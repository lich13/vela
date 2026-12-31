use super::*;

const PROVIDER: &str = "00000000-0000-0000-0000-000000000001";
const BACKUP: &str = "00000000-0000-0000-0000-000000000002";
const CLIENT: ClientId = ClientId::Codex;
const SECOND: Duration = Duration::from_secs(1);

fn named() -> Notices {
    let notices = Notices::default();
    both(&notices);
    notices
}
/// Has the client use both providers.
fn both(notices: &Notices) {
    let both = [(PROVIDER, "Fixture"), (BACKUP, "Backup")];
    notices.providers(CLIENT, both.into_iter());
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
fn followed_by(action: Action) -> Record {
    let basis = Some(ErrorBasis::ServiceError);
    record(Told::UpstreamService, action, basis)
}
fn failure() -> Record {
    followed_by(Action::Returned)
}
fn of(provider: &str, mut record: Record) -> Record {
    record.provider_id = Some(provider.into());
    record
}
fn sent(receiver: &mut broadcast::Receiver<Notice>) -> Vec<Notice> {
    std::iter::from_fn(|| receiver.try_recv().ok()).collect()
}
fn said(receiver: &mut broadcast::Receiver<Notice>) -> Vec<(Reason, State, u32)> {
    let sent = sent(receiver);
    sent.iter().map(|n| (n.reason, n.state, n.count)).collect()
}
fn names(sent: &[Notice]) -> Vec<&str> {
    let of = sent.iter().filter_map(|notice| notice.provider.as_ref());
    of.map(|provider| provider.name.as_str()).collect()
}
/// `time` from now, as `settle` would see it by then with no request under
/// way.
fn later(notices: &Notices, time: Duration) {
    notices.settle_at(Instant::now() + time, &[]);
}
/// The same while a request is, which may be receiving its response.
fn meanwhile(notices: &Notices, time: Duration, receiving: bool) {
    let under_way = UnderWay {
        client: CLIENT,
        receiving,
    };
    notices.settle_at(Instant::now() + time, &[under_way]);
}

#[test]
fn a_failure_is_told_of_after_a_minute_without_an_answer_and_ends_with_one() {
    let notices = named();
    let mut heard = notices.subscribe();
    notices.follow(&failure());
    later(&notices, LASTING - SECOND);
    assert_eq!(said(&mut heard), []);
    later(&notices, LASTING);
    let first = sent(&mut heard).remove(0);
    assert_eq!(first.reason, Reason::RequestFailed);
    assert_eq!(first.category, Category::Fault);
    assert_eq!(first.cause, Some(Cause::Service));
    assert_eq!(first.provider.as_ref().unwrap().name, "Fixture");
    assert_eq!((first.seq, first.count, first.waiting), (1, 1, false));

    // More of the same wait for a later round rather than each being sent.
    for _ in 0..11 {
        notices.follow(&failure());
    }
    notices.settle(&[]);
    assert_eq!(said(&mut heard), []);
    later(&notices, LASTING + AGAIN);
    assert_eq!(
        said(&mut heard),
        [(Reason::RequestFailed, State::Raised, 12)]
    );

    // Whoever answers the client ends it, once that has gone well for a while.
    notices.succeeded(CLIENT, BACKUP);
    notices.settle(&[]);
    assert_eq!(said(&mut heard), []);
    later(&notices, WELL_FOR);
    assert_eq!(
        said(&mut heard),
        [(Reason::RequestFailed, State::Cleared, 1)]
    );
    assert!(!notices.any());

    // It fails again, for as long: that is news once more.
    notices.follow(&failure());
    assert_eq!(said(&mut heard), []);
    later(&notices, LASTING);
    assert_eq!(
        said(&mut heard),
        [(Reason::RequestFailed, State::Raised, 1)]
    );
}

#[test]
fn a_failure_answered_within_the_minute_is_never_told_of() {
    for who in [PROVIDER, BACKUP] {
        let notices = named();
        let mut heard = notices.subscribe();
        notices.follow(&failure());
        let mut unserved = failure();
        unserved.provider_id = None;
        unserved.details.local_code = Some(code::NO_ELIGIBLE_PROVIDER.into());
        notices.follow(&unserved);
        notices.succeeded(CLIENT, who);
        assert!(!notices.any());
        later(&notices, LATEST);
        assert_eq!(said(&mut heard), []);
    }
    // Another client's answer says nothing of this one's.
    let notices = named();
    let mut heard = notices.subscribe();
    notices.follow(&failure());
    notices.succeeded(ClientId::Grok, PROVIDER);
    later(&notices, LASTING);
    assert_eq!(
        said(&mut heard),
        [(Reason::RequestFailed, State::Raised, 1)]
    );
}

/// One 5xx, and then a try that goes well and streams for minutes: its end
/// is what the failure waits for.
#[test]
fn a_response_being_received_is_waited_for_but_not_forever() {
    let notices = named();
    let mut heard = notices.subscribe();
    notices.follow(&failure());
    meanwhile(&notices, LASTING, true);
    meanwhile(&notices, LATEST - SECOND, true);
    assert_eq!(said(&mut heard), []);
    notices.succeeded(CLIENT, PROVIDER);
    meanwhile(&notices, LATEST, false);
    assert_eq!(said(&mut heard), []);

    notices.follow(&failure());
    meanwhile(&notices, LATEST - SECOND, true);
    assert_eq!(said(&mut heard), []);
    meanwhile(&notices, LATEST, true);
    assert_eq!(
        said(&mut heard),
        [(Reason::RequestFailed, State::Raised, 1)]
    );

    // It is told of as soon as that response is no more.
    let notices = named();
    let mut heard = notices.subscribe();
    notices.follow(&failure());
    meanwhile(&notices, LASTING, true);
    meanwhile(&notices, LASTING + SECOND, false);
    assert_eq!(
        said(&mut heard),
        [(Reason::RequestFailed, State::Raised, 1)]
    );
}

/// Not even as it fails once more is it told of what was kept back so far.
#[test]
fn one_more_failure_does_not_go_ahead_of_a_response_being_received() {
    let notices = named();
    let mut heard = notices.subscribe();
    notices.follow(&failure());
    for standing in notices.0.kept.lock().standing.values_mut() {
        standing.due = Some(Instant::now());
    }
    meanwhile(&notices, Duration::ZERO, true);
    notices.follow(&failure());
    meanwhile(&notices, Duration::ZERO, true);
    assert_eq!(said(&mut heard), []);
    meanwhile(&notices, Duration::ZERO, false);
    assert_eq!(
        said(&mut heard),
        [(Reason::RequestFailed, State::Raised, 2)]
    );
}

#[test]
fn a_request_tried_again_and_again_is_told_of_after_five_minutes() {
    for action in [Action::RetryingSame, Action::Waiting, Action::Reconnecting] {
        let notices = named();
        let mut heard = notices.subscribe();
        notices.follow(&followed_by(action));
        meanwhile(&notices, WINDOW - SECOND, false);
        assert_eq!(said(&mut heard), []);
        meanwhile(&notices, WINDOW, false);
        let told = sent(&mut heard);
        assert_eq!((told.len(), told[0].waiting), (1, true));
        // It goes on by itself once it is answered.
        notices.succeeded(CLIENT, PROVIDER);
        later(&notices, WINDOW + WELL_FOR);
        let over = sent(&mut heard);
        assert_eq!(
            (over[0].state, over[0].waiting, over.len()),
            (State::Cleared, true, 1)
        );
    }

    // One of them that is given up makes it a failure, told of as one.
    let notices = named();
    let mut heard = notices.subscribe();
    notices.follow(&followed_by(Action::RetryingSame));
    notices.follow(&failure());
    notices.follow(&followed_by(Action::RetryingSame));
    later(&notices, LASTING);
    let told = sent(&mut heard);
    assert_eq!((told.len(), told[0].waiting), (1, false));
}

#[test]
fn a_request_told_of_as_waiting_that_then_fails_is_told_of_as_failed() {
    let notices = named();
    let mut heard = notices.subscribe();
    let tried = followed_by(Action::RetryingSame);
    notices.follow(&tried);
    meanwhile(&notices, WINDOW, false);
    assert!(sent(&mut heard)[0].waiting);
    notices.gave_up(&tried);
    later(&notices, WINDOW + AGAIN);
    let told = sent(&mut heard);
    assert_eq!((told.len(), told[0].waiting), (1, false));
}

#[test]
fn a_request_its_client_gave_up_on_is_not_told_of() {
    let notices = named();
    let mut heard = notices.subscribe();
    notices.follow(&followed_by(Action::RetryingSame));
    later(&notices, WINDOW);
    later(&notices, WINDOW * 2);
    assert_eq!(said(&mut heard), []);
    assert!(!notices.any());

    // Nor where its client was given an error once before, long ago.
    notices.follow(&failure());
    later(&notices, LASTING);
    assert_eq!(sent(&mut heard).len(), 1);
    for standing in notices.0.kept.lock().standing.values_mut() {
        standing.last = standing.last.checked_sub(WINDOW).unwrap();
    }
    notices.follow(&followed_by(Action::RetryingSame));
    later(&notices, WINDOW);
    assert_eq!(said(&mut heard), []);
}

#[test]
fn a_provider_passed_by_is_told_of_only_where_the_next_failed_as_well() {
    let notices = named();
    let mut heard = notices.subscribe();
    notices.follow(&followed_by(Action::TryingNext));
    meanwhile(&notices, WINDOW, true);
    later(&notices, WINDOW);
    assert_eq!(said(&mut heard), []);
    assert!(!notices.any());

    notices.follow(&followed_by(Action::TryingNext));
    notices.follow(&of(BACKUP, failure()));
    later(&notices, LASTING);
    let told = sent(&mut heard);
    assert_eq!(names(&told), ["Fixture", "Backup"]);
    // No client was given the first failure.
    assert_eq!(
        told.iter().map(|n| n.waiting).collect::<Vec<_>>(),
        [true, false]
    );

    // The second completes requests from here on: that the first still does
    // not keeps nothing from ending.
    notices.succeeded(CLIENT, BACKUP);
    notices.follow(&followed_by(Action::TryingNext));
    later(&notices, WELL_FOR);
    let over = sent(&mut heard);
    assert_eq!(over.len(), 2);
    assert!(over.iter().all(|n| n.state == State::Cleared));
}

#[test]
fn a_failure_between_two_good_answers_keeps_the_condition_standing() {
    let notices = named();
    let mut heard = notices.subscribe();
    notices.follow(&failure());
    later(&notices, LASTING);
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
    later(&notices, LASTING);
    later(&notices, LASTING + AGAIN);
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
    let down = || notices.follow(&record(Told::NetworkHold, Action::Waiting, None));
    let restored = || notices.released(CLIENT, PROVIDER, true);
    notices.follow(&unconnected());
    down();
    // Back within a minute, it is no news: what waited was sent again.
    later(&notices, LASTING - SECOND);
    restored();
    later(&notices, LASTING);
    assert_eq!(said(&mut heard), []);

    // One that lasts is told of once, however often it is met with, and
    // whatever else fails to connect by then waits as well.
    down();
    down();
    notices.follow(&unconnected());
    later(&notices, LASTING);
    later(&notices, LASTING + AGAIN);
    // What the provider answers at another address does not end it.
    notices.succeeded(CLIENT, PROVIDER);
    later(&notices, LASTING + WELL_FOR);
    assert!(notices.any());
    restored();
    assert_eq!(
        said(&mut heard),
        [
            (Reason::NetworkHold, State::Raised, 2),
            (Reason::NetworkHold, State::Cleared, 1)
        ]
    );

    // With nobody left waiting for it there is nothing to tell. One told of
    // before stands until the network is back, or another answers.
    down();
    notices.released(CLIENT, PROVIDER, false);
    later(&notices, LASTING);
    assert_eq!(said(&mut heard), []);
    for back in [true, false] {
        down();
        later(&notices, LASTING);
        notices.released(CLIENT, PROVIDER, false);
        if back {
            restored();
        } else {
            notices.succeeded(CLIENT, BACKUP);
            later(&notices, LASTING + WELL_FOR);
        }
        assert_eq!(
            said(&mut heard),
            [
                (Reason::NetworkHold, State::Raised, 1),
                (Reason::NetworkHold, State::Cleared, 1)
            ]
        );
    }

    // One the client is given for good is a failure like any other.
    down();
    let failed = unconnected();
    notices.follow(&failed);
    notices.gave_up(&failed);
    notices.released(CLIENT, PROVIDER, false);
    assert_eq!(said(&mut heard), []);
    later(&notices, LASTING);
    let told = sent(&mut heard);
    assert_eq!(told.len(), 1);
    assert_eq!(told[0].reason, Reason::RequestFailed);
    assert_eq!((told[0].cause, told[0].count), (Some(Cause::Connection), 1));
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
        notices.follow(&record(Told::Authentication, Action::Returned, Some(basis)));
        // What is asked about a quota is waited for.
        if expected == Reason::QuotaExhausted {
            assert_eq!(said(&mut heard), []);
            later(&notices, ASKED);
        }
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
        for action in [Action::Returned, Action::TryingNext, Action::RetryingSame] {
            notices.follow(&record(Told::ProtocolError, action, Some(basis)));
        }
    }
    assert!(!notices.any());

    let mut unserved = record(Told::FailoverExhausted, Action::Returned, None);
    unserved.provider_id = None;
    unserved.details.local_code = Some(code::NO_ELIGIBLE_PROVIDER.into());
    notices.follow(&unserved);
    assert_eq!(said(&mut heard), []);
    later(&notices, LASTING);
    assert_eq!(said(&mut heard), [(Reason::NoProvider, State::Raised, 1)]);
}

#[test]
fn a_key_turned_down_is_told_of_at_once_and_again_when_no_other_provider_helped() {
    let notices = named();
    let mut heard = notices.subscribe();
    let refused = record(
        Told::Authentication,
        Action::TryingNext,
        Some(ErrorBasis::Authentication),
    );
    notices.follow(&refused);
    let told = sent(&mut heard);
    assert_eq!((told.len(), told[0].passed_on), (1, true));
    notices.gave_up(&refused);
    let told = sent(&mut heard);
    assert_eq!(
        (told.len(), told[0].passed_on, told[0].count),
        (1, false, 1)
    );
    notices.gave_up(&refused);
    assert_eq!(said(&mut heard), []);
    // Another provider's answers say nothing of the key.
    notices.succeeded(CLIENT, BACKUP);
    later(&notices, WELL_FOR);
    assert_eq!(said(&mut heard), []);
    notices.succeeded(CLIENT, PROVIDER);
    later(&notices, WELL_FOR);
    assert_eq!(said(&mut heard), [(Reason::KeyRejected, State::Cleared, 1)]);
}

/// Endless mode waits for the quota: that is told of like any request that is
/// tried again and again.
#[test]
fn a_refusal_that_is_waited_out_is_told_of_once_that_takes_long() {
    let refused = |action| record(Told::RateLimit, action, Some(ErrorBasis::QuotaExhausted));
    let spent = Some((now_secs() + 3_600, Some(Window::FiveHours)));
    let notices = named();
    let mut heard = notices.subscribe();
    notices.follow(&refused(Action::RetryingSame));
    notices.quota_window(CLIENT, PROVIDER, spent);
    meanwhile(&notices, WINDOW - SECOND, false);
    assert_eq!(said(&mut heard), []);
    notices.succeeded(CLIENT, PROVIDER);
    assert!(!notices.any());

    notices.follow(&refused(Action::RetryingSame));
    meanwhile(&notices, WINDOW, false);
    assert_eq!(
        said(&mut heard),
        [(Reason::QuotaExhausted, State::Raised, 1)]
    );

    // One that is given up is told of like any other.
    let notices = named();
    let mut heard = notices.subscribe();
    let tried = refused(Action::RetryingSame);
    notices.follow(&tried);
    notices.gave_up(&tried);
    later(&notices, ASKED);
    assert_eq!(
        said(&mut heard),
        [(Reason::QuotaExhausted, State::Raised, 1)]
    );
}

#[test]
fn a_quota_that_has_run_out_says_when_there_is_some_again() {
    let refused = || {
        record(
            Told::RateLimit,
            Action::Returned,
            Some(ErrorBasis::QuotaExhausted),
        )
    };
    let back = now_secs() + 3_600;
    let spent = Some((back, Some(Window::FiveHours)));
    let times = |told: &[Notice]| -> Vec<_> {
        let of = |n: &Notice| (n.state, n.retry_at, n.window);
        told.iter().map(of).collect()
    };
    let notices = named();
    let mut heard = notices.subscribe();
    notices.follow(&refused());
    notices.quota_window(CLIENT, PROVIDER, spent);
    notices.quota_window(CLIENT, PROVIDER, spent);
    // Met with again, it knows still.
    later(&notices, ASKED);
    notices.follow(&refused());
    later(&notices, AGAIN);
    let raised = (State::Raised, Some(back), Some(Window::FiveHours));
    assert_eq!(times(&sent(&mut heard)), [raised, raised]);
    // The period started over.
    notices.quota_window(CLIENT, PROVIDER, None);
    assert_eq!(
        said(&mut heard),
        [(Reason::QuotaExhausted, State::Cleared, 1)]
    );

    // Nobody knows when, as of most providers: it is told of all the same,
    // and no period that has room is the end of it.
    notices.follow(&refused());
    later(&notices, ASKED);
    notices.quota_window(CLIENT, PROVIDER, None);
    assert_eq!(times(&sent(&mut heard)), [(State::Raised, None, None)]);
    // It is known later on.
    notices.quota_window(CLIENT, PROVIDER, spent);
    assert_eq!(said(&mut heard), []);
    later(&notices, ASKED + AGAIN);
    assert_eq!(times(&sent(&mut heard)), [raised]);
}

#[test]
fn a_limit_that_lasts_says_when_it_ends() {
    let limited = |basis, seconds| {
        let mut record = record(Told::RateLimit, Action::Returned, Some(basis));
        record.details.wait_seconds = Some(seconds);
        let notices = named();
        let mut heard = notices.subscribe();
        notices.follow(&record);
        later(&notices, LASTING);
        let told = sent(&mut heard);
        assert_eq!(told.len(), 1);
        told[0].retry_at
    };
    let ends = limited(ErrorBasis::UsageLimit, LONG_LIMIT).unwrap();
    assert!((LONG_LIMIT - 5..=LONG_LIMIT).contains(&(ends - now_secs())));
    assert_eq!(limited(ErrorBasis::UsageLimit, LONG_LIMIT - 1), None);
    assert_eq!(limited(ErrorBasis::Rpm, LONG_LIMIT), None);
}

#[test]
fn a_notice_holds_nothing_an_upstream_wrote() {
    let notices = named();
    let mut heard = notices.subscribe();
    let mut told = failure();
    told.details.message = Some("fixture upstream text".into());
    told.details.upstream_code = Some("fixture_upstream_code".into());
    notices.follow(&told);
    later(&notices, LASTING);
    let sent = serde_json::to_string(&sent(&mut heard)).unwrap();
    assert!(sent.contains("request_failed"), "{sent}");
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
    later(&notices, LASTING);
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
    let mut heard = notices.subscribe();
    let without = || notices.providers(CLIENT, [(BACKUP, "Backup")].into_iter());
    // Nobody was told of it yet.
    notices.follow(&failure());
    without();
    assert!(!notices.any());
    assert_eq!(said(&mut heard), []);

    both(&notices);
    notices.follow(&failure());
    later(&notices, LASTING);
    notices.follow(&record(
        Told::Authentication,
        Action::Returned,
        Some(ErrorBasis::Authentication),
    ));
    notices.reading(CLIENT, PROVIDER, Reading::default());
    assert_eq!(sent(&mut heard).len(), 3);
    without();
    // Its key and its quota are nobody's any more, which is no recovery.
    let mut over = sent(&mut heard);
    over.sort_by_key(|notice| notice.reason == Reason::QuotaReading);
    let ends: Vec<_> = over.iter().map(|n| (n.reason, n.state, n.gone)).collect();
    assert_eq!(
        ends,
        [
            (Reason::KeyRejected, State::Cleared, true),
            (Reason::QuotaReading, State::Cleared, true)
        ]
    );
    assert_eq!(names(&over), ["Fixture", "Fixture"]);
    // Whoever did not listen is told so however often they are edited since.
    without();
    assert_eq!(said(&mut heard), []);
    let since = Since {
        run: Some(notices.run().into()),
        seq: 3,
    };
    assert_eq!(notices.missed(&since).notices.len(), 2);
    // Requests fail still, until another provider answers them.
    assert!(notices.any());
    notices.succeeded(CLIENT, BACKUP);
    later(&notices, WELL_FOR);
    let over = sent(&mut heard);
    assert_eq!(
        (over.len(), over[0].reason, over[0].gone),
        (1, Reason::RequestFailed, false)
    );
}

#[test]
fn a_gateway_that_does_not_start_is_told_of_until_it_runs() {
    let notices = named();
    let mut heard = notices.subscribe();
    let error = |code| AppError::new(code, "fixture");
    notices.not_started(CLIENT, &error(code::PORT), 43721);
    notices.not_started(CLIENT, &error(code::CONFLICT), 43721);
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

/// How a gateway spares a provider is for the journal alone.
#[test]
fn a_circuit_that_opens_is_not_told_of() {
    let notices = named();
    notices.follow(&record(Told::CircuitOpen, Action::Stopped, None));
    assert!(!notices.any());
}

#[test]
fn what_another_vela_tells_of_is_read_as_unknown() {
    let sent = serde_json::to_value(Sent {
        run: "fixture".into(),
        notice: Notice::new(Reason::KeyRejected, Some(CLIENT)),
    })
    .unwrap();
    // What it has nothing to say of is left out, which an older one reads.
    let fields = sent.as_object().unwrap();
    for field in ["waiting", "passedOn", "gone", "window", "retryAt"] {
        assert!(!fields.contains_key(field), "{field}");
    }
    // The first two are of servers before v0.70.
    for reason in ["circuit_open", "start_failed", "fixture_new_reason"] {
        let mut value = sent.clone();
        value["reason"] = reason.into();
        value["category"] = "fixture_new_category".into();
        value["cause"] = "fixture_new_cause".into();
        value["window"] = "fixture_new_window".into();
        value["model"] = "fixture-model".into();
        value["fixtureNewField"] = 1.into();
        let read: Sent = serde_json::from_value(value).unwrap();
        assert_eq!(read.notice.reason, Reason::Unknown);
        assert_eq!(read.notice.category, Category::Unknown);
        assert_eq!(read.notice.cause, Some(Cause::Unknown));
        assert_eq!(read.notice.window, Some(Window::Unknown));
    }
}
