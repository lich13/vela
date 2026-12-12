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
    tokio::time::timeout(WAIT, request.send())
        .await
        .unwrap()
        .unwrap()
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
