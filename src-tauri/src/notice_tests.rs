use super::*;
use crate::events::{CircuitEvidence, Details};

const PROVIDER: &str = "00000000-0000-0000-0000-000000000001";
const CLIENT: ClientId = ClientId::Codex;

fn named() -> Notices {
    let notices = Notices::default();
    notices.providers(CLIENT, [(PROVIDER, "Fixture")].into_iter());
    notices
}
fn record(reason: Told, action: Action, basis: Option<ErrorBasis>) -> Record {
    let mut record = Record::new(
        Some(CLIENT),
        Some(PROVIDER),
        Some("fixture-model"),
        reason,
        action,
        None,
        Some(1),
    );
    record.details.error_basis = basis;
    record
}
fn failure() -> Record {
    record(
        Told::UpstreamService,
        Action::Returned,
        Some(ErrorBasis::ServiceError),
    )
}
fn sent(receiver: &mut broadcast::Receiver<Notice>) -> Vec<Notice> {
    std::iter::from_fn(|| receiver.try_recv().ok()).collect()
}
fn said(receiver: &mut broadcast::Receiver<Notice>) -> Vec<(Reason, State, u32)> {
    let sent = sent(receiver);
    sent.iter().map(|n| (n.reason, n.state, n.count)).collect()
}
/// `time` from now, as `settle` would see it by then.
fn later(notices: &Notices, time: Duration) {
    notices.settle_at(Instant::now() + time);
}

#[test]
fn a_failure_is_told_of_at_once_then_counted_and_ends_when_requests_are_answered_again() {
    let notices = named();
    let mut heard = notices.subscribe();
    notices.follow(&failure());
    let first = sent(&mut heard).remove(0);
    assert_eq!(first.reason, Reason::RequestFailed);
    assert_eq!(first.category, Category::Fault);
    assert_eq!(first.cause, Some(Cause::Service));
    assert_eq!(first.provider.as_ref().unwrap().name, "Fixture");
    assert_eq!((first.seq, first.count), (1, 1));

    // More of the same wait for the next round rather than each being sent.
    for _ in 0..11 {
        notices.follow(&failure());
    }
    notices.settle();
    assert_eq!(said(&mut heard), []);
    later(&notices, AGAIN);
    assert_eq!(
        said(&mut heard),
        [(Reason::RequestFailed, State::Raised, 12)]
    );

    // An answer of another provider's says nothing of this one, and one of
    // its own not until it has gone well for a while.
    notices.succeeded(CLIENT, "another");
    later(&notices, WELL_FOR);
    notices.succeeded(CLIENT, PROVIDER);
    notices.settle();
    assert_eq!(said(&mut heard), []);
    later(&notices, WELL_FOR);
    assert_eq!(
        said(&mut heard),
        [(Reason::RequestFailed, State::Cleared, 1)]
    );
    assert!(!notices.any());

    // It fails again: that is news once more.
    notices.follow(&failure());
    assert_eq!(
        said(&mut heard),
        [(Reason::RequestFailed, State::Raised, 1)]
    );
}

#[test]
fn a_failure_between_two_good_answers_keeps_the_condition_standing() {
    let notices = named();
    let mut heard = notices.subscribe();
    notices.follow(&failure());
    notices.succeeded(CLIENT, PROVIDER);
    notices.follow(&failure());
    later(&notices, WELL_FOR);
    assert!(notices.any());
    assert!(said(&mut heard)
        .iter()
        .all(|(_, state, _)| *state == State::Raised));
}

#[test]
fn a_request_told_of_twice_is_counted_once() {
    let notices = named();
    let mut heard = notices.subscribe();
    let failed = failure();
    notices.follow(&failed);
    notices.gave_up(&failed);
    let mut summed_up = record(
        Told::FailoverExhausted,
        Action::Returned,
        Some(ErrorBasis::ServiceError),
    );
    summed_up.details.cause_id = Some(failed.id.clone());
    notices.follow(&summed_up);
    later(&notices, AGAIN);
    assert_eq!(
        said(&mut heard),
        [(Reason::RequestFailed, State::Raised, 1)]
    );
}

#[test]
fn a_connection_that_failed_waits_to_be_held_and_the_wait_is_told_of_in_its_place() {
    let unconnected = || {
        let mut record = record(Told::Network, Action::Returned, None);
        record.details.phase = Some(Phase::Connect);
        record
    };
    let notices = named();
    let mut heard = notices.subscribe();
    notices.follow(&unconnected());
    assert_eq!(said(&mut heard), []);
    let down = || notices.follow(&record(Told::NetworkHold, Action::Waiting, None));
    let restored = || notices.follow(&record(Told::NetworkRestored, Action::RetryingSame, None));
    down();
    later(&notices, MAY_BE_HELD);
    // Back within a minute, it is no news: what waited was sent again.
    restored();
    later(&notices, OUTAGE);
    assert_eq!(said(&mut heard), []);

    // One that lasts is told of once, however often it is met with.
    down();
    down();
    later(&notices, OUTAGE);
    later(&notices, OUTAGE + AGAIN);
    restored();
    assert_eq!(
        said(&mut heard),
        [
            (Reason::NetworkHold, State::Raised, 2),
            (Reason::NetworkHold, State::Cleared, 1)
        ]
    );

    // With nobody left waiting for it there is nothing to tell. One told of
    // before stands until the network is back.
    down();
    notices.released(CLIENT, PROVIDER);
    later(&notices, OUTAGE);
    assert_eq!(said(&mut heard), []);
    down();
    later(&notices, OUTAGE);
    notices.released(CLIENT, PROVIDER);
    restored();
    assert_eq!(
        said(&mut heard),
        [
            (Reason::NetworkHold, State::Raised, 1),
            (Reason::NetworkHold, State::Cleared, 1)
        ]
    );

    // One the client is given for good is told of at once.
    let failed = unconnected();
    notices.follow(&failed);
    notices.gave_up(&failed);
    let told = sent(&mut heard);
    assert_eq!(told.len(), 1);
    assert_eq!(told[0].reason, Reason::RequestFailed);
    assert_eq!(told[0].cause, Some(Cause::Connection));
}

#[test]
fn what_a_provider_turned_down_is_named_and_what_the_request_did_wrong_is_not() {
    for (basis, expected) in [
        (ErrorBasis::Authentication, Reason::KeyRejected),
        (ErrorBasis::Permission, Reason::KeyRejected),
        (ErrorBasis::Billing, Reason::QuotaExhausted),
        (ErrorBasis::QuotaExhausted, Reason::QuotaExhausted),
    ] {
        let notices = named();
        let mut heard = notices.subscribe();
        // Another provider may have answered the request: it is told of still.
        notices.follow(&record(
            Told::Authentication,
            Action::TryingNext,
            Some(basis),
        ));
        assert_eq!(said(&mut heard), [(expected, State::Raised, 1)]);
    }
    let notices = named();
    let mut heard = notices.subscribe();
    for basis in [
        ErrorBasis::InvalidRequest,
        ErrorBasis::RequestTooLarge,
        ErrorBasis::SafetyRejection,
        ErrorBasis::Unsupported,
    ] {
        notices.follow(&record(Told::ProtocolError, Action::Returned, Some(basis)));
    }
    // One of several tries, whose request goes on.
    notices.follow(&record(
        Told::UpstreamService,
        Action::RetryingSame,
        Some(ErrorBasis::ServiceError),
    ));
    assert_eq!(said(&mut heard), []);

    let mut unserved = record(Told::FailoverExhausted, Action::Returned, None);
    unserved.provider_id = None;
    unserved.details.local_code = Some(code::NO_ELIGIBLE_PROVIDER.into());
    notices.follow(&unserved);
    assert_eq!(said(&mut heard), [(Reason::NoProvider, State::Raised, 1)]);
}

#[test]
fn a_circuit_names_what_it_covers_and_when_it_is_tried_again() {
    let opened = |scope| {
        let mut record = record(Told::CircuitOpen, Action::Stopped, None);
        record.details = Details {
            health_scope: Some(scope),
            circuit: Some(CircuitEvidence {
                cause_reason: Some(Told::RateLimit),
                retry_at: Some(2_000),
                failures: 6,
                failure_threshold: 6,
                failed_requests: 6,
                requests: 6,
                trigger: "transient_failures".into(),
            }),
            ..Default::default()
        };
        record
    };
    let notices = named();
    let mut heard = notices.subscribe();
    notices.follow(&opened(HealthScope::Provider));
    notices.follow(&opened(HealthScope::Model));
    let told = sent(&mut heard);
    assert_eq!(told[0].model, None);
    assert_eq!(told[1].model.as_deref(), Some("fixture-model"));
    for notice in &told {
        assert_eq!(notice.reason, Reason::CircuitOpen);
        assert_eq!(notice.cause, Some(Cause::RateLimit));
        assert_eq!(notice.retry_at, Some(2_000));
        // What was answered well meanwhile does not close it.
        notices.succeeded(CLIENT, PROVIDER);
        later(&notices, WELL_FOR);
        assert_eq!(said(&mut heard), []);
        notices.clear(&notice.key());
        assert_eq!(said(&mut heard), [(Reason::CircuitOpen, State::Cleared, 1)]);
    }
}

#[test]
fn a_notice_holds_nothing_an_upstream_wrote() {
    let notices = named();
    let mut heard = notices.subscribe();
    let mut told = failure();
    told.details.message = Some("fixture upstream text".into());
    told.details.upstream_code = Some("fixture_upstream_code".into());
    notices.follow(&told);
    let sent = serde_json::to_string(&sent(&mut heard)).unwrap();
    assert!(!sent.contains("fixture upstream text"), "{sent}");
    assert!(!sent.contains("fixture_upstream_code"), "{sent}");
}

#[test]
fn whoever_comes_back_is_told_the_latest_of_each_condition_it_missed() {
    let notices = named();
    let told = |since: &Since| -> Vec<(Reason, State)> {
        let missed = notices.missed(since).notices.into_iter();
        missed
            .map(|notice| serde_json::from_value::<Notice>(notice).unwrap())
            .map(|notice| (notice.reason, notice.state))
            .collect()
    };
    notices.follow(&failure());
    let first = notices.missed(&Since::default());
    // Nobody listened before: what stands from earlier is no news.
    assert_eq!((first.latest, first.notices.len()), (1, 0));
    let since = Since {
        run: Some(first.run),
        seq: first.latest,
    };
    assert_eq!(told(&since), []);

    notices.stand(CLIENT, None, Reason::ConfigTaken, true);
    // The same condition looked at again is no news either.
    notices.stand(CLIENT, None, Reason::ConfigTaken, true);
    notices.succeeded(CLIENT, PROVIDER);
    later(&notices, WELL_FOR);
    assert_eq!(
        told(&since),
        [
            (Reason::ConfigTaken, State::Raised),
            (Reason::RequestFailed, State::Cleared)
        ]
    );
    // Vela started over since: all it has told of since then was missed.
    let another = Since {
        run: Some("another".into()),
        seq: 900,
    };
    assert_eq!(told(&another).len(), 2);
}

#[test]
fn a_provider_that_is_gone_takes_what_stood_against_it_along() {
    let notices = named();
    notices.follow(&failure());
    notices.providers(CLIENT, std::iter::empty());
    assert!(!notices.any());
    let since = Since {
        run: Some(String::new()),
        seq: 0,
    };
    assert_eq!(notices.missed(&since).notices.len(), 0);
}

#[test]
fn a_gateway_that_does_not_start_is_told_of_until_it_runs() {
    let notices = named();
    let mut heard = notices.subscribe();
    let error = |code| AppError::new(code, "fixture");
    // Asked for by the user, who is shown why at once.
    notices.not_started(CLIENT, &error(code::CONFLICT), 43721, false);
    assert_eq!(said(&mut heard), []);
    notices.not_started(CLIENT, &error(code::PORT), 43721, false);
    notices.not_started(CLIENT, &error(code::CONFLICT), 43721, true);
    let told = sent(&mut heard);
    assert_eq!(told[0].reason, Reason::PortInUse);
    assert_eq!(told[0].port, Some(43721));
    assert_eq!(told[1].reason, Reason::ResumeFailed);
    assert_eq!(told[1].cause, Some(Cause::Changed));
    notices.started(CLIENT);
    assert_eq!(
        said(&mut heard),
        [
            (Reason::PortInUse, State::Cleared, 1),
            (Reason::ResumeFailed, State::Cleared, 1)
        ]
    );
}

#[test]
fn what_a_newer_vela_tells_of_is_read_as_unknown() {
    let mut value = serde_json::to_value(Sent {
        run: "fixture".into(),
        notice: Notice::new(Reason::StartFailed, Some(CLIENT)),
    })
    .unwrap();
    value["reason"] = "fixture_new_reason".into();
    value["category"] = "fixture_new_category".into();
    value["cause"] = "fixture_new_cause".into();
    value["fixtureNewField"] = 1.into();
    let read: Sent = serde_json::from_value(value).unwrap();
    assert_eq!(read.notice.reason, Reason::Unknown);
    assert_eq!(read.notice.category, Category::Unknown);
    assert_eq!(read.notice.cause, Some(Cause::Unknown));
}
