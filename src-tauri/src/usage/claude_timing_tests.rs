//! Claude Code writes one line for each block of an answer, and a line for
//! the request it answers. These read such files as a sync does and say how
//! long each message took and when its first block began.
use super::{line, timestamp};
use serde_json::{json, Value};
use std::{
    fs::{self, File, OpenOptions},
    io::{BufReader, Write},
    path::Path,
};

const BASE: i64 = 20_000 * 86_400_000;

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
            block("fixture-message", "fixture-line-0", "fixture-user", 14_888, thinking()),
            json!({"requestRef": "fixture-request", "apiBlockIndex": 0,
                "thinkingDurationMs": 3501, "effort": "xhigh", "perTurnEffort": "xhigh"}),
        ),
        with(
            block("fixture-message", "fixture-line-1", "fixture-line-0", 16_526, tool_use()),
            json!({"requestRef": "fixture-request", "apiBlockIndex": 1,
                "toolInputStreamMs": 1636, "effort": "xhigh", "perTurnEffort": "xhigh"}),
        ),
    ]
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
        assert!(!value.to_string().contains("fixture-content.example.invalid"));
    }
}
