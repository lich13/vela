//! pi's requests through the gateway, end to end over loopback upstreams:
//! each protocol to its own providers, conversations kept per protocol, the
//! gateway's errors in each protocol's shape and words, endless mode kept
//! alive, and how a Messages provider is sent its key.
use super::*;
use crate::gateway::{
    english::English,
    model::Edit,
    test_support::{digest, loopback::serve, settled},
    ClientId,
};
use hyper::HeaderMap;
use serde_json::{json, Value};
use std::{path::PathBuf, sync::Arc};

const RESPONSES: &str = r#"{"id":"resp_fixture","object":"response","model":"fixture-model","status":"completed","output":[],"usage":{"input_tokens":1,"output_tokens":1}}"#;
const CHAT: &str = r#"{"id":"chatcmpl-fixture","object":"chat.completion","model":"fixture-model","choices":[{"index":0,"message":{"role":"assistant","content":"fixture"},"finish_reason":"stop"}],"usage":{"prompt_tokens":1,"completion_tokens":1}}"#;
const MESSAGES: &str = r#"{"id":"msg_fixture","type":"message","model":"fixture-model","role":"assistant","content":[],"stop_reason":"end_turn","usage":{"input_tokens":1,"output_tokens":1}}"#;
const GEMINI: &str = r#"{"candidates":[{"content":{"parts":[{"text":"fixture"}]},"finishReason":"STOP"}],"modelVersion":"fixture-model","usageMetadata":{"promptTokenCount":1,"candidatesTokenCount":1}}"#;
const MODEL: &str = r#"{"id":"fixture-model","object":"model"}"#;

type Seen = Arc<parking_lot::Mutex<Vec<(String, HeaderMap)>>>;

/// An upstream that keeps what it was sent and answers as its protocol does.
async fn upstream() -> (u16, Seen) {
    let seen = Seen::default();
    let port = serve({
        let seen = seen.clone();
        move |request| {
            let seen = seen.clone();
            async move {
                let (parts, sent) = request.into_parts();
                let _ = sent.collect().await;
                let path = parts.uri.path().to_owned();
                seen.lock().push((
                    parts.uri.path_and_query().unwrap().to_string(),
                    parts.headers,
                ));
                let body = if path.ends_with("/responses") {
                    RESPONSES
                } else if path.ends_with("/chat/completions") {
                    CHAT
                } else if path.ends_with("/messages") || path.ends_with(":rawPredict") {
                    MESSAGES
                } else if path.contains(':') {
                    GEMINI
                } else {
                    MODEL
                };
                Response::builder()
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(replay::full(body))
                    .unwrap()
            }
        }
    })
    .await;
    (port, seen)
}

struct Fixture {
    _temp: tempfile::TempDir,
    _root: Gateway,
    pi: Gateway,
    home: PathBuf,
}
impl Fixture {
    fn edit(&self, edit: Edit) -> crate::storage::Result<super::super::View> {
        self.pi.edit(edit, &self.pi.view().revision, &self.home)
    }
    /// Saves a provider of pi's in `protocol` at `base`, with `fields` over
    /// the form's, and gives its id.
    fn save(&self, protocol: &str, base: String, fields: Value) -> String {
        let n = self.pi.view().providers.len();
        let mut edit = json!({
            "op": "savePiProvider",
            "baseUrl": base,
            "token": format!("fixture-key-{n}"),
            "name": format!("Fixture {n}"),
            "protocol": protocol,
        });
        edit.as_object_mut()
            .unwrap()
            .extend(fields.as_object().unwrap().clone());
        self.edit(serde_json::from_value(edit).unwrap()).unwrap();
        self.pi.view().providers.last().unwrap().id.clone()
    }
    fn takes_new(&self, id: &str) -> crate::storage::Result<super::super::View> {
        self.edit(Edit::TakeoverProvider {
            id: id.into(),
            handoff_after_compaction: None,
            take_new_threads: Some(true),
        })
    }
    async fn start(&self) {
        self.pi
            .start(&self.pi.view().revision, &self.home)
            .await
            .unwrap();
    }
    fn address(&self, path: &str) -> String {
        format!("http://127.0.0.1:{}{path}", self.pi.view().listener.port)
    }
    async fn send(&self, path: &str, headers: &[(&str, &str)], body: &Value) -> reqwest::Response {
        let mut request = reqwest::Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(15))
            .build()
            .unwrap()
            .post(self.address(path))
            .bearer_auth(self.pi.0.inner.lock().store.local_token.clone())
            .json(body);
        for (name, value) in headers {
            request = request.header(*name, *value);
        }
        let response = tokio::time::timeout(Duration::from_secs(10), request.send()).await;
        crate::gateway::test_support::in_english(response.unwrap().unwrap()).await
    }
    async fn get(&self, path: &str) -> u16 {
        let request = reqwest::Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(10))
            .build()
            .unwrap()
            .get(self.address(path))
            .bearer_auth(self.pi.0.inner.lock().store.local_token.clone());
        let response = request.send().await.unwrap();
        let status = response.status().as_u16();
        let _ = response.bytes().await;
        status
    }
}

async fn fixture() -> Fixture {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().join("pi-home");
    let root = Gateway::new(temp.path().join("data")).unwrap();
    let pi = root.pi_companion(temp.path().join("data/pi")).unwrap();
    let free = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = free.local_addr().unwrap().port();
    drop(free);
    root.set_listener_port(port, &root.listener_view().revision)
        .unwrap();
    let f = Fixture {
        _temp: temp,
        _root: root,
        pi,
        home,
    };
    f.edit(Edit::Mode {
        mode: "auto".into(),
    })
    .unwrap();
    f
}

fn paths(seen: &Seen) -> Vec<String> {
    seen.lock().iter().map(|(path, _)| path.clone()).collect()
}

#[tokio::test]
async fn each_path_goes_to_the_providers_of_its_protocol_and_gemini_calls_to_gemini_s_alone() {
    let f = fixture().await;
    let mut seen = Vec::new();
    let mut ids = Vec::new();
    for (protocol, base) in [
        ("responses", "/v1"),
        ("chat_completions", "/v1"),
        ("messages", "/v1"),
        ("gemini_native", ""),
    ] {
        let (port, upstream) = upstream().await;
        ids.push(f.save(
            protocol,
            format!("http://127.0.0.1:{port}{base}"),
            json!({}),
        ));
        seen.push(upstream);
    }
    f.start().await;
    let ask =
        json!({"model": "fixture-model", "messages": [{"role": "user", "content": "fixture"}]});
    for path in [
        "/v1/responses",
        "/v1/chat/completions",
        "/v1/messages?beta=true",
        "/v1beta/models/fixture-model:generateContent",
        // Under `/v1`, ahead of three providers that take `/v1/models/*`.
        "/v1/models/fixture-model:generateContent",
    ] {
        let response = f.send(path, &[], &ask).await;
        assert_eq!(response.status(), 200, "{path}");
    }
    assert_eq!(paths(&seen[0]), ["/v1/responses"]);
    assert_eq!(paths(&seen[1]), ["/v1/chat/completions"]);
    assert_eq!(paths(&seen[2]), ["/v1/messages?beta=true"]);
    assert_eq!(
        paths(&seen[3]),
        [
            "/v1beta/models/fixture-model:generateContent",
            "/v1/models/fixture-model:generateContent"
        ]
    );
    // With the Gemini provider ahead, the models of `/v1` are still the
    // other three's, and Gemini's own versions Gemini's.
    let mut order = ids.clone();
    order.rotate_right(1);
    f.edit(Edit::Reorder { ids: order }).unwrap();
    assert_eq!(f.get("/v1/models/fixture-model").await, 200);
    assert_eq!(f.get("/v1beta/models/fixture-model").await, 200);
    assert_eq!(paths(&seen[0]).last().unwrap(), "/v1/models/fixture-model");
    assert_eq!(
        paths(&seen[3]).last().unwrap(),
        "/v1beta/models/fixture-model"
    );
    assert_eq!(seen[3].lock().len(), 3);
    f.pi.stop().await.unwrap();
}

/// Sends `request` over a connection of its own and reads what comes back.
async fn raw(port: u16, request: String) -> String {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let mut stream = tokio::net::TcpStream::connect(("127.0.0.1", port))
        .await
        .unwrap();
    stream.write_all(request.as_bytes()).await.unwrap();
    let mut read = Vec::new();
    let _ = tokio::time::timeout(Duration::from_secs(5), async {
        let mut buf = [0u8; 4096];
        while !String::from_utf8_lossy(&read).contains("WS_UNSUPPORTED") {
            match stream.read(&mut buf).await {
                Ok(0) | Err(_) => break,
                Ok(n) => read.extend_from_slice(&buf[..n]),
            }
        }
    })
    .await;
    String::from_utf8_lossy(&read).into_owned()
}

#[tokio::test]
async fn a_request_that_asks_to_upgrade_is_refused_before_any_provider() {
    let f = fixture().await;
    let (port, seen) = upstream().await;
    f.save(
        "responses",
        format!("http://127.0.0.1:{port}/v1"),
        json!({}),
    );
    f.start().await;
    let token = f.pi.0.inner.lock().store.local_token.clone();
    let listener = f.pi.view().listener.port;
    let socket = raw(
        listener,
        format!(
            "GET /v1/responses HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer {token}\r\n\
             Connection: Upgrade\r\nUpgrade: websocket\r\nSec-WebSocket-Version: 13\r\n\
             Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\r\n"
        ),
    )
    .await;
    assert!(socket.starts_with("HTTP/1.1 400"), "{socket}");
    assert!(socket.contains("WS_UNSUPPORTED"), "{socket}");
    let body = r#"{"model":"fixture-model","input":"fixture"}"#;
    let other = raw(
        listener,
        format!(
            "POST /v1/responses HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer {token}\r\n\
             Connection: Upgrade\r\nUpgrade: h2c\r\nContent-Type: application/json\r\n\
             Content-Length: {}\r\n\r\n{body}",
            body.len()
        ),
    )
    .await;
    assert!(other.starts_with("HTTP/1.1 400"), "{other}");
    assert!(seen.lock().is_empty());
    f.pi.stop().await.unwrap();
}

const RESPONSES_FIRST: &str = r#"{"model":"fixture-model","input":[{"role":"developer","content":"fixture"},{"role":"user","content":"fixture"}]}"#;
const RESPONSES_LATER: &str = r#"{"model":"fixture-model","input":[{"role":"user","content":"fixture"},{"role":"assistant","content":"fixture"},{"role":"user","content":"fixture"}]}"#;
/// pi's system prompt goes as the developer's to a reasoning model.
const CHAT_FIRST: &str = r#"{"model":"fixture-model","messages":[{"role":"developer","content":"fixture"},{"role":"user","content":"fixture"}]}"#;
const CHAT_LATER: &str = r#"{"model":"fixture-model","messages":[{"role":"system","content":"fixture"},{"role":"user","content":"fixture"},{"role":"assistant","content":"fixture"},{"role":"user","content":"fixture"}]}"#;
const MESSAGES_FIRST: &str =
    r#"{"model":"fixture-model","max_tokens":16,"messages":[{"role":"user","content":"fixture"}]}"#;
const MESSAGES_LATER: &str = r#"{"model":"fixture-model","max_tokens":16,"messages":[{"role":"user","content":"fixture"},{"role":"assistant","content":"fixture"},{"role":"user","content":"fixture"}]}"#;

#[tokio::test]
async fn a_session_is_kept_with_its_provider_in_each_protocol_once_one_takes_new_threads() {
    let f = fixture().await;
    let mut seen = Vec::new();
    let mut ids = Vec::new();
    for (protocol, base) in [
        ("responses", "/v1"),
        ("responses", "/v1"),
        ("chat_completions", "/v1"),
        ("chat_completions", "/v1"),
        ("messages", "/v1"),
        ("gemini_native", ""),
    ] {
        let (port, upstream) = upstream().await;
        ids.push(f.save(
            protocol,
            format!("http://127.0.0.1:{port}{base}"),
            json!({}),
        ));
        seen.push(upstream);
    }
    // pi has no compacted conversations to hand over, and Gemini's requests
    // name none.
    let refused = f.edit(Edit::TakeoverProvider {
        id: ids[1].clone(),
        handoff_after_compaction: Some(true),
        take_new_threads: None,
    });
    assert_eq!(refused.err().unwrap().code, code::SETTINGS);
    assert_eq!(f.takes_new(&ids[5]).err().unwrap().code, code::SETTINGS);
    for index in [1, 3, 4] {
        f.takes_new(&ids[index]).unwrap();
    }
    f.start().await;
    let asked =
        |path: &'static str, headers: Vec<(&'static str, &'static str)>, body: &'static str| {
            let (f, seen) = (&f, &seen);
            async move {
                let before: Vec<_> = seen.iter().map(|s: &Seen| s.lock().len()).collect();
                let body: Value = serde_json::from_str(body).unwrap();
                let response = f.send(path, &headers, &body).await;
                let status = response.status().as_u16();
                let _ = response.bytes().await;
                settled(&f.pi).await;
                assert_eq!(status, 200, "{path} {headers:?}");
                let answered: Vec<_> = seen
                    .iter()
                    .enumerate()
                    .filter(|(i, s)| s.lock().len() > before[*i])
                    .map(|(i, _)| i)
                    .collect();
                assert_eq!(answered.len(), 1, "{path}");
                answered[0]
            }
        };
    let responses = |id| vec![("session-id", id)];
    let chat = |id| {
        vec![
            ("session_id", id),
            ("x-session-affinity", id),
            ("x-client-request-id", id),
        ]
    };
    // A new conversation goes to the provider that takes new ones, and stays.
    assert_eq!(
        asked("/v1/responses", responses("fixture-s"), RESPONSES_FIRST).await,
        1
    );
    assert_eq!(
        asked("/v1/responses", responses("fixture-s"), RESPONSES_LATER).await,
        1
    );
    // The same session turned to a Chat model is another conversation there:
    // first seen with history, it goes to a provider that takes none new.
    assert_eq!(
        asked("/v1/chat/completions", chat("fixture-s"), CHAT_LATER).await,
        2
    );
    assert_eq!(
        asked("/v1/chat/completions", chat("fixture-s"), CHAT_LATER).await,
        2
    );
    // And back on the Responses model, it is where it was.
    assert_eq!(
        asked("/v1/responses", responses("fixture-s"), RESPONSES_LATER).await,
        1
    );
    let ledger = |protocol: &str| {
        f.pi.0
            .compaction
            .owner(&digest(&format!("{protocol}\n{}", digest("fixture-s"))))
    };
    assert_eq!(ledger("responses"), Some(ids[1].clone()));
    assert_eq!(ledger("chat_completions"), Some(ids[2].clone()));
    assert_eq!(f.pi.0.compaction.owner(&digest("fixture-s")), None);
    // A first Chat turn, the developer's and the user's, is a new one.
    assert_eq!(
        asked("/v1/chat/completions", chat("fixture-t"), CHAT_FIRST).await,
        3
    );
    assert_eq!(
        asked("/v1/chat/completions", chat("fixture-t"), CHAT_LATER).await,
        3
    );
    // A request that names no session, a summary or a conversation kept out
    // of the cache, is not turned away by the one Messages provider taking
    // new threads alone.
    for body in [MESSAGES_LATER, MESSAGES_LATER, MESSAGES_FIRST] {
        assert_eq!(asked("/v1/messages?beta=true", vec![], body).await, 4);
    }
    let messages = vec![("x-session-affinity", "fixture-u")];
    assert_eq!(
        asked("/v1/messages?beta=true", messages, MESSAGES_FIRST).await,
        4
    );
    // Gemini's calls are never kept.
    let gemini = r#"{"contents":[{"role":"user","parts":[{"text":"fixture"}]}]}"#;
    let path = "/v1beta/models/fixture-model:generateContent";
    assert_eq!(
        asked(path, vec![("x-session-affinity", "fixture-s")], gemini).await,
        5
    );
    f.pi.stop().await.unwrap();
}

#[tokio::test]
async fn with_no_provider_taking_new_threads_every_request_starts_at_the_head() {
    let f = fixture().await;
    let (first_port, first) = upstream().await;
    let (second_port, second) = upstream().await;
    f.save(
        "responses",
        format!("http://127.0.0.1:{first_port}/v1"),
        json!({}),
    );
    f.save(
        "responses",
        format!("http://127.0.0.1:{second_port}/v1"),
        json!({}),
    );
    f.start().await;
    for body in [RESPONSES_FIRST, RESPONSES_LATER] {
        let body: Value = serde_json::from_str(body).unwrap();
        let response = f
            .send("/v1/responses", &[("session-id", "fixture-head")], &body)
            .await;
        assert_eq!(response.status(), 200);
        let _ = response.bytes().await;
        settled(&f.pi).await;
    }
    assert_eq!((first.lock().len(), second.lock().len()), (2, 0));
    let key = digest(&format!("responses\n{}", digest("fixture-head")));
    assert_eq!(f.pi.0.compaction.owner(&key), None);
    f.pi.stop().await.unwrap();
}

async fn json_of(response: Response<WireBody>) -> Value {
    serde_json::from_slice(&response.into_body().collect().await.unwrap().to_bytes()).unwrap()
}

#[tokio::test]
async fn the_gateway_s_own_errors_are_told_pi_in_the_shape_and_words_of_its_protocol() {
    const MESSAGES_PATH: &str = "/v1/messages";
    const GEMINI_PATH: &str = "/v1beta/models/fixture-model:streamGenerateContent";
    const UNAVAILABLE: &str = "No provider can take the request.";
    const SPENT: &str = "The time set for waiting is used up.";
    let told = |path: &str, response: Response<WireBody>| answer(ClientId::Pi, path, response);
    let unavailable = || {
        error(
            StatusCode::SERVICE_UNAVAILABLE,
            code::NO_PROVIDER,
            English::new(UNAVAILABLE),
        )
    };
    assert_eq!(
        json_of(told(MESSAGES_PATH, unavailable())).await,
        json!({"type": "error", "error": {"type": "api_error", "message": UNAVAILABLE}})
    );
    // Google's, with the status pi reads no other way as a number.
    assert_eq!(
        json_of(told(GEMINI_PATH, unavailable())).await,
        json!({"error": {"code": 503, "message": UNAVAILABLE, "status": "UNAVAILABLE"}})
    );
    for path in ["/v1/chat/completions", "/v1/responses", "/v1/models"] {
        assert_eq!(
            json_of(told(path, unavailable())).await,
            json!({"error": {"type": "vela_gateway", "code": "NO_PROVIDER", "message": UNAVAILABLE}})
        );
    }
    // What asking again would not change carries pi's word for the end.
    let budget = || {
        error(
            StatusCode::GATEWAY_TIMEOUT,
            code::RETRY_BUDGET_EXHAUSTED,
            English::new(SPENT),
        )
    };
    type Made = fn() -> Response<WireBody>;
    let finals: [(Made, &str); 3] = [
        (
            budget,
            "out of budget: The time set for waiting is used up.",
        ),
        (stopped, "out of budget: The gateway has stopped."),
        (
            || {
                error(
                    StatusCode::CONFLICT,
                    code::CANCELLED,
                    english!("Cancelled."),
                )
            },
            "out of budget: Cancelled.",
        ),
    ];
    for (made, message) in finals {
        let response = told(MESSAGES_PATH, made());
        assert_eq!(response.headers()["x-should-retry"], "false");
        assert_eq!(json_of(response).await["error"]["message"], message);
        assert_eq!(
            json_of(told(GEMINI_PATH, made())).await["error"]["message"],
            message
        );
        assert_eq!(
            json_of(told("/v1/chat/completions", made())).await["error"]["message"],
            message
        );
    }
    assert_eq!(
        json_of(told(GEMINI_PATH, budget())).await,
        json!({"error": {"code": 504, "message": format!("out of budget: {SPENT}"), "status": "DEADLINE_EXCEEDED"}})
    );
    // A quota found spent says so in OpenAI's code, which pi stops on.
    let quota = "insufficient_quota: The provider's quota was checked and is used up, and no other provider can take the request.";
    assert_eq!(
        json_of(told(MESSAGES_PATH, quota_spent())).await,
        json!({"type": "error", "error": {"type": "rate_limit_error", "message": quota}})
    );
    assert_eq!(
        json_of(told(GEMINI_PATH, quota_spent())).await,
        json!({"error": {"code": 429, "message": quota, "status": "RESOURCE_EXHAUSTED"}})
    );
    assert_eq!(
        json_of(told("/v1/responses", quota_spent())).await,
        json!({"error": {"type": "vela_gateway", "code": "HTTP", "message": quota}})
    );
    // What an upstream answered goes back as it came.
    let upstream = || {
        Response::builder()
            .status(429)
            .body(replay::full(r#"{"error":{"message":"fixture upstream"}}"#))
            .unwrap()
    };
    assert_eq!(
        json_of(told(MESSAGES_PATH, upstream())).await,
        json!({"error": {"message": "fixture upstream"}})
    );
    // Every other client is answered as before.
    for client in [
        ClientId::Codex,
        ClientId::Claude,
        ClientId::Grok,
        ClientId::Agy,
        ClientId::Dsh,
    ] {
        for path in [MESSAGES_PATH, GEMINI_PATH] {
            assert_eq!(
                json_of(answer(client, path, budget())).await,
                json!({"error": {"type": "vela_gateway", "code": "RETRY_BUDGET_EXHAUSTED", "message": SPENT}})
            );
            assert_eq!(
                json_of(answer(client, path, quota_spent())).await["error"]["message"],
                "The provider's quota was checked and is used up, and no other provider can take the request."
            );
        }
    }
}

#[tokio::test]
async fn a_request_no_provider_speaks_is_refused_in_its_own_protocol_s_shape() {
    let f = fixture().await;
    let (port, seen) = upstream().await;
    f.save(
        "responses",
        format!("http://127.0.0.1:{port}/v1"),
        json!({}),
    );
    f.start().await;
    let ask =
        json!({"model": "fixture-model", "messages": [{"role": "user", "content": "fixture"}]});
    let refused = |path: &'static str| {
        let (f, ask) = (&f, &ask);
        async move {
            let response = f.send(path, &[], ask).await;
            assert_eq!(response.status(), 503, "{path}");
            response.json::<Value>().await.unwrap()
        }
    };
    assert_eq!(
        refused("/v1/messages?beta=true").await["error"]["type"],
        "api_error"
    );
    assert_eq!(
        refused("/v1beta/models/fixture-model:generateContent").await["error"]["code"],
        503
    );
    assert_eq!(
        refused("/v1/chat/completions").await["error"]["code"],
        "NO_PROVIDER"
    );
    assert!(seen.lock().is_empty());
    f.pi.stop().await.unwrap();
}

/// An upstream that answers a stream after `delay`, as its protocol does.
async fn slow_upstream(delay: Duration) -> u16 {
    serve(move |request| async move {
        let path = request.uri().path().to_owned();
        let _ = request.into_body().collect().await;
        tokio::time::sleep(delay).await;
        let events: &'static str = if path.ends_with("/responses") {
            "event: response.completed\ndata: {\"type\":\"response.completed\",\"response\":{\"id\":\"resp_fixture\",\"status\":\"completed\",\"model\":\"fixture-model\",\"output\":[],\"usage\":{\"input_tokens\":1,\"output_tokens\":1}}}\n\n"
        } else if path.ends_with("/chat/completions") {
            "data: {\"id\":\"chatcmpl-fixture\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\"fixture\"},\"finish_reason\":\"stop\"}],\"usage\":{\"prompt_tokens\":1,\"completion_tokens\":1}}\n\ndata: [DONE]\n\n"
        } else if path.ends_with("/messages") {
            "event: message_start\ndata: {\"type\":\"message_start\",\"message\":{\"id\":\"msg_fixture\",\"model\":\"fixture-model\",\"usage\":{\"input_tokens\":1,\"output_tokens\":0}}}\n\nevent: message_delta\ndata: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"end_turn\"},\"usage\":{\"output_tokens\":1}}\n\nevent: message_stop\ndata: {\"type\":\"message_stop\"}\n\n"
        } else {
            "data: {\"candidates\":[{\"content\":{\"parts\":[{\"text\":\"fixture\"}]},\"finishReason\":\"STOP\"}],\"usageMetadata\":{\"promptTokenCount\":1,\"candidatesTokenCount\":1}}\n\n"
        };
        Response::builder()
            .header(header::CONTENT_TYPE, "text/event-stream")
            .body(replay::full(events))
            .unwrap()
    })
    .await
}

#[tokio::test]
async fn endless_mode_opens_pi_s_stream_at_once_and_keeps_it_alive_in_every_protocol() {
    let f = fixture().await;
    let port = slow_upstream(Duration::from_millis(1500)).await;
    for (protocol, base) in [
        ("responses", "/v1"),
        ("chat_completions", "/v1"),
        ("messages", "/v1"),
        ("gemini_native", ""),
    ] {
        f.save(
            protocol,
            format!("http://127.0.0.1:{port}{base}"),
            json!({"endlessMode": true}),
        );
    }
    f.start().await;
    for (path, body, alive, said) in [
        (
            "/v1/responses",
            json!({"model": "fixture-model", "stream": true, "input": "fixture"}),
            &b": keepalive\n\n"[..],
            "response.completed",
        ),
        (
            "/v1/chat/completions",
            json!({"model": "fixture-model", "stream": true, "messages": [{"role": "user", "content": "fixture"}]}),
            b": keepalive\n\n",
            "[DONE]",
        ),
        (
            "/v1/messages?beta=true",
            json!({"model": "fixture-model", "stream": true, "max_tokens": 16, "messages": [{"role": "user", "content": "fixture"}]}),
            b"event: ping\ndata: {\"type\":\"ping\"}\n\n",
            "message_stop",
        ),
        (
            "/v1beta/models/fixture-model:streamGenerateContent?alt=sse",
            json!({"contents": [{"role": "user", "parts": [{"text": "fixture"}]}]}),
            b": keepalive\n\n",
            "finishReason",
        ),
    ] {
        let started = std::time::Instant::now();
        let mut response = f.send(path, &[], &body).await;
        assert_eq!(response.status(), 200, "{path}");
        assert_eq!(
            response.headers()["content-type"],
            "text/event-stream",
            "{path}"
        );
        // Before the provider has answered: within pi's idle limit, at once.
        let first = tokio::time::timeout(Duration::from_secs(5), response.chunk())
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        assert!(started.elapsed() < Duration::from_millis(1400), "{path}");
        assert_eq!(first.as_ref(), alive, "{path}");
        let rest = String::from_utf8(response.bytes().await.unwrap().to_vec()).unwrap();
        assert!(rest.contains(said), "{path}: {rest}");
    }
    f.pi.stop().await.unwrap();
}

#[tokio::test]
async fn a_refusal_after_the_stream_opened_tells_pi_its_status_in_the_message() {
    let f = fixture().await;
    let port = serve(|request| async move {
        let _ = request.into_body().collect().await;
        tokio::time::sleep(Duration::from_millis(300)).await;
        Response::builder()
            .status(400)
            .header(header::CONTENT_TYPE, "application/json")
            .body(replay::full(r#"{"error":{"message":"fixture refused"}}"#))
            .unwrap()
    })
    .await;
    f.save(
        "chat_completions",
        format!("http://127.0.0.1:{port}/v1"),
        json!({"endlessMode": true}),
    );
    f.start().await;
    let body = json!({"model": "fixture-model", "stream": true, "messages": [{"role": "user", "content": "fixture"}]});
    let response = f.send("/v1/chat/completions", &[], &body).await;
    assert_eq!(response.status(), 200);
    let told = tokio::time::timeout(Duration::from_secs(10), response.text())
        .await
        .unwrap()
        .unwrap();
    assert!(told.starts_with(": keepalive\n\n"), "{told}");
    assert!(
        told.contains(r#""message":"400 fixture refused""#),
        "{told}"
    );
    f.pi.stop().await.unwrap();
}

#[tokio::test]
async fn a_messages_provider_is_sent_its_key_the_way_it_keeps_and_vertex_s_last() {
    let f = fixture().await;
    let (port, seen) = upstream().await;
    let id = f.save("messages", format!("http://127.0.0.1:{port}/v1"), json!({}));
    f.start().await;
    let ask = json!({"model": "claude-fixture-4-5-20251001", "max_tokens": 16, "messages": [{"role": "user", "content": "fixture"}]});
    let sent = |seen: &Seen| seen.lock().last().unwrap().1.clone();
    assert_eq!(f.send("/v1/messages", &[], &ask).await.status(), 200);
    let headers = sent(&seen);
    assert_eq!(headers["x-api-key"], "fixture-key-0");
    assert!(!headers.contains_key("authorization"));
    assert_eq!(headers["anthropic-version"], "2023-06-01");
    let base = format!("http://127.0.0.1:{port}/v1");
    let keep = |auth: Value| {
        let edit = json!({"op": "savePiProvider", "id": id, "baseUrl": base, "token": "",
            "protocol": "messages", "messagesAuth": auth});
        f.edit(serde_json::from_value(edit).unwrap()).unwrap();
    };
    keep(json!("bearer"));
    assert_eq!(f.send("/v1/messages", &[], &ask).await.status(), 200);
    let headers = sent(&seen);
    assert_eq!(headers["authorization"], "Bearer fixture-key-0");
    assert!(!headers.contains_key("x-api-key"));
    keep(json!("apiKey"));
    assert_eq!(f.send("/v1/messages", &[], &ask).await.status(), 200);
    assert_eq!(sent(&seen)["x-api-key"], "fixture-key-0");

    // Claude on Vertex AI: Google's key in place of either, however the
    // provider would send its own.
    let publisher = "/v1/projects/fixture/locations/global/publishers/anthropic";
    for auth in [json!(null), json!("bearer")] {
        let edit = json!({"op": "savePiProvider", "id": id,
            "baseUrl": format!("http://127.0.0.1:{port}{publisher}"), "token": "",
            "protocol": "messages", "messagesAuth": auth});
        f.edit(serde_json::from_value(edit).unwrap()).unwrap();
        let response = f
            .send(
                "/v1/messages?beta=true",
                &[("anthropic-version", "2023-06-01")],
                &ask,
            )
            .await;
        assert_eq!(response.status(), 200, "{auth}");
        let (path, headers) = seen.lock().last().unwrap().clone();
        assert_eq!(
            path,
            format!("{publisher}/models/claude-fixture-4-5@20251001:rawPredict")
        );
        assert_eq!(headers["x-goog-api-key"], "fixture-key-0", "{auth}");
        assert!(!headers.contains_key("authorization"), "{auth}");
        assert!(!headers.contains_key("x-api-key"), "{auth}");
        assert!(!headers.contains_key("anthropic-version"), "{auth}");
    }
    f.pi.stop().await.unwrap();
}

#[tokio::test]
async fn a_test_before_pi_has_asked_anything_carries_the_installed_pi_s_agent() {
    let f = fixture().await;
    let id = f.save(
        "messages",
        "https://one.example.invalid".into(),
        json!({"messagesAuth": "bearer"}),
    );
    let agent = "pi/1.9.0 (darwin; node/v26.13.1; arm64)";
    crate::pi_version::assume("1.9.0", agent);
    assert_eq!(crate::pi_version::version().as_deref(), Some("1.9.0"));
    let target = f.pi.test_target(&id, None).unwrap();
    assert_eq!(target.headers[header::USER_AGENT], agent);
    assert_eq!(
        target.headers[header::AUTHORIZATION],
        "Bearer fixture-key-0"
    );
    assert!(!target.headers.contains_key("x-api-key"));
    // What pi itself sent through the gateway is what it is tested with.
    f.pi.remember_test_user_agent(b"pi/2.0.0 (linux; node/v24.0.0; x64)");
    let target = f.pi.test_target(&id, None).unwrap();
    assert_eq!(
        target.headers[header::USER_AGENT],
        "pi/2.0.0 (linux; node/v24.0.0; x64)"
    );
    // On Vertex AI, Google's key alone.
    let edit = json!({"op": "savePiProvider", "id": id,
        "baseUrl": "https://example.invalid/v1/projects/fixture/locations/global/publishers/anthropic",
        "token": "", "protocol": "messages"});
    f.edit(serde_json::from_value(edit).unwrap()).unwrap();
    let target = f.pi.test_target(&id, None).unwrap();
    assert!(target.vertex().is_some());
    assert_eq!(target.headers["x-goog-api-key"], "fixture-key-0");
    assert!(!target.headers.contains_key(header::AUTHORIZATION));
    assert!(!target.headers.contains_key("x-api-key"));
}

#[tokio::test]
async fn an_upstream_s_chinese_errors_reach_pi_in_english_in_each_of_its_protocols() {
    let port = crate::gateway::english_tests::chinese_upstream().await;
    let message = |name: &'static str| move |prompt: &str| json!({"model": "fixture-model", "stream": true, name: [{"role": "user", "content": prompt}]});
    for (protocol, base, path) in [
        ("responses", "/v1", "/v1/responses"),
        ("chat_completions", "/v1", "/v1/chat/completions"),
        ("messages", "/v1", "/v1/messages"),
        (
            "gemini_native",
            "",
            "/v1beta/models/fixture-model:streamGenerateContent?alt=sse",
        ),
    ] {
        let f = fixture().await;
        f.save(
            protocol,
            format!("http://127.0.0.1:{port}{base}"),
            json!({}),
        );
        f.start().await;
        let name = if protocol == "responses" {
            "input"
        } else {
            "messages"
        };
        crate::gateway::english_tests::is_told_in_english(&f.pi, path, message(name)).await;
    }
}
