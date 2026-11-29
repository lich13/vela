// 覆盖模型隔离后的健康状态与恢复探测。
use super::super::{
    circuit::{CircuitState, Outcome},
    model::Settings,
};
use super::Models;
use crate::{
    events::{Action, Reason, Record},
    gateway::ClientId,
};

const PROVIDER: &str = "00000000-0000-0000-0000-000000000001";

#[test]
fn model_health_retains_half_open_probe_until_success_threshold() {
    let models = Models::default();
    let circuit = models.circuit("fixture-model");
    let settings = Settings {
        failure_threshold: 1,
        success_threshold: 2,
        cooldown_seconds: 0,
        ..Settings::default()
    };

    let mut failure = circuit.acquire().expect("initial circuit permit");
    failure.set_failure_event(Record::new(
        Some(ClientId::Codex),
        Some(PROVIDER),
        Some("fixture-model"),
        Reason::Authentication,
        Action::Returned,
        Some(401),
        Some(1),
    ));
    failure.finish(Outcome::Failure(None), &settings);
    assert_eq!(circuit.health().state, CircuitState::Open);

    circuit
        .acquire()
        .expect("expired circuit permits a recovery probe")
        .finish(Outcome::Success, &settings);
    let after_first_success = models.states();
    assert_eq!(after_first_success.len(), 1);
    assert_eq!(after_first_success[0].health.state, CircuitState::HalfOpen);
    assert!(after_first_success[0].health.available);
    assert_eq!(after_first_success[0].health.failures, 0);
    assert!(after_first_success[0].health.cause.is_none());

    circuit
        .acquire()
        .expect("half-open circuit permits the second recovery probe")
        .finish(Outcome::Success, &settings);
    assert_eq!(circuit.health().state, CircuitState::Closed);
    assert!(models.states().is_empty());
}

#[test]
fn full_cache_preserves_single_recovery_probe_on_expired_cooldown_and_reclaims_idle_window() {
    use std::time::Duration;

    let models = Models::default();
    let settings = Settings {
        failure_threshold: 1,
        transient_failure_threshold: 3,
        success_threshold: 1,
        cooldown_seconds: 0,
        capacity_retry_seconds: 0,
        rate_limit_seconds: 0,
        ..Settings::default()
    };

    // Target 1: Open circuit whose cooldown (0s) has already expired, waiting for single probe.
    let open_expired = models.circuit("expired-open-model");
    let mut p1 = open_expired.acquire().expect("initial permit");
    p1.set_failure_event(Record::new(
        Some(ClientId::Codex),
        Some(PROVIDER),
        Some("expired-open-model"),
        Reason::Authentication,
        Action::Returned,
        Some(500),
        Some(1),
    ));
    p1.finish(Outcome::Failure(None), &settings);
    drop(open_expired);

    // Target 2: Cooldown circuit (retry_until) whose cooldown has already expired, waiting for single retry_probe.
    let retry_expired = models.circuit("expired-retry-model");
    let mut p2 = retry_expired.acquire().expect("initial permit");
    p2.set_failure_event(Record::new(
        Some(ClientId::Codex),
        Some(PROVIDER),
        Some("expired-retry-model"),
        Reason::RateLimit,
        Action::Waiting,
        Some(429),
        Some(1),
    ));
    p2.finish(Outcome::CapacityLimited(Some(Duration::ZERO)), &settings);
    drop(retry_expired);

    // Fill remaining 1022 slots with sub-threshold Closed failures, then age 10 of them past 60s.
    for idx in 0..1022 {
        let name = format!("filler-model-{idx}");
        let c = models.circuit(&name);
        let mut pf = c.acquire().expect("filler permit");
        let mut ev = Record::new(
            Some(ClientId::Codex),
            Some(PROVIDER),
            Some(&name),
            Reason::UpstreamService,
            Action::TryingNext,
            Some(502),
            Some(1),
        );
        ev.details.error_basis = Some(crate::events::ErrorBasis::ServiceError);
        pf.set_failure_event(ev);
        pf.finish(Outcome::Failure(None), &settings);
        if idx < 10 {
            c.backdate_samples_for_test(Duration::from_secs(61));
        }
    }

    // Triggering a 1025th model runs `retain(|_, c| !c.discardable())`:
    // aged sub-threshold Closed entries are reclaimed, while both expired-cooldown circuits stay!
    let fresh = models.circuit("overflow-new-model");
    drop(fresh);

    let open_after = models.circuit("expired-open-model");
    let first_open_probe = open_after.acquire();
    let second_open_probe = open_after.acquire();
    assert!(
        first_open_probe.is_some(),
        "expired open circuit must allow the first recovery probe"
    );
    assert!(
        second_open_probe.is_none(),
        "concurrent request must not bypass single recovery probe after full-cache sweep"
    );
    first_open_probe
        .unwrap()
        .finish(Outcome::Success, &settings);

    let retry_after = models.circuit("expired-retry-model");
    let first_retry_probe = retry_after.acquire();
    let second_retry_probe = retry_after.acquire();
    assert!(
        first_retry_probe.is_some(),
        "expired retry cooldown circuit must allow the first recovery probe"
    );
    assert!(
        second_retry_probe.is_none(),
        "concurrent request must not bypass single retry_probe after full-cache sweep"
    );
    first_retry_probe
        .unwrap()
        .finish(Outcome::Success, &settings);
}
