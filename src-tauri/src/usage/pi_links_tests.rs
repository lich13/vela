//! pi's requests through Vela's nodes for other clients, set against those
//! clients' gateway records of them.
use super::super::{
    model::*, pi_sessions, pricing::Pricing, sessions, store::Store, test_support::between,
};
use super::*;
use serde_json::{json, Value};
use std::{fs, path::PathBuf};

const PORT: u16 = crate::gateway::DEFAULT_SHARED_PORT;
const AT: i64 = 1_797_069_600_000;
const CLAUDE_KEY: &str = "pi-link-claude-00000000-0000-4000-8000-0000000000c1";
const CODEX_KEY: &str = "pi-link-codex-00000000-0000-4000-8000-0000000000c2";

fn fixture() -> (tempfile::TempDir, Store, Pricing, PathBuf) {
    issue_for_test(vec![
        (ClientId::Claude, CLAUDE_KEY.into()),
        (ClientId::Codex, CODEX_KEY.into()),
    ]);
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path()).unwrap();
    let pricing = Pricing::new(dir.path()).unwrap();
    // Both links' nodes were written by the gateway, and are still on.
    fs::create_dir_all(dir.path().join("pi")).unwrap();
    let written =
        |client: &str, key: &str| json!({"client": client, "keyId": key, "from": AT - 10_000});
    let kept = json!({"piLinks": {"written": [written("claude", CLAUDE_KEY), written("codex", CODEX_KEY)]}});
    fs::write(dir.path().join("pi").join("gateway.json"), kept.to_string()).unwrap();
    let home = dir.path().join("agent");
    fs::create_dir_all(home.join("sessions/--fixture-cwd--")).unwrap();
    fs::write(home.join("models.json"), models().to_string()).unwrap();
    (dir, store, pricing, home)
}
fn models() -> Value {
    let vela = json!({"baseUrl": format!("http://127.0.0.1:{PORT}/v1"), "models": []});
    json!({"providers": {"vela-claude": vela, "vela-codex": vela}})
}
fn iso(at: i64) -> String {
    chrono::DateTime::from_timestamp_millis(at)
        .unwrap()
        .to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}
/// pi's answer of entry `id` from `provider`, asked `at`, with `response`
/// as its id where it has one.
fn answer(id: &str, provider: &str, api: &str, at: i64, response: Option<&str>) -> Value {
    let mut message = json!({
        "role": "assistant", "content": [], "api": api, "provider": provider,
        "model": "fixture-model",
        "usage": {"input": 120, "output": 30, "cacheRead": 40, "cacheWrite": 0, "totalTokens": 190,
                  "cost": {"input": 0, "output": 0, "cacheRead": 0, "cacheWrite": 0, "total": 0}},
        "stopReason": "stop", "timestamp": at, "durationMs": 900,
    });
    if let Some(response) = response {
        message["responseId"] = json!(response);
    }
    json!({"type": "message", "id": id, "parentId": "u0", "timestamp": iso(at + 950), "message": message})
}
fn session(lines: &[Value]) -> String {
    let mut text = json!({"type": "session", "version": 3, "id": "fixture-linked-session",
                          "timestamp": iso(AT - 1000), "cwd": "/fixture/cwd"})
    .to_string();
    for line in lines {
        text.push('\n');
        text.push_str(&line.to_string());
    }
    text.push('\n');
    text
}
/// What a sync of `text` makes of each line.
fn parsed(text: &str) -> Vec<Record> {
    let routes = pi_sessions::Routes::of(&models(), PORT);
    let mut state = pi_sessions::State::default();
    text.lines()
        .flat_map(|line| {
            let v: Value = serde_json::from_str(line).unwrap();
            let at = chrono::DateTime::parse_from_rfc3339(v["timestamp"].as_str().unwrap())
                .unwrap()
                .timestamp_millis();
            pi_sessions::parse(&v, &mut state, at, &routes)
        })
        .collect()
}
/// The gateway's record of `client` of a request that came in with `key`,
/// with what pi's line `line` counted.
fn gateway(id: &str, client: &str, key: &str, line: &Record, response: Option<&str>) -> Record {
    let a = &line.attempts[0];
    Record {
        id: id.into(),
        client: client.into(),
        source: "proxy".into(),
        entry_key: Some(key.into()),
        started_at: a.started_at + 5,
        finished_at: Some(a.started_at + 900),
        completed: true,
        attempts: vec![Attempt {
            id: format!("{id}-attempt"),
            provider: Some("fixture-provider".into()),
            requested_model: Some("fixture-model".into()),
            response_model: Some("fixture-model".into()),
            pricing_model: Some("fixture-model".into()),
            response_id: response.map(safe_id),
            status: Some(200),
            outcome: "completed".into(),
            started_at: a.started_at + 5,
            duration_ms: 880,
            transport: "http".into(),
            tokens: a.tokens.clone(),
            ..Attempt::default()
        }],
        ..Record::default()
    }
}
fn sync(store: &mut Store, pricing: &Pricing, home: &std::path::Path) {
    let report = sessions::sync(store, pricing, &Settings::default(), "pi", home, false).unwrap();
    assert_eq!(report.errors, 0);
}
fn all_time() -> Filter {
    between(1_700_000_000_000, 1_900_000_000_000)
}
fn groups(store: &Store) -> Vec<(String, u64)> {
    let stats = store.pi_stats(&all_time(), 1_900_000_000_000).unwrap();
    stats
        .providers
        .iter()
        .map(|g| (g.id.clone(), g.requests))
        .collect()
}

#[test]
fn a_linked_request_is_one_with_the_record_of_the_client_it_reached_in_either_order() {
    for gateway_first in [true, false] {
        let (_dir, mut store, pricing, home) = fixture();
        // One through each of two clients at once: Claude Code's by the
        // answer's id, Codex's, whose answer has none, by its figures.
        let text = session(&[
            answer(
                "a1",
                "vela-claude",
                "anthropic-messages",
                AT,
                Some("msg-linked-1"),
            ),
            answer("a2", "vela-codex", "openai-responses", AT + 60_000, None),
        ]);
        let lines = parsed(&text);
        assert_eq!(target(&lines[0]), Some("claude"));
        assert_eq!(target(&lines[1]), Some("codex"));
        let records = [
            gateway(
                "gw-claude",
                "claude",
                CLAUDE_KEY,
                &lines[0],
                Some("msg-linked-1"),
            ),
            gateway("gw-codex", "codex", CODEX_KEY, &lines[1], None),
        ];
        let path = home.join("sessions/--fixture-cwd--/linked.jsonl");
        if gateway_first {
            store.write_batch(&records, None).unwrap();
            fs::write(&path, &text).unwrap();
            sync(&mut store, &pricing, &home);
        } else {
            fs::write(&path, &text).unwrap();
            sync(&mut store, &pricing, &home);
            store.write_batch(&records, None).unwrap();
        }
        let claude = store.detail("gw-claude").unwrap();
        assert_eq!(claude.deduplication, "response_id", "{gateway_first}");
        assert_eq!(claude.merged_sources, ["pi", "proxy"]);
        let codex = store.detail("gw-codex").unwrap();
        assert_eq!(codex.deduplication, "strict_match", "{gateway_first}");
        assert_eq!(codex.merged_sources, ["pi", "proxy"]);
        for (line, gateway) in lines.iter().zip(["gw-claude", "gw-codex"]) {
            assert_eq!(
                store.detail(&line.id).unwrap().duplicate_of.as_deref(),
                Some(gateway)
            );
        }
        // Counted once, as the clients' requests.
        assert_eq!(store.dashboard(&all_time()).unwrap().totals.requests, 2);
        // pi's page shows each in a group of the node's.
        assert_eq!(
            groups(&store),
            [("vela-claude".to_owned(), 1), ("vela-codex".to_owned(), 1)]
        );
    }
}

/// pi's `models.json` once its links are gone, cut one by one or with pi's
/// gateway stopped: none of Vela's nodes are left in it.
fn unlink(home: &std::path::Path) {
    fs::write(
        home.join("models.json"),
        json!({"providers": {}}).to_string(),
    )
    .unwrap();
}

#[test]
fn a_linked_request_read_after_its_link_is_gone_is_still_one_with_the_record() {
    // Read first once the links went, or read again by a rebuild after.
    for rebuild in [false, true] {
        let (_dir, mut store, pricing, home) = fixture();
        let text = session(&[
            answer(
                "a1",
                "vela-claude",
                "anthropic-messages",
                AT,
                Some("msg-linked-1"),
            ),
            answer("a2", "vela-codex", "openai-responses", AT + 60_000, None),
        ]);
        let lines = parsed(&text);
        store
            .write_batch(
                &[
                    gateway(
                        "gw-claude",
                        "claude",
                        CLAUDE_KEY,
                        &lines[0],
                        Some("msg-linked-1"),
                    ),
                    gateway("gw-codex", "codex", CODEX_KEY, &lines[1], None),
                ],
                None,
            )
            .unwrap();
        fs::write(home.join("sessions/--fixture-cwd--/linked.jsonl"), &text).unwrap();
        if rebuild {
            sync(&mut store, &pricing, &home);
            unlink(&home);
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
        } else {
            unlink(&home);
            sync(&mut store, &pricing, &home);
        }
        for (line, gateway) in lines.iter().zip(["gw-claude", "gw-codex"]) {
            assert_eq!(
                store.detail(&line.id).unwrap().duplicate_of.as_deref(),
                Some(gateway),
                "{rebuild}"
            );
        }
        assert_eq!(
            store.detail("gw-claude").unwrap().deduplication,
            "response_id"
        );
        assert_eq!(
            store.dashboard(&all_time()).unwrap().totals.requests,
            2,
            "{rebuild}"
        );
        assert_eq!(
            groups(&store),
            [("vela-claude".to_owned(), 1), ("vela-codex".to_owned(), 1)]
        );
    }
}

#[test]
fn a_linked_request_cleaned_away_on_either_side_is_still_counted_once() {
    // pi's line archived before the gateway's record of it arrives, or
    // after the two were one; or the record archived before the line
    // arrives.
    for order in [
        "line, then record",
        "record and line, then",
        "record, then line",
    ] {
        let (_dir, mut store, pricing, home) = fixture();
        // Through the node for Codex, with an answer of no id, told by its
        // figures alone: among them a cache write Codex's record says
        // nothing of.
        let mut answered = answer("a1", "vela-codex", "openai-responses", AT, None);
        answered["message"]["usage"]["cacheWrite"] = json!(16);
        let text = session(&[answered]);
        let line = parsed(&text).remove(0);
        assert_eq!(line.final_attempt().unwrap().tokens.cache_write, Some(16));
        let mut record = gateway("gw-codex", "codex", CODEX_KEY, &line, None);
        record.attempts[0].tokens.cache_write = None;
        let path = home.join("sessions/--fixture-cwd--/linked.jsonl");
        let archive = |store: &mut Store, id: &str| {
            store.archive_batch(&[id.to_owned()]).unwrap();
            assert!(store.detail(id).is_err(), "{order}");
        };
        match order {
            "line, then record" => {
                fs::write(&path, &text).unwrap();
                sync(&mut store, &pricing, &home);
                archive(&mut store, &line.id);
                // What is left of the line is told as the line was.
                let kept: Option<String> = store
                    .connection
                    .query_row("SELECT usage_text(signature) FROM receipts", [], |row| {
                        row.get(0)
                    })
                    .unwrap();
                assert_eq!(kept, line.signature());
                store.write_batch(&[record], None).unwrap();
                // The record may be of the request the line counted: it
                // waits for review and is not counted again.
                let held = store.detail("gw-codex").unwrap();
                assert_eq!(held.deduplication, "ambiguous");
            }
            "record and line, then" => {
                store.write_batch(&[record.clone()], None).unwrap();
                fs::write(&path, &text).unwrap();
                sync(&mut store, &pricing, &home);
                assert_eq!(
                    store.detail(&line.id).unwrap().duplicate_of.as_deref(),
                    Some("gw-codex")
                );
                assert_eq!(
                    store.detail("gw-codex").unwrap().deduplication,
                    "strict_match"
                );
                archive(&mut store, &line.id);
                // The record, written again, is still the one counted: what
                // is left of the line was never counted.
                store.write_batch(&[record], None).unwrap();
                assert_eq!(store.detail("gw-codex").unwrap().deduplication, "");
            }
            _ => {
                store.write_batch(&[record], None).unwrap();
                archive(&mut store, "gw-codex");
                fs::write(&path, &text).unwrap();
                sync(&mut store, &pricing, &home);
                let held = store.detail(&line.id).unwrap();
                assert_eq!(held.deduplication, "ambiguous");
            }
        }
        assert_eq!(
            store.dashboard(&all_time()).unwrap().totals.requests,
            1,
            "{order}"
        );
    }
}

#[test]
fn a_node_of_a_link_s_name_goes_through_vela_while_the_gateway_had_written_it() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().join("agent");
    let data = temp.path().join("data");
    fs::create_dir_all(&home).unwrap();
    fs::create_dir_all(data.join("pi")).unwrap();
    // The user's own provider, of the name a link to Claude Code would have:
    // linking found it in place, so a key was handed out and taken back, and
    // the node was never written.
    let own =
        json!({"providers": {"vela-claude": {"baseUrl": "https://relay.example.invalid/v1"}}});
    fs::write(home.join("models.json"), own.to_string()).unwrap();
    let kept = |written: Value| {
        let links = json!({
            "on": [],
            "issued": [
                {"client": "claude", "keyId": CLAUDE_KEY, "at": AT - 5000},
                {"client": "codex", "keyId": CODEX_KEY, "at": AT - 5000},
            ],
            "written": written,
        });
        fs::write(
            data.join("pi").join("gateway.json"),
            json!({"piLinks": links}).to_string(),
        )
        .unwrap();
        pi_sessions::Routes::load(&home, Some(&data))
    };
    // Codex's node was written from AT to AT + 1000, and is gone from the
    // file since.
    let routes = kept(json!([
        {"client": "codex", "keyId": CODEX_KEY, "from": AT, "until": AT + 1000},
    ]));
    let through = |provider: &str, at: i64| routes.through(provider, "fixture-model", at);
    assert!(!through("vela-claude", AT + 10));
    assert!(through("vela-codex", AT + 10));
    assert!(!through("vela-codex", AT - 10));
    assert!(!through("vela-codex", AT + 1000));
    assert!(!through("vela-grok", AT + 10));
    // pi's records of the user's own node are its own: a failure is kept,
    // and a summary counted; through the link's node, neither is.
    let routes = pi_sessions::Routes::of(&json!({}), PORT).with_links(
        crate::usage::pi_links::Written::from([("vela-codex", vec![(AT, Some(AT + 1000))])]),
    );
    let failure = |at: i64| {
        let mut state = pi_sessions::State::default();
        let session = json!({"type": "session", "id": "fixture-linked-session"});
        pi_sessions::parse(&session, &mut state, at, &routes);
        let mut failed = answer("a1", "vela-codex", "openai-responses", at, None);
        failed["message"]["stopReason"] = "error".into();
        pi_sessions::parse(&failed, &mut state, at + 950, &routes)
    };
    let own = failure(AT + 5000);
    assert_eq!(own.len(), 1);
    assert_eq!(own[0].attempts[0].transport, pi_sessions::DIRECT);
    assert_eq!(own[0].attempts[0].outcome, "failed");
    assert!(failure(AT + 10).is_empty());
}

#[test]
fn a_session_line_of_the_clients_own_written_alone_is_never_one_with_a_linked_record() {
    // Claude Code's line by its answer's id, Codex's, which has none, by
    // its figures.
    for (client, key, node, api, response) in [
        (
            "claude",
            CLAUDE_KEY,
            "vela-claude",
            "anthropic-messages",
            Some("msg-linked-1"),
        ),
        ("codex", CODEX_KEY, "vela-codex", "openai-responses", None),
    ] {
        let (_dir, mut store, pricing, home) = fixture();
        let text = session(&[answer("a1", node, api, AT, response)]);
        let lines = parsed(&text);
        // The gateway's record of pi's request, written by itself.
        store
            .write_batch(
                &[gateway("gw-linked", client, key, &lines[0], response)],
                None,
            )
            .unwrap();
        // Then, by itself, a line of the client's own sessions that is like
        // it in all it tells.
        let mut own = gateway("own-line", client, key, &lines[0], response);
        own.source = client.into();
        own.entry_key = None;
        own.attempts[0].provider = None;
        own.attempts[0].status = None;
        own.attempts[0].transport = "session".into();
        store.write_batch(&[own], None).unwrap();
        let own = store.detail("own-line").unwrap();
        assert_eq!(
            (own.duplicate_of, own.deduplication.as_str()),
            (None, ""),
            "{client}"
        );
        assert_eq!(store.detail("gw-linked").unwrap().deduplication, "");
        assert_eq!(store.dashboard(&all_time()).unwrap().totals.requests, 2);
        // pi's line is still the one the record is one with.
        fs::write(home.join("sessions/--fixture-cwd--/linked.jsonl"), &text).unwrap();
        sync(&mut store, &pricing, &home);
        assert_eq!(
            store.detail(&lines[0].id).unwrap().duplicate_of.as_deref(),
            Some("gw-linked"),
            "{client}"
        );
        assert_eq!(
            store.detail("own-line").unwrap().duplicate_of,
            None,
            "{client}"
        );
        assert_eq!(store.dashboard(&all_time()).unwrap().totals.requests, 2);
    }
}

#[test]
fn rebuilding_the_clients_sessions_keeps_what_pis_line_gave_the_record() {
    let (_dir, mut store, pricing, home) = fixture();
    let text = session(&[answer(
        "a1",
        "vela-claude",
        "anthropic-messages",
        AT,
        Some("msg-linked-1"),
    )]);
    let lines = parsed(&text);
    // The gateway was told nothing of what the answer used.
    let mut record = gateway(
        "gw-claude",
        "claude",
        CLAUDE_KEY,
        &lines[0],
        Some("msg-linked-1"),
    );
    record.attempts[0].tokens = Tokens::default();
    store.write_batch(&[record], None).unwrap();
    fs::write(home.join("sessions/--fixture-cwd--/linked.jsonl"), &text).unwrap();
    sync(&mut store, &pricing, &home);
    let supplied = store.detail("gw-claude").unwrap();
    assert_eq!(supplied.tokens().input, Some(120));
    assert!(supplied.gateway_reported.is_some());
    let check = |store: &Store, why: &str| {
        let kept = store.detail("gw-claude").unwrap();
        assert_eq!(kept.tokens(), supplied.tokens(), "{why}");
        assert_eq!(
            kept.final_attempt().unwrap().usage_status,
            "session_supplemented",
            "{why}"
        );
        assert!(kept.gateway_reported.is_some(), "{why}");
        assert_eq!(kept.merged_sources, ["pi", "proxy"], "{why}");
        assert_eq!(kept.deduplication, "response_id", "{why}");
        assert_eq!(
            store.detail(&lines[0].id).unwrap().duplicate_of.as_deref(),
            Some("gw-claude"),
            "{why}"
        );
    };
    // The client's own sessions read again give it nothing and take nothing.
    for source in ["claude", "codex"] {
        store.rebuild(source, &[], &[]).unwrap();
        check(&store, source);
    }
    // pi's read again give it back.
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
    check(&store, "pi");
    assert_eq!(store.dashboard(&all_time()).unwrap().totals.requests, 1);
}

#[test]
fn a_record_of_a_key_not_issued_to_pi_is_the_clients_own() {
    let (_dir, mut store, pricing, home) = fixture();
    let text = session(&[answer(
        "a1",
        "vela-claude",
        "anthropic-messages",
        AT,
        Some("msg-linked-1"),
    )]);
    let lines = parsed(&text);
    store
        .write_batch(
            &[gateway(
                "gw-own",
                "claude",
                "fixture-own-key",
                &lines[0],
                Some("msg-linked-1"),
            )],
            None,
        )
        .unwrap();
    fs::write(home.join("sessions/--fixture-cwd--/linked.jsonl"), &text).unwrap();
    sync(&mut store, &pricing, &home);
    assert_eq!(store.detail("gw-own").unwrap().deduplication, "");
    let line = store.detail(&lines[0].id).unwrap();
    assert_eq!((line.duplicate_of, line.deduplication.as_str()), (None, ""));
    assert_eq!(store.dashboard(&all_time()).unwrap().totals.requests, 2);
    // pi's line is pi's alone.
    assert_eq!(groups(&store), [("vela-claude".to_owned(), 1)]);
}

#[test]
fn an_answer_id_two_records_hold_is_told_by_neither() {
    let (_dir, mut store, pricing, home) = fixture();
    let text = session(&[answer(
        "a1",
        "vela-claude",
        "anthropic-messages",
        AT,
        Some("msg-linked-1"),
    )]);
    let lines = parsed(&text);
    store
        .write_batch(
            &[
                gateway(
                    "gw-1",
                    "claude",
                    CLAUDE_KEY,
                    &lines[0],
                    Some("msg-linked-1"),
                ),
                gateway(
                    "gw-2",
                    "claude",
                    CLAUDE_KEY,
                    &lines[0],
                    Some("msg-linked-1"),
                ),
            ],
            None,
        )
        .unwrap();
    fs::write(home.join("sessions/--fixture-cwd--/linked.jsonl"), &text).unwrap();
    sync(&mut store, &pricing, &home);
    assert_eq!(
        store.detail(&lines[0].id).unwrap().deduplication,
        "ambiguous"
    );
    for id in ["gw-1", "gw-2"] {
        assert_eq!(store.detail(id).unwrap().deduplication, "");
    }
    assert_eq!(store.dashboard(&all_time()).unwrap().totals.requests, 2);
}

#[test]
fn a_linked_record_stays_as_pis_own_do() {
    let (_dir, mut store, _, _) = fixture();
    let line = &parsed(&session(&[answer(
        "a1",
        "vela-codex",
        "openai-responses",
        AT,
        None,
    )]))[0];
    let linked = gateway("gw-linked", "codex", CODEX_KEY, line, None);
    let own = gateway("gw-own", "codex", "fixture-own-key", line, None);
    store.write_batch(&[linked, own], None).unwrap();
    store.compact(AT + 70 * 86_400_000).unwrap();
    assert!(store.detail("gw-linked").is_ok());
    assert!(store.detail("gw-own").is_err());
}

#[test]
fn the_nodes_are_those_of_the_clients() {
    assert_eq!(node_client("vela-agy"), Some(ClientId::Agy));
    assert_eq!(node_client("vela"), None);
    assert_eq!(node_of("antigravity"), Some("vela-agy"));
    let links = Links::of([(ClientId::Agy, "pi-link-agy-fixture".to_owned())]);
    assert_eq!(links.clients(), ["antigravity"]);
    assert_eq!(links.json_of("antigravity"), r#"["pi-link-agy-fixture"]"#);
    assert_eq!(links.json_of("codex"), "[]");
}

#[test]
fn the_keys_are_read_as_the_pi_gateway_keeps_them() {
    let temp = tempfile::tempdir().unwrap();
    let data = temp.path();
    fs::create_dir_all(data.join("pi")).unwrap();
    let kept = json!({
        "piLinks": {
            "on": [],
            "issued": [
                {"client": "claude", "keyId": CLAUDE_KEY, "at": AT},
                {"client": "codex", "keyId": CODEX_KEY, "at": AT + 1},
            ],
        },
    });
    fs::write(data.join("pi").join("gateway.json"), kept.to_string()).unwrap();
    let links = Links::load(Some(data));
    assert_eq!(links.clients(), ["claude", "codex"]);
    assert_eq!(links.json_of("claude"), format!(r#"["{CLAUDE_KEY}"]"#));
    assert_eq!(links.json_of("codex"), format!(r#"["{CODEX_KEY}"]"#));
    assert_eq!(Links::load(Some(&data.join("missing"))), Links::default());
}

#[test]
fn what_pi_set_off_is_the_same_wherever_it_is_asked_for() {
    let (_dir, mut store, pricing, home) = fixture();
    // One through each node, both told by pi as well, one of pi's own and one
    // of Codex's own.
    let text = session(&[
        answer(
            "a1",
            "vela-claude",
            "anthropic-messages",
            AT,
            Some("msg-linked-1"),
        ),
        answer("a2", "vela-codex", "openai-responses", AT + 60_000, None),
        answer(
            "a3",
            "fixture-own",
            "openai-responses",
            AT + 120_000,
            Some("own-1"),
        ),
    ]);
    let lines = parsed(&text);
    let mut own = gateway("gw-own", "codex", "unused", &lines[1], Some("own-2"));
    own.entry_key = None;
    own.started_at += 600_000;
    own.attempts[0].started_at += 600_000;
    let records = [
        gateway(
            "gw-claude",
            "claude",
            CLAUDE_KEY,
            &lines[0],
            Some("msg-linked-1"),
        ),
        gateway("gw-codex", "codex", CODEX_KEY, &lines[1], None),
        own,
    ];
    store.write_batch(&records, None).unwrap();
    fs::write(home.join("sessions/--fixture-cwd--/linked.jsonl"), &text).unwrap();
    sync(&mut store, &pricing, &home);

    let day = between(AT - 3_600_000, AT + 3_600_000);
    let by_pi = Filter {
        client: Some("pi".into()),
        ..day.clone()
    };
    for (f, requests, clients) in [
        (&by_pi, 3, vec!["claude", "codex", "pi"]),
        (&day, 4, vec!["claude", "codex", "pi"]),
    ] {
        let board = store.dashboard(f).unwrap().totals;
        assert_eq!(board.requests, requests);
        let trend = store.trend(f, super::super::trend::Split::Client).unwrap();
        assert_eq!(json!(trend.totals), json!(board));
        let mut told: Vec<_> = trend.series.iter().map(|s| &*s.id).collect();
        told.sort();
        assert_eq!(told, clients);
        assert_eq!(store.logs(f).unwrap().total, requests);
        // None of them has a price.
        assert_eq!(store.unpriced(f).unwrap().requests, requests);
    }
    let stats = store.pi_stats(&day, AT + 3_600_000).unwrap();
    let asked: u64 = stats.providers.iter().map(|g| g.requests).sum();
    assert_eq!(asked, 3);
}
