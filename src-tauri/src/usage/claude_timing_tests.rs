//! Claude Code writes one line for each block of an answer, and a line for
//! the request it answers. These read such files as a sync does and say how
//! long each message took and when its first block began.
use super::super::{model::*, pricing::Pricing, store::Store};
use super::{claude, line, sync, timestamp, Cursor, Report};
use serde_json::{json, Value};
use std::{
    fs::{self, File, OpenOptions},
    io::{BufReader, Write},
    path::Path,
};

const DAY: i64 = 86_400_000;
const BASE: i64 = 20_000 * DAY;

/// The time `ms` after the fixture's start, as a session file writes it.
fn stamp(ms: i64) -> String {
    chrono::DateTime::from_timestamp_millis(BASE + ms)
        .unwrap()
        .to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

/// The line that says request `id` was sent, as Claude Code 2.1 writes it.
fn request(id: &str, ms: i64) -> Value {
    json!({"type": "api-request", "sessionId": "fixture-session",
        "agentId": "fixture-agent", "id": id, "timestamp": stamp(ms),
        "version": "0.0.0", "querySource": "fixture", "shapeHash": "0".repeat(64),
        "params": {"model": "claude-fixture", "betas": ["fixture-beta"],
            "max_tokens": 1000, "thinking": {"type": "adaptive", "display": "summary"},
            "context_management": {"edits": [{"type": "fixture", "keep": "all"}]},
            "output_config": {"effort": "high"}},
        "thread": {"type": "main"}, "echoWireToolInputs": false, "keep": 0,
        "tail": ["0".repeat(64), "1".repeat(64)],
        "cacheControl": [{"path": ["system", 0], "value": {"type": "ephemeral"}}],
        "requestDigest": "2".repeat(64)})
}

fn turn(uuid: &str, ms: i64) -> Value {
    json!({"type": "user", "sessionId": "fixture-session", "uuid": uuid,
        "parentUuid": null, "timestamp": stamp(ms),
        "message": {"role": "user", "content": "fixture-content.example.invalid"}})
}

fn attachment(uuid: &str, parent: &str, ms: i64) -> Value {
    json!({"type": "attachment", "sessionId": "fixture-session", "uuid": uuid,
        "parentUuid": parent, "timestamp": stamp(ms),
        "attachment": {"type": "fixture", "content": "fixture-content.example.invalid"}})
}

/// One block of the answer `message`: the line `uuid`, written at `ms`. Every
/// line of a message holds the usage of all of it and how it ended.
fn block(message: &str, uuid: &str, parent: &str, ms: i64, content: Value) -> Value {
    json!({"parentUuid": parent, "isSidechain": false, "agentId": "fixture-agent",
        "message": {"model": "claude-fixture", "id": message, "type": "message",
            "role": "assistant", "content": [content], "stop_reason": "tool_use",
            "stop_sequence": null,
            "usage": {"input_tokens": 100, "cache_creation_input_tokens": 20,
                "cache_read_input_tokens": 40, "output_tokens": 300,
                "service_tier": "standard",
                "cache_creation": {"ephemeral_5m_input_tokens": 20,
                    "ephemeral_1h_input_tokens": 0}}},
        "requestId": "fixture-upstream-request", "type": "assistant", "uuid": uuid,
        "timestamp": stamp(ms), "sessionId": "fixture-session", "version": "0.0.0"})
}

/// The same line with what Claude Code says of the block at its top level.
fn with(mut line: Value, fields: Value) -> Value {
    for (key, value) in fields.as_object().unwrap() {
        line[key] = value.clone();
    }
    line
}

fn thinking() -> Value {
    json!({"type": "thinking", "thinking": "fixture-content.example.invalid",
        "signature": "fixture-signature"})
}

fn tool_use() -> Value {
    json!({"type": "tool_use", "id": "fixture-tool", "name": "fixture",
        "input": {"path": "fixture-content.example.invalid"}})
}

fn text() -> Value {
    json!({"type": "text", "text": "fixture-content.example.invalid"})
}

/// The first block of an answer to `request`, with what its line says of it.
fn first(
    message: &str,
    parent: &str,
    request: &str,
    ms: i64,
    content: Value,
    said: Value,
) -> Value {
    with(
        with(
            block(message, &format!("{message}-line-0"), parent, ms, content),
            json!({"requestRef": request, "apiBlockIndex": 0}),
        ),
        said,
    )
}

fn write(path: &Path, rows: &[Value]) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, "").unwrap();
    append(path, rows);
}

fn append(path: &Path, rows: &[Value]) {
    let mut file = OpenOptions::new().append(true).open(path).unwrap();
    for row in rows {
        serde_json::to_writer(&mut file, row).unwrap();
        file.write_all(b"\n").unwrap();
    }
}

/// A request sent at 10.669 s whose answer is a thinking block written at
/// 14.888 s after 3501 ms of thinking, and a tool call written at 16.526 s
/// after 1636 ms of streaming its input.
fn answered() -> Vec<Value> {
    vec![
        turn("fixture-user", 10_600),
        request("fixture-request", 10_669),
        with(
            block(
                "fixture-message",
                "fixture-line-0",
                "fixture-user",
                14_888,
                thinking(),
            ),
            json!({"requestRef": "fixture-request", "apiBlockIndex": 0,
                "thinkingDurationMs": 3501, "effort": "xhigh", "perTurnEffort": "xhigh"}),
        ),
        with(
            block(
                "fixture-message",
                "fixture-line-1",
                "fixture-line-0",
                16_526,
                tool_use(),
            ),
            json!({"requestRef": "fixture-request", "apiBlockIndex": 1,
                "toolInputStreamMs": 1636, "effort": "xhigh", "perTurnEffort": "xhigh"}),
        ),
    ]
}

/// A second tool call of the same answer, written at 17.2 s.
fn third() -> Value {
    with(
        block(
            "fixture-message",
            "fixture-line-2",
            "fixture-line-1",
            17_200,
            tool_use(),
        ),
        json!({"requestRef": "fixture-request", "apiBlockIndex": 2,
            "toolInputStreamMs": 600, "effort": "xhigh", "perTurnEffort": "xhigh"}),
    )
}

fn fixture() -> (tempfile::TempDir, Store, Pricing) {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path()).unwrap();
    let prices = Pricing::new(dir.path()).unwrap();
    (dir, store, prices)
}

fn read(store: &mut Store, prices: &Pricing, home: &Path) -> Report {
    sync(store, prices, &Settings::default(), "claude", home, false).unwrap()
}

/// The record of what `message` answered.
fn answer(store: &Store, message: &str) -> Record {
    store
        .detail(&safe_id(&format!("claude:{}", safe_id(message))))
        .unwrap()
}

/// When the answer began and ended and how long it took, in the fixture's
/// time, and the first token estimated for it.
fn timing(record: &Record) -> (i64, i64, u64, Option<u64>) {
    let a = &record.attempts[0];
    // A session file measures no first token and says nothing of a stream.
    assert_eq!((a.first_token_ms, a.stream), (None, false));
    assert_eq!(a.transport, "session");
    assert_eq!(record.measured_first_token_ms(), None);
    let finished = record.finished_at.unwrap();
    assert_eq!(a.started_at + a.duration_ms as i64, finished);
    (
        a.started_at - BASE,
        finished - BASE,
        a.duration_ms,
        a.estimated_first_token_ms,
    )
}

#[test]
fn the_projection_keeps_what_times_a_message_and_none_of_its_content() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("projects/fixture/main.jsonl");
    write(&path, &answered());
    let mut reader = BufReader::new(File::open(&path).unwrap());
    let mut read = || line(&mut reader).unwrap().unwrap().0.unwrap();
    let (_, sent, first, second) = (read(), read(), read(), read());

    assert_eq!(sent["type"], "api-request");
    assert_eq!(sent["id"], "fixture-request");
    assert_eq!(timestamp(&sent["timestamp"]), Some(BASE + 10_669));
    assert!(sent.get("uuid").is_none());

    assert_eq!(first["type"], "assistant");
    assert_eq!(first["requestRef"], "fixture-request");
    assert_eq!(first["apiBlockIndex"], 0);
    assert_eq!(first["thinkingDurationMs"], 3501);
    assert_eq!(first["effort"], "xhigh");
    assert_eq!(first["parentUuid"], "fixture-user");
    assert_eq!(first["message"]["id"], "fixture-message");
    assert_eq!(first["message"]["stop_reason"], "tool_use");
    assert_eq!(first["message"]["usage"]["output_tokens"], 300);
    assert_eq!(timestamp(&first["timestamp"]), Some(BASE + 14_888));

    assert_eq!(second["apiBlockIndex"], 1);
    assert_eq!(second["toolInputStreamMs"], 1636);
    assert!(second.get("thinkingDurationMs").is_none());
    assert_eq!(timestamp(&second["timestamp"]), Some(BASE + 16_526));

    for value in [&sent, &first, &second] {
        assert!(!value
            .to_string()
            .contains("fixture-content.example.invalid"));
    }
}

#[test]
fn a_message_lasts_from_its_request_to_the_last_of_its_blocks() {
    let (dir, mut store, prices) = fixture();
    let home = dir.path().join("home");
    let mut lines = answered();
    lines.push(third());
    write(&home.join("projects/fixture/main.jsonl"), &lines);

    assert_eq!(read(&mut store, &prices, &home).imported, 1);
    assert_eq!(store.logs(&Filter::default()).unwrap().total, 1);
    let row = answer(&store, "fixture-message");
    // From the request to the last line, whatever each line took; the
    // thinking that was written at 14.888 s began 3501 ms before.
    assert_eq!(timing(&row), (10_669, 17_200, 6531, Some(718)));
    assert!(row.completed);
    assert_eq!(row.attempts[0].outcome, "success");
    assert_eq!(row.attempts[0].tokens.output, Some(300));
    assert_eq!(row.attempts[0].reasoning_effort.as_deref(), Some("xhigh"));
    let body = serde_json::to_string(&row).unwrap();
    assert!(body.contains(r#""estimatedFirstTokenMs":718"#));
    assert!(!body.contains("fixture-content.example.invalid"));
    assert!(!body.contains("fixture-request"));
    // Its time is a request's time; its first token is no measurement.
    let totals = store
        .dashboard(&Filter {
            start: Some(BASE),
            end: Some(BASE + DAY),
            ..Filter::default()
        })
        .unwrap()
        .totals;
    assert_eq!((totals.requests, totals.duration_ms), (1, 6531));
    assert_eq!(
        (totals.first_token_sum_ms, totals.first_token_samples),
        (0, 0)
    );

    assert_eq!(read(&mut store, &prices, &home).imported, 0);
}

#[test]
fn only_a_first_block_that_says_how_long_it_took_gives_a_first_token() {
    let (dir, mut store, prices) = fixture();
    let home = dir.path().join("home");
    write(
        &home.join("projects/fixture/main.jsonl"),
        &[
            turn("fixture-user", 19_000),
            // A tool call that streamed its input for 1500 ms.
            request("fixture-request-tool", 20_000),
            first(
                "fixture-tool-first",
                "fixture-user",
                "fixture-request-tool",
                22_000,
                tool_use(),
                json!({"toolInputStreamMs": 1500}),
            ),
            // Text says nothing of when it began, and a later block is not
            // the first.
            request("fixture-request-text", 30_000),
            first(
                "fixture-text-first",
                "fixture-user",
                "fixture-request-text",
                31_000,
                text(),
                json!({}),
            ),
            with(
                block(
                    "fixture-text-first",
                    "fixture-text-second",
                    "fixture-user",
                    32_000,
                    tool_use(),
                ),
                json!({"requestRef": "fixture-request-text", "apiBlockIndex": 1,
                    "toolInputStreamMs": 800}),
            ),
            // Thinking said to have begun before its request was sent.
            request("fixture-request-early", 40_000),
            first(
                "fixture-early-first",
                "fixture-user",
                "fixture-request-early",
                41_000,
                thinking(),
                json!({"thinkingDurationMs": 5000}),
            ),
            // No request is known for this one: it began with the line it
            // answers, and its first token is taken from there.
            first(
                "fixture-unsent-first",
                "fixture-user",
                "fixture-request-unknown",
                21_000,
                thinking(),
                json!({"thinkingDurationMs": 1200}),
            ),
        ],
    );
    assert_eq!(read(&mut store, &prices, &home).imported, 4);
    let of = |message| timing(&answer(&store, message));
    assert_eq!(of("fixture-tool-first"), (20_000, 22_000, 2000, Some(500)));
    assert_eq!(of("fixture-text-first"), (30_000, 32_000, 2000, None));
    assert_eq!(of("fixture-early-first"), (40_000, 41_000, 1000, None));
    assert_eq!(
        of("fixture-unsent-first"),
        (19_000, 21_000, 2000, Some(800))
    );
}

#[test]
fn a_request_and_the_lines_of_its_answer_may_be_read_in_different_syncs() {
    let (dir, mut store, prices) = fixture();
    let home = dir.path().join("home");
    let path = home.join("projects/fixture/main.jsonl");
    let lines = answered();
    fix(&prices, "0.01");
    write(&path, &lines[..2]);
    assert_eq!(read(&mut store, &prices, &home).imported, 0);

    append(&path, &lines[2..3]);
    assert_eq!(read(&mut store, &prices, &home).imported, 1);
    let row = answer(&store, "fixture-message");
    assert_eq!(timing(&row), (10_669, 14_888, 4219, Some(718)));
    let price = row.attempts[0].price.clone();
    assert!(price.is_some());

    append(&path, &[lines[3].clone(), third()]);
    assert_eq!(read(&mut store, &prices, &home).imported, 1);
    // The same record, longer; what its first line said of it stays.
    assert_eq!(store.logs(&Filter::default()).unwrap().total, 1);
    let row = answer(&store, "fixture-message");
    assert_eq!(timing(&row), (10_669, 17_200, 6531, Some(718)));
    assert_eq!(row.attempts[0].price, price);
    assert_eq!(read(&mut store, &prices, &home).imported, 0);
}

#[test]
fn an_answer_to_an_attachment_begins_with_the_line_the_attachment_is_of() {
    let (dir, mut store, prices) = fixture();
    let home = dir.path().join("home");
    write(
        &home.join("projects/fixture/main.jsonl"),
        &[
            turn("fixture-user", 10_000),
            // Written after the answer began, the second after it ended.
            attachment("fixture-attached", "fixture-user", 12_000),
            attachment("fixture-attached-late", "fixture-attached", 15_000),
            block(
                "fixture-message",
                "fixture-line-0",
                "fixture-attached-late",
                14_000,
                text(),
            ),
            block(
                "fixture-message",
                "fixture-line-1",
                "fixture-line-0",
                14_500,
                tool_use(),
            ),
        ],
    );
    assert_eq!(read(&mut store, &prices, &home).imported, 1);
    assert_eq!(
        timing(&answer(&store, "fixture-message")),
        (10_000, 14_500, 4500, None)
    );
}

#[test]
fn a_message_begins_with_the_later_of_its_request_and_the_line_it_answers() {
    let (dir, mut store, prices) = fixture();
    let home = dir.path().join("home");
    write(
        &home.join("projects/fixture/main.jsonl"),
        &[
            // The line it answers was written after the request: the request
            // was sent again.
            request("fixture-request-again", 50_000),
            turn("fixture-user-again", 50_500),
            first(
                "fixture-again",
                "fixture-user-again",
                "fixture-request-again",
                52_000,
                text(),
                json!({}),
            ),
            // A line said to be written after the answer is not what the
            // answer began with.
            request("fixture-request-late", 60_000),
            turn("fixture-user-late", 63_000),
            first(
                "fixture-late",
                "fixture-user-late",
                "fixture-request-late",
                62_000,
                text(),
                json!({}),
            ),
            block(
                "fixture-late",
                "fixture-late-line-1",
                "fixture-user-late",
                64_000,
                tool_use(),
            ),
        ],
    );
    assert_eq!(read(&mut store, &prices, &home).imported, 2);
    let of = |message| timing(&answer(&store, message));
    assert_eq!(of("fixture-again"), (50_500, 52_000, 1500, None));
    // Once known the beginning stays, whatever a later line answers.
    assert_eq!(of("fixture-late"), (60_000, 64_000, 4000, None));
}

#[test]
fn the_effort_a_line_names_is_kept_where_it_is_a_known_one() {
    let (dir, mut store, prices) = fixture();
    let home = dir.path().join("home");
    let answer_with = |message: &str, ms: i64, said: Value| {
        with(
            block(
                message,
                &format!("{message}-line"),
                "fixture-user",
                ms,
                text(),
            ),
            said,
        )
    };
    write(
        &home.join("projects/fixture/main.jsonl"),
        &[
            turn("fixture-user", 10_000),
            answer_with("fixture-known", 11_000, json!({"effort": "High"})),
            answer_with(
                "fixture-unknown",
                12_000,
                json!({"effort": "fixture-effort"}),
            ),
            answer_with("fixture-other", 13_000, json!({"effort": 3})),
            answer_with("fixture-silent", 14_000, json!({})),
        ],
    );
    assert_eq!(read(&mut store, &prices, &home).imported, 4);
    let effort = |message| answer(&store, message).attempts[0].reasoning_effort.clone();
    assert_eq!(effort("fixture-known").as_deref(), Some("high"));
    assert_eq!(effort("fixture-unknown"), None);
    assert_eq!(effort("fixture-other"), None);
    assert_eq!(effort("fixture-silent"), None);
}

#[test]
fn a_cursor_keeps_the_latest_requests_and_messages_only() {
    let mut cursor = Cursor::default();
    for i in 0..200i64 {
        let (sent, id) = (i * 1000, format!("fixture-request-{i}"));
        assert!(claude(&request(&id, sent), &mut cursor, BASE + sent).is_none());
        let line = first(
            &format!("fixture-message-{i}"),
            "fixture-user",
            &id,
            sent + 900,
            thinking(),
            json!({"thinkingDurationMs": 500}),
        );
        let record = claude(&line, &mut cursor, BASE + sent + 900).unwrap();
        assert_eq!(timing(&record), (sent, sent + 900, 900, Some(400)));
    }
    assert_eq!(cursor.requests.len(), 128);
    assert_eq!(cursor.messages.len(), 128);
    assert_eq!(cursor.spans.len(), 128);
    assert_eq!(cursor.message_usage.len(), 128);
    let kept = |i: i64| {
        (
            cursor
                .requests
                .contains_key(&safe_id(&format!("fixture-request-{i}"))),
            cursor
                .spans
                .contains_key(&safe_id(&format!("fixture-message-{i}"))),
        )
    };
    assert_eq!(
        (kept(71), kept(72), kept(199)),
        ((false, false), (true, true), (true, true))
    );
    // What is kept is read back as it was written.
    let saved = serde_json::to_string(&cursor).unwrap();
    let restored: Cursor = serde_json::from_str(&saved).unwrap();
    assert_eq!(restored.requests, cursor.requests);
    assert_eq!(restored.spans, cursor.spans);
    // A cursor written before either was kept has neither.
    let earlier: Cursor = serde_json::from_str(r#"{"source":"claude","offset":7}"#).unwrap();
    assert!(earlier.requests.is_empty() && earlier.spans.is_empty());
}

/// Fixes the price of the fixture's model, each kind of token at `rate`.
fn fix(prices: &Pricing, rate: &str) {
    let view = prices.view();
    let mut config = view.config;
    config.auto_update = false;
    config.fixed.insert(
        "claude-fixture".into(),
        json!({"input_cost_per_token": rate, "output_cost_per_token": rate,
            "cache_read_input_token_cost": rate, "cache_creation_input_token_cost": rate}),
    );
    prices.configure(config, &view.revision).unwrap();
}

#[test]
fn sessions_an_earlier_version_read_are_read_again_once_and_keep_their_prices() {
    let (dir, mut store, prices) = fixture();
    let home = dir.path().join("home");
    let mut lines = answered();
    lines.push(third());
    write(&home.join("projects/fixture/main.jsonl"), &lines);
    fix(&prices, "0.01");
    assert_eq!(read(&mut store, &prices, &home).imported, 1);
    let row = answer(&store, "fixture-message");
    let price = row.attempts[0].price.clone().unwrap();
    assert_eq!(price.source, "fixed");

    // What an earlier version made of the same lines: the first of them
    // alone, timed from the line it answers.
    let mut earlier = row.clone();
    earlier.started_at = BASE + 10_600;
    earlier.finished_at = Some(BASE + 14_888);
    let a = &mut earlier.attempts[0];
    a.started_at = BASE + 10_600;
    a.duration_ms = 4288;
    a.estimated_first_token_ms = None;
    a.reasoning_effort = None;
    store.write_batch(&[earlier], None).unwrap();
    let row = answer(&store, "fixture-message");
    assert_eq!(timing(&row), (10_600, 14_888, 4288, None));
    assert_eq!(row.attempts[0].price.as_ref(), Some(&price));
    // Prices changed since.
    fix(&prices, "0.05");
    // Its database says nothing of how the sessions were read.
    let generation = store.source_generation("claude").unwrap();
    store
        .connection
        .execute(
            "DELETE FROM metadata WHERE key='claude_timing_backfill_version'",
            [],
        )
        .unwrap();
    assert_eq!(read(&mut store, &prices, &home).imported, 0);
    drop(store);

    // Opening it asks for them once, and leaves the schema's number alone.
    for _ in 0..2 {
        let store = Store::open(dir.path()).unwrap();
        assert_eq!(store.source_generation("claude").unwrap(), generation + 1);
        let version: i64 = store
            .connection
            .query_row("PRAGMA user_version", [], |row| row.get(0))
            .unwrap();
        assert_eq!(version, 15);
    }
    let mut store = Store::open(dir.path()).unwrap();
    assert_eq!(read(&mut store, &prices, &home).imported, 1);
    assert_eq!(store.logs(&Filter::default()).unwrap().total, 1);
    let row = answer(&store, "fixture-message");
    let a = &row.attempts[0];
    assert_eq!(
        (a.started_at - BASE, row.finished_at.unwrap() - BASE),
        (10_669, 17_200)
    );
    assert_eq!(
        (a.duration_ms, a.estimated_first_token_ms),
        (6531, Some(718))
    );
    assert_eq!(a.reasoning_effort.as_deref(), Some("xhigh"));
    // The usage is what it was, so the price it was given stays.
    assert_eq!(a.price.as_ref(), Some(&price));
    assert_eq!(read(&mut store, &prices, &home).imported, 0);

    // A database made by this version has nothing to read again.
    let fresh = tempfile::tempdir().unwrap();
    for _ in 0..2 {
        let store = Store::open(fresh.path()).unwrap();
        assert_eq!(store.source_generation("claude").unwrap(), 0);
    }
}
