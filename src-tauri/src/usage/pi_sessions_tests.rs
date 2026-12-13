//! pi's session files, as pi 1.9.0 wrote them against a fake upstream on
//! the loopback (`fixtures/pi`, every text replaced), read as a sync reads
//! them and set against the gateway's records.
use super::super::{pricing::Pricing, sessions, store::Store};
use super::*;
use serde_json::json;
use std::fs;

const CHAT: &str = include_str!("fixtures/pi/chat.jsonl");
const RESPONSES: &str = include_str!("fixtures/pi/responses.jsonl");
const MESSAGES: &str = include_str!("fixtures/pi/messages.jsonl");
const GEMINI: &str = include_str!("fixtures/pi/gemini.jsonl");
/// A Messages answer of `relay`, which the tests make a provider of its own.
const DIRECT_ANSWER: &str = include_str!("fixtures/pi/direct.jsonl");
/// A 503 through Vela, the `context_edit` that drops it and the answer of
/// the try after.
const RETRY: &str = include_str!("fixtures/pi/retry.jsonl");
/// A 400 of `relay` pi did not try again.
const DIRECT_FAILURE: &str = include_str!("fixtures/pi/direct-failure.jsonl");
/// Two turns of a model with a tiny window, each compacted after: the
/// second compaction took two requests and holds their sum.
const COMPACTION_VELA: &str = include_str!("fixtures/pi/compaction-vela.jsonl");
const COMPACTION_DIRECT: &str = include_str!("fixtures/pi/compaction-direct.jsonl");
const VELA_PORT: u16 = crate::gateway::DEFAULT_SHARED_PORT;

fn fixture() -> (tempfile::TempDir, Store, Pricing) {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path()).unwrap();
    let pricing = Pricing::new(dir.path()).unwrap();
    (dir, store, pricing)
}
/// pi's agent directory under `dir`, with `relay` at `relay`.
fn home(dir: &Path, relay: &str) -> PathBuf {
    let home = dir.join("agent");
    fs::create_dir_all(home.join("sessions")).unwrap();
    fs::write(
        home.join("models.json"),
        json!({"providers": {
            "vela": {"baseUrl": format!("http://127.0.0.1:{VELA_PORT}/v1"), "models": []},
            "relay": {"baseUrl": relay, "models": []},
        }})
        .to_string(),
    )
    .unwrap();
    home
}
const RELAY: &str = "https://relay.example.invalid/v1";
fn write(home: &Path, name: &str, text: &str) -> PathBuf {
    let path = home.join("sessions").join("--fixture-cwd--").join(name);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, text).unwrap();
    path
}
fn sync(store: &mut Store, pricing: &Pricing, home: &Path) -> sessions::Report {
    sessions::sync(store, pricing, &Settings::default(), "pi", home, false).unwrap()
}
fn all_time() -> Filter {
    Filter {
        start: Some(1_700_000_000_000),
        end: Some(1_900_000_000_000),
        ..Filter::default()
    }
}
fn requests(store: &Store) -> u64 {
    store.dashboard(&all_time()).unwrap().totals.requests
}
/// The records `text` tells of, read line by line with `routes`.
fn read(text: &str, routes: &Routes) -> Vec<Record> {
    let mut state = State::default();
    text.lines()
        .flat_map(|line| {
            let v: Value = serde_json::from_str(line).unwrap();
            let Some(at) = v["timestamp"].as_str() else {
                return Vec::new();
            };
            let at = chrono::DateTime::parse_from_rfc3339(at)
                .unwrap()
                .timestamp_millis();
            parse(&v, &mut state, at, routes)
        })
        .collect()
}
fn routes() -> Routes {
    Routes::of(
        &json!({"providers": {"relay": {"baseUrl": RELAY}}}),
        VELA_PORT,
    )
}
fn answers(text: &str) -> Vec<Value> {
    text.lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .filter(|v| v["message"]["role"] == "assistant")
        .collect()
}

#[test]
fn each_protocol_is_read_as_the_gateway_reads_its_answer() {
    // What the fake upstream sent, as the gateway sees it.
    let gateway = [
        (
            CHAT,
            json!({"id": "chatcmpl-fixture-1", "object": "chat.completion.chunk", "choices": []}),
        ),
        (
            RESPONSES,
            json!({"type": "response.completed", "response": {"id": "resp_fixture_3", "object": "response"}}),
        ),
        (
            MESSAGES,
            json!({"type": "message_start", "message": {"id": "msg_fixture_4", "type": "message"}}),
        ),
        (
            GEMINI,
            json!({"candidates": [], "responseId": "gem-fixture-5"}),
        ),
    ];
    for (index, (text, answer)) in gateway.into_iter().enumerate() {
        let records = read(text, &routes());
        let r = &records[0];
        let a = &r.attempts[0];
        let line = &answers(text)[0];
        assert_eq!(a.response_id, response_id(&answer).map(safe_id));
        assert_eq!(
            r.id,
            safe_id(&format!(
                "pi:{}:{}:{}",
                line["id"].as_str().unwrap(),
                line["message"]["timestamp"],
                line["message"]["responseId"].as_str().unwrap()
            ))
        );
        assert_eq!((r.client.as_str(), r.source.as_str()), ("pi", "pi"));
        assert_eq!(a.api_provider.as_deref(), Some("vela"));
        assert_eq!(a.provider, None);
        assert_eq!(a.transport, THROUGH_VELA);
        assert!(r.completed);
        // Messages tells its cache writes, and counts input as Vela does.
        let expected = if index == 2 {
            (Some(11), Some(7), None, Some(3), Some(2), Some(16))
        } else {
            (Some(8), Some(7), Some(0), Some(3), None, Some(11))
        };
        let t = &a.tokens;
        assert_eq!(
            (
                t.input,
                t.output,
                t.reasoning,
                t.cache_read,
                t.cache_write,
                t.inclusive_input
            ),
            expected,
            "{}",
            line["message"]["api"]
        );
    }
    // Only Chat and Messages tell the model that answered.
    let model = |text: &str| {
        let a = &read(text, &routes())[0].attempts[0];
        (
            a.requested_model.clone().unwrap(),
            a.response_model.clone().unwrap(),
        )
    };
    assert_eq!(
        model(CHAT),
        ("m-chat".into(), "m-chat-upstream-fixture".into())
    );
    assert_eq!(
        model(MESSAGES),
        ("m-msg".into(), "m-msg-upstream-fixture".into())
    );
    assert_eq!(model(RESPONSES), ("m-resp".into(), "m-resp".into()));
    assert_eq!(model(GEMINI), ("m-gem".into(), "m-gem".into()));
    assert_eq!(read(CHAT, &routes()).len(), 2);
}

#[test]
fn a_provider_goes_through_vela_where_its_address_is_vela_port() {
    let routes = Routes::of(
        &json!({"providers": {
            "own": {"baseUrl": format!("http://localhost:{VELA_PORT}/v1")},
            "other-port": {"baseUrl": "http://127.0.0.1:11434/v1"},
            "mixed": {"baseUrl": RELAY, "models": [{"id": "local", "baseUrl": format!("http://[::1]:{VELA_PORT}")}]},
        }}),
        VELA_PORT,
    );
    let through =
        |provider: &str, model: &str| routes.through_vela(&(provider.into(), model.into()), 0);
    assert!(through("vela", "any"));
    assert!(through("own", "any"));
    assert!(!through("other-port", "any"));
    assert!(through("mixed", "local"));
    assert!(!through("mixed", "remote"));
    assert!(!through("anthropic", "claude-example"));
}

#[test]
fn sessions_are_found_where_pi_writes_them() {
    let dir = tempfile::tempdir().unwrap();
    let home = home(dir.path(), RELAY);
    write(&home, "a.jsonl", CHAT);
    fs::write(home.join("sessions").join("flat.jsonl"), CHAT).unwrap();
    let deeper = home.join("sessions").join("--cwd--").join("nested");
    fs::create_dir_all(&deeper).unwrap();
    fs::write(deeper.join("too-deep.jsonl"), CHAT).unwrap();
    let named = dir.path().join("named");
    fs::create_dir_all(named.join("sub")).unwrap();
    fs::write(named.join("b.jsonl"), CHAT).unwrap();
    fs::write(named.join("sub").join("c.jsonl"), CHAT).unwrap();
    let names = |paths: Vec<PathBuf>| -> Vec<String> {
        paths
            .iter()
            .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect()
    };
    assert_eq!(
        names(paths(&home, None).unwrap()),
        ["a.jsonl", "flat.jsonl"]
    );
    // The directory named in pi's settings is read flat, beside its own.
    fs::write(
        home.join("settings.json"),
        json!({"sessionDir": named}).to_string(),
    )
    .unwrap();
    let mut found = names(paths(&home, None).unwrap());
    found.sort();
    assert_eq!(found, ["a.jsonl", "b.jsonl", "flat.jsonl"]);
    // The variable comes first; a relative directory is no directory.
    assert_eq!(
        names(paths(&home, Some(named.join("sub").into_os_string())).unwrap()).len(),
        3
    );
    assert_eq!(
        names(paths(&home, Some("relative".into())).unwrap()).len(),
        3
    );
    fs::write(home.join("settings.json"), r#"{"sessionDir":"relative"}"#).unwrap();
    assert_eq!(names(paths(&home, None).unwrap()).len(), 2);
}

#[test]
fn a_fork_or_a_rewritten_file_counts_nothing_twice() {
    let (dir, mut store, pricing) = fixture();
    let home = home(dir.path(), RELAY);
    let original = write(&home, "2026-12-12T10-48-53-800Z_a.jsonl", CHAT);
    sync(&mut store, &pricing, &home);
    assert_eq!(requests(&store), 2);
    let session = safe_id("01a269de-b927-77c0-9671-91707c898e75");
    let first = read(CHAT, &routes())[0].id.clone();
    assert_eq!(
        store.detail(&first).unwrap().session_id.as_deref(),
        Some(session.as_str())
    );

    // A fork copies every entry, ids and times and all, under its own header.
    let mut lines: Vec<String> = CHAT.lines().map(str::to_owned).collect();
    lines[0] = json!({"type": "session", "version": 3, "id": "fixture-fork", "timestamp": "2026-12-12T10:50:00.000Z", "cwd": "/fixture/env/cwd", "parentSession": "/fixture/a.jsonl"}).to_string();
    let mut next: Value = serde_json::from_str(lines.last().unwrap()).unwrap();
    let last = next["id"].clone();
    next["id"] = json!("f0f0f0f0");
    next["parentId"] = last;
    next["timestamp"] = json!("2026-12-12T10:51:00.000Z");
    next["message"]["timestamp"] = json!(1_797_072_660_000_i64);
    next["message"]["responseId"] = json!("chatcmpl-fixture-fork");
    lines.push(next.to_string());
    write(
        &home,
        "2026-12-12T10-50-00-000Z_b.jsonl",
        &(lines.join("\n") + "\n"),
    );
    sync(&mut store, &pricing, &home);
    assert_eq!(requests(&store), 3);
    // What the fork copied stays with the session that asked for it.
    assert_eq!(
        store.detail(&first).unwrap().session_id.as_deref(),
        Some(session.as_str())
    );

    // pi may write a file whole again: it is read from its start again.
    let mut rewritten: Vec<&str> = CHAT.lines().collect();
    let info = r#"{"type":"session_info","id":"5e551011","parentId":null,"timestamp":"2026-12-12T10:48:53.801Z","name":"fixture"}"#;
    rewritten.insert(1, info);
    fs::write(&original, rewritten.join("\n") + "\n").unwrap();
    sync(&mut store, &pricing, &home);
    assert_eq!(requests(&store), 3);
    // And so does a rebuild.
    sessions::sync(
        &mut store,
        &pricing,
        &Settings::default(),
        "pi",
        &home,
        true,
    )
    .unwrap();
    assert_eq!(requests(&store), 3);
}

#[test]
fn a_failure_through_vela_is_left_to_the_gateway() {
    // The 503 and the context_edit that drops it leave the answer after.
    let records = read(RETRY, &routes());
    assert_eq!(records.len(), 1);
    assert_eq!(
        records[0].attempts[0].response_id,
        Some(safe_id("chatcmpl-fixture-8"))
    );
    // Of a provider that goes elsewhere the failure is a failed request.
    let failed = read(DIRECT_FAILURE, &routes());
    let [r] = &failed[..] else {
        panic!("one record of the 400, got {failed:?}");
    };
    let a = &r.attempts[0];
    assert!(!r.completed);
    assert_eq!(
        (a.outcome.as_str(), a.transport.as_str()),
        ("failed", DIRECT)
    );
    assert_eq!(a.api_provider.as_deref(), Some("relay"));
    assert_eq!(
        verdict(&r.source, a.status, &a.outcome, r.completed),
        Some(false)
    );
    // Where `relay` is Vela's port, the gateway has its own record of it.
    let local = Routes::of(
        &json!({"providers": {"relay": {"baseUrl": format!("http://127.0.0.1:{VELA_PORT}/v1")}}}),
        VELA_PORT,
    );
    assert!(read(DIRECT_FAILURE, &local).is_empty());
    assert_eq!(
        read(DIRECT_ANSWER, &local)[0].attempts[0].transport,
        THROUGH_VELA
    );

    let (dir, mut store, pricing) = fixture();
    let home = home(dir.path(), RELAY);
    write(&home, "failure.jsonl", DIRECT_FAILURE);
    write(&home, "retry.jsonl", RETRY);
    sync(&mut store, &pricing, &home);
    let dashboard = store.dashboard(&all_time()).unwrap();
    assert_eq!(dashboard.totals.requests, 2);
}

#[test]
fn a_summary_counts_where_it_went_directly() {
    let direct = read(COMPACTION_DIRECT, &routes());
    assert_eq!(direct.len(), 4);
    let summaries: Vec<_> = direct
        .iter()
        .filter(|r| r.attempts[0].response_id.is_none())
        .collect();
    assert_eq!(summaries.len(), 2);
    for r in &summaries {
        let a = &r.attempts[0];
        // The entry names no model: the branch was on relay's m-tiny.
        assert_eq!(a.api_provider.as_deref(), Some("relay"));
        assert_eq!(a.requested_model.as_deref(), Some("m-tiny"));
        assert_eq!(a.transport, DIRECT);
    }
    // The second compaction took two requests and pi kept their sum.
    let t = &summaries[1].attempts[0].tokens;
    assert_eq!(
        (t.input, t.output, t.cache_read),
        (Some(16), Some(14), Some(6))
    );
    // Through Vela the gateway counts each of its requests.
    let through = read(COMPACTION_VELA, &routes());
    assert_eq!(through.len(), 2);
    assert!(through.iter().all(|r| r.attempts[0].response_id.is_some()));
}

#[test]
fn a_summary_whose_way_cannot_be_told_waits_for_review() {
    let (dir, mut store, pricing) = fixture();
    let home = home(dir.path(), RELAY);
    let lines = [
        r#"{"type":"session","version":3,"id":"fixture-orphan","timestamp":"2026-12-12T10:00:00.000Z","cwd":"/fixture"}"#,
        r#"{"type":"branch_summary","id":"0b0b0b0b","parentId":"missing0","timestamp":"2026-12-12T10:00:01.000Z","fromId":"missing0","summary":"fixture","usage":{"input":5,"output":4,"cacheRead":0,"cacheWrite":0,"totalTokens":9}}"#,
        r#"{"type":"usage","id":"0c0c0c0c","parentId":"0b0b0b0b","timestamp":"2026-12-12T10:00:02.000Z","kind":"cache_warm","provider":"relay","model":"m-chat","usage":{"input":0,"output":1,"cacheRead":20,"cacheWrite":0,"totalTokens":21}}"#,
    ];
    let records = read(&lines.join("\n"), &routes());
    assert_eq!(records[0].attempts[0].transport, UNROUTED);
    assert_eq!(records[0].attempts[0].api_provider, None);
    assert_eq!(records[1].attempts[0].transport, DIRECT);
    let summary = records[0].id.clone();
    write(&home, "orphan.jsonl", &(lines.join("\n") + "\n"));
    sync(&mut store, &pricing, &home);
    assert_eq!(store.detail(&summary).unwrap().deduplication, "ambiguous");
    // The cache warm-up counts; the summary waits.
    assert_eq!(requests(&store), 1);
}

fn proxy(id: &str, response: Option<&str>, at: i64, tokens: Tokens) -> Record {
    proxy_of("m-chat-upstream-fixture", id, response, at, tokens)
}
fn proxy_of(model: &str, id: &str, response: Option<&str>, at: i64, tokens: Tokens) -> Record {
    Record {
        id: id.into(),
        client: "pi".into(),
        source: "proxy".into(),
        started_at: at,
        finished_at: Some(at + 15),
        completed: true,
        attempts: vec![Attempt {
            id: format!("{id}-attempt"),
            provider: Some("fixture-provider".into()),
            requested_model: Some(model.into()),
            response_model: Some(model.into()),
            response_id: response.map(safe_id),
            status: Some(200),
            outcome: "completed".into(),
            started_at: at,
            duration_ms: 15,
            transport: "http".into(),
            tokens,
            ..Attempt::default()
        }],
        ..Record::default()
    }
}
fn chat_tokens() -> Tokens {
    Tokens {
        input: Some(8),
        output: Some(7),
        cache_read: Some(3),
        ..Tokens::default()
    }
}

#[test]
fn an_answer_through_vela_is_one_with_the_gateway_record_of_it() {
    let (dir, mut store, pricing) = fixture();
    let home = home(dir.path(), RELAY);
    let at = |text: &str| answers(text)[0]["message"]["timestamp"].as_i64().unwrap();
    // The chat answer by its id; the Responses one, whose record at the
    // gateway lost its id, by its model and figures alone.
    store
        .write_batch(
            &[
                proxy(
                    "fixture-gateway-1",
                    Some("chatcmpl-fixture-1"),
                    at(CHAT),
                    chat_tokens(),
                ),
                proxy_of(
                    "m-resp",
                    "fixture-gateway-2",
                    None,
                    at(RESPONSES),
                    chat_tokens(),
                ),
            ],
            None,
        )
        .unwrap();
    write(&home, "chat.jsonl", CHAT);
    write(&home, "responses.jsonl", RESPONSES);
    sync(&mut store, &pricing, &home);
    // The two gateway records and the chat's second turn.
    assert_eq!(requests(&store), 3);
    let exact = store.detail("fixture-gateway-1").unwrap();
    assert_eq!(exact.deduplication, "response_id");
    assert_eq!(exact.merged_sources, ["pi", "proxy"]);
    let other = store.detail("fixture-gateway-2").unwrap();
    assert_eq!(other.deduplication, "strict_match");
    assert_eq!(other.merged_sources, ["pi", "proxy"]);
    let line = &read(CHAT, &routes())[0];
    assert_eq!(
        store.detail(&line.id).unwrap().duplicate_of.as_deref(),
        Some("fixture-gateway-1")
    );
}

#[test]
fn a_direct_answer_is_one_with_nothing() {
    let (dir, mut store, pricing) = fixture();
    let home = home(dir.path(), RELAY);
    // Another provider's answer with the same id, which relays may repeat,
    // and a gateway record with it too.
    let mut other: Value = serde_json::from_str(DIRECT_ANSWER.lines().nth(5).unwrap()).unwrap();
    assert_eq!(other["message"]["role"], "assistant");
    let response = other["message"]["responseId"].as_str().unwrap().to_owned();
    other["id"] = json!("0d0d0d0d");
    other["message"]["provider"] = json!("anthropic");
    let mut text = DIRECT_ANSWER.to_owned();
    text.push_str(&other.to_string());
    text.push('\n');
    let at = other["message"]["timestamp"].as_i64().unwrap();
    let tokens = read(DIRECT_ANSWER, &routes())[0].attempts[0].tokens.clone();
    store
        .write_batch(
            &[proxy("fixture-gateway", Some(&response), at, tokens)],
            None,
        )
        .unwrap();
    write(&home, "direct.jsonl", &text);
    sync(&mut store, &pricing, &home);
    assert_eq!(requests(&store), 3);
    assert_eq!(store.detail("fixture-gateway").unwrap().deduplication, "");
}

#[test]
fn a_gateway_record_is_one_with_one_line_at_most() {
    let (dir, mut store, pricing) = fixture();
    let home = home(dir.path(), RELAY);
    let lines = answers(CHAT);
    // A second line of another entry with the first one's answer.
    let mut twin = lines[0].clone();
    twin["id"] = json!("0e0e0e0e");
    let text = format!("{}\n{twin}\n", CHAT.trim_end());
    let at = lines[0]["message"]["timestamp"].as_i64().unwrap();
    store
        .write_batch(
            &[proxy(
                "fixture-gateway",
                Some("chatcmpl-fixture-1"),
                at,
                chat_tokens(),
            )],
            None,
        )
        .unwrap();
    write(&home, "chat.jsonl", &text);
    sync(&mut store, &pricing, &home);
    let read = read(&text, &routes());
    for r in read
        .iter()
        .filter(|r| r.attempts[0].response_id == Some(safe_id("chatcmpl-fixture-1")))
    {
        assert_eq!(store.detail(&r.id).unwrap().deduplication, "ambiguous");
    }
    // The gateway's record and the second turn.
    assert_eq!(requests(&store), 2);
    assert_eq!(store.detail("fixture-gateway").unwrap().deduplication, "");
}

#[test]
fn figures_are_by_provider_and_by_the_account_then_signed_in() {
    let (dir, mut store, pricing) = fixture();
    let home = home(dir.path(), RELAY);
    let at = answers(DIRECT_ANSWER)[0]["message"]["timestamp"]
        .as_i64()
        .unwrap();
    fs::write(
        dir.path().join("pi-accounts.json"),
        json!({
            "entries": [
                {"id": "acct-a", "provider": "relay", "name": "账号 A"},
                {"id": "acct-b", "provider": "relay", "name": "账号 B"},
            ],
            // As `crate::pi_auth` keeps it.
            "schema": 1,
            "providers": {"relay": {
                "active": "acct-b",
                "activations": [
                    {"account": "acct-a", "sinceMs": at - 3_600_000},
                    {"account": "acct-b", "sinceMs": at + 3_600_000},
                ],
            }},
        })
        .to_string(),
    )
    .unwrap();
    let chat = answers(CHAT)[0]["message"]["timestamp"].as_i64().unwrap();
    store
        .write_batch(
            &[proxy(
                "fixture-gateway",
                Some("chatcmpl-fixture-1"),
                chat,
                chat_tokens(),
            )],
            None,
        )
        .unwrap();
    write(&home, "chat.jsonl", CHAT);
    write(&home, "direct.jsonl", DIRECT_ANSWER);
    sync(&mut store, &pricing, &home);
    let stats = store.pi_stats(&all_time(), 1_900_000_000_000).unwrap();
    assert_eq!(stats.requests, 3);
    let groups: Vec<_> = stats
        .providers
        .iter()
        .map(|g| (g.id.as_str(), g.label.as_deref(), g.requests))
        .collect();
    assert_eq!(
        groups,
        [
            ("vela", None, 2),
            ("relay/acct-a", Some("relay · 账号 A"), 1)
        ]
    );
    // pi's models are shown by their own names.
    assert!(stats.families.iter().any(|f| f.family.starts_with("m-msg")));
    // Without the accounts a provider is one group.
    fs::remove_file(dir.path().join("pi-accounts.json")).unwrap();
    let stats = store.pi_stats(&all_time(), 1_900_000_000_000).unwrap();
    assert!(stats
        .providers
        .iter()
        .any(|g| g.id == "relay" && g.label.is_none()));
}

// What a session of a provider pi asks directly tells of how its requests
// went: written here as pi 1.10.0 writes it, one entry at a time.

const ULTRA_SESSION: &str = r#"{"type":"session","version":3,"id":"01a269de-0000-7000-8000-0000000000aa","timestamp":"2026-12-12T10:00:00.000Z","cwd":"/fixture/env/cwd"}"#;
const ULTRA_AT: i64 = 1_797_069_600_000;
fn iso(at: i64) -> String {
    chrono::DateTime::from_timestamp_millis(at)
        .unwrap()
        .to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}
/// An answer of `google-ai-ultra`'s, the entry `id` under `parent`, asked
/// `at` and written 40 ms after; `extra` is laid over its message.
fn ultra(id: &str, parent: &str, at: i64, stop: &str, extra: Value) -> String {
    let failed = stop != "toolUse" && stop != "stop";
    let used = if failed { 0 } else { 1 };
    let mut message = json!({
        "role": "assistant", "content": [], "api": "google-interactions",
        "provider": "google-ai-ultra", "model": "gemini-fixture",
        "usage": {"input": 10 * used, "output": 5 * used, "cacheRead": 0, "cacheWrite": 0,
                  "totalTokens": 15 * used,
                  "cost": {"input": 0, "output": 0, "cacheRead": 0, "cacheWrite": 0, "total": 0}},
        "stopReason": stop, "timestamp": at, "durationMs": 37, "thinkingLevel": "xhigh",
    });
    if !failed {
        message["responseId"] = json!(format!("ultra-{id}"));
    }
    for (key, value) in extra.as_object().into_iter().flatten() {
        message[key] = value.clone();
    }
    json!({"type": "message", "id": id, "parentId": parent, "timestamp": iso(at + 40), "message": message})
        .to_string()
}
/// The `context_edit` pi writes to leave `target` out before it tries again.
fn omit(id: &str, target: &str, at: i64) -> String {
    json!({"type": "context_edit", "id": id, "parentId": target, "timestamp": iso(at),
           "targetId": target, "replacement": null})
    .to_string()
}
fn user(id: &str, parent: &str, at: i64) -> String {
    json!({"type": "message", "id": id, "parentId": parent, "timestamp": iso(at),
           "message": {"role": "user", "content": [{"type": "text", "text": "fixture text"}], "timestamp": at}})
    .to_string()
}
fn append(path: &Path, line: &str) {
    use std::io::Write;
    let mut file = fs::OpenOptions::new().append(true).open(path).unwrap();
    writeln!(file, "{line}").unwrap();
}
/// The record of the answer of entry `id` asked `at`.
fn ultra_record(store: &Store, id: &str, at: i64, response: Option<&str>) -> Record {
    store
        .detail(&safe_id(&format!(
            "pi:{id}:{at}:{}",
            response.unwrap_or_default()
        )))
        .unwrap()
}
const NETWORK: &str = "fetch failed: other side closed (UND_ERR_SOCKET)";

#[test]
fn a_failure_tells_its_status_code_effort_and_time() {
    let failed = read(DIRECT_FAILURE, &routes());
    let a = &failed[0].attempts[0];
    // `400: {"type":"vela_gateway","code":"NO_PROVIDER",…}`
    assert_eq!(a.status, Some(400));
    assert_eq!(a.error_code.as_deref(), Some("no_provider"));
    // pi's `off`, and its own timing.
    assert_eq!(a.reasoning_effort.as_deref(), Some("none"));
    assert_eq!(a.duration_ms, 12);
    assert_eq!(kind_of(a), crate::events::FailureKind::Rejected);

    let text = [
        ULTRA_SESSION.to_owned(),
        ultra("e1", "u0", ULTRA_AT, "error", json!({"errorMessage": NETWORK})),
        ultra(
            "e2",
            "e1",
            ULTRA_AT + 1000,
            "error",
            json!({"errorMessage": "503 The service is currently unavailable.", "providerThinkingLevel": "HIGH"}),
        ),
        ultra(
            "a3",
            "e2",
            ULTRA_AT + 2000,
            "stop",
            json!({"usage": {"input": 4, "output": 900, "imageOutput": 896, "cacheRead": 0, "cacheWrite": 0}}),
        ),
    ]
    .join("\n");
    let records = read(&text, &routes());
    let [network, unavailable, image] = &records[..] else {
        panic!("three records, got {records:?}");
    };
    let a = &network.attempts[0];
    assert_eq!(
        (a.status, a.error_code.as_deref()),
        (None, Some("connection_error"))
    );
    assert_eq!(a.reasoning_effort.as_deref(), Some("xhigh"));
    assert_eq!(a.duration_ms, 37);
    assert_eq!(kind_of(a), crate::events::FailureKind::Broken);
    let a = &unavailable.attempts[0];
    assert_eq!(a.status, Some(503));
    // The provider's own name of the effort comes first.
    assert_eq!(a.reasoning_effort.as_deref(), Some("high"));
    assert_eq!(kind_of(a), crate::events::FailureKind::Server);
    let a = &image.attempts[0];
    assert_eq!(
        (a.tokens.output, a.tokens.image_output),
        (Some(900), Some(896))
    );
    assert!(image.completed);
}
fn kind_of(a: &Attempt) -> crate::events::FailureKind {
    super::super::curves::kind(a.status, a.error_code.as_deref())
}

#[test]
fn a_request_the_user_stopped_is_neither_a_success_nor_an_error() {
    let text = [
        ULTRA_SESSION.to_owned(),
        ultra(
            "x1",
            "u0",
            ULTRA_AT,
            "aborted",
            json!({"errorMessage": "Operation aborted"}),
        ),
    ]
    .join("\n");
    let records = read(&text, &routes());
    let a = &records[0].attempts[0];
    assert_eq!(a.outcome, CANCELLED);
    assert!(!records[0].completed);
    assert_eq!(verdict("pi", a.status, &a.outcome, false), None);
    // Through Vela the gateway tells of it.
    let local = Routes::of(
        &json!({"providers": {"google-ai-ultra": {"baseUrl": format!("http://127.0.0.1:{VELA_PORT}/v1")}}}),
        VELA_PORT,
    );
    assert!(read(&text, &local).is_empty());
}

#[test]
fn a_failure_pi_tried_again_counts_as_the_try_after_it() {
    let (dir, mut store, pricing) = fixture();
    let home = home(dir.path(), RELAY);
    // The failure, the entry that leaves it out and the try's answer, each
    // read by a sync of its own.
    let path = write(
        &home,
        "ultra.jsonl",
        &format!(
            "{ULTRA_SESSION}\n{}\n{}\n",
            user("u0", "s0", ULTRA_AT - 10),
            ultra(
                "e1",
                "u0",
                ULTRA_AT,
                "error",
                json!({"errorMessage": NETWORK})
            )
        ),
    );
    sync(&mut store, &pricing, &home);
    let failed = ultra_record(&store, "e1", ULTRA_AT, None);
    assert_eq!(failed.attempts[0].outcome, "failed");
    let totals = store.dashboard(&all_time()).unwrap().totals;
    assert_eq!(
        (totals.requests, totals.success, totals.status_known),
        (1, 0, 1)
    );

    append(&path, &omit("c1", "e1", ULTRA_AT + 47));
    sync(&mut store, &pricing, &home);
    // pi has yet to try: it may be waiting, and it may never.
    let failed = ultra_record(&store, "e1", ULTRA_AT, None);
    assert_eq!(failed.attempts[0].outcome, "failed");

    append(
        &path,
        &ultra("a2", "c1", ULTRA_AT + 2000, "toolUse", json!({})),
    );
    sync(&mut store, &pricing, &home);
    let retried = ultra_record(&store, "e1", ULTRA_AT, None);
    assert_eq!(retried.attempts[0].outcome, RETRIED);
    assert_eq!(
        retried.attempts[0].error_code.as_deref(),
        Some("connection_error")
    );
    let answer = ultra_record(&store, "a2", ULTRA_AT + 2000, Some("ultra-a2"));
    assert!(answer.completed);
    // Two requests, of which the one known how it ended succeeded.
    let totals = store.dashboard(&all_time()).unwrap().totals;
    assert_eq!(
        (totals.requests, totals.success, totals.status_known),
        (2, 1, 1)
    );

    // A file read whole again comes to the same.
    let report = sessions::sync(
        &mut store,
        &pricing,
        &Settings::default(),
        "pi",
        &home,
        true,
    )
    .unwrap();
    assert_eq!(report.errors, 0);
    assert_eq!(
        ultra_record(&store, "e1", ULTRA_AT, None).attempts[0].outcome,
        RETRIED
    );
    let totals = store.dashboard(&all_time()).unwrap().totals;
    assert_eq!(
        (totals.requests, totals.success, totals.status_known),
        (2, 1, 1)
    );
}

#[test]
fn a_failure_left_out_but_never_tried_again_stays_a_failure() {
    // The user stopped pi while it waited, and asked again.
    let text = [
        ULTRA_SESSION.to_owned(),
        ultra(
            "e1",
            "u0",
            ULTRA_AT,
            "error",
            json!({"errorMessage": "429 Too Many Requests"}),
        ),
        omit("c1", "e1", ULTRA_AT + 47),
        user("u2", "c1", ULTRA_AT + 900),
        ultra("a3", "u2", ULTRA_AT + 1000, "stop", json!({})),
    ]
    .join("\n");
    let records = read(&text, &routes());
    let outcomes: Vec<_> = records
        .iter()
        .map(|r| r.attempts[0].outcome.as_str())
        .collect();
    assert_eq!(outcomes, ["failed", "completed"]);
    assert_eq!(records[0].attempts[0].status, Some(429));
    // Nor is a failure tried again once another request came after it.
    let text = [
        ULTRA_SESSION.to_owned(),
        ultra(
            "e1",
            "u0",
            ULTRA_AT,
            "error",
            json!({"errorMessage": NETWORK}),
        ),
        ultra("a2", "e1", ULTRA_AT + 500, "stop", json!({})),
        omit("c3", "e1", ULTRA_AT + 900),
        ultra("a4", "c3", ULTRA_AT + 1000, "stop", json!({})),
    ]
    .join("\n");
    let outcomes: Vec<_> = read(&text, &routes())
        .iter()
        .map(|r| r.attempts[0].outcome.clone())
        .collect();
    assert_eq!(outcomes, ["failed", "completed", "completed"]);
}

#[test]
fn a_request_tried_again_after_its_tools_and_a_compaction_is_known_by_its_answer() {
    // pi leaves out the failure and its tool's result, compacts, and tries.
    let text = [
        ULTRA_SESSION.to_owned(),
        ultra("e1", "u0", ULTRA_AT, "error", json!({"errorMessage": "400 prompt is too long"})),
        json!({"type": "message", "id": "t1", "parentId": "e1", "timestamp": iso(ULTRA_AT + 41),
               "message": {"role": "toolResult", "toolCallId": "call-1", "content": [], "isError": true, "timestamp": ULTRA_AT + 41}})
        .to_string(),
        omit("c1", "e1", ULTRA_AT + 47),
        json!({"type": "context_edit", "id": "c2", "parentId": "c1", "timestamp": iso(ULTRA_AT + 48),
               "targetId": "t1", "replacement": null})
        .to_string(),
        json!({"type": "compaction", "id": "k3", "parentId": "c2", "timestamp": iso(ULTRA_AT + 900),
               "summary": "fixture text", "firstKeptEntryId": "u0", "tokensBefore": 1000})
        .to_string(),
        ultra("a4", "k3", ULTRA_AT + 1000, "stop", json!({})),
    ]
    .join("\n");
    let records = read(&text, &routes());
    let outcomes: Vec<_> = records
        .iter()
        .map(|r| r.attempts[0].outcome.as_str())
        .collect();
    // The failure, then its record again with the answer.
    assert_eq!(outcomes, ["failed", RETRIED, "completed"]);
    assert_eq!(records[0].id, records[1].id);
    // A context_edit that replaces is no leaving out.
    let text = [
        ULTRA_SESSION.to_owned(),
        ultra("e1", "u0", ULTRA_AT, "error", json!({"errorMessage": NETWORK})),
        json!({"type": "context_edit", "id": "c1", "parentId": "e1", "timestamp": iso(ULTRA_AT + 47),
               "targetId": "e1", "replacement": {"role": "assistant", "content": []}})
        .to_string(),
        ultra("a2", "c1", ULTRA_AT + 1000, "stop", json!({})),
    ]
    .join("\n");
    let outcomes: Vec<_> = read(&text, &routes())
        .iter()
        .map(|r| r.attempts[0].outcome.clone())
        .collect();
    assert_eq!(outcomes, ["failed", "completed"]);
}

#[test]
fn a_used_up_allowance_is_kept_with_when_it_comes_back() {
    let (dir, mut store, pricing) = fixture();
    let home = home(dir.path(), RELAY);
    let allowance = "429 You've reached your monthly Google AI Ultra allowance in third-party apps. Resets in 12d 4h. Learn more: https://ai.dev/connect";
    write(
        &home,
        "ultra.jsonl",
        &[
            ULTRA_SESSION.to_owned(),
            ultra(
                "e1",
                "u0",
                ULTRA_AT,
                "error",
                json!({"errorMessage": allowance}),
            ),
            ultra(
                "e2",
                "e1",
                ULTRA_AT + 5000,
                "error",
                json!({"errorMessage": NETWORK}),
            ),
        ]
        .join("\n"),
    );
    sync(&mut store, &pricing, &home);
    let failed = ultra_record(&store, "e1", ULTRA_AT, None);
    assert_eq!(failed.attempts[0].status, Some(429));
    assert_eq!(
        failed.attempts[0].error_code.as_deref(),
        Some("quota_exhausted")
    );
    let written = ULTRA_AT + 40;
    assert_eq!(
        store.pi_allowance("google-ai-ultra").unwrap(),
        Some((written, Some(written + (12 * 24 + 4) * 3_600_000)))
    );
    // pi's own words for it, without a time.
    let said = json!({"errorMessage": "429 rate limit exceeded (usage per month). Monthly Google AI Ultra allowance reached. Use a Gemini API key until then."});
    assert_eq!(allowance_of(&said), Some(None));
    assert_eq!(allowance_of(&json!({"errorMessage": NETWORK})), None);
    // What is kept is the latest.
    store
        .save_pi_allowance(&Exhausted {
            provider: "google-ai-ultra".into(),
            at: written - 1,
            resets_at: None,
        })
        .unwrap();
    assert_eq!(
        store
            .pi_allowance("google-ai-ultra")
            .unwrap()
            .map(|(at, _)| at),
        Some(written)
    );
}
fn allowance_of(message: &Value) -> Option<Option<i64>> {
    allowance(message)
}

#[test]
fn sessions_read_before_are_read_again_once() {
    let (dir, store, _) = fixture();
    let generation = store.source_generation("pi").unwrap();
    store
        .connection
        .execute(
            "DELETE FROM metadata WHERE key='pi_session_read_version'",
            [],
        )
        .unwrap();
    drop(store);
    for _ in 0..2 {
        let store = Store::open(dir.path()).unwrap();
        assert_eq!(store.source_generation("pi").unwrap(), generation + 1);
    }
}
