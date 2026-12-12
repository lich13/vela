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
        .filter_map(|line| {
            let v: Value = serde_json::from_str(line).unwrap();
            let at = chrono::DateTime::parse_from_rfc3339(v["timestamp"].as_str()?)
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
        |provider: &str, model: &str| routes.through_vela(&(provider.into(), model.into()));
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
