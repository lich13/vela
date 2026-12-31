//! Health permits and terminal settlement shared by HTTP, native WebSocket and
//! admission. Keep ownership/drop order independent of either transport.
use super::{
    circuit::{Outcome, Permit},
    model::Settings,
    Gateway, Route,
};
use crate::events::{Action, Reason};
use std::time::Duration;

/// An ephemeral receipt bound to this emitted event. Cached health causes are
/// deliberately unconfirmed; their presence cannot suppress a new failure.
pub(super) struct Reported {
    pub record: crate::events::Record,
    pub queued: bool,
}
impl std::ops::Deref for Reported {
    type Target = crate::events::Record;
    fn deref(&self) -> &Self::Target {
        &self.record
    }
}
impl From<crate::events::Record> for Reported {
    fn from(record: crate::events::Record) -> Self {
        Self {
            record,
            queued: false,
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn observe_protocol(
    protocol: &super::protocol::Protocol,
    permits: &mut Permits,
    cfg: &Settings,
    g: &Gateway,
    route: &Route,
    model: Option<&str>,
    status: Option<u16>,
    attempt: usize,
) {
    if permits.provider.is_some() {
        let reason = match protocol.terminal() {
            Some(super::protocol::Terminal::ModelUnavailable) => Some(Reason::ModelUnavailable),
            Some(super::protocol::Terminal::Failure) if protocol.transport_failure() => {
                Some(Reason::Network)
            }
            Some(super::protocol::Terminal::Failure) if status.is_some_and(|value| value < 400) => {
                Some(Reason::ProtocolError)
            }
            Some(super::protocol::Terminal::Failure) => Some(Reason::UpstreamService),
            Some(super::protocol::Terminal::Rejected)
                if protocol.observation.error != crate::events::Details::default() =>
            {
                Some(Reason::ProtocolError)
            }
            _ => None,
        };
        if let Some(reason) = reason {
            let mut details = protocol.observation.error.clone();
            details.phase = Some(crate::events::Phase::Stream);
            details.wait_seconds = protocol
                .observation
                .retry_after
                .map(|d| d.as_secs().saturating_add(u64::from(d.subsec_nanos() > 0)));
            details.counted_failure = Some(
                !route.endless()
                    && (reason == Reason::Network || reason == Reason::UpstreamService),
            );
            protocol.report_failure(|| {
                permits.report(
                    g,
                    route,
                    model,
                    reason,
                    Action::Returned,
                    status,
                    attempt,
                    details,
                )
            });
        }
    }
    settle_protocol_for(protocol, permits, cfg, status, route.endless());
}
pub(super) fn settle_protocol(
    protocol: &super::protocol::Protocol,
    permits: &mut Permits,
    cfg: &Settings,
    status: Option<u16>,
) {
    settle_protocol_for(protocol, permits, cfg, status, false);
}
fn settle_protocol_for(
    protocol: &super::protocol::Protocol,
    permits: &mut Permits,
    cfg: &Settings,
    status: Option<u16>,
    endless: bool,
) {
    use super::protocol::Terminal;
    if !matches!(
        protocol.terminal(),
        None | Some(Terminal::Success | Terminal::Limited)
    ) && protocol.observation.error.error_basis.is_some()
    {
        // Endless mode keeps retrying the provider, so only a rejection that
        // cannot recover leaves a cooldown behind.
        if endless
            && !matches!(
                super::failure_policy::outcome(
                    status,
                    &protocol.observation.error,
                    protocol.observation.retry_after
                ),
                Outcome::HardRejected(_)
            )
        {
            permits.observed(cfg);
            return;
        }
        permits.policy(
            cfg,
            status,
            &protocol.observation.error,
            protocol.observation.retry_after,
        );
        return;
    }
    match protocol.terminal() {
        Some(Terminal::Success | Terminal::Limited) => permits.success(cfg),
        Some(Terminal::Failure)
            if protocol.transport_failure() || status.is_none_or(|value| value >= 400) =>
        {
            if endless {
                permits.observed(cfg);
            } else {
                permits.failure(cfg, None);
            }
        }
        Some(_) => permits.neutral(cfg),
        None => (),
    }
}
pub(super) fn publish(g: &Gateway, event: crate::events::Record) -> Reported {
    let queued =
        g.0.diagnostics
            .lock()
            .as_ref()
            .is_some_and(|service| service.emit_checked(event.clone()));
    Reported {
        record: event,
        queued,
    }
}

pub(super) struct Permits {
    provider: Option<Permit>,
    model: Option<Permit>,
    /// The second permit is of a tool the provider runs beside its models.
    tool: bool,
    scope: crate::events::HealthScope,
    failure: Option<(Option<u16>, crate::events::Details)>,
    /// The scheduler that admitted the request, and its provider there. It is
    /// told once when the permits are back.
    admitted: Option<(super::admission::Scheduler, String)>,
    /// Whom to ask when the provider has quota again, once it rests for want
    /// of it.
    spent: Option<(Gateway, String)>,
}
impl Drop for Permits {
    fn drop(&mut self) {
        // Permits that were never settled go back before the scheduler looks.
        self.provider = None;
        self.model = None;
        self.returned();
    }
}
impl Permits {
    /// Has `scheduler` look at the provider again once these permits are back.
    pub(super) fn admitted_by(&mut self, scheduler: super::admission::Scheduler, provider: String) {
        self.admitted = Some((scheduler, provider));
    }

    /// Both permits are back with their circuits.
    fn returned(&mut self) {
        if let Some((scheduler, provider)) = self.admitted.take() {
            scheduler.settled(&provider);
        }
    }

    /// Where a failure that would be settled at `scope` is. A tool has limits
    /// and faults of its own: whatever goes wrong with a call of one stays on
    /// the tool's circuit, and the provider's conversations are not judged by
    /// it.
    fn scoped(&self, scope: crate::events::HealthScope) -> crate::events::HealthScope {
        if self.tool && scope == crate::events::HealthScope::Provider {
            crate::events::HealthScope::Model
        } else {
            scope
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn report(
        &mut self,
        g: &Gateway,
        route: &Route,
        model: Option<&str>,
        reason: Reason,
        action: Action,
        status: Option<u16>,
        attempt: usize,
        details: crate::events::Details,
    ) -> Reported {
        let event = self.prepare_report(g, route, model, reason, action, status, attempt, details);
        publish(g, event)
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn prepare_report(
        &mut self,
        g: &Gateway,
        route: &Route,
        model: Option<&str>,
        mut reason: Reason,
        action: Action,
        status: Option<u16>,
        attempt: usize,
        mut details: crate::events::Details,
    ) -> crate::events::Record {
        use crate::events::{HealthScope, Phase};
        if details.error_basis.is_some() {
            let policy = super::failure_policy::decision(status, &details);
            details.counted_failure = Some(!route.endless() && policy.counted_failure);
            reason = policy.reason;
            if !route.endless() && !policy.hard && !policy.temporary && !policy.counted_failure {
                details.wait_seconds = None;
            }
        }
        self.scope = self.scoped(details.health_scope.unwrap_or_else(|| {
            if (reason == Reason::Network
                && status.is_none()
                && matches!(details.phase, Some(Phase::Connect | Phase::WsHandshake)))
                || (self.model.is_none() && super::failure_policy::temporary(&details))
            {
                HealthScope::Provider
            } else if self.model.is_some() {
                HealthScope::Model
            } else {
                HealthScope::Request
            }
        }));
        let target = match self.scope {
            HealthScope::Provider => &mut self.provider,
            _ => &mut self.model,
        };
        if let Some(permit) = target {
            let cfg = g.0.inner.lock().store.settings.clone();
            if let Some(delay) = permit.prepare_delay(&cfg, &details) {
                details.wait_seconds =
                    Some(delay.as_millis().div_ceil(1000).min(u128::from(u64::MAX)) as u64);
            }
        }
        if self.scope == HealthScope::Provider
            && matches!(
                details.error_basis,
                Some(crate::events::ErrorBasis::Rpm | crate::events::ErrorBasis::Rps)
            )
        {
            details.rpm_wait_reason = Some(crate::events::RpmWaitReason::UpstreamBackoff);
        }
        details.health_scope = Some(self.scope);
        self.spent = (details.error_basis == Some(crate::events::ErrorBasis::QuotaExhausted)
            && !route.endless())
        .then(|| (g.clone(), route.provider.id.clone()));
        self.failure = Some((status, details.clone()));
        if self.scope == HealthScope::Request {
            details.counted_failure = Some(false);
        }
        if details.upstream_code.is_none() && details.local_code.is_none() {
            details.local_code = serde_json::to_value(reason.code())
                .ok()
                .and_then(|v| v.as_str().map(str::to_owned));
        }
        let mut event = crate::events::Record::new(
            Some(g.0.client),
            Some(&route.provider.id),
            model,
            reason,
            action,
            status,
            Some(attempt.min(u32::MAX as usize) as u32),
        );
        event.details = details.sanitized();
        let target = match self.scope {
            HealthScope::Provider => &mut self.provider,
            _ => &mut self.model,
        };
        if let Some(p) = target {
            p.set_failure_event(event.clone());
        }
        event
    }

    fn settle_raw(&mut self, cfg: &Settings, outcome: Outcome) {
        use crate::events::HealthScope;
        match self.scope {
            HealthScope::Provider => {
                let rests = matches!(outcome, Outcome::HardRejected(_));
                if let Some(p) = self.provider.take() {
                    p.finish(outcome, cfg);
                }
                if let Some((g, id)) = self.spent.take().filter(|_| rests) {
                    g.turned_away_for_quota(&id);
                }
                if let Some(p) = self.model.take() {
                    p.finish(Outcome::Neutral, cfg);
                }
            }
            HealthScope::Model => {
                if let Some(p) = self.model.take() {
                    p.finish(outcome, cfg);
                }
                if let Some(p) = self.provider.take() {
                    p.finish(Outcome::Neutral, cfg);
                }
            }
            HealthScope::Request => self.neutral(cfg),
        }
        self.returned();
    }
    fn settle(&mut self, cfg: &Settings, outcome: Outcome) {
        let outcome = match (&self.failure, outcome) {
            (
                Some((status, details)),
                Outcome::Failure(retry)
                | Outcome::RateLimited(retry)
                | Outcome::CapacityLimited(retry),
            ) if details.error_basis.is_some() => {
                super::failure_policy::outcome(*status, details, retry)
            }
            (_, outcome) => outcome,
        };
        self.settle_raw(cfg, outcome);
    }
    pub(super) fn observed(&mut self, cfg: &Settings) {
        self.settle_raw(cfg, Outcome::Observed);
    }
    pub(super) fn capacity_limited(&mut self, cfg: &Settings, retry: Option<Duration>) {
        self.settle(cfg, Outcome::CapacityLimited(retry));
    }
    pub(super) fn rate_limited(&mut self, cfg: &Settings, retry: Option<Duration>) {
        self.settle(cfg, Outcome::RateLimited(retry));
    }
    pub(super) fn policy(
        &mut self,
        cfg: &Settings,
        status: Option<u16>,
        details: &crate::events::Details,
        retry: Option<Duration>,
    ) {
        if self.failure.is_none() {
            self.scope = self.scoped(details.health_scope.unwrap_or_else(|| {
                if self.model.is_none() && super::failure_policy::temporary(details) {
                    crate::events::HealthScope::Provider
                } else {
                    self.scope
                }
            }));
            let mut timing = details.clone();
            timing.wait_seconds = retry.map(|d| d.as_secs() + u64::from(d.subsec_nanos() > 0));
            let target = if self.scope == crate::events::HealthScope::Provider {
                &mut self.provider
            } else {
                &mut self.model
            };
            if let Some(permit) = target {
                permit.prepare_delay(cfg, &timing);
            }
        }
        self.settle(cfg, super::failure_policy::outcome(status, details, retry));
    }
    pub(super) fn acquire_for(
        route: &Route,
        requirement: &super::routing::Requirement,
    ) -> Option<Self> {
        let provider = route.provider_circuit.acquire_for(route.endless())?;
        let model = match route.model_circuit(requirement) {
            Some(circuit) => Some(circuit.acquire_for(route.endless())?),
            None => None,
        };
        let scope = if model.is_some() {
            crate::events::HealthScope::Model
        } else {
            crate::events::HealthScope::Request
        };
        Some(Self {
            provider: Some(provider),
            model,
            tool: matches!(
                requirement,
                super::routing::Requirement::Tool(_) | super::routing::Requirement::App(_)
            ),
            scope,
            failure: None,
            admitted: None,
            spent: None,
        })
    }
    pub(super) fn success(&mut self, cfg: &Settings) {
        if let Some(p) = self.provider.take() {
            p.finish(Outcome::Success, cfg);
        }
        if let Some(p) = self.model.take() {
            p.finish(Outcome::Success, cfg);
        }
        self.returned();
    }
    pub(super) fn neutral(&mut self, cfg: &Settings) {
        if let Some(p) = self.provider.take() {
            p.finish(Outcome::Neutral, cfg);
        }
        if let Some(p) = self.model.take() {
            p.finish(Outcome::Neutral, cfg);
        }
        self.returned();
    }
    pub(super) fn failure(&mut self, cfg: &Settings, retry: Option<Duration>) {
        self.settle(cfg, Outcome::Failure(retry));
    }
}
