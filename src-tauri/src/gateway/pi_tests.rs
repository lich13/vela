use super::*;
use crate::gateway::test_support::loopback::serve;
use http_body_util::BodyExt;
use provider_protocol::{MessagesAuth, Protocol};
use serde_json::{json, Value};
use std::sync::Arc;

struct Fixture {
    temp: tempfile::TempDir,
    root: Gateway,
    pi: Gateway,
    /// pi's directory, made by the first file the gateway writes there.
    home: PathBuf,
}
impl Fixture {
    fn edit(&self, edit: Value) -> Result<View> {
        let edit: Edit = serde_json::from_value(edit).unwrap();
        self.pi.edit(edit, &self.pi.view().revision, &self.home)
    }
    /// Saves a provider of pi's from the form's fields over a Responses one.
    fn save(&self, fields: Value) -> Result<View> {
        let mut edit = json!({
            "op": "savePiProvider",
            "baseUrl": "https://one.example.invalid/v1",
            "token": "fixture-upstream",
            "protocol": "responses",
        });
        edit.as_object_mut()
            .unwrap()
            .extend(fields.as_object().unwrap().clone());
        self.edit(edit)
    }
    fn provider(&self, id: &str) -> ProviderView {
        self.pi
            .view()
            .providers
            .into_iter()
            .find(|p| p.id == id)
            .unwrap()
    }
    async fn start(&self) -> View {
        self.pi
            .start(&self.pi.view().revision, &self.home)
            .await
            .unwrap()
    }
    fn token(&self) -> String {
        self.pi.0.inner.lock().store.local_token.clone()
    }
}

async fn fixture() -> Fixture {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().join("pi-home");
    let root = Gateway::new(temp.path().join("data")).unwrap();
    let pi = root.pi_companion(temp.path().join("data/pi")).unwrap();
    assert_eq!(pi.client_id(), ClientId::Pi);
    let free = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = free.local_addr().unwrap().port();
    drop(free);
    root.set_listener_port(port, &root.listener_view().revision)
        .unwrap();
    let fixture = Fixture {
        temp,
        root,
        pi,
        home,
    };
    fixture.edit(json!({"op": "mode", "mode": "auto"})).unwrap();
    fixture
}

#[tokio::test]
async fn the_gateway_starts_and_stops_with_its_node_in_pi_s_models() {
    let f = fixture().await;
    f.save(json!({})).unwrap();
    let view = f.start().await;
    assert!(view.running);
    assert_eq!(view.error, None);
    assert_eq!(view.listener.running_clients, [ClientId::Pi]);
    assert!(!f.root.view().running);
    assert_eq!(
        view.address,
        format!("http://127.0.0.1:{}/v1", view.listener.port)
    );
    assert_eq!(view.pi.unwrap().node, PiNodeState::Managed);
    let models = f.home.join("models.json");
    assert!(models.exists());
    // Quitting keeps the wish to run, and the next start comes back; the node
    // goes meanwhile.
    f.pi.stop_for_exit().await.unwrap();
    assert!(!models.exists());
    assert!(f.pi.0.inner.lock().store.resume.as_ref().unwrap().desired);
    f.pi.resume(&f.home).await.unwrap();
    assert!(f.pi.view().running);
    assert!(models.exists());
    // Turned off by the user: it stays off.
    let view = f.pi.stop().await.unwrap();
    assert!(!view.running);
    assert!(view.listener.running_clients.is_empty());
    assert!(!f.pi.0.inner.lock().store.resume.as_ref().unwrap().desired);
    f.pi.resume(&f.home).await.unwrap();
    assert!(!f.pi.view().running);
    assert!(!models.exists());
}

#[tokio::test]
async fn a_provider_of_pi_s_keeps_what_its_protocol_allows() {
    let f = fixture().await;
    let view = f
        .save(json!({
            "protocol": "messages",
            "messagesAuth": "bearer",
            "takeNewThreads": true,
            "endlessMode": true,
            "riskCodes": [429],
        }))
        .unwrap();
    let id = view.providers.last().unwrap().id.clone();
    let p = f.provider(&id);
    assert_eq!(p.protocol, Some(Protocol::Messages));
    assert_eq!(p.messages_auth, Some(MessagesAuth::Bearer));
    assert!(p.take_new_threads && p.endless_mode);
    assert_eq!(p.risk_codes, [429]);
    // What is left out stays as it was.
    f.save(json!({"id": id, "token": "", "protocol": "messages"}))
        .unwrap();
    let p = f.provider(&id);
    assert_eq!(p.messages_auth, Some(MessagesAuth::Bearer));
    assert!(p.take_new_threads && p.endless_mode);
    assert_eq!(p.risk_codes, [429]);
    // Null goes back to the protocol's own way.
    f.save(json!({"id": id, "token": "", "protocol": "messages", "messagesAuth": null}))
        .unwrap();
    assert_eq!(f.provider(&id).messages_auth, None);
    f.save(json!({"id": id, "token": "", "protocol": "messages", "messagesAuth": "apiKey"}))
        .unwrap();
    assert_eq!(f.provider(&id).messages_auth, Some(MessagesAuth::ApiKey));
    // Another protocol has no way of its own to keep.
    f.save(
        json!({"id": id, "token": "", "protocol": "chat_completions", "messagesAuth": "bearer"}),
    )
    .unwrap();
    let p = f.provider(&id);
    assert_eq!(p.protocol, Some(Protocol::ChatCompletions));
    assert_eq!(p.messages_auth, None);
    assert!(p.take_new_threads);
    // Gemini's requests tell no new thread.
    f.save(json!({"id": id, "token": "", "protocol": "gemini_native", "takeNewThreads": true}))
        .unwrap();
    let p = f.provider(&id);
    assert_eq!(p.protocol, Some(Protocol::GeminiNative));
    assert!(!p.take_new_threads);
    f.save(json!({"id": id, "token": "", "protocol": "responses", "takeNewThreads": false}))
        .unwrap();
    assert!(!f.provider(&id).take_new_threads);
}

#[tokio::test]
async fn the_view_carries_pi_s_part_and_every_provider_s_way_of_sending_its_key() {
    let f = fixture().await;
    f.save(json!({"protocol": "messages", "messagesAuth": "bearer"}))
        .unwrap();
    f.save(json!({"name": "Fixture Chat", "protocol": "chat_completions"}))
        .unwrap();
    let mut value = serde_json::to_value(f.pi.view()).unwrap();
    // The version is the installed pi's, which another test may stand in for.
    assert!(value["pi"]
        .as_object_mut()
        .unwrap()
        .remove("version")
        .is_some());
    // Every platform pi may be linked to is listed, none linked yet.
    let links = value["pi"]
        .as_object_mut()
        .unwrap()
        .remove("links")
        .unwrap();
    assert_eq!(
        links[0],
        json!({
            "clientId": "codex",
            "nodeName": "vela-codex",
            "enabled": false,
            "node": "absent",
            "authConflict": false,
            "models": [],
            "targetRunning": false,
            "keyMissing": false,
            "identityMissing": false,
        })
    );
    let listed: Vec<_> = links
        .as_array()
        .unwrap()
        .iter()
        .map(|link| link["clientId"].as_str().unwrap())
        .collect();
    // A server has no Antigravity to link to.
    let platforms = ["codex", "claude", "agy", "grok", "dsh"]
        .into_iter()
        .filter(|client| cfg!(feature = "desktop") || *client != "agy");
    assert_eq!(listed, platforms.collect::<Vec<_>>());
    assert_eq!(
        value["pi"],
        json!({
            "node": "absent",
            "authConflict": false,
            "models": [],
            "defaultProvider": null,
            "defaultModel": null,
            "defaultModified": false,
            "blockComments": false,
            // pi-web-access is not installed here.
            "web": null,
            // There is no models.json yet.
            "modelsRevision": crate::storage::revision(None),
        })
    );
    assert_eq!(value["providers"][0]["messagesAuth"], "bearer");
    assert_eq!(value["providers"][1]["messagesAuth"], Value::Null);
    // Every other client has neither, and still says so.
    let codex_home = f.temp.path().join("codex-home");
    let edit = form(json!({"name": "Fixture"}));
    f.root
        .edit(edit, &f.root.view().revision, &codex_home)
        .unwrap();
    let value = serde_json::to_value(f.root.view()).unwrap();
    assert!(value.as_object().unwrap().contains_key("pi"));
    assert_eq!(value["pi"], Value::Null);
    let provider = value["providers"][0].as_object().unwrap();
    assert_eq!(provider.get("messagesAuth"), Some(&Value::Null));
    // A node in another shape is named as the contract names it.
    for (state, name) in [
        (PiNodeState::Managed, "managed"),
        (PiNodeState::Modified, "modified"),
        (PiNodeState::Foreign, "foreign"),
    ] {
        assert_eq!(serde_json::to_value(state).unwrap(), name);
    }
}

#[tokio::test]
async fn the_edits_of_pi_s_own_files_wait_for_its_gateway_and_belong_to_pi_alone() {
    let f = fixture().await;
    for edit in [
        json!({"op": "setPiDefault", "model": "fixture-model"}),
        json!({"op": "setPiDefault", "model": null}),
        json!({"op": "rewritePiNode"}),
    ] {
        assert_eq!(
            f.edit(edit.clone()).err().unwrap().code,
            code::GATEWAY_STOPPED
        );
        let edit: Edit = serde_json::from_value(edit).unwrap();
        let error = f
            .root
            .edit(edit, &f.root.view().revision, &f.home)
            .err()
            .unwrap();
        assert_eq!(error.code, code::CLIENT);
    }
    let save: Edit = serde_json::from_value(json!({
        "op": "savePiProvider",
        "baseUrl": "https://one.example.invalid/v1",
        "token": "fixture-upstream",
        "protocol": "responses",
    }))
    .unwrap();
    let error = f
        .root
        .edit(save, &f.root.view().revision, &f.home)
        .err()
        .unwrap();
    assert_eq!(error.code, code::CLIENT);
    assert_eq!(
        f.edit(json!({"op": "import"})).err().unwrap().code,
        code::CLIENT
    );
    // pi has no one file for the configuration commands to mean.
    assert_eq!(
        f.pi.read_config(&f.home).err().unwrap().code,
        code::UNSUPPORTED
    );
}

type Seen = Arc<parking_lot::Mutex<Vec<(String, hyper::HeaderMap)>>>;

/// An upstream that keeps what it was sent and answers each call with `body`.
async fn upstream(body: &'static str) -> (u16, Seen) {
    let seen = Seen::default();
    let port = serve({
        let seen = seen.clone();
        move |request| {
            let seen = seen.clone();
            async move {
                let (parts, sent) = request.into_parts();
                let _ = sent.collect().await;
                seen.lock().push((parts.uri.to_string(), parts.headers));
                hyper::Response::builder()
                    .header("content-type", "application/json")
                    .body(replay::full(body))
                    .unwrap()
            }
        }
    })
    .await;
    (port, seen)
}

#[tokio::test]
async fn each_protocol_reaches_the_provider_that_speaks_it_through_one_key() {
    const RESPONSES: &str = r#"{"id":"fixture-response","object":"response","model":"fixture-model","status":"completed","output":[],"usage":{"input_tokens":1,"output_tokens":1}}"#;
    const CHAT: &str = r#"{"id":"fixture-chat","object":"chat.completion","model":"fixture-model","choices":[{"index":0,"message":{"role":"assistant","content":"fixture"},"finish_reason":"stop"}],"usage":{"prompt_tokens":1,"completion_tokens":1}}"#;
    const MESSAGES: &str = r#"{"id":"fixture-message","type":"message","model":"fixture-model","role":"assistant","content":[],"stop_reason":"end_turn","usage":{"input_tokens":1,"output_tokens":1}}"#;
    const GEMINI: &str = r#"{"candidates":[{"content":{"parts":[{"text":"fixture"}]},"finishReason":"STOP"}],"modelVersion":"fixture-model","usageMetadata":{"promptTokenCount":1,"candidatesTokenCount":1}}"#;
    let f = fixture().await;
    let mut upstreams = Vec::new();
    for (protocol, body, base) in [
        ("responses", RESPONSES, "/v1"),
        ("chat_completions", CHAT, "/v1"),
        ("messages", MESSAGES, "/v1"),
        ("gemini_native", GEMINI, ""),
    ] {
        let (port, seen) = upstream(body).await;
        f.save(json!({
            "name": format!("Fixture {protocol}"),
            "baseUrl": format!("http://127.0.0.1:{port}{base}"),
            "token": format!("fixture-{protocol}"),
            "protocol": protocol,
        }))
        .unwrap();
        upstreams.push((body, seen));
    }
    f.start().await;
    let port = f.pi.view().listener.port;
    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    let requests = [
        (
            "/v1/responses",
            json!({"model": "fixture-model", "input": "fixture"}),
            "/v1/responses",
        ),
        (
            "/v1/chat/completions",
            json!({"model": "fixture-model", "messages": [{"role": "user", "content": "fixture"}]}),
            "/v1/chat/completions",
        ),
        (
            "/v1/messages",
            json!({"model": "fixture-model", "max_tokens": 16, "messages": [{"role": "user", "content": "fixture"}]}),
            "/v1/messages",
        ),
        (
            "/v1beta/models/fixture-model:generateContent",
            json!({"contents": [{"role": "user", "parts": [{"text": "fixture"}]}]}),
            "/v1beta/models/fixture-model:generateContent",
        ),
    ];
    for (index, (path, body, sent_to)) in requests.into_iter().enumerate() {
        let response = client
            .post(format!("http://127.0.0.1:{port}{path}"))
            .bearer_auth(f.token())
            .json(&body)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 200, "{path}");
        assert_eq!(response.text().await.unwrap(), upstreams[index].0, "{path}");
        for (other, (_, seen)) in upstreams.iter().enumerate() {
            let seen = seen.lock();
            if other == index {
                assert_eq!(seen.len(), 1, "{path}");
                assert_eq!(seen[0].0.split('?').next(), Some(sent_to), "{path}");
            } else if other > index {
                assert!(seen.is_empty(), "{path} reached provider {other}");
            }
        }
    }
    let protocol = format!("fixture-{}", "gemini_native");
    assert_eq!(
        upstreams[3].1.lock()[0].1["x-goog-api-key"],
        protocol.as_str()
    );
    f.pi.stop().await.unwrap();
}
