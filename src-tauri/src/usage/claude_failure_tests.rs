//! Claude Code writes an API error into its session file in place of an
//! answer. These read such files as a sync does and say what is left of them.
use super::super::{model::*, pricing::Pricing, query, storage_v12, store::Store};
use super::{sync, Report};
use serde_json::{json, Value};
use std::{fs, io::Write, path::Path};

const DAY: i64 = 86_400_000;
const HOUR: i64 = 3_600_000;
const BASE: i64 = 1_700_000_000_000;
/// A turn that was answered, one that ended in a 429 and one that ended with
/// no status at all, as Claude Code 2 writes them.
const SESSION: &str = include_str!("fixtures/v015/claude-api-error.jsonl");
/// The session of that file.
const FIXTURE: &str = "fixture-claude-session";

fn fixture() -> (tempfile::TempDir, Store, Pricing) {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path()).unwrap();
    let prices = Pricing::new(dir.path()).unwrap();
    (dir, store, prices)
}

fn write(home: &Path, relative: &str, contents: &str) {
    let path = home.join(relative);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, contents).unwrap();
}

fn read(store: &mut Store, prices: &Pricing, home: &Path, rebuild: bool) -> Report {
    sync(store, prices, &Settings::default(), "claude", home, rebuild).unwrap()
}

fn all_time() -> Filter {
    Filter {
        start: Some(BASE - DAY),
        end: Some(BASE + 100 * DAY),
        ..Filter::default()
    }
}

fn rows(store: &Store) -> Vec<Record> {
    let page = store.logs(&Filter::default()).unwrap();
    assert_eq!(page.total as usize, page.rows.len());
    page.rows
}

fn row<'a>(rows: &'a [Record], id: &str) -> &'a Record {
    rows.iter()
        .find(|row| row.id == id)
        .unwrap_or_else(|| panic!("no record {id}"))
}

/// The id of the record of the error line `line` of `session`.
fn error_id(session: &str, line: &str) -> String {
    safe_id(&format!("claude:error:{session}:{line}"))
}

/// The id of the record of what `message` answered.
fn answer_id(message: &str) -> String {
    safe_id(&format!("claude:{}", safe_id(message)))
}

/// Lines of a session file: a turn, an answer that ended, and an API error
/// written down in place of an answer.
fn turn(session: &str, line: &str, at: i64) -> String {
    format!(
        r#"{{"type":"user","sessionId":"{session}","uuid":"{line}","timestamp":{at},"message":{{"role":"user","content":"fixture-content.example.invalid"}}}}"#
    )
}
fn answer(session: &str, message: &str, at: i64) -> String {
    format!(
        r#"{{"type":"assistant","sessionId":"{session}","uuid":"{message}-line","timestamp":{at},"message":{{"id":"{message}","model":"claude-fixture","stop_reason":"end_turn","usage":{{"input_tokens":100,"output_tokens":8,"cache_read_input_tokens":20,"cache_creation_input_tokens":5}}}}}}"#
    )
}
fn error(session: &str, line: &str, at: i64) -> String {
    format!(
        r#"{{"type":"assistant","sessionId":"{session}","uuid":"{line}","timestamp":{at},"message":{{"id":"fixture-synthetic","model":"<synthetic>","stop_reason":"stop_sequence","usage":{{"input_tokens":0,"output_tokens":0}}}},"error":"server_error","isApiErrorMessage":true,"apiErrorStatus":529}}"#
    )
}
fn file(lines: &[String]) -> String {
    lines.iter().map(|line| format!("{line}\n")).collect()
}

/// What the gateway records of a request of `client` that ended at `at`.
fn gateway(id: &str, client: &str, at: i64, status: Option<u16>, outcome: &str) -> Record {
    Record {
        id: id.into(),
        client: client.into(),
        source: "proxy".into(),
        started_at: at - 500,
        finished_at: Some(at),
        completed: outcome == "success",
        attempts: vec![Attempt {
            id: format!("{id}-attempt"),
            provider: Some("fixture-provider".into()),
            requested_model: Some("claude-fixture".into()),
            response_model: Some("claude-fixture".into()),
            pricing_model: Some("claude-fixture".into()),
            cost_multiplier: "1".into(),
            status,
            outcome: outcome.into(),
            started_at: at - 500,
            duration_ms: 500,
            transport: "http".into(),
            ..Attempt::default()
        }],
        ..Record::default()
    }
}

/// The gateway's record of the request `message` answered.
fn answered(id: &str, message: &str, at: i64) -> Record {
    let mut record = gateway(id, "claude", at, Some(200), "success");
    record.attempts[0].response_id = Some(safe_id(message));
    record.attempts[0].tokens = Tokens {
        input: Some(100),
        output: Some(8),
        cache_read: Some(20),
        cache_write: Some(5),
        ..Tokens::default()
    };
    record
}

/// Whether the store holds a record of that id, counted or not.
fn kept(store: &Store, id: &str) -> bool {
    store.detail(id).is_ok()
}

/// The gateway record the answer to `message` is one request with, if any.
fn joined(store: &Store, message: &str) -> Option<String> {
    store.detail(&answer_id(message)).unwrap().duplicate_of
}

/// What a dashboard counts: requests, those with a known outcome, successes.
fn counted(store: &Store) -> (u64, u64, u64) {
    let totals = store.dashboard(&all_time()).unwrap().totals;
    (totals.requests, totals.status_known, totals.success)
}

#[test]
fn an_api_error_in_a_session_file_is_a_failed_request_and_an_ended_message_a_success() {
    let (dir, mut store, prices) = fixture();
    let home = dir.path().join("home");
    write(&home, "projects/fixture/main.jsonl", SESSION);
    let report = read(&mut store, &prices, &home, false);
    assert_eq!((report.imported, report.skipped, report.errors), (3, 0, 0));

    let rows = rows(&store);
    assert_eq!(rows.len(), 3);
    let session = Some(safe_id(FIXTURE));

    let answer = row(&rows, &answer_id("fixture-claude-answer"));
    let attempt = answer.final_attempt().unwrap();
    assert!(answer.completed);
    assert_eq!(attempt.outcome, "success");
    assert_eq!(attempt.status, None);
    assert_eq!(answer.session_id, session);
    assert_eq!(answer.known_success(), Some(true));

    let limited = row(&rows, &error_id(FIXTURE, "fixture-error-limited"));
    let attempt = limited.final_attempt().unwrap();
    assert_eq!(limited.attempts.len(), 1);
    assert!(!limited.completed);
    assert_eq!(attempt.outcome, "failed");
    assert_eq!(attempt.status, Some(429));
    assert_eq!(attempt.error_code.as_deref(), Some("rate_limit"));
    // The line's model is a placeholder: the request asked for the model of
    // the answer before it, and no model answered. Turned away, it consumed
    // what its usage says, nothing; the fixture's model has no price here.
    assert_eq!(
        (attempt.requested_model.as_deref(), &attempt.response_model),
        (Some("claude-fixture"), &None)
    );
    assert_eq!(
        (attempt.tokens.input, attempt.tokens.output),
        (Some(0), Some(0))
    );
    assert!(!attempt.tokens.has_consumption());
    assert_eq!(attempt.response_id, None);
    assert!(attempt.price.is_none());
    assert_eq!(attempt.transport, "session");
    assert_eq!(limited.session_id, session);
    // It began when the turn it answers was written and ended with the line.
    assert_eq!(
        (limited.started_at, limited.finished_at, attempt.duration_ms),
        (BASE + 60_000, Some(BASE + 62_500), 2_500)
    );
    assert_eq!(limited.known_success(), Some(false));

    let dropped = row(&rows, &error_id(FIXTURE, "fixture-error-dropped"));
    let attempt = dropped.final_attempt().unwrap();
    assert!(!dropped.completed);
    assert_eq!(attempt.outcome, "failed");
    // No answer came back, so there is no status; it failed all the same.
    assert_eq!(attempt.status, None);
    assert_eq!(attempt.error_code.as_deref(), Some("server_error"));
    // The turn it answers follows the failure before it, which names no
    // model: the answer before that one does. Of its usage nothing is known.
    assert_eq!(attempt.requested_model.as_deref(), Some("claude-fixture"));
    assert_eq!(attempt.tokens, Tokens::default());
    assert_eq!(dropped.session_id, session);
    assert_eq!(dropped.finished_at, Some(BASE + 121_000));
    assert_eq!(dropped.known_success(), Some(false));

    // An id is a digest, and nothing the file identifies itself or its lines
    // by, nor anything it says in words, is in what was kept.
    let kept = serde_json::to_string(&rows).unwrap();
    for row in &rows {
        assert_eq!(row.id.len(), 64, "{}", row.id);
        assert!(row.id.bytes().all(|b| b.is_ascii_hexdigit()), "{}", row.id);
    }
    for told in [
        "fixture-claude-session",
        "fixture-error-",
        "fixture-turn-",
        "fixture-synthetic-",
        "synthetic",
        "example.invalid",
        "API Error",
        "connection_failed",
        "/fixture/project",
    ] {
        assert!(!kept.contains(told), "{told}");
    }

    assert_eq!(counted(&store), (3, 3, 1));
    let totals = store.dashboard(&all_time()).unwrap().totals;
    assert_eq!(
        (totals.tokens.input, totals.tokens.output),
        (Some(100), Some(8))
    );
    assert_eq!(totals.cost, "0");

    // Nothing is read twice, and reading everything again changes nothing.
    assert_eq!(read(&mut store, &prices, &home, false).imported, 0);
    assert_eq!(read(&mut store, &prices, &home, true).imported, 3);
    let again = self::rows(&store);
    assert_eq!(
        serde_json::to_value(&again).unwrap(),
        serde_json::to_value(&rows).unwrap()
    );
    assert_eq!(counted(&store), (3, 3, 1));
}

#[test]
fn an_error_line_gives_a_status_and_a_code_only_where_it_names_them() {
    let (dir, mut store, prices) = fixture();
    let home = dir.path().join("home");
    let line = |uuid: &str, second: u32, extra: &str| {
        format!(
            r#"{{"type":"assistant","sessionId":"fixture-claude-session","uuid":"{uuid}","timestamp":"2023-11-14T22:13:{second:02}.000Z","message":{{"id":"fixture-synthetic","model":"<synthetic>","stop_reason":"stop_sequence","usage":{{"input_tokens":0,"output_tokens":0}}}},"isApiErrorMessage":true{extra}}}"#
        )
    };
    let lines = [
        line("fixture-error-overloaded", 21, r#","error":"server_error","apiErrorStatus":529"#),
        // Neither is a status a server answers with.
        line("fixture-error-low", 22, r#","error":"unknown","apiErrorStatus":0"#),
        line("fixture-error-high", 23, r#","error":"unknown","apiErrorStatus":600"#),
        // A sentence is not a code.
        line("fixture-error-worded", 24, r#","error":"fixture-content.example.invalid said no","apiErrorStatus":500"#),
        // Nor is the name of a host, or what could be a key.
        line("fixture-error-host", 27, r#","error":"relay.example.invalid","apiErrorStatus":502"#),
        line("fixture-error-key", 28, r#","error":"fixture-Key-0123","apiErrorStatus":401"#),
        line("fixture-error-bare", 25, ""),
        // Not marked as an error, and with no usage: no request at all.
        r#"{"type":"assistant","sessionId":"fixture-claude-session","uuid":"fixture-plain","timestamp":"2023-11-14T22:13:26.000Z","message":{"id":"fixture-synthetic","model":"<synthetic>","stop_reason":"stop_sequence","usage":{"input_tokens":0,"output_tokens":0}},"isApiErrorMessage":false,"apiErrorStatus":500}"#.to_owned(),
    ];
    write(
        &home,
        "projects/fixture/main.jsonl",
        &lines.map(|line| line + "\n").concat(),
    );
    let report = read(&mut store, &prices, &home, false);
    assert_eq!((report.imported, report.skipped, report.errors), (7, 0, 0));

    let rows = rows(&store);
    let told = |line: &str| {
        let row = row(&rows, &error_id(FIXTURE, line));
        let attempt = row.final_attempt().unwrap();
        assert_eq!(attempt.outcome, "failed", "{line}");
        assert!(!row.completed, "{line}");
        // With no turn before it in the file, it began as it ended.
        assert_eq!(
            (row.finished_at, attempt.duration_ms),
            (Some(row.started_at), 0),
            "{line}"
        );
        (attempt.status, attempt.error_code.clone())
    };
    assert_eq!(
        told("fixture-error-overloaded"),
        (Some(529), Some("server_error".into()))
    );
    assert_eq!(told("fixture-error-low"), (None, Some("unknown".into())));
    assert_eq!(told("fixture-error-high"), (None, Some("unknown".into())));
    assert_eq!(told("fixture-error-worded"), (Some(500), None));
    assert_eq!(told("fixture-error-host"), (Some(502), None));
    assert_eq!(told("fixture-error-key"), (Some(401), None));
    assert_eq!(told("fixture-error-bare"), (None, None));
    assert_eq!(counted(&store), (7, 7, 0));
}

#[test]
fn a_failure_after_a_request_that_went_through_the_gateway_is_left_to_the_gateway() {
    let (dir, mut store, prices) = fixture();
    let home = dir.path().join("home");
    // What the gateway recorded of the session's three requests.
    store
        .write_batch(
            &[
                answered(
                    "fixture-gateway-answer",
                    "fixture-claude-answer",
                    BASE + 1_000,
                ),
                gateway(
                    "fixture-gateway-limited",
                    "claude",
                    BASE + 62_000,
                    Some(429),
                    "rejected",
                ),
                gateway(
                    "fixture-gateway-dropped",
                    "claude",
                    BASE + 120_500,
                    None,
                    "failure",
                ),
            ],
            None,
        )
        .unwrap();
    write(&home, "projects/fixture/main.jsonl", SESSION);
    for rebuild in [false, true] {
        assert_eq!(read(&mut store, &prices, &home, rebuild).errors, 0);
        // The answer is one request with the gateway's, so the session went
        // through the gateway, and neither failure after it is written: the
        // second has the same request before it as the first.
        assert_eq!(
            joined(&store, "fixture-claude-answer").as_deref(),
            Some("fixture-gateway-answer")
        );
        for line in ["fixture-error-limited", "fixture-error-dropped"] {
            assert!(
                !kept(&store, &error_id(FIXTURE, line)),
                "{line} rebuild={rebuild}"
            );
        }
        let mut listed: Vec<_> = rows(&store).into_iter().map(|row| row.id).collect();
        listed.sort();
        assert_eq!(
            listed,
            [
                "fixture-gateway-answer",
                "fixture-gateway-dropped",
                "fixture-gateway-limited"
            ]
        );
        // Each request once: one answered and two failed.
        assert_eq!(counted(&store), (3, 3, 1), "rebuild={rebuild}");
    }
}

#[test]
fn a_failure_after_a_request_that_went_straight_to_the_api_is_counted_whatever_the_gateway_recorded(
) {
    let (dir, mut store, prices) = fixture();
    let home = dir.path().join("home");
    // Another conversation of the client went through the gateway, and failed
    // there within the minute before each failure of this one.
    store
        .write_batch(
            &[
                gateway(
                    "fixture-gateway-limited",
                    "claude",
                    BASE + 62_000,
                    Some(429),
                    "rejected",
                ),
                gateway(
                    "fixture-gateway-dropped",
                    "claude",
                    BASE + 120_500,
                    None,
                    "failure",
                ),
            ],
            None,
        )
        .unwrap();
    write(&home, "projects/fixture/main.jsonl", SESSION);
    for rebuild in [false, true] {
        assert_eq!(read(&mut store, &prices, &home, rebuild).errors, 0);
        assert_eq!(joined(&store, "fixture-claude-answer"), None);
        for line in ["fixture-error-limited", "fixture-error-dropped"] {
            assert!(
                kept(&store, &error_id(FIXTURE, line)),
                "{line} rebuild={rebuild}"
            );
        }
        // The session's answer and its two failures, and the gateway's two.
        assert_eq!(counted(&store), (5, 5, 1), "rebuild={rebuild}");
    }
}

#[test]
fn with_no_request_before_it_a_failure_is_the_gateways_where_the_gateway_recorded_one_in_the_minute_before(
) {
    // What the gateway recorded, for which client and how long before the
    // line was written; then whether the failure is written.
    type Recorded = Option<(&'static str, i64, Option<u16>, &'static str)>;
    let cases: [(&str, Recorded, bool); 11] = [
        ("nothing", None, true),
        (
            "a rejection a second before",
            Some(("claude", -1_000, Some(429), "rejected")),
            false,
        ),
        (
            "a failure with no status",
            Some(("claude", -1_000, None, "failure")),
            false,
        ),
        (
            "a model that was not there",
            Some(("claude", -1_000, Some(404), "model_unavailable")),
            false,
        ),
        (
            "a rejection a minute before",
            Some(("claude", -60_000, Some(429), "rejected")),
            false,
        ),
        (
            "a rejection as the line was written",
            Some(("claude", 0, Some(429), "rejected")),
            false,
        ),
        (
            "a rejection more than a minute before",
            Some(("claude", -60_001, Some(429), "rejected")),
            true,
        ),
        (
            "a rejection after the line was written",
            Some(("claude", 1, Some(429), "rejected")),
            true,
        ),
        (
            "an answer",
            Some(("claude", -1_000, Some(200), "success")),
            true,
        ),
        (
            "a request the client gave up",
            Some(("claude", -1_000, Some(200), "cancelled")),
            true,
        ),
        (
            "a rejection of another client",
            Some(("codex", -1_000, Some(429), "rejected")),
            true,
        ),
    ];
    let (dir, mut store, prices) = fixture();
    let home = dir.path().join("home");
    // Each in a session of its own, ten minutes from the next.
    let session = |index: usize| format!("fixture-session-{index}");
    for (index, (_, recorded, _)) in cases.iter().enumerate() {
        let at = BASE + index as i64 * 600_000;
        write(
            &home,
            &format!("projects/fixture/{}.jsonl", session(index)),
            &file(&[error(&session(index), "fixture-error", at)]),
        );
        if let Some((client, offset, status, outcome)) = recorded {
            let id = format!("fixture-gateway-{index}");
            store
                .write_batch(&[gateway(&id, client, at + offset, *status, outcome)], None)
                .unwrap();
        }
    }
    for rebuild in [false, true] {
        assert_eq!(read(&mut store, &prices, &home, rebuild).errors, 0);
        for (index, (name, _, written)) in cases.iter().enumerate() {
            assert_eq!(
                kept(&store, &error_id(&session(index), "fixture-error")),
                *written,
                "{name} rebuild={rebuild}"
            );
        }
    }
}

#[test]
fn what_the_gateway_recorded_under_an_access_key_tells_nothing_of_a_session_here() {
    let (dir, mut store, prices) = fixture();
    let home = dir.path().join("home");
    write(
        &home,
        "projects/fixture/fixture-session.jsonl",
        &file(&[error("fixture-session", "fixture-error", BASE)]),
    );
    // A client elsewhere was rejected a second before the line was written.
    let elsewhere = Record {
        entry_key: Some("fixture-key".into()),
        ..gateway(
            "fixture-gateway",
            "claude",
            BASE - 1_000,
            Some(429),
            "rejected",
        )
    };
    store.write_batch(&[elsewhere], None).unwrap();
    for rebuild in [false, true] {
        assert_eq!(read(&mut store, &prices, &home, rebuild).errors, 0);
        assert!(
            kept(&store, &error_id("fixture-session", "fixture-error")),
            "rebuild={rebuild}"
        );
    }
}

#[test]
fn a_request_more_than_six_hours_before_tells_nothing_of_the_way_a_failure_went() {
    // A session made a request through the gateway and failed this long
    // after; whether the gateway recorded a failure a second before that;
    // then whether the session's failure is written.
    let cases = [
        ("six hours after", 6 * HOUR, false, false),
        ("more than six hours after", 6 * HOUR + 1, false, true),
        (
            "more than six hours after, the gateway failing too",
            6 * HOUR + 1,
            true,
            false,
        ),
    ];
    let (dir, mut store, prices) = fixture();
    let home = dir.path().join("home");
    let session = |index: usize| format!("fixture-session-{index}");
    let message = |index: usize| format!("fixture-message-{index}");
    for (index, (_, after, failed, _)) in cases.iter().enumerate() {
        let at = BASE + index as i64 * DAY;
        let mut recorded = vec![answered(
            &format!("fixture-gateway-{index}"),
            &message(index),
            at,
        )];
        if *failed {
            recorded.push(gateway(
                &format!("fixture-gateway-failure-{index}"),
                "claude",
                at + after - 1_000,
                Some(429),
                "rejected",
            ));
        }
        store.write_batch(&recorded, None).unwrap();
        write(
            &home,
            &format!("projects/fixture/{}.jsonl", session(index)),
            &file(&[
                answer(&session(index), &message(index), at),
                error(&session(index), "fixture-error", at + after),
            ]),
        );
    }
    for rebuild in [false, true] {
        assert_eq!(read(&mut store, &prices, &home, rebuild).errors, 0);
        for (index, (name, _, _, written)) in cases.iter().enumerate() {
            assert_eq!(
                joined(&store, &message(index)),
                Some(format!("fixture-gateway-{index}")),
                "{name}"
            );
            assert_eq!(
                kept(&store, &error_id(&session(index), "fixture-error")),
                *written,
                "{name} rebuild={rebuild}"
            );
        }
    }
}

#[test]
fn a_failure_is_judged_after_everything_else_of_the_write_it_came_in() {
    let message = "fixture-message";
    for first in [true, false] {
        // A write goes in the order of its ids, as does what a rebuild
        // staged: an error line whose record comes before the answer's, and
        // one whose record comes after.
        let line = (0..)
            .map(|n| format!("fixture-error-{n}"))
            .find(|line| (error_id(FIXTURE, line) < answer_id(message)) == first)
            .unwrap();
        for through_gateway in [true, false] {
            for rebuild in [false, true] {
                let (dir, mut store, prices) = fixture();
                let home = dir.path().join("home");
                // Either the gateway recorded the answer, or the session went
                // straight to the API while another conversation failed at
                // the gateway a second before it did. Taken before the
                // answer is written, the failure would be judged by the
                // gateway's failures alone, and wrongly both times.
                let recorded = if through_gateway {
                    answered("fixture-gateway-answer", message, BASE)
                } else {
                    gateway(
                        "fixture-gateway-other",
                        "claude",
                        BASE + 59_000,
                        Some(429),
                        "rejected",
                    )
                };
                store.write_batch(&[recorded], None).unwrap();
                write(
                    &home,
                    "projects/fixture/main.jsonl",
                    &file(&[
                        answer(FIXTURE, message, BASE),
                        error(FIXTURE, &line, BASE + 60_000),
                    ]),
                );
                assert_eq!(read(&mut store, &prices, &home, rebuild).errors, 0);
                assert_eq!(
                    kept(&store, &error_id(FIXTURE, &line)),
                    !through_gateway,
                    "first={first} through_gateway={through_gateway} rebuild={rebuild}"
                );
            }
        }
    }
}

#[test]
fn failures_of_one_write_are_judged_in_the_order_they_happened() {
    // A session went straight to the API and failed twice, half a minute
    // apart; between the two, another conversation failed at the gateway.
    // The later failure's record comes first in the order of ids.
    let early = "fixture-error-early";
    let late = (0..)
        .map(|n| format!("fixture-error-late-{n}"))
        .find(|line| error_id(FIXTURE, line) < error_id(FIXTURE, early))
        .unwrap();
    let other = gateway(
        "fixture-gateway-other",
        "claude",
        BASE + 20_000,
        Some(429),
        "rejected",
    );
    for rebuild in [false, true] {
        let (dir, mut store, prices) = fixture();
        let home = dir.path().join("home");
        store
            .write_batch(std::slice::from_ref(&other), None)
            .unwrap();
        write(
            &home,
            "projects/fixture/main.jsonl",
            &file(&[
                error(FIXTURE, early, BASE),
                error(FIXTURE, &late, BASE + 30_000),
            ]),
        );
        assert_eq!(read(&mut store, &prices, &home, rebuild).errors, 0);
        // The later one has the earlier before it, which went straight.
        for line in [early, late.as_str()] {
            assert!(
                kept(&store, &error_id(FIXTURE, line)),
                "{line} rebuild={rebuild}"
            );
        }
    }
    // Alone, the later one has only the gateway's failure before it.
    let (dir, mut store, prices) = fixture();
    let home = dir.path().join("home");
    store.write_batch(&[other], None).unwrap();
    write(
        &home,
        "projects/fixture/main.jsonl",
        &file(&[error(FIXTURE, &late, BASE + 30_000)]),
    );
    assert_eq!(read(&mut store, &prices, &home, false).errors, 0);
    assert!(!kept(&store, &error_id(FIXTURE, &late)));
}

#[test]
fn a_failure_written_before_its_session_was_found_at_the_gateway_is_removed_when_read_again() {
    let (dir, mut store, prices) = fixture();
    let home = dir.path().join("home");
    let failures =
        ["fixture-error-limited", "fixture-error-dropped"].map(|line| error_id(FIXTURE, line));
    write(&home, "projects/fixture/main.jsonl", SESSION);
    assert_eq!(read(&mut store, &prices, &home, false).errors, 0);
    assert!(failures.iter().all(|id| kept(&store, id)));
    assert_eq!(counted(&store), (3, 3, 1));

    // The gateway's records of the same three requests are written late.
    store
        .write_batch(
            &[
                answered(
                    "fixture-gateway-answer",
                    "fixture-claude-answer",
                    BASE + 1_000,
                ),
                gateway(
                    "fixture-gateway-limited",
                    "claude",
                    BASE + 62_000,
                    Some(429),
                    "rejected",
                ),
                gateway(
                    "fixture-gateway-dropped",
                    "claude",
                    BASE + 120_500,
                    None,
                    "failure",
                ),
            ],
            None,
        )
        .unwrap();
    // No line is read again, so what was written of the failures stays.
    assert_eq!(read(&mut store, &prices, &home, false).imported, 0);
    assert!(failures.iter().all(|id| kept(&store, id)));
    assert_eq!(counted(&store), (5, 5, 1));

    // The file is replaced by one that begins otherwise, so all of it is
    // read again: the answer is the gateway's by now, and the failures go.
    write(
        &home,
        "projects/fixture/main.jsonl",
        &format!(
            "{}\n{SESSION}",
            turn(FIXTURE, "fixture-turn-zero", BASE - 1_000)
        ),
    );
    assert_eq!(read(&mut store, &prices, &home, false).errors, 0);
    assert_eq!(
        joined(&store, "fixture-claude-answer").as_deref(),
        Some("fixture-gateway-answer")
    );
    assert!(!failures.iter().any(|id| kept(&store, id)));
    assert_eq!(counted(&store), (3, 3, 1));
}

#[test]
fn the_requests_before_a_failure_are_found_by_their_time() {
    let (dir, _store, _prices) = fixture();
    let c = rusqlite::Connection::open(dir.path().join("usage.sqlite")).unwrap();
    query::register(&c).unwrap();
    for sql in [storage_v12::CLAUDE_ROUTE, storage_v12::GATEWAY_BEFORE] {
        let mut statement = c.prepare(&format!("EXPLAIN QUERY PLAN {sql}")).unwrap();
        let mut steps = statement.raw_query();
        let mut plan = Vec::new();
        while let Some(step) = steps.next().unwrap() {
            plan.push(step.get::<_, String>(3).unwrap());
        }
        // The range of the index and nothing else: no row outside it is
        // read, and the nearest comes first with nothing sorted.
        assert_eq!(
            plan,
            ["SEARCH v12_rows USING INDEX v12_time (time>? AND time<?)"],
            "{sql}"
        );
    }
}

/// A line of a session file of the fixture's session: `fields`, the line's
/// id, the line it follows and when it was written.
fn entry(line: &str, parent: Option<&str>, at: i64, fields: Value) -> String {
    let mut entry =
        json!({"sessionId": FIXTURE, "uuid": line, "parentUuid": parent, "timestamp": at});
    for (key, value) in fields.as_object().unwrap() {
        entry[key] = value.clone();
    }
    entry.to_string()
}
fn prompt(line: &str, parent: Option<&str>, at: i64) -> String {
    entry(
        line,
        parent,
        at,
        json!({"type": "user", "message": {"role": "user",
            "content": "fixture-content.example.invalid"}}),
    )
}
/// The answer `message` of `model`, which ended.
fn reply(line: &str, parent: &str, at: i64, message: &str, model: &str) -> String {
    entry(
        line,
        Some(parent),
        at,
        json!({"type": "assistant", "message": {"id": message, "model": model,
            "role": "assistant", "stop_reason": "end_turn",
            "usage": {"input_tokens": 100, "output_tokens": 8,
                "cache_read_input_tokens": 20, "cache_creation_input_tokens": 5}}}),
    )
}
/// What Claude Code 2.1 writes once the account's allowance is used up: an
/// API error with a placeholder for a model and a usage of zeros.
fn used_up(line: &str, parent: &str, at: i64) -> String {
    entry(
        line,
        Some(parent),
        at,
        json!({"type": "assistant", "isApiErrorMessage": true, "apiErrorStatus": 429,
            "apiError": "usage_limit_reached", "apiErrorType": "rate_limit_error",
            "error": "rate_limit", "requestId": "fixture-request",
            "message": {"id": "fixture-synthetic", "model": "<synthetic>",
                "role": "assistant", "stop_reason": "stop_sequence",
                "usage": {"input_tokens": 0, "output_tokens": 0,
                    "cache_creation_input_tokens": 0, "cache_read_input_tokens": 0,
                    "server_tool_use": {"web_search_requests": 0}},
                "content": [{"type": "text", "text": "fixture-content.example.invalid"}]}}),
    )
}
/// The same line as a subagent of the session writes it.
fn in_agent(line: String) -> String {
    let mut line: Value = serde_json::from_str(&line).unwrap();
    line["isSidechain"] = true.into();
    line["agentId"] = "fixture-agent".into();
    line.to_string()
}
fn append(home: &Path, relative: &str, lines: &[String]) {
    let mut file = fs::OpenOptions::new()
        .append(true)
        .open(home.join(relative))
        .unwrap();
    file.write_all(self::file(lines).as_bytes()).unwrap();
}
/// Gives each of `models` a price for every kind of token.
fn price(prices: &Pricing, models: &[&str]) {
    let view = prices.view();
    let mut config = view.config;
    config.auto_update = false;
    for model in models {
        config.fixed.insert(
            (*model).into(),
            json!({"input_cost_per_token": "0.01", "output_cost_per_token": "0.01",
                "cache_read_input_token_cost": "0.01",
                "cache_creation_input_token_cost": "0.01"}),
        );
    }
    prices.configure(config, &view.revision).unwrap();
}
const MAIN: &str = "projects/fixture/fixture-claude-session.jsonl";
const AGENT: &str = "projects/fixture/fixture-claude-session/subagents/agent-fixture.jsonl";

/// What the record of the error line `line` says it asked for and consumed,
/// and what it cost.
fn asked(store: &Store, line: &str) -> (Option<String>, Option<String>, Tokens, Option<String>) {
    let row = store.detail(&error_id(FIXTURE, line)).unwrap();
    let a = row.final_attempt().unwrap();
    assert_eq!(
        (a.outcome.as_str(), row.completed),
        ("failed", false),
        "{line}"
    );
    assert_eq!(a.response_model, None, "{line}");
    (
        a.requested_model.clone(),
        a.pricing_model.clone(),
        a.tokens.clone(),
        a.price.as_ref().map(|price| price.cost.clone()),
    )
}
/// The usage of zeros a used-up allowance is written with.
fn zeros() -> Tokens {
    parse_tokens(
        &json!({"input_tokens": 0, "output_tokens": 0,
            "cache_creation_input_tokens": 0, "cache_read_input_tokens": 0}),
        true,
    )
}

#[test]
fn a_used_up_allowance_asked_for_the_model_of_the_answer_before_it_and_cost_nothing() {
    let (dir, mut store, prices) = fixture();
    let home = dir.path().join("home");
    price(
        &prices,
        &[
            "claude-fixture",
            "claude-fixture-other",
            "claude-fixture-agent",
        ],
    );
    write(
        &home,
        MAIN,
        &file(&[
            prompt("fixture-p1", None, BASE),
            reply(
                "fixture-r1",
                "fixture-p1",
                BASE + 1_000,
                "fixture-m1",
                "claude-fixture",
            ),
            prompt("fixture-p2", Some("fixture-r1"), BASE + 2_000),
            used_up("fixture-e1", "fixture-p2", BASE + 3_000),
            prompt("fixture-p3", Some("fixture-e1"), BASE + 60_000),
            reply(
                "fixture-r2",
                "fixture-p3",
                BASE + 61_000,
                "fixture-m2",
                "claude-fixture-other",
            ),
            // The conversation went back to the first answer and on from
            // there: the answer before this turn is that one, not the last
            // one of the file.
            prompt("fixture-p4", Some("fixture-r1"), BASE + 120_000),
            used_up("fixture-e2", "fixture-p4", BASE + 121_000),
            // A line the file holds nothing before: the last answer of it.
            used_up("fixture-e3", "fixture-elsewhere", BASE + 180_000),
        ]),
    );
    write(
        &home,
        AGENT,
        &file(&[
            in_agent(prompt("fixture-a1", None, BASE + 4_000)),
            in_agent(reply(
                "fixture-a2",
                "fixture-a1",
                BASE + 5_000,
                "fixture-m3",
                "claude-fixture-agent",
            )),
            in_agent(prompt("fixture-a3", Some("fixture-a2"), BASE + 6_000)),
            in_agent(used_up("fixture-a4", "fixture-a3", BASE + 7_000)),
        ]),
    );
    let report = read(&mut store, &prices, &home, false);
    assert_eq!((report.imported, report.errors), (7, 0));
    for (line, model) in [
        ("fixture-e1", "claude-fixture"),
        ("fixture-e2", "claude-fixture"),
        ("fixture-e3", "claude-fixture-other"),
        ("fixture-a4", "claude-fixture-agent"),
    ] {
        // Asked for that model, which is what it is priced by: it consumed
        // nothing and cost nothing.
        assert_eq!(
            asked(&store, line),
            (
                Some(model.into()),
                Some(model.into()),
                zeros(),
                Some("0".into())
            ),
            "{line}"
        );
        let row = store.detail(&error_id(FIXTURE, line)).unwrap();
        assert_eq!(row.final_attempt().unwrap().status, Some(429), "{line}");
        assert_eq!(row.cost(), Some(rust_decimal::Decimal::ZERO), "{line}");
    }
    // Every request has a price: the three answers and the four failures.
    let totals = store.dashboard(&all_time()).unwrap().totals;
    assert_eq!((totals.requests, totals.unpriced), (7, 0));
    assert_eq!(counted(&store), (7, 7, 3));
    // Nothing the files identify their lines by, nor what they say in words,
    // is kept.
    let kept = serde_json::to_string(&rows(&store)).unwrap();
    for told in [
        "fixture-e1",
        "fixture-a4",
        "fixture-p4",
        "fixture-m1",
        "fixture-elsewhere",
        "fixture-request",
        "synthetic",
        "usage_limit_reached",
        "example.invalid",
    ] {
        assert!(!kept.contains(told), "{told}");
    }
}

#[test]
fn the_answer_before_a_failure_may_have_been_read_by_an_earlier_sync() {
    let (dir, mut store, prices) = fixture();
    let home = dir.path().join("home");
    price(&prices, &["claude-fixture"]);
    write(
        &home,
        MAIN,
        &file(&[
            prompt("fixture-p1", None, BASE),
            reply(
                "fixture-r1",
                "fixture-p1",
                BASE + 1_000,
                "fixture-m1",
                "claude-fixture",
            ),
        ]),
    );
    assert_eq!(read(&mut store, &prices, &home, false).imported, 1);
    append(
        &home,
        MAIN,
        &[
            prompt("fixture-p2", Some("fixture-r1"), BASE + 2_000),
            used_up("fixture-e1", "fixture-p2", BASE + 3_000),
        ],
    );
    assert_eq!(read(&mut store, &prices, &home, false).imported, 1);
    // And one whose line the file holds nothing before, the sync after.
    append(
        &home,
        MAIN,
        &[used_up("fixture-e2", "fixture-elsewhere", BASE + 60_000)],
    );
    assert_eq!(read(&mut store, &prices, &home, false).imported, 1);
    for line in ["fixture-e1", "fixture-e2"] {
        assert_eq!(
            asked(&store, line),
            (
                Some("claude-fixture".into()),
                Some("claude-fixture".into()),
                zeros(),
                Some("0".into())
            ),
            "{line}"
        );
    }
    assert_eq!(store.dashboard(&all_time()).unwrap().totals.unpriced, 0);
}

#[test]
fn with_no_answer_before_it_in_its_file_a_failure_names_no_model() {
    let (dir, mut store, prices) = fixture();
    let home = dir.path().join("home");
    price(&prices, &["claude-fixture"]);
    // The session's own file, read first, has an answer, and after it a
    // failure whose line tells nothing of its usage.
    let mut unreported: Value =
        serde_json::from_str(&used_up("fixture-e0", "fixture-p2", BASE + 3_000)).unwrap();
    unreported["message"]
        .as_object_mut()
        .unwrap()
        .remove("usage");
    write(
        &home,
        MAIN,
        &file(&[
            prompt("fixture-p1", None, BASE),
            reply(
                "fixture-r1",
                "fixture-p1",
                BASE + 1_000,
                "fixture-m1",
                "claude-fixture",
            ),
            prompt("fixture-p2", Some("fixture-r1"), BASE + 2_000),
            unreported.to_string(),
        ]),
    );
    // A subagent's file has no answer before its failure: only a line
    // Claude Code made up itself, with a placeholder for a model.
    write(
        &home,
        AGENT,
        &file(&[
            in_agent(prompt("fixture-a1", None, BASE + 4_000)),
            in_agent(entry(
                "fixture-a2",
                Some("fixture-a1"),
                BASE + 4_500,
                json!({"type": "assistant", "message": {"id": "fixture-synthetic",
                    "model": "<synthetic>", "role": "assistant",
                    "stop_reason": "stop_sequence",
                    "usage": {"input_tokens": 0, "output_tokens": 0}}}),
            )),
            in_agent(prompt("fixture-a3", Some("fixture-a2"), BASE + 5_000)),
            in_agent(used_up("fixture-a4", "fixture-a3", BASE + 6_000)),
        ]),
    );
    let report = read(&mut store, &prices, &home, false);
    assert_eq!((report.imported, report.errors), (3, 0));
    // The model is known, its usage is not, so there is no price.
    assert_eq!(
        asked(&store, "fixture-e0"),
        (
            Some("claude-fixture".into()),
            Some("claude-fixture".into()),
            Tokens::default(),
            None
        )
    );
    // No answer of another file lends it a model: it consumed nothing, but
    // with no model there is nothing to price it by.
    assert_eq!(asked(&store, "fixture-a4"), (None, None, zeros(), None));
    let totals = store.dashboard(&all_time()).unwrap().totals;
    assert_eq!((totals.requests, totals.unpriced), (3, 2));
}

#[test]
fn failures_an_earlier_version_read_are_read_again_where_their_files_are_left() {
    let (dir, mut store, prices) = fixture();
    let home = dir.path().join("home");
    let path = |name: &str| format!("projects/fixture/{name}.jsonl");
    for (name, at) in [("fixture-left", BASE), ("fixture-gone", BASE + DAY)] {
        let line = |n: &str| format!("{name}-{n}");
        write(
            &home,
            &path(name),
            &file(&[
                prompt(&line("p1"), None, at),
                reply(
                    &line("r1"),
                    &line("p1"),
                    at + 1_000,
                    &line("m1"),
                    "claude-fixture",
                ),
                prompt(&line("p2"), Some(&line("r1")), at + 2_000),
                used_up(&line("e1"), &line("p2"), at + 3_000),
            ]),
        );
    }
    // Read with no prices yet, then made what an earlier version made of
    // the failures: no model and no usage. A record with less output than
    // the one stored does not take its place, so that one goes first.
    assert_eq!(read(&mut store, &prices, &home, false).imported, 4);
    let failures = ["fixture-left-e1", "fixture-gone-e1"].map(|line| error_id(FIXTURE, line));
    for id in &failures {
        let mut earlier = store.detail(id).unwrap();
        let a = &mut earlier.attempts[0];
        a.requested_model = None;
        a.pricing_model = None;
        a.tokens = Tokens::default();
        storage_v12::remove_record(&store.connection, id).unwrap();
        store.write_batch(&[earlier], None).unwrap();
    }
    let earlier = store.detail(&failures[1]).unwrap();
    let a = &earlier.attempts[0];
    assert_eq!(
        (&a.requested_model, &a.tokens, &a.price),
        (&None, &Tokens::default(), &None)
    );
    // Its database was read as version 1 read sessions.
    let generation = store.source_generation("claude").unwrap();
    store
        .connection
        .execute(
            "UPDATE metadata SET value='1' WHERE key='claude_timing_backfill_version'",
            [],
        )
        .unwrap();
    price(&prices, &["claude-fixture"]);
    assert_eq!(read(&mut store, &prices, &home, false).imported, 0);
    drop(store);
    fs::remove_file(home.join(path("fixture-gone"))).unwrap();

    // Opening it asks for the files to be read again, once.
    for _ in 0..2 {
        let store = Store::open(dir.path()).unwrap();
        assert_eq!(store.source_generation("claude").unwrap(), generation + 1);
    }
    let mut store = Store::open(dir.path()).unwrap();
    assert_eq!(read(&mut store, &prices, &home, false).imported, 2);
    // The failure whose file is left is the same record, now with the model
    // asked for and its usage of zeros, at no cost.
    assert_eq!(
        asked(&store, "fixture-left-e1"),
        (
            Some("claude-fixture".into()),
            Some("claude-fixture".into()),
            zeros(),
            Some("0".into())
        )
    );
    // The one whose file is gone is not read again, but mended from the
    // request before it in its session, to what its file would have said.
    assert_ne!(
        serde_json::to_value(store.detail(&failures[1]).unwrap()).unwrap(),
        serde_json::to_value(&earlier).unwrap()
    );
    assert_eq!(
        asked(&store, "fixture-gone-e1"),
        asked(&store, "fixture-left-e1")
    );
    // Nothing is counted twice, and nothing is read again after.
    assert_eq!(store.logs(&Filter::default()).unwrap().total, 4);
    assert_eq!(counted(&store), (4, 4, 2));
    assert_eq!(read(&mut store, &prices, &home, false).imported, 0);
}

/// A record of a session as versions before the second way of reading
/// Claude Code sessions kept it: no model and no usage.
fn old_record(
    id: &str,
    session: &str,
    source: &str,
    at: i64,
    ended: (&str, Option<u16>),
) -> Record {
    let (outcome, status) = ended;
    Record {
        id: id.into(),
        client: source.into(),
        source: source.into(),
        started_at: at - 500,
        finished_at: Some(at),
        session_id: Some(safe_id(session)),
        completed: outcome == "success",
        attempts: vec![Attempt {
            id: id.into(),
            status,
            outcome: outcome.into(),
            started_at: at - 500,
            duration_ms: 500,
            transport: "session".into(),
            cost_multiplier: "1".into(),
            pricing_basis: Some("estimated_import_snapshot".into()),
            ..Attempt::default()
        }],
        ..Record::default()
    }
}
/// An answer of a Claude Code session, priced.
fn old_answer(
    prices: &Pricing,
    id: &str,
    session: &str,
    at: i64,
    models: (Option<&str>, Option<&str>),
) -> Record {
    let mut r = old_record(id, session, "claude", at, ("success", None));
    let a = &mut r.attempts[0];
    (a.requested_model, a.response_model) = (models.0.map(Into::into), models.1.map(Into::into));
    a.pricing_model = a.response_model.clone().or(a.requested_model.clone());
    a.tokens = Tokens {
        input: Some(100),
        output: Some(8),
        ..Tokens::default()
    };
    a.price = a.calculate_price(prices, "claude");
    assert!(a.price.is_some());
    r
}

#[test]
fn an_api_error_whose_file_is_gone_is_mended_once_from_its_session() {
    let (dir, mut store, prices) = fixture();
    let home = dir.path().join("home");
    price(&prices, &["claude-fixture", "claude-fixture-other"]);
    // A session whose file is left: its failure is read again from it.
    write(
        &home,
        MAIN,
        &file(&[
            prompt("fixture-p1", None, BASE),
            reply(
                "fixture-r1",
                "fixture-p1",
                BASE + 1_000,
                "fixture-m1",
                "claude-fixture",
            ),
            prompt("fixture-p2", Some("fixture-r1"), BASE + 2_000),
            used_up("fixture-e1", "fixture-p2", BASE + 3_000),
        ]),
    );
    assert_eq!(read(&mut store, &prices, &home, false).imported, 2);
    let left = error_id(FIXTURE, "fixture-e1");
    let mut earlier = store.detail(&left).unwrap();
    let a = &mut earlier.attempts[0];
    (a.requested_model, a.pricing_model) = (None, None);
    (a.tokens, a.price) = (Tokens::default(), None);
    storage_v12::remove_record(&store.connection, &left).unwrap();
    store.write_batch(&[earlier], None).unwrap();

    // Sessions whose files are gone, as an earlier version kept them.
    let gone = "fixture-gone";
    let turned_away = ("failed", Some(429));
    let id = |session: &str, line: &str| error_id(session, line);
    let (e1, e2, e3, e4) = (
        id(gone, "e1"),
        id(gone, "e2"),
        id("fixture-other", "e3"),
        id("fixture-lonely", "e4"),
    );
    let (dropped, answered_unknown, pi) = (id(gone, "n1"), id(gone, "n2"), id(gone, "pi"));
    let at = BASE + DAY;
    store
        .write_batch(
            &[
                old_answer(
                    &prices,
                    "fixture-gone-answer",
                    gone,
                    at,
                    (Some("claude-fixture"), Some("claude-fixture")),
                ),
                old_record(&e1, gone, "claude", at + 2_000, turned_away),
                // A failure with no status, and an answer that names no
                // model and no usage, are no such failure.
                old_record(&dropped, gone, "claude", at + 3_000, ("failed", None)),
                old_record(
                    &answered_unknown,
                    gone,
                    "claude",
                    at + 4_000,
                    ("success", None),
                ),
                // Nor is one of another client.
                old_record(&pi, gone, "pi", at + 4_500, turned_away),
                old_record(&e2, gone, "claude", at + 5_000, turned_away),
                // An answer that names only the model that answered.
                old_answer(
                    &prices,
                    "fixture-other-answer",
                    "fixture-other",
                    at + DAY,
                    (None, Some("claude-fixture-other")),
                ),
                old_record(
                    &e3,
                    "fixture-other",
                    "claude",
                    at + DAY + 1_000,
                    turned_away,
                ),
                // The first request of its session.
                old_record(&e4, "fixture-lonely", "claude", at + 2 * DAY, turned_away),
            ],
            None,
        )
        .unwrap();
    let as_kept =
        |store: &Store, id: &str| serde_json::to_value(store.detail(id).unwrap()).unwrap();
    let untouched = [&dropped, &answered_unknown, &pi, &e4];
    let before: Vec<_> = untouched.iter().map(|id| as_kept(&store, id)).collect();
    let totals = store.dashboard(&all_time()).unwrap().totals;
    assert_eq!((totals.requests, totals.unpriced), (11, 8));

    // Its database was read as version 1 read sessions.
    store
        .connection
        .execute(
            "UPDATE metadata SET value='1' WHERE key='claude_timing_backfill_version'",
            [],
        )
        .unwrap();
    drop(store);
    let mut store = Store::open(dir.path()).unwrap();
    let generation = store.source_generation("claude").unwrap();
    // Opening it mends nothing yet: that waits for the files to be read.
    assert_eq!(
        store
            .metadata_value("claude_error_repair")
            .unwrap()
            .as_deref(),
        Some("1")
    );
    assert_eq!(store.detail(&e1).unwrap().attempts[0].requested_model, None);
    let report = read(&mut store, &prices, &home, false);
    assert_eq!((report.imported, report.errors), (2, 0));

    let mended = |model: &str| {
        (
            Some(model.to_owned()),
            Some(model.to_owned()),
            zeros(),
            Some("0".to_owned()),
        )
    };
    // What the file that is left says, and what is mended where the files
    // are gone, the same.
    assert_eq!(asked(&store, "fixture-e1"), mended("claude-fixture"));
    let asked_by = |id: &str| {
        let a = store.detail(id).unwrap().attempts[0].clone();
        assert_eq!((a.outcome.as_str(), a.response_model), ("failed", None));
        (
            a.requested_model,
            a.pricing_model,
            a.tokens,
            a.price.map(|price| price.cost),
        )
    };
    assert_eq!(asked_by(&e1), mended("claude-fixture"));
    // The failure before it is no request that names a model: the answer
    // before that one is.
    assert_eq!(asked_by(&e2), mended("claude-fixture"));
    assert_eq!(asked_by(&e3), mended("claude-fixture-other"));
    for (id, before) in untouched.iter().zip(&before) {
        assert_eq!(&as_kept(&store, id), before);
    }
    assert_eq!(store.metadata_value("claude_error_repair").unwrap(), None);
    // The same requests, four of them priced now at nothing.
    let after = store.dashboard(&all_time()).unwrap().totals;
    assert_eq!((after.requests, after.unpriced), (11, 4));
    assert_eq!(after.cost, totals.cost);
    assert_eq!(store.logs(&Filter::default()).unwrap().total, 11);

    // Once: a failure kept as before is left as it is from now on.
    let e5 = id(gone, "e5");
    store
        .write_batch(
            &[old_record(&e5, gone, "claude", at + 6_000, turned_away)],
            None,
        )
        .unwrap();
    assert_eq!(read(&mut store, &prices, &home, false).errors, 0);
    drop(store);
    let mut store = Store::open(dir.path()).unwrap();
    assert_eq!(store.source_generation("claude").unwrap(), generation);
    assert_eq!(read(&mut store, &prices, &home, false).errors, 0);
    assert_eq!(store.detail(&e5).unwrap().attempts[0].requested_model, None);
}
