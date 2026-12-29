//! A request a provider takes over at a reasoning effort of its own: where
//! each protocol is told the effort, and how one that runs without thinking
//! has it turned off, as DeepSeek's own API reads it. Every upstream is a
//! loopback one.
use super::delegation_tests::{answered, message, send, upstream};
use super::*;
use crate::gateway::{model::EFFORT_NONE, upstream::effort_patches};
use serde_json::Value;

const VERTEX: &str =
    "https://example.invalid/v1/projects/fixture/locations/global/publishers/anthropic";

/// `body` as a request at `path` is sent on at the effort `level`, to
/// Claude on Vertex AI where `vertex`.
async fn at_effort(path: &str, level: &str, body: &Value, vertex: bool) -> Value {
    let dir = tempfile::tempdir().unwrap();
    let body = http_body_util::Full::new(Bytes::from(body.to_string()));
    let spool = crate::gateway::spool::Spool::new(dir.path().into());
    let replay = replay::Replay::capture_progress(body, &spool, None)
        .await
        .unwrap();
    let (sent, _) = replay
        .rewritten(
            "identity",
            None,
            &effort_patches(path, level),
            vertex.then_some((VERTEX, path)),
        )
        .await
        .unwrap();
    serde_json::from_slice(&sent).unwrap()
}

#[tokio::test]
async fn each_protocol_is_told_an_effort_where_it_keeps_one() {
    for (path, level, body, sent) in [
        // A response keeps it among its reasoning settings, whatever it is.
        (
            "/v1/responses",
            "low",
            json!({"model": "m", "reasoning": {"effort": "xhigh", "summary": "auto"}}),
            json!({"model": "m", "reasoning": {"effort": "low", "summary": "auto"}}),
        ),
        (
            "/v1/responses",
            EFFORT_NONE,
            json!({"model": "m", "reasoning": {"effort": "xhigh", "summary": "auto"}}),
            json!({"model": "m", "reasoning": {"effort": "none", "summary": "auto"}}),
        ),
        (
            "/v1/responses/compact",
            EFFORT_NONE,
            json!({"model": "m", "reasoning": null}),
            json!({"model": "m", "reasoning": {"effort": "none"}}),
        ),
        // A message keeps it among its output settings, and its thinking
        // beside them.
        (
            "/v1/messages",
            "low",
            json!({"model": "m", "thinking": {"type": "adaptive"},
                "output_config": {"effort": "xhigh", "format": {"type": "json_schema"}}}),
            json!({"model": "m", "thinking": {"type": "adaptive"},
                "output_config": {"effort": "low", "format": {"type": "json_schema"}}}),
        ),
        // A chat completion keeps it at its top.
        (
            "/v1/chat/completions",
            "high",
            json!({"model": "m", "thinking": {"type": "enabled"}, "reasoning_effort": "low",
                "reasoning": {"effort": "low"}}),
            json!({"model": "m", "thinking": {"type": "enabled"}, "reasoning_effort": "high",
                "reasoning": {"effort": "low"}}),
        ),
        (
            "/chat/completions",
            "high",
            json!({"model": "m"}),
            json!({"model": "m", "reasoning_effort": "high"}),
        ),
    ] {
        assert_eq!(
            at_effort(path, level, &body, false).await,
            sent,
            "{path} {level} {body}"
        );
    }
}

#[tokio::test]
async fn an_effort_of_none_turns_thinking_off_where_the_protocol_sets_it() {
    for (path, body, sent) in [
        // A message has its thinking turned off whatever it was, and no
        // effort beside it; the output settings it has otherwise are kept.
        (
            "/v1/messages",
            json!({"model": "m", "thinking": {"type": "enabled", "budget_tokens": 1024},
                "output_config": {"effort": "xhigh", "format": {"type": "json_schema"}}}),
            json!({"model": "m", "thinking": {"type": "disabled"},
                "output_config": {"format": {"type": "json_schema"}}}),
        ),
        (
            "/v1/messages",
            json!({"model": "m", "thinking": {"type": "adaptive"},
                "output_config": {"effort": "high"}}),
            json!({"model": "m", "thinking": {"type": "disabled"}}),
        ),
        (
            "/v1/messages",
            json!({"model": "m"}),
            json!({"model": "m", "thinking": {"type": "disabled"}}),
        ),
        // A chat completion that sets `thinking` has it turned off there as
        // well: DeepSeek reads it before the effort. One that sets none is
        // given none.
        (
            "/v1/chat/completions",
            json!({"model": "m", "thinking": {"type": "enabled"}, "reasoning_effort": "high"}),
            json!({"model": "m", "thinking": {"type": "disabled"}, "reasoning_effort": "none"}),
        ),
        (
            "/v1/chat/completions",
            json!({"model": "m", "reasoning_effort": "high"}),
            json!({"model": "m", "reasoning_effort": "none"}),
        ),
        (
            "/chat/completions",
            json!({"model": "m"}),
            json!({"model": "m", "reasoning_effort": "none"}),
        ),
    ] {
        assert_eq!(
            at_effort(path, EFFORT_NONE, &body, false).await,
            sent,
            "{path} {body}"
        );
    }
    // Claude on Vertex AI is told as any message is.
    let body = json!({"model": "claude-fixture", "thinking": {"type": "adaptive"},
        "output_config": {"effort": "xhigh", "format": {"type": "json_schema"}}});
    let mut sent = at_effort("/v1/messages", EFFORT_NONE, &body, true).await;
    assert!(sent
        .as_object_mut()
        .unwrap()
        .remove("anthropic_version")
        .is_some());
    assert_eq!(
        sent,
        json!({"thinking": {"type": "disabled"},
            "output_config": {"format": {"type": "json_schema"}}})
    );
}

#[tokio::test]
async fn a_taker_that_runs_without_thinking_turns_it_off_in_what_it_takes_over() {
    const AUXILIARY: (&str, &str) = ("x-claude-code-request-class", "auxiliary");
    const THOUGHT: &[u8] = br#"{"model":"claude-fixture","stream":false,"max_tokens":32,
      "thinking":{"type":"adaptive"},"output_config":{"effort":"xhigh","format":{"type":"json_schema","schema":{"type":"object"}}},
      "messages":[{"role":"user","content":"fixture"}]}"#;
    const UNSET: &[u8] = br#"{"model":"claude-fixture","stream":false,"max_tokens":32,
      "output_config":{"effort":"high"},"messages":[{"role":"user","content":"fixture"}]}"#;
    let parsed = |body: &[u8]| serde_json::from_slice::<Value>(body).unwrap();
    let (main, main_seen) = upstream(|n| answered(200, message(&format!("msg_main_{n}")))).await;
    let (side, side_seen) = upstream(|n| answered(200, message(&format!("msg_side_{n}")))).await;
    let f = Fixture::new(ClientId::Claude, &[main.url(""), side.url("")]).await;
    f.edit(Edit::Mode {
        mode: "auto".into(),
    });
    let view = f.gateway.view();
    let taker = &view.providers[1];
    f.edit(form(json!({
        "id": taker.id, "baseUrl": taker.base_url, "token": "",
        "takeAuxiliary": true, "auxiliaryModel": "aux-model", "auxiliaryEffort": EFFORT_NONE,
    })));
    f.start().await;

    let (status, _) = send(&f.gateway, "/v1/messages", &[AUXILIARY], THOUGHT).await;
    assert_eq!(status, 200);
    let mut sent = parsed(THOUGHT);
    sent["model"] = json!("aux-model");
    sent["thinking"] = json!({"type": "disabled"});
    sent["output_config"]
        .as_object_mut()
        .unwrap()
        .remove("effort");
    assert_eq!(parsed(&side_seen.lock()[0]), sent);
    // A request that set no thinking is told as much, and keeps no output
    // settings that held its effort alone.
    let (status, _) = send(&f.gateway, "/v1/messages", &[AUXILIARY], UNSET).await;
    assert_eq!(status, 200);
    let mut sent = parsed(UNSET);
    sent["model"] = json!("aux-model");
    sent["thinking"] = json!({"type": "disabled"});
    sent.as_object_mut().unwrap().remove("output_config");
    assert_eq!(parsed(&side_seen.lock()[1]), sent);
    // The conversation itself is sent as the client wrote it.
    let (status, _) = send(&f.gateway, "/v1/messages", &[], THOUGHT).await;
    assert_eq!(status, 200);
    assert_eq!(main_seen.lock().as_slice(), [Bytes::from_static(THOUGHT)]);
    // Each is recorded at the effort it was sent at.
    let rows = recorded(&f.usage, 3).await;
    let efforts: Vec<_> = ["msg_side_1", "msg_side_2", "msg_main_1"]
        .into_iter()
        .map(|response| {
            rows.iter()
                .filter_map(|row| row.final_attempt())
                .find(|attempt| attempt.response_id == Some(safe_id(response)))
                .and_then(|attempt| attempt.reasoning_effort.clone())
        })
        .collect();
    assert_eq!(
        efforts,
        [
            Some("none".into()),
            Some("none".into()),
            Some("xhigh".into())
        ]
    );
    f.stop().await;
}

#[tokio::test]
async fn what_a_provider_that_takes_nothing_else_fails_without_thinking_is_sent_on_as_the_client_thought_it(
) {
    const AUXILIARY: (&str, &str) = ("x-claude-code-request-class", "auxiliary");
    const THOUGHT: &[u8] = br#"{"model":"claude-fixture","stream":false,"max_tokens":32,
      "thinking":{"type":"adaptive"},"output_config":{"effort":"xhigh"},
      "messages":[{"role":"user","content":"fixture"}]}"#;
    const FAILURE: &str =
        r#"{"type":"error","error":{"type":"api_error","message":"fixture failure"}}"#;
    let parsed = |body: &[u8]| serde_json::from_slice::<Value>(body).unwrap();
    let (main, main_seen) = upstream(|n| answered(200, message(&format!("msg_main_{n}")))).await;
    let (side, side_seen) = upstream(|_| answered(500, FAILURE.into())).await;
    // As a key of DeepSeek's is added: beside the provider chosen, taking
    // nothing but what it takes over, and that without thinking.
    let f = Fixture::new(ClientId::Claude, &[main.url(""), side.url("")]).await;
    let view = f.gateway.view();
    let taker = &view.providers[1];
    f.edit(form(json!({
        "id": taker.id, "baseUrl": taker.base_url, "token": "", "specialOnly": true,
        "takeAuxiliary": true, "auxiliaryModel": "aux-model", "auxiliaryEffort": EFFORT_NONE,
    })));
    f.start().await;

    let (status, body) = send(&f.gateway, "/v1/messages", &[AUXILIARY], THOUGHT).await;
    assert_eq!(
        (status, body.as_ref()),
        (200, message("msg_main_1").as_bytes())
    );
    // It had the request with thinking off, each time it was asked.
    let mut sent = parsed(THOUGHT);
    sent["model"] = json!("aux-model");
    sent["thinking"] = json!({"type": "disabled"});
    sent.as_object_mut().unwrap().remove("output_config");
    let asked = side_seen.lock().clone();
    assert!(!asked.is_empty());
    for body in &asked {
        assert_eq!(parsed(body), sent);
    }
    // The ordinary queue has it byte for byte as the client wrote it.
    assert_eq!(main_seen.lock().as_slice(), [Bytes::from_static(THOUGHT)]);
    f.stop().await;
}
