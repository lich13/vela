//! What the gateway tells the event log and the usage ledger.
use super::*;

impl Gateway {
    /// `entry_key` is the id of the handed-out key the request came in with,
    /// and `None` for the client's own.
    pub(super) fn usage_operation(
        &self,
        model: Option<&str>,
        operation: crate::usage::model::Operation,
        entry_key: Option<&str>,
    ) -> Option<crate::usage::Trace> {
        self.0
            .usage
            .lock()
            .as_ref()
            .map(|s| s.begin_operation(self.0.client.usage_name(), model, operation, entry_key))
    }
    /// Tells of the circuits that opened since, and of those told of that
    /// closed. Called round after round.
    pub fn report_diagnostics(&self) {
        let circuits: Vec<_> = {
            let state = self.request_state();
            state
                .circuits
                .values()
                .cloned()
                .chain(
                    state
                        .model_circuits
                        .values()
                        .flat_map(model_health::Models::circuits),
                )
                .collect()
        };
        let Some(events) = self.0.diagnostics.lock().clone() else {
            return;
        };
        let mut open = self.0.open.lock();
        for circuit in &circuits {
            let Some(event) = circuit.take_open_event() else {
                continue;
            };
            let (provider, scope) = (event.provider_id.clone(), event.details.health_scope);
            let key = crate::notice::Key {
                reason: crate::notice::Reason::CircuitOpen,
                platform: Some(self.0.client),
                provider,
                model: (event.model.clone())
                    .filter(|_| scope != Some(crate::events::HealthScope::Provider)),
            };
            events.emit(event);
            open.insert(key, circuit.clone());
        }
        open.retain(|key, circuit| {
            // One of a provider that changed or went is asked no more.
            let stands = circuits.iter().any(|held| held.is(circuit)) && !circuit.closed();
            if !stands {
                events.notices().clear(key);
            }
            stands
        });
    }
    pub fn set_diagnostics(&self, events: crate::events::Service) {
        self.0.endpoints.diagnostics(self.0.client, events.clone());
        self.0
            .compaction
            .notifications(self.0.client, events.clone());
        self.0
            .compaction
            .provider_names(&self.0.inner.lock().store.providers);
        *self.0.diagnostics.lock() = Some(events);
    }
    pub(super) fn record(
        &self,
        provider: Option<&str>,
        model: Option<&str>,
        reason: crate::events::Reason,
        action: crate::events::Action,
        status: Option<u16>,
        attempt: Option<u32>,
    ) {
        if let Some(events) = self.0.diagnostics.lock().as_ref() {
            events.emit(crate::events::Record::new(
                Some(self.0.client),
                provider,
                model,
                reason,
                action,
                status,
                attempt,
            ));
        }
    }
    pub(super) fn record_final(
        &self,
        cause: Option<&health_settlement::Reported>,
        reported: bool,
        provider: Option<&str>,
        model: Option<&str>,
        status: Option<u16>,
        attempt: usize,
    ) {
        use crate::events::{Action, Reason};
        if let Some(cause) = cause.filter(|cause| reported && cause.queued) {
            if let Some(events) = self.0.diagnostics.lock().as_ref() {
                events.notices().gave_up(cause);
            }
            return;
        }
        let mut event = crate::events::Record::new(
            Some(self.0.client),
            provider,
            model,
            Reason::FailoverExhausted,
            Action::Returned,
            cause.and_then(|c| c.status).or(status),
            Some(attempt.min(u32::MAX as usize) as u32),
        );
        if let Some(cause) = cause {
            event.details = cause.details.clone();
            event.details.cause_id = Some(cause.id.clone());
        }
        if cause.is_none() {
            event.details.local_code = Some(code::NO_ELIGIBLE_PROVIDER.into());
            event.details.message = Some("没有符合当前路由条件的可用供应商".into());
        }
        if let Some(service) = self.0.diagnostics.lock().as_ref() {
            service.emit(event);
        }
    }
    pub(super) fn record_policy_rejection(
        &self,
        model: Option<&str>,
        websocket: bool,
        message: &'static str,
    ) {
        use crate::events::{Action, Details, Phase, Reason, Record};
        let mut event = Record::new(
            Some(self.0.client),
            None,
            model,
            Reason::ProtocolError,
            Action::Returned,
            (!websocket).then_some(503),
            Some(0),
        );
        event.details = Details {
            local_code: Some(code::NO_ELIGIBLE_PROVIDER.into()),
            message: Some(message.into()),
            phase: Some(Phase::Admission),
            counted_failure: Some(false),
            ..Default::default()
        };
        if let Some(service) = self.0.diagnostics.lock().as_ref() {
            service.emit(event);
        }
    }
}
