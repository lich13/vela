//! Attempt policy and delivery settlement shared by the transports. HTTP body
//! error frames and native WebSocket close frames keep their own wire encoding.
//! Protocol::finish remains the single usage/terminal finalizer.
use super::protocol::{Delivery, DownstreamError, Protocol};
use crate::errors::code;
use std::sync::Arc;

/// Transport failures are replayable only before any response data arrives.
/// Explicit, fully parsed first-event rejections have a separate eligibility path.
pub(super) fn transport_retry(received: bool, eligible: bool, failure: &str) -> bool {
    eligible && !received && failure != code::FIRST_BYTE_TIMEOUT
}

/// `ids`, the providers a request may go to as the gateway now stands in
/// their order, without hard-denied provider versions, and the routes among
/// them that speak the request path.
pub(super) fn queue(
    gateway: &super::Gateway,
    mut ids: Vec<String>,
    hard_denied: &std::collections::HashSet<(String, String)>,
    path: &str,
) -> (Vec<String>, std::collections::HashMap<String, super::Route>) {
    let snapshot = gateway.routes_snapshot(Some(&ids));
    let mut routes = std::collections::HashMap::with_capacity(snapshot.len());
    ids.retain(|id| {
        let Some(route) = snapshot
            .get(id)
            .filter(|route| !hard_denied.contains(&(id.clone(), route.provider.version.clone())))
        else {
            return false;
        };
        if route.accepts_protocol(path) {
            routes.insert(id.clone(), route.clone());
        }
        true
    });
    (ids, routes)
}

/// Keeps the candidates that serve the model when any does. Says whether one
/// did, and whether a provider that takes new threads was passed over for
/// not serving it.
pub(super) fn serving_model(
    candidates: &mut Vec<super::Route>,
    requirement: &super::routing::Requirement,
    ownership: Option<&super::compaction::Lease>,
) -> (bool, bool) {
    let serves = |r: &super::Route| requirement.allows(r.provider.allowed_models.as_deref());
    let any = candidates.iter().any(serves);
    let new_thread_denied = ownership
        .is_some_and(|lease| lease.admission_policy().0 == super::compaction::Intake::NewThread)
        && candidates
            .iter()
            .any(|r| r.provider.take_new_threads && !serves(r));
    if any {
        candidates.retain(serves);
    }
    (any, new_thread_denied)
}

pub(super) struct DeliveryGuard {
    pub delivery: Arc<Delivery>,
    pub complete: bool,
}
impl Drop for DeliveryGuard {
    fn drop(&mut self) {
        if !self.complete {
            self.delivery.dropped();
        }
    }
}

#[derive(Clone, Copy)]
pub(super) enum DownstreamEnd {
    Closed,
    Timeout(u64),
    PeerClosed { error: u8, writing: bool },
}
impl DownstreamEnd {
    pub fn record(self, delivery: &Delivery, protocol: &mut Protocol) {
        match self {
            Self::Timeout(seconds) => {
                delivery.event("downstream_write_timeout");
                let _ = delivery.error.compare_exchange(
                    0,
                    DownstreamError::WriteTimeout.into(),
                    std::sync::atomic::Ordering::AcqRel,
                    std::sync::atomic::Ordering::Relaxed,
                );
                protocol.timeout("downstream_write", seconds);
                delivery.settle();
            }
            Self::Closed if !delivery.is_settled() => delivery.dropped(),
            Self::Closed => (),
            Self::PeerClosed { error, writing } => {
                delivery.failed(if error != 0 {
                    error
                } else if writing {
                    DownstreamError::ConnectionError.into()
                } else {
                    DownstreamError::Closed.into()
                });
            }
        }
    }
}

/// Whether another queued provider could take this request now. It reads the
/// admission gate without reserving anything; the next admission checks the
/// same gate again when it takes a slot.
#[allow(clippy::too_many_arguments)]
pub(super) fn fallback_action(
    gateway: &super::Gateway,
    current: &str,
    candidates: Vec<super::Route>,
    requirement: &super::routing::Requirement,
    needs: super::ability::Needs,
    path: &str,
    lease: Option<&super::compaction::Lease>,
    unidentified: bool,
    allowed: bool,
) -> crate::events::Action {
    use crate::events::Action;
    if !allowed {
        return Action::Returned;
    }
    let queued = gateway.routing_ids(None);
    let eligible = |routes| {
        if let Some(lease) = lease {
            lease.preview_after_failure(routes, requirement)
        } else if unidentified {
            super::compaction::unidentified_candidates(routes)
        } else {
            routes
        }
    };
    // The current request still filters its retained route snapshots before
    // admission revalidates live configuration. A newly relaxed receiver
    // policy cannot make a previously ineligible snapshot a real fallback.
    let matches_request = |route: &super::Route| {
        route.provider.id != current
            && route.accepts_protocol(path)
            && requirement.allows(route.provider.allowed_models.as_deref())
            && gateway.admits(route, needs)
    };
    let candidates = eligible(candidates.into_iter().filter(matches_request).collect());
    let live_routes = gateway.routes_snapshot(Some(&queued));
    let candidates = eligible(
        candidates
            .into_iter()
            .filter_map(|route| {
                live_routes
                    .get(&route.provider.id)
                    .filter(|live| live.provider.version == route.provider.version)
                    .cloned()
            })
            .filter(|route| queued.contains(&route.provider.id) && matches_request(route))
            .collect(),
    );
    let gates = gateway
        .0
        .admission
        .peek(&candidates.iter().collect::<Vec<_>>(), requirement);
    if gates.contains(&super::admission::Gate::Ready) {
        Action::TryingNext
    } else {
        Action::Returned
    }
}

/// Whether a failed attempt may move on to another queued provider at all.
pub(super) fn may_fail_over(
    manual: bool,
    pinned: Option<&str>,
    unknown_affinity: bool,
    ordinary_attempts: usize,
    max_retries: usize,
) -> bool {
    !manual && pinned.is_none() && !unknown_affinity && ordinary_attempts <= max_retries
}

/// `fallback_action` over the route snapshots this request retained.
#[allow(clippy::too_many_arguments)]
pub(super) fn retained_fallback(
    gateway: &super::Gateway,
    current: &str,
    ids: &[String],
    routes: &std::collections::HashMap<String, super::Route>,
    requirement: &super::routing::Requirement,
    needs: super::ability::Needs,
    path: &str,
    lease: Option<&super::compaction::Lease>,
    unidentified: bool,
    allowed: bool,
) -> crate::events::Action {
    fallback_action(
        gateway,
        current,
        ids.iter()
            .filter_map(|id| routes.get(id).cloned())
            .collect(),
        requirement,
        needs,
        path,
        lease,
        unidentified,
        allowed,
    )
}

/// Whether a request that failed at `route` stays there for its short retries:
/// the conversation is that provider's, chosen by hand or owned where Codex is
/// the client, given by its profile where DeepSeek Harness is, and an ordinary
/// attempt is left. Whether the failure leaves the request to be sent again at
/// all is the caller's to say.
pub(super) fn stays(
    route: &super::Route,
    pinned: Option<&str>,
    ownership: Option<&super::compaction::Lease>,
    fixed_dsh: Option<&str>,
    ordinary_attempts: usize,
    cfg: &super::Settings,
) -> bool {
    let id = route.provider.id.as_str();
    let codex = || pinned == Some(id) || ownership.is_some_and(|lease| lease.owns(id));
    ordinary_attempts <= cfg.max_retries
        && ((route.client_id == super::ClientId::Codex && codex()) || fixed_dsh == Some(id))
}

/// A provider that failed transiently is retried in place while it stays
/// available, or while its closed circuit only honours an upstream Retry-After.
pub(super) fn same_provider_delay(
    retry_same: bool,
    health: &super::Health,
    retries: &mut u8,
    retry_after: Option<std::time::Duration>,
) -> Option<std::time::Duration> {
    (retry_same
        && (health.available
            || (health.state == super::circuit::CircuitState::Closed
                && health.cooldown_reason.as_deref() == Some("retry_after"))))
    .then(|| super::routing::transient_delay(retries, retry_after))
    .flatten()
}
