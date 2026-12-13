use super::{
    admission::{CapacitySource, Rejected},
    Gateway, Route,
};
use crate::events::{Action, ErrorBasis, HealthScope, Level, Phase, QuotaVerdict, Record};
use std::time::Duration;

impl Gateway {
    pub(super) fn capacity_cause(
        &self,
        provider: &str,
        model: Option<&str>,
        health: &super::circuit::Health,
    ) -> Option<Record> {
        let cause = health
            .cause
            .as_ref()
            .filter(|cause| cause.error_basis == Some(ErrorBasis::UsageLimit))?;
        let mut event = Record::new(
            Some(self.0.client),
            Some(provider),
            model,
            cause.reason,
            Action::Waiting,
            cause.status,
            None,
        );
        event.id = cause.event_id.clone();
        event.details.error_basis = cause.error_basis;
        event.details.upstream_code = Some(cause.code.clone());
        event.details.upstream_reason = cause.upstream_reason.clone();
        // A provider shut until it is reset has no wait to show.
        event.details.wait_seconds = health.retry_seconds();
        Some(event)
    }
    /// The capacity timer is started once, before querying. Dropping this future
    /// releases both the waiter and the last subscription to an error probe.
    pub(super) async fn wait_capacity_checked(
        &self,
        sources: &[CapacitySource],
        delay: Duration,
        max_waiting: usize,
        owner: bool,
        route: Option<&Route>,
        event: Option<&Record>,
    ) -> Result<bool, Rejected> {
        let query = route
            .filter(|route| {
                self.is_mode_eligible(&route.provider.id)
                    && event.is_some_and(|e| e.details.error_basis == Some(ErrorBasis::UsageLimit))
            })
            .and_then(|route| {
                self.query_input(&route.provider.id).ok().filter(|q| {
                    q.version == self.0.inner.lock().cached_quota_version(&route.provider)
                })
            });
        // Keep one cancellable waiter while the query is pending, even when
        // the configured retry is shorter than its ten-second deadline. The
        // original retry clock continues running and is never started again.
        let hold = if query.is_some() {
            delay.max(Duration::from_secs(10))
        } else {
            delay
        };
        let retry_clock = tokio::time::sleep(delay);
        tokio::pin!(retry_clock);
        let waiting = async {
            if owner {
                self.0
                    .admission
                    .wait_owner_capacity(sources, hold, max_waiting)
                    .await
            } else {
                self.0
                    .admission
                    .wait_capacity(sources, hold, max_waiting)
                    .await
            }
        };
        tokio::pin!(waiting);
        let Some(query) = query else {
            return waiting.await.map(|()| false);
        };
        let id = query.id.clone();
        let version = query.version.clone();
        let probe = self.0.quota.probe(query);
        tokio::pin!(probe);
        let check = tokio::select! {
            biased;
            result = &mut waiting => return result.map(|()| false),
            check = &mut probe => check,
        };
        // A reset/configuration notification may race the HTTP response. Never
        // authorize another provider with stale credentials or a reset waiter.
        if !self.0.admission.capacity_current(sources)
            || !self.query_input(&id).is_ok_and(|q| q.version == version)
            || self.route(&id).is_none_or(|_| !self.is_mode_eligible(&id))
        {
            return waiting.await.map(|()| false);
        }
        self.changed();
        let exhausted = check.verdict == QuotaVerdict::Exhausted;
        if let Some(previous) = event {
            let mut record = Record::new(
                Some(self.0.client),
                Some(&id),
                previous.model.as_deref(),
                previous.reason,
                if exhausted {
                    Action::TryingNext
                } else {
                    Action::Waiting
                },
                previous.status,
                previous.attempt,
            );
            record.level = Level::Info;
            record.details = previous.details.clone();
            record.details.phase = Some(Phase::Admission);
            record.details.health_scope = Some(HealthScope::Request);
            record.details.counted_failure = Some(false);
            record.details.cause_id = Some(previous.id.clone());
            record.details.quota_check = Some(check);
            if exhausted {
                record.details.error_basis = Some(ErrorBasis::QuotaExhausted);
                record.details.wait_seconds = None;
            }
            if let Some(service) = self.0.diagnostics.lock().as_ref() {
                service.emit(record);
            }
        }
        if exhausted {
            return Ok(true);
        }
        tokio::select! {
            biased;
            result = &mut waiting => result.map(|()| false),
            _ = &mut retry_clock => Ok(false),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gateway::{
        circuit::{Circuit, Outcome},
        model::Settings,
    };

    #[test]
    fn a_usage_limit_shows_its_wait_unless_only_a_reset_ends_it() {
        let data = tempfile::tempdir().unwrap();
        let gateway = Gateway::new(data.path().to_path_buf()).unwrap();
        // The wait shown for a provider whose usage limit asked for `wait`.
        let shown = |wait: Duration| {
            let circuit = Circuit::default();
            let mut event = Record::new(
                None,
                Some("fixture-provider"),
                None,
                crate::events::Reason::RateLimit,
                Action::Returned,
                Some(429),
                None,
            );
            event.details.error_basis = Some(ErrorBasis::UsageLimit);
            let mut permit = circuit.acquire().unwrap();
            permit.set_failure_event(event);
            permit.finish(Outcome::RateLimited(Some(wait)), &Settings::default());
            gateway
                .capacity_cause("fixture-provider", None, &circuit.health())
                .expect("a usage limit is the cause")
                .details
                .wait_seconds
        };
        assert!(matches!(shown(Duration::from_secs(90)), Some(90..=91)));
        // A wait the clock cannot hold lasts until the provider is reset.
        assert_eq!(shown(Duration::MAX), None);
    }
}
