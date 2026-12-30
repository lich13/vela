//! Codex's images, and Gemini's embeddings, files and cached contents: each
//! through the shared listener to loopback upstreams. All keys are fixtures.
use super::{
    replay::{self, WireBody},
    test_support::{
        downstream::usage_records,
        form,
        scoped::{server, LoopbackServer},
        UsageFixture,
    },
    Edit, Gateway, Settings,
};
use crate::usage::model::{Operation, Record};
use bytes::Bytes;
use http_body_util::BodyExt;
use parking_lot::Mutex;
use serde_json::{json, Value};
use std::{sync::Arc, time::Duration};

const WAIT: Duration = Duration::from_secs(5);
const KEY: &str = "fixture-upstream-key";

/// What an upstream was sent.
#[derive(Clone, Debug)]
struct Sent {
    method: String,
    uri: String,
    headers: hyper::HeaderMap,
    body: Bytes,
}
impl Sent {
    fn json(&self) -> Value {
        serde_json::from_slice(&self.body).unwrap()
    }
}

type Answer = Arc<dyn Fn(&Sent) -> hyper::Response<WireBody> + Send + Sync>;

/// A loopback upstream that keeps what it is sent and answers as `answer`
/// says.
struct Upstream {
    server: LoopbackServer,
    seen: Arc<Mutex<Vec<Sent>>>,
}
impl Upstream {
    async fn new(
        answer: impl Fn(&Sent) -> hyper::Response<WireBody> + Send + Sync + 'static,
    ) -> Self {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let answer: Answer = Arc::new(answer);
        let server = server({
            let seen = seen.clone();
            move |request| {
                let (seen, answer) = (seen.clone(), answer.clone());
                async move {
                    let (parts, body) = request.into_parts();
                    let sent = Sent {
                        method: parts.method.to_string(),
                        uri: parts.uri.to_string(),
                        headers: parts.headers,
                        body: body.collect().await.unwrap().to_bytes(),
                    };
                    let response = answer(&sent);
                    seen.lock().push(sent);
                    response
                }
            }
        })
        .await;
        Self { server, seen }
    }
    fn url(&self, path: &str) -> String {
        self.server.url(path)
    }
    fn seen(&self) -> Vec<Sent> {
        self.seen.lock().clone()
    }
}

fn json_response(status: u16, body: Value) -> hyper::Response<WireBody> {
    hyper::Response::builder()
        .status(status)
        .header("content-type", "application/json")
        .body(replay::full(body.to_string()))
        .unwrap()
}

/// Sends a request to `gateway`'s listener with its own key.
async fn send(
    gateway: &Gateway,
    method: reqwest::Method,
    path: &str,
    headers: &[(&str, &str)],
    body: Option<(&str, Vec<u8>)>,
) -> reqwest::Response {
    let mut request = reqwest::Client::builder()
        .no_proxy()
        .build()
        .unwrap()
        .request(
            method,
            format!("http://127.0.0.1:{}{path}", gateway.view().listener.port),
        )
        .bearer_auth(gateway.0.inner.lock().store.local_token.clone());
    for (name, value) in headers {
        request = request.header(*name, *value);
    }
    if let Some((content_type, body)) = body {
        request = request.header("content-type", content_type).body(body);
    }
    let response = tokio::time::timeout(WAIT, request.send()).await;
    super::test_support::in_english(response.unwrap().unwrap()).await
}

async fn recorded(service: &crate::usage::Service, count: usize) -> Vec<Record> {
    let mut events = service.subscribe();
    tokio::time::timeout(WAIT, async {
        loop {
            let rows = usage_records(service);
            if rows.len() >= count {
                assert_eq!(rows.len(), count);
                return rows;
            }
            events.recv().await.expect("fixture usage writer stopped");
        }
    })
    .await
    .expect("fixture usage record was not written")
}

/// Settings a test's gateway runs with, on a port of its own.
async fn settings() -> Settings {
    let free = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    Settings {
        port: free.local_addr().unwrap().port(),
        max_retries: 0,
        first_byte_seconds: 5,
        idle_seconds: 5,
        connect_seconds: 2,
        queue_seconds: 2,
        network_probe: false,
        ..Settings::default()
    }
}

/// Codex's gateway with a provider at each of `providers`: its address and
/// what its form says besides.
async fn codex(providers: &[(String, Value)]) -> UsageFixture {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("client-home");
    std::fs::create_dir(&home).unwrap();
    let config = format!(
        "model_provider='custom'\n[model_providers.custom]\nbase_url={}\nexperimental_bearer_token={}\nwire_api='responses'\n",
        serde_json::to_string(&providers[0].0).unwrap(),
        serde_json::to_string(KEY).unwrap()
    );
    std::fs::write(home.join("config.toml"), config).unwrap();
    let gateway = Gateway::new(dir.path().join("gateway-data")).unwrap();
    let f = UsageFixture::over(dir, home, gateway);
    f.edit(Edit::Settings {
        settings: settings().await,
    });
    f.edit(Edit::Mode {
        mode: "auto".into(),
    });
    for (index, (url, fields)) in providers.iter().enumerate() {
        let mut fields = fields.clone();
        fields.as_object_mut().unwrap().extend(
            json!({"name": format!("fixture-P{}", index + 1), "baseUrl": url, "token": KEY})
                .as_object()
                .unwrap()
                .clone(),
        );
        f.edit(form(fields));
    }
    f
}

/// Sets the price of each of `cards`, and nothing else.
fn price(f: &UsageFixture, cards: &[(&str, Value)]) {
    let pricing = f.usage.prices().unwrap();
    let view = pricing.view();
    let mut config = view.config;
    config.auto_update = false;
    for (model, card) in cards {
        config.fixed.insert((*model).into(), card.clone());
    }
    pricing.configure(config, &view.revision).unwrap();
}

/// An image endpoint's answer: images, and what making them took.
fn images_answer() -> Value {
    json!({
        "created": 1,
        // An image is long; what is counted of the answer is its usage.
        "data": [{"b64_json": "A".repeat(200_000)}],
        "usage": {
            "total_tokens": 150,
            "input_tokens": 50,
            "output_tokens": 100,
            "input_tokens_details": {"text_tokens": 40, "image_tokens": 10}
        }
    })
}

#[tokio::test]
async fn codex_images_pass_a_chat_list_keep_their_model_and_are_priced_as_images() {
    let upstream = Upstream::new(|_| json_response(200, images_answer())).await;
    let f = codex(&[(upstream.url("/v1"), json!({}))]).await;
    let id = f.gateway.view().providers[0].id.clone();
    // A list of chat models is no list of image models.
    f.edit(Edit::ModelsProvider {
        id,
        allowed_models: Some(vec!["gpt-chat-fixture".into()]),
    });
    price(
        &f,
        &[
            (
                "gpt-image-fixture",
                json!({
                    "input_cost_per_token": "0.001",
                    "output_cost_per_token": "0.004",
                    "input_cost_per_image_token": "0.002",
                    "output_cost_per_image_token": "0.01"
                }),
            ),
            // Text rates alone say nothing of what an image costs.
            (
                "gpt-image-text-only",
                json!({"input_cost_per_token": "0.001", "output_cost_per_token": "0.004"}),
            ),
        ],
    );
    f.start().await;

    let asked = json!({"model": "gpt-image-fixture", "prompt": "fixture"});
    let response = send(
        &f.gateway,
        reqwest::Method::POST,
        "/v1/images/generations",
        &[],
        Some(("application/json", asked.to_string().into_bytes())),
    )
    .await;
    assert_eq!(response.status(), 200);
    assert_eq!(response.json::<Value>().await.unwrap()["created"], 1);
    // An edit names its model among the parts of its form.
    let boundary = "fixture-boundary";
    let multipart = format!(
        "--{boundary}\r\nContent-Disposition: form-data; name=\"model\"\r\n\r\ngpt-image-text-only\r\n--{boundary}\r\nContent-Disposition: form-data; name=\"image\"; filename=\"fixture.png\"\r\nContent-Type: image/png\r\n\r\nfixture-png\r\n--{boundary}\r\nContent-Disposition: form-data; name=\"prompt\"\r\n\r\nfixture\r\n--{boundary}--\r\n"
    );
    let response = send(
        &f.gateway,
        reqwest::Method::POST,
        "/v1/images/edits",
        &[],
        Some((
            &format!("multipart/form-data; boundary={boundary}"),
            multipart.clone().into_bytes(),
        )),
    )
    .await;
    assert_eq!(response.status(), 200);
    let _ = response.bytes().await;

    let seen = upstream.seen();
    assert_eq!(seen.len(), 2);
    assert_eq!(seen[0].uri, "/v1/images/generations");
    assert_eq!(seen[0].json(), asked);
    assert_eq!(seen[1].uri, "/v1/images/edits");
    assert_eq!(seen[1].body, multipart.as_bytes());

    let rows = recorded(&f.usage, 2).await;
    let attempts: Vec<_> = rows.iter().map(|row| &row.attempts[0]).collect();
    let generation = attempts
        .iter()
        .find(|a| a.requested_model.as_deref() == Some("gpt-image-fixture"))
        .unwrap();
    assert_eq!(generation.operation, Operation::ImageGeneration);
    assert_eq!(generation.tokens.input, Some(50));
    assert_eq!(generation.tokens.image_input, Some(10));
    assert_eq!(generation.tokens.output, Some(100));
    // What an image endpoint puts out is images.
    assert_eq!(generation.tokens.image_output, Some(100));
    // 40 × 0.001 + 10 × 0.002 + 100 × 0.01
    assert_eq!(generation.price.as_ref().unwrap().cost, "1.06");
    let edit = attempts
        .iter()
        .find(|a| a.requested_model.as_deref() == Some("gpt-image-text-only"))
        .unwrap();
    assert_eq!(edit.operation, Operation::ImageGeneration);
    assert_eq!(edit.tokens.image_output, Some(100));
    assert!(edit.price.is_none(), "no image rate, no price");
    f.stop().await;
}

#[tokio::test]
async fn a_provider_set_to_make_no_images_is_not_asked_for_them() {
    let refusing = Upstream::new(|_| json_response(200, images_answer())).await;
    let making = Upstream::new(|_| json_response(200, images_answer())).await;
    let f = codex(&[
        (refusing.url("/v1"), json!({"abilities": {"images": "off"}})),
        (making.url("/v1"), json!({})),
    ])
    .await;
    f.start().await;
    let response = send(
        &f.gateway,
        reqwest::Method::POST,
        "/v1/images/generations",
        &[],
        Some((
            "application/json",
            json!({"model": "gpt-image-fixture", "prompt": "fixture"})
                .to_string()
                .into_bytes(),
        )),
    )
    .await;
    assert_eq!(response.status(), 200);
    let _ = response.bytes().await;
    assert!(refusing.seen().is_empty());
    assert_eq!(making.seen().len(), 1);
    f.stop().await;
}

/// Antigravity's gateway beside the shared listener, recording usage.
struct Agy {
    _root: Gateway,
    f: UsageFixture,
}
impl std::ops::Deref for Agy {
    type Target = UsageFixture;
    fn deref(&self) -> &UsageFixture {
        &self.f
    }
}
impl Agy {
    async fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("home");
        std::fs::create_dir_all(&home).unwrap();
        let root = Gateway::new(dir.path().join("data")).unwrap();
        let agy = root
            .agy_companion(dir.path().join("data/antigravity"))
            .unwrap();
        let port = settings().await.port;
        root.set_listener_port(port, &root.listener_view().revision)
            .unwrap();
        let f = UsageFixture::over(dir, home, agy);
        f.edit(Edit::Mode {
            mode: "auto".into(),
        });
        let mut settings = f.gateway.view().settings;
        settings.max_retries = 0;
        settings.network_probe = false;
        f.edit(Edit::Settings { settings });
        Self { _root: root, f }
    }
    /// Saves a provider at `base`, with `fields` over the form's; gives its id.
    fn save(&self, base: &str, fields: Value) -> String {
        let n = self.gateway.view().providers.len();
        let mut fields = fields;
        fields.as_object_mut().unwrap().extend(
            json!({"name": format!("fixture-G{}", n + 1), "baseUrl": base, "token": format!("{KEY}-{n}")})
                .as_object()
                .unwrap()
                .clone(),
        );
        self.edit(form(fields)).providers.last().unwrap().id.clone()
    }
    async fn send(
        &self,
        method: reqwest::Method,
        path: &str,
        headers: &[(&str, &str)],
        body: Option<(&str, Vec<u8>)>,
    ) -> reqwest::Response {
        send(&self.gateway, method, path, headers, body).await
    }
    async fn post(&self, path: &str, body: Value) -> reqwest::Response {
        self.send(
            reqwest::Method::POST,
            path,
            &[],
            Some(("application/json", body.to_string().into_bytes())),
        )
        .await
    }
}

/// A Gemini provider's answers: its list of models, and vectors for each
/// content it is asked to embed.
fn gemini_answer(sent: &Sent) -> hyper::Response<WireBody> {
    let path = sent.uri.split('?').next().unwrap();
    if path.ends_with("/models") {
        json_response(
            200,
            json!({"models": [
                {"name": "models/gemini-chat-fixture",
                 "supportedGenerationMethods": ["generateContent", "countTokens", "createCachedContent"]},
                {"name": "models/gemini-embedding-fixture",
                 "supportedGenerationMethods": ["embedContent", "countTextTokens"]},
                {"name": "models/gemini-undeclared-fixture"}
            ]}),
        )
    } else if path.ends_with(":embedContent") {
        json_response(
            200,
            json!({"embedding": {"values": [0.25, 0.5]}, "usageMetadata": {"promptTokenCount": 12}}),
        )
    } else if path.ends_with(":batchEmbedContents") {
        json_response(
            200,
            json!({"embeddings": [{"values": [0.25]}, {"values": [0.5]}],
                   "usageMetadata": {"promptTokenCount": 30}}),
        )
    } else {
        let answer = json!({"candidates": [{"content": {"parts": [{"text": "fixture"}]}, "finishReason": "STOP"}],
                   "usageMetadata": {"promptTokenCount": 3, "candidatesTokenCount": 1}});
        if path.ends_with(":streamGenerateContent") {
            return hyper::Response::builder()
                .header("content-type", "text/event-stream")
                .body(replay::full(format!("data: {answer}\n\n")))
                .unwrap();
        }
        json_response(200, answer)
    }
}

#[tokio::test]
async fn gemini_embeddings_pass_a_chat_list_are_priced_by_tokens_and_listed_as_declared() {
    let upstream = Upstream::new(gemini_answer).await;
    let f = Agy::new().await;
    let id = f.save(&upstream.url(""), json!({}));
    // The provider's own list is read once: what it declared stays known.
    let listed = f.gateway.list_models(&id, true).await.unwrap();
    assert_eq!(
        listed.models,
        ["gemini-chat-fixture", "gemini-undeclared-fixture"]
    );
    assert_eq!(
        listed.methods["gemini-embedding-fixture"],
        ["embedContent", "countTextTokens"]
    );
    assert!(!listed.methods.contains_key("gemini-undeclared-fixture"));
    f.edit(Edit::ModelsProvider {
        id,
        allowed_models: Some(vec!["gemini-chat-fixture".into()]),
    });
    price(
        &f,
        &[(
            "gemini-embedding-fixture",
            json!({"input_cost_per_token": "0.001", "output_cost_per_token": "0.002"}),
        )],
    );
    f.start().await;

    // Antigravity is shown the chat models as they generate, and the models
    // that only embed after them.
    let list = f
        .send(
            reqwest::Method::GET,
            "/v1beta/models?pageSize=1000",
            &[],
            None,
        )
        .await
        .json::<Value>()
        .await
        .unwrap();
    let entries: Vec<_> = list["models"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| {
            (
                m["name"].as_str().unwrap(),
                m["supportedGenerationMethods"].clone(),
            )
        })
        .collect();
    assert_eq!(
        entries,
        [
            (
                "models/gemini-chat-fixture",
                json!(["generateContent", "countTokens", "createCachedContent"])
            ),
            (
                "models/gemini-embedding-fixture",
                json!(["embedContent", "countTextTokens"])
            ),
        ]
    );

    let one = json!({"content": {"parts": [{"text": "fixture"}]}});
    let response = f
        .post(
            "/v1beta/models/gemini-embedding-fixture:embedContent",
            one.clone(),
        )
        .await;
    assert_eq!(response.status(), 200);
    assert_eq!(
        response.json::<Value>().await.unwrap()["embedding"]["values"],
        json!([0.25, 0.5])
    );
    let many = json!({"requests": [
        {"model": "models/gemini-embedding-fixture", "content": {"parts": [{"text": "a"}]}},
        {"model": "models/gemini-embedding-fixture", "content": {"parts": [{"text": "b"}]}}
    ]});
    let response = f
        .post(
            "/v1/models/gemini-embedding-fixture:batchEmbedContents",
            many.clone(),
        )
        .await;
    assert_eq!(response.status(), 200);
    let _ = response.bytes().await;

    let seen = upstream.seen();
    let calls: Vec<_> = seen.iter().skip(1).map(|s| s.uri.as_str()).collect();
    assert_eq!(
        calls,
        [
            "/v1beta/models/gemini-embedding-fixture:embedContent",
            "/v1/models/gemini-embedding-fixture:batchEmbedContents"
        ]
    );
    assert_eq!(seen[1].json(), one);
    assert_eq!(seen[2].json(), many);
    assert_eq!(seen[1].headers["x-goog-api-key"], format!("{KEY}-0"));

    let rows = recorded(&f.usage, 2).await;
    let mut costs: Vec<_> = rows
        .iter()
        .map(|row| {
            let attempt = &row.attempts[0];
            assert_eq!(attempt.operation, Operation::Embedding);
            assert_eq!(
                attempt.requested_model.as_deref(),
                Some("gemini-embedding-fixture")
            );
            assert_eq!(attempt.tokens.output, Some(0));
            attempt.price.as_ref().unwrap().cost.clone()
        })
        .collect();
    costs.sort();
    // 12 and 30 tokens at 0.001.
    assert_eq!(costs, ["0.012", "0.03"]);
    f.stop().await;
}

#[tokio::test]
async fn a_provider_set_not_to_embed_is_not_asked_to_and_pi_embeds_through_gemini_s() {
    let refusing = Upstream::new(gemini_answer).await;
    let embedding = Upstream::new(gemini_answer).await;
    let f = Agy::new().await;
    f.save(
        &refusing.url(""),
        json!({"abilities": {"embeddings": "off"}}),
    );
    f.save(&embedding.url(""), json!({}));
    f.start().await;
    let response = f
        .post(
            "/v1beta/models/gemini-embedding-fixture:embedContent",
            json!({"content": {"parts": [{"text": "fixture"}]}}),
        )
        .await;
    assert_eq!(response.status(), 200);
    let _ = response.bytes().await;
    assert!(refusing.seen().is_empty());
    assert_eq!(embedding.seen().len(), 1);
    // A generation still goes to the first.
    let response = f
        .post(
            "/v1beta/models/gemini-chat-fixture:generateContent",
            json!({"contents": [{"parts": [{"text": "fixture"}]}]}),
        )
        .await;
    assert_eq!(response.status(), 200);
    let _ = response.bytes().await;
    assert_eq!(refusing.seen().len(), 1);
    f.stop().await;

    // pi's Gemini provider is asked to embed under Gemini's version, and
    // its OpenAI providers never are.
    let gemini = Upstream::new(gemini_answer).await;
    let openai = Upstream::new(|_| json_response(200, json!({}))).await;
    let dir = tempfile::tempdir().unwrap();
    let root = Gateway::new(dir.path().join("data")).unwrap();
    let pi = root.pi_companion(dir.path().join("data/pi")).unwrap();
    root.set_listener_port(settings().await.port, &root.listener_view().revision)
        .unwrap();
    let home = dir.path().join("pi-home");
    for (protocol, base) in [
        ("responses", openai.url("/v1")),
        ("gemini_native", gemini.url("")),
    ] {
        let edit = json!({"op": "savePiProvider", "baseUrl": base, "token": KEY,
            "name": protocol, "protocol": protocol});
        pi.edit(
            serde_json::from_value(edit).unwrap(),
            &pi.view().revision,
            &home,
        )
        .unwrap();
    }
    pi.start(&pi.view().revision, &home).await.unwrap();
    let response = send(
        &pi,
        reqwest::Method::POST,
        "/v1beta/models/gemini-embedding-fixture:batchEmbedContents",
        &[],
        Some((
            "application/json",
            json!({"requests": []}).to_string().into_bytes(),
        )),
    )
    .await;
    assert_eq!(response.status(), 200);
    let _ = response.bytes().await;
    assert_eq!(
        gemini.seen()[0].uri,
        "/v1beta/models/gemini-embedding-fixture:batchEmbedContents"
    );
    assert!(openai.seen().is_empty());
    pi.stop().await.unwrap();
}

/// An RFC 3339 time `seconds` from now.
fn at(seconds: i64) -> String {
    (chrono::Utc::now() + chrono::Duration::seconds(seconds)).to_rfc3339()
}

/// A Gemini provider that keeps files and cached contents, named after `tag`.
/// An upload starts at an address of another host, as the Gemini API's do;
/// a file asked for alone is said to have expired, and a cached content
/// lives as long as `cache_life` says.
fn keeping_answer(
    tag: &'static str,
    cache_life: Arc<Mutex<i64>>,
) -> impl Fn(&Sent) -> hyper::Response<WireBody> + Send + Sync + 'static {
    let uploads = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    move |sent| {
        let path = sent.uri.split('?').next().unwrap();
        let command = sent
            .headers
            .get("x-goog-upload-command")
            .map(|v| v.to_str().unwrap().to_owned())
            .unwrap_or_default();
        let file = |name: &str, expires: String| {
            json!({"name": name, "uri": format!("https://generativelanguage.example.invalid/v1beta/{name}"),
                   "expirationTime": expires, "state": "ACTIVE"})
        };
        if path == "/upload/v1beta/files" && command == "start" {
            let n = uploads.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            return hyper::Response::builder()
                .header(
                    "x-goog-upload-url",
                    format!("https://upload.example.invalid/upload/v1beta/files?upload_id={tag}-{n}&upload_protocol=resumable"),
                )
                .header("x-goog-upload-control-url", "https://upload.example.invalid/control")
                .header("x-goog-upload-status", "active")
                .body(replay::empty())
                .unwrap();
        }
        if path == "/upload/v1beta/files" {
            // The bytes, or a whole upload in one request.
            let name = sent
                .uri
                .split("upload_id=")
                .nth(1)
                .map(|rest| rest.split('&').next().unwrap().to_owned())
                .unwrap_or_else(|| format!("{tag}-whole"));
            return json_response(
                200,
                json!({"file": file(&format!("files/{name}"), at(3600))}),
            );
        }
        if let Some(name) = path.strip_prefix("/v1beta/") {
            if name.starts_with("files/") && sent.method == "GET" {
                return json_response(200, file(name, at(-60)));
            }
            if name.starts_with("cachedContents") && sent.method != "DELETE" {
                let name = if sent.method == "POST" {
                    format!("cachedContents/{tag}-cache")
                } else {
                    name.to_owned()
                };
                return json_response(
                    200,
                    json!({"name": name, "model": "models/gemini-chat-fixture",
                           "expireTime": at(*cache_life.lock()),
                           "usageMetadata": {"totalTokenCount": 10}}),
                );
            }
            if name == "files" || name == "cachedContents" || sent.method == "DELETE" {
                return json_response(200, json!({}));
            }
        }
        gemini_answer(sent)
    }
}

/// A generation that names `parts` among its contents, and `cache` if any.
fn naming(parts: Value, cache: Option<&str>) -> Value {
    let mut body = json!({"contents": [{"role": "user", "parts": parts}]});
    if let Some(cache) = cache {
        body["cachedContent"] = cache.into();
    }
    body
}

/// The paths each of `upstreams` was sent, in order.
fn paths(upstreams: &[&Upstream]) -> Vec<Vec<String>> {
    upstreams
        .iter()
        .map(|u| {
            u.seen()
                .iter()
                .map(|s| format!("{} {}", s.method, s.uri))
                .collect()
        })
        .collect()
}

async fn refused(response: reqwest::Response) -> String {
    assert_eq!(response.status(), 400);
    let body = response.json::<Value>().await.unwrap();
    assert_eq!(body["error"]["code"], "RESOURCE_UNAVAILABLE", "{body}");
    body["error"]["message"].as_str().unwrap().to_owned()
}

#[tokio::test]
async fn an_upload_goes_on_at_vela_and_its_file_stays_at_the_provider_and_address_it_was_made_at() {
    let life = Arc::new(Mutex::new(3600));
    let a1 = Upstream::new(keeping_answer("a1", life.clone())).await;
    let a2 = Upstream::new(keeping_answer("a2", life.clone())).await;
    let b = Upstream::new(keeping_answer("b", life.clone())).await;
    let f = Agy::new().await;
    let p1 = f.save(&a1.url(""), json!({}));
    let p2 = f.save(&b.url(""), json!({}));
    f.edit(Edit::EndpointsProvider {
        id: p1.clone(),
        base_urls: vec![a2.url("")],
    });
    f.start().await;
    let port = f.gateway.view().listener.port;

    // The upload starts at the first provider, which gives an address for
    // its bytes; the client is given one of Vela's for it.
    let response = f
        .send(
            reqwest::Method::POST,
            "/upload/v1beta/files",
            &[
                ("x-goog-upload-protocol", "resumable"),
                ("x-goog-upload-command", "start"),
                ("x-goog-upload-header-content-length", "7"),
                ("x-goog-upload-header-content-type", "video/mp4"),
            ],
            Some((
                "application/json",
                json!({"file": {"display_name": "fixture"}})
                    .to_string()
                    .into_bytes(),
            )),
        )
        .await;
    assert_eq!(response.status(), 200);
    let given = response.headers()["x-goog-upload-url"]
        .to_str()
        .unwrap()
        .to_owned();
    assert!(!response.headers().contains_key("x-goog-upload-control-url"));
    let prefix = format!("http://127.0.0.1:{port}/upload/v1beta/files?vela_upload=");
    assert!(given.starts_with(&prefix), "{given}");
    assert!(!given.contains("upload_id"));
    let _ = response.bytes().await;

    // Whatever the queue and the provider's address are now, the bytes go
    // where the upload started, with that provider's key.
    f.edit(Edit::Reorder {
        ids: vec![p2.clone(), p1.clone()],
    });
    let second = f.gateway.0.inner.lock().store.provider_endpoints[&p1][0].clone();
    assert!(second.starts_with(&a2.url("")), "{second}");
    f.edit(Edit::SwapEndpoint {
        id: p1.clone(),
        base_url: second,
    });
    let upload = &given[format!("http://127.0.0.1:{port}").len()..];
    let response = f
        .send(
            reqwest::Method::PUT,
            upload,
            &[
                ("x-goog-upload-command", "upload, finalize"),
                ("x-goog-upload-offset", "0"),
            ],
            Some(("video/mp4", b"fixture".to_vec())),
        )
        .await;
    assert_eq!(response.status(), 200);
    let uploaded = response.json::<Value>().await.unwrap();
    assert_eq!(uploaded["file"]["name"], "files/a1-0");
    let sent = a1.seen().last().unwrap().clone();
    assert_eq!(
        sent.uri,
        "/upload/v1beta/files?upload_id=a1-0&upload_protocol=resumable"
    );
    assert_eq!(sent.body, b"fixture".as_slice());
    assert_eq!(sent.headers["x-goog-api-key"], format!("{KEY}-0"));
    // An upload goes on once: its address is no more.
    refused(
        f.send(
            reqwest::Method::PUT,
            upload,
            &[],
            Some(("video/mp4", b"x".to_vec())),
        )
        .await,
    )
    .await;
    refused(
        f.send(
            reqwest::Method::PUT,
            "/upload/v1beta/files?vela_upload=unknown",
            &[],
            Some(("video/mp4", b"x".to_vec())),
        )
        .await,
    )
    .await;

    // A generation naming the file goes where it is, by its address or
    // its name; one naming nothing goes to the head of the queue.
    let uri = uploaded["file"]["uri"].as_str().unwrap();
    for named in [uri, "files/a1-0"] {
        let response = f
            .post(
                "/v1beta/models/gemini-chat-fixture:generateContent",
                naming(
                    json!([{"text": "fixture"}, {"fileData": {"mimeType": "video/mp4", "fileUri": named}}]),
                    None,
                ),
            )
            .await;
        assert_eq!(response.status(), 200, "{named}");
        let _ = response.bytes().await;
    }
    // Snake case is Gemini's too, and an address of a page is no file.
    let response = f
        .post(
            "/v1beta/models/gemini-chat-fixture:streamGenerateContent?alt=sse",
            json!({"contents": [{"parts": [{"file_data": {"file_uri": uri}}]}]}),
        )
        .await;
    assert_eq!(response.status(), 200);
    let _ = response.bytes().await;
    let response = f
        .post(
            "/v1beta/models/gemini-chat-fixture:generateContent",
            naming(
                json!([{"fileData": {"fileUri": "https://www.example.invalid/watch?v=fixture"}}]),
                None,
            ),
        )
        .await;
    assert_eq!(response.status(), 200);
    let _ = response.bytes().await;
    // The file asked for alone goes where it is too; its answer says it has
    // expired, and from then on it is not known.
    let response = f
        .send(reqwest::Method::GET, "/v1beta/files/a1-0", &[], None)
        .await;
    assert_eq!(response.status(), 200);
    let _ = response.bytes().await;
    assert_eq!(
        refused(
            f.post(
                "/v1beta/models/gemini-chat-fixture:generateContent",
                naming(json!([{"fileData": {"fileUri": uri}}]), None),
            )
            .await
        )
        .await,
        "No one provider in use keeps every file this request names; upload them again."
    );
    refused(
        f.send(reqwest::Method::GET, "/v1beta/files/never-made", &[], None)
            .await,
    )
    .await;
    assert_eq!(
        paths(&[&a1, &a2, &b]),
        [
            vec![
                "POST /upload/v1beta/files".to_owned(),
                "PUT /upload/v1beta/files?upload_id=a1-0&upload_protocol=resumable".into(),
                "POST /v1beta/models/gemini-chat-fixture:generateContent".into(),
                "POST /v1beta/models/gemini-chat-fixture:generateContent".into(),
                "POST /v1beta/models/gemini-chat-fixture:streamGenerateContent?alt=sse".into(),
                "GET /v1beta/files/a1-0".into(),
            ],
            vec![],
            vec!["POST /v1beta/models/gemini-chat-fixture:generateContent".to_owned()],
        ]
    );

    // A file uploaded in one request is the provider's it went to; a list
    // is of the head of the queue. Deleted, the file is not known.
    let response = f
        .send(
            reqwest::Method::POST,
            "/upload/v1beta/files",
            &[("x-goog-upload-protocol", "multipart")],
            Some((
                "multipart/related; boundary=fixture",
                b"--fixture--".to_vec(),
            )),
        )
        .await;
    assert_eq!(
        response.json::<Value>().await.unwrap()["file"]["name"],
        "files/b-whole"
    );
    for (method, path) in [
        (reqwest::Method::GET, "/v1beta/files?pageSize=10"),
        (reqwest::Method::DELETE, "/v1beta/files/b-whole"),
    ] {
        let response = f.send(method, path, &[], None).await;
        assert_eq!(response.status(), 200, "{path}");
        let _ = response.bytes().await;
    }
    refused(
        f.send(reqwest::Method::DELETE, "/v1beta/files/b-whole", &[], None)
            .await,
    )
    .await;
    assert_eq!(
        paths(&[&b])[0][1..],
        [
            "POST /upload/v1beta/files",
            "GET /v1beta/files?pageSize=10",
            "DELETE /v1beta/files/b-whole"
        ]
    );

    // Out of the queue, the provider keeps what it has for nobody here.
    let response = f
        .send(
            reqwest::Method::POST,
            "/upload/v1beta/files",
            &[("x-goog-upload-protocol", "multipart")],
            Some((
                "multipart/related; boundary=fixture",
                b"--fixture--".to_vec(),
            )),
        )
        .await;
    assert_eq!(response.status(), 200);
    let _ = response.bytes().await;
    f.edit(Edit::QueueProvider {
        id: p2.clone(),
        queued: false,
    });
    refused(
        f.post(
            "/v1beta/models/gemini-chat-fixture:generateContent",
            naming(json!([{"fileData": {"fileUri": "files/b-whole"}}]), None),
        )
        .await,
    )
    .await;
    assert_eq!(b.seen().len(), 5);
    f.stop().await;
}

#[tokio::test]
async fn a_cached_content_stays_with_its_provider_until_it_expires_and_one_request_names_one_provider_s(
) {
    let life = Arc::new(Mutex::new(3600));
    let a = Upstream::new(keeping_answer("a", life.clone())).await;
    let b = Upstream::new(keeping_answer("b", life.clone())).await;
    let f = Agy::new().await;
    // The first provider keeps no cached contents, and files as any.
    f.save(&a.url(""), json!({"abilities": {"cached_contents": "off"}}));
    f.save(&b.url(""), json!({}));
    f.start().await;
    let made = f
        .post(
            "/v1beta/cachedContents",
            json!({"model": "models/gemini-chat-fixture", "ttl": "3600s",
                   "contents": [{"role": "user", "parts": [{"text": "fixture"}]}]}),
        )
        .await;
    assert_eq!(made.status(), 200);
    assert_eq!(
        made.json::<Value>().await.unwrap()["name"],
        "cachedContents/b-cache"
    );
    let generate = |cache: Option<&'static str>, parts: Value| {
        f.post(
            "/v1beta/models/gemini-chat-fixture:generateContent",
            naming(parts, cache),
        )
    };
    for cache in [Some("cachedContents/b-cache"), None] {
        let response = generate(cache, json!([{"text": "fixture"}])).await;
        assert_eq!(response.status(), 200);
        let _ = response.bytes().await;
    }
    // A file at the first provider and a cache at the second are no one
    // provider's.
    let response = f
        .send(
            reqwest::Method::POST,
            "/upload/v1beta/files",
            &[("x-goog-upload-protocol", "multipart")],
            Some((
                "multipart/related; boundary=fixture",
                b"--fixture--".to_vec(),
            )),
        )
        .await;
    assert_eq!(
        response.json::<Value>().await.unwrap()["file"]["name"],
        "files/a-whole"
    );
    let message = refused(
        generate(
            Some("cachedContents/b-cache"),
            json!([{"fileData": {"fileUri": "files/a-whole"}}]),
        )
        .await,
    )
    .await;
    assert_eq!(
        message,
        "No one provider in use keeps every file this request names; upload them again."
    );

    // Renewed to a time gone by, it is gone; renewed ahead, it lives on.
    *life.lock() = -60;
    let response = f
        .send(
            reqwest::Method::PATCH,
            "/v1beta/cachedContents/b-cache?updateMask=ttl",
            &[],
            Some((
                "application/json",
                json!({"ttl": "1s"}).to_string().into_bytes(),
            )),
        )
        .await;
    assert_eq!(response.status(), 200);
    let _ = response.bytes().await;
    refused(generate(Some("cachedContents/b-cache"), json!([{"text": "x"}])).await).await;
    *life.lock() = 1;
    let made = f
        .post(
            "/v1beta/cachedContents",
            json!({"model": "models/gemini-chat-fixture"}),
        )
        .await;
    assert_eq!(made.status(), 200);
    let _ = made.bytes().await;
    *life.lock() = 3600;
    let response = f
        .send(
            reqwest::Method::PATCH,
            "/v1beta/cachedContents/b-cache",
            &[],
            Some((
                "application/json",
                json!({"ttl": "3600s"}).to_string().into_bytes(),
            )),
        )
        .await;
    assert_eq!(response.status(), 200);
    let _ = response.bytes().await;
    tokio::time::sleep(Duration::from_millis(1500)).await;
    for (method, path) in [
        (reqwest::Method::GET, "/v1beta/cachedContents/b-cache"),
        (reqwest::Method::GET, "/v1beta/cachedContents"),
        (reqwest::Method::DELETE, "/v1beta/cachedContents/b-cache"),
    ] {
        let response = f.send(method, path, &[], None).await;
        assert_eq!(response.status(), 200, "{path}");
        let _ = response.bytes().await;
    }
    refused(
        f.send(
            reqwest::Method::GET,
            "/v1beta/cachedContents/b-cache",
            &[],
            None,
        )
        .await,
    )
    .await;
    assert_eq!(
        paths(&[&a, &b]),
        [
            vec![
                "POST /v1beta/models/gemini-chat-fixture:generateContent".to_owned(),
                "POST /upload/v1beta/files".into(),
            ],
            vec![
                "POST /v1beta/cachedContents".to_owned(),
                "POST /v1beta/models/gemini-chat-fixture:generateContent".into(),
                "PATCH /v1beta/cachedContents/b-cache?updateMask=ttl".into(),
                "POST /v1beta/cachedContents".into(),
                "PATCH /v1beta/cachedContents/b-cache".into(),
                "GET /v1beta/cachedContents/b-cache".into(),
                "GET /v1beta/cachedContents".into(),
                "DELETE /v1beta/cachedContents/b-cache".into(),
            ],
        ]
    );
    // The cached content was kept in the client's own data, and what an
    // upload went on at was not.
    let kept = std::fs::read_to_string(f.gateway.0.data.join("resources.json")).unwrap();
    assert!(
        kept.contains("files/a-whole") && !kept.contains("b-cache"),
        "{kept}"
    );
    assert!(!kept.contains("127.0.0.1"));
    f.stop().await;
}

#[tokio::test]
async fn what_is_kept_but_could_not_be_written_down_is_said_on_the_gateway_s_page() {
    let a = Upstream::new(keeping_answer("a", Arc::new(Mutex::new(3600)))).await;
    let f = Agy::new().await;
    f.save(&a.url(""), json!({}));
    f.start().await;
    // Nothing can be written where the record of what is kept goes.
    std::fs::create_dir_all(f.gateway.0.data.join("resources.json")).unwrap();
    let made = f
        .post(
            "/v1beta/cachedContents",
            json!({"model": "models/gemini-chat-fixture"}),
        )
        .await;
    assert_eq!(made.status(), 200);
    let _ = made.bytes().await;
    // It is kept for this run all the same.
    let response = f
        .post(
            "/v1beta/models/gemini-chat-fixture:generateContent",
            naming(json!([{"text": "fixture"}]), Some("cachedContents/a-cache")),
        )
        .await;
    assert_eq!(response.status(), 200);
    let _ = response.bytes().await;
    let error = f.gateway.view().error;
    assert!(
        error
            .as_deref()
            .is_some_and(|e| e.starts_with("资源归属记录保存失败")),
        "{error:?}"
    );
    f.stop().await;
}

#[tokio::test]
async fn a_cache_endpoint_missing_is_learned_without_the_files_the_cache_names() {
    let keeping = keeping_answer("a", Arc::new(Mutex::new(3600)));
    // A router's own page for cached contents; files are kept as any.
    let a = Upstream::new(move |sent| {
        if sent.method == "POST" && sent.uri.split('?').next() == Some("/v1beta/cachedContents") {
            hyper::Response::builder()
                .status(404)
                .header("content-type", "text/plain")
                .body(replay::full("404 page not found"))
                .unwrap()
        } else {
            keeping(sent)
        }
    })
    .await;
    let f = Agy::new().await;
    let id = f.save(&a.url(""), json!({}));
    f.start().await;
    let response = f
        .send(
            reqwest::Method::POST,
            "/upload/v1beta/files",
            &[("x-goog-upload-protocol", "multipart")],
            Some((
                "multipart/related; boundary=fixture",
                b"--fixture--".to_vec(),
            )),
        )
        .await;
    assert_eq!(
        response.json::<Value>().await.unwrap()["file"]["name"],
        "files/a-whole"
    );
    let made = f
        .post(
            "/v1beta/cachedContents",
            json!({"model": "models/gemini-chat-fixture",
                   "contents": [{"role": "user", "parts": [{"fileData": {"fileUri": "files/a-whole"}}]}]}),
        )
        .await;
    assert_eq!(made.status(), 503);
    let _ = made.bytes().await;
    let learned = |ability| {
        f.gateway
            .view()
            .providers
            .into_iter()
            .find(|p| p.id == id)
            .unwrap()
            .abilities[&ability]
            .learned_unsupported_until
    };
    assert!(learned(super::model::Ability::CachedContents).is_some());
    assert_eq!(learned(super::model::Ability::Files), None);
    // The file it named is still asked for where it is.
    let response = f
        .send(reqwest::Method::GET, "/v1beta/files/a-whole", &[], None)
        .await;
    assert_eq!(response.status(), 200);
    let _ = response.bytes().await;
    assert_eq!(
        paths(&[&a]),
        [vec![
            "POST /upload/v1beta/files".to_owned(),
            "POST /v1beta/cachedContents".into(),
            "GET /v1beta/files/a-whole".into(),
        ]]
    );
    f.stop().await;
}

#[tokio::test]
async fn pi_uploads_through_its_gemini_provider_and_names_the_file_there() {
    let life = Arc::new(Mutex::new(3600));
    let gemini = Upstream::new(keeping_answer("g", life)).await;
    let openai = Upstream::new(|_| json_response(200, json!({}))).await;
    let dir = tempfile::tempdir().unwrap();
    let root = Gateway::new(dir.path().join("data")).unwrap();
    let pi = root.pi_companion(dir.path().join("data/pi")).unwrap();
    root.set_listener_port(settings().await.port, &root.listener_view().revision)
        .unwrap();
    let home = dir.path().join("pi-home");
    for (protocol, base) in [
        ("responses", openai.url("/v1")),
        ("gemini_native", gemini.url("/v1beta")),
    ] {
        let edit = json!({"op": "savePiProvider", "baseUrl": base, "token": KEY,
            "name": protocol, "protocol": protocol});
        pi.edit(
            serde_json::from_value(edit).unwrap(),
            &pi.view().revision,
            &home,
        )
        .unwrap();
    }
    pi.start(&pi.view().revision, &home).await.unwrap();
    let response = send(
        &pi,
        reqwest::Method::POST,
        "/upload/v1beta/files",
        &[
            ("x-goog-upload-protocol", "resumable"),
            ("x-goog-upload-command", "start"),
        ],
        Some(("application/json", b"{}".to_vec())),
    )
    .await;
    let given = response.headers()["x-goog-upload-url"]
        .to_str()
        .unwrap()
        .to_owned();
    let _ = response.bytes().await;
    let path = &given[given.find("/upload/").unwrap()..];
    let response = send(
        &pi,
        reqwest::Method::PUT,
        path,
        &[("x-goog-upload-command", "upload, finalize")],
        Some(("video/mp4", b"fixture".to_vec())),
    )
    .await;
    let uri = response.json::<Value>().await.unwrap()["file"]["uri"]
        .as_str()
        .unwrap()
        .to_owned();
    for (method, path, body) in [
        (
            reqwest::Method::POST,
            "/v1beta/models/gemini-chat-fixture:generateContent",
            Some(naming(json!([{"fileData": {"fileUri": uri}}]), None)),
        ),
        (reqwest::Method::GET, "/v1beta/files/g-0", None),
    ] {
        let body = body.map(|body| ("application/json", body.to_string().into_bytes()));
        let response = send(&pi, method, path, &[], body).await;
        assert_eq!(response.status(), 200, "{path}");
        let _ = response.bytes().await;
    }
    assert_eq!(
        paths(&[&gemini])[0],
        [
            // The address keeps one version, the one the upload names.
            "POST /upload/v1beta/files",
            "PUT /upload/v1beta/files?upload_id=g-0&upload_protocol=resumable",
            "POST /v1beta/models/gemini-chat-fixture:generateContent",
            "GET /v1beta/files/g-0",
        ]
    );
    assert!(openai.seen().is_empty());
    pi.stop().await.unwrap();
}
