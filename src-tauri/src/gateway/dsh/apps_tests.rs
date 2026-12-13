//! DeepSeek's endpoints beside its models as DSH asks for them through the
//! shared listener: OCR, ASR and TTS, its files, and the documents it parses
//! as they are uploaded. Upstreams are loopback fixtures.
use super::*;
use crate::gateway::{account::tests::sign_in_dsh, resources::Kind};
use crate::usage::model::{Filter, Operation, Record};
use bytes::Bytes;
use http_body_util::StreamBody;
use hyper::body::Frame;
use std::sync::atomic::{AtomicUsize, Ordering};
use tokio::sync::Notify;

const OCR: &str = "/v1/tools/ocr";
const ASR: &str = "/v1/tools/asr";
const TTS: &str = "/v1/tools/tts";
const BOUNDARY: &str = "fixture-boundary";
const MULTIPART: &str = "multipart/form-data; boundary=fixture-boundary";
/// The bytes of a WAV head and samples, none of them text.
const AUDIO: &[u8] = &[0x52, 0x49, 0x46, 0x46, 0x00, 0xff, 0x10, 0x80];
const SPEECH: &[u8] = r#"{"text":"你好 world","voice_id":"stella","format":"wav"}"#.as_bytes();
const READ: &[u8] = br#"{"id":"ocr-fixture","object":"ocr.result","created":1762790000,"purpose":"text_recognition","page_count":2,"pages":[{"index":0,"text":"one","finish_reason":"stop"},{"index":1,"text":"two","finish_reason":"stop"}],"usage":{"input_tokens":1536,"output_tokens":412,"total_tokens":1948}}"#;
const FAILED: &[u8] = br#"{"error":{"message":"OCR did not finish in time","type":"gateway_timeout_error","param":null,"code":"gateway_timeout_error"}}"#;

/// A form of `fields`, in their order; the one named `file` is a file.
fn multipart(fields: &[(&str, &[u8])]) -> Vec<u8> {
    let mut body = Vec::new();
    for (name, value) in fields {
        let filename = if *name == "file" {
            "; filename=\"fixture.pdf\""
        } else {
            ""
        };
        body.extend_from_slice(
            format!(
                "--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"{name}\"{filename}\r\n\r\n"
            )
            .as_bytes(),
        );
        body.extend_from_slice(value);
        body.extend_from_slice(b"\r\n");
    }
    body.extend_from_slice(format!("--{BOUNDARY}--\r\n").as_bytes());
    body
}
fn upload(purpose: &str) -> Vec<u8> {
    multipart(&[("purpose", purpose.as_bytes()), ("file", b"%PDF-fixture")])
}

/// What a provider was asked.
#[derive(Clone, Debug, PartialEq)]
struct Asked {
    provider: usize,
    method: String,
    path: String,
    authorization: Option<String>,
    token: Option<String>,
    body: Vec<u8>,
}
struct Vendors {
    servers: Vec<crate::gateway::grok_protocol_tests::LoopbackServer>,
    asked: Arc<Mutex<Vec<Asked>>>,
}
impl Vendors {
    /// `count` providers, each answering as `answer` says.
    async fn new<F>(count: usize, answer: F) -> Self
    where
        F: Fn(&Asked) -> Response<replay::WireBody> + Clone + Send + Sync + 'static,
    {
        let asked = Arc::new(Mutex::new(Vec::new()));
        let mut servers = vec![];
        for provider in 0..count {
            let (asked, answer) = (asked.clone(), answer.clone());
            servers.push(
                server(move |request| {
                    let (asked, answer) = (asked.clone(), answer.clone());
                    async move {
                        let (parts, body) = request.into_parts();
                        let header = |name: &str| {
                            parts
                                .headers
                                .get(name)
                                .and_then(|v| v.to_str().ok())
                                .map(str::to_owned)
                        };
                        let seen = Asked {
                            provider,
                            method: parts.method.to_string(),
                            path: parts.uri.path().to_owned(),
                            authorization: header("authorization"),
                            token: header("x-dsh-auth-token"),
                            body: body.collect().await.unwrap().to_bytes().to_vec(),
                        };
                        asked.lock().push(seen.clone());
                        let mut response = answer(&seen);
                        if let Some(ms) = response
                            .headers_mut()
                            .remove(LATER)
                            .and_then(|v| v.to_str().ok()?.parse().ok())
                        {
                            tokio::time::sleep(Duration::from_millis(ms)).await;
                        }
                        response
                    }
                })
                .await,
            );
        }
        Self { servers, asked }
    }
    fn bases(&self) -> Vec<String> {
        self.servers.iter().map(|s| s.url("/v1")).collect()
    }
    /// Who was asked for what, in order.
    fn asked(&self) -> Vec<(usize, String, String)> {
        self.asked
            .lock()
            .iter()
            .map(|a| (a.provider, a.method.clone(), a.path.clone()))
            .collect()
    }
}
/// The header an answer of the fixture's says how long it is held back in.
const LATER: &str = "x-fixture-later-ms";
fn later(ms: u64, mut response: Response<replay::WireBody>) -> Response<replay::WireBody> {
    response
        .headers_mut()
        .insert(LATER, ms.to_string().parse().unwrap());
    response
}
fn asked(provider: usize, method: &str, path: &str) -> (usize, String, String) {
    (provider, method.into(), path.into())
}
fn json(status: u16, body: impl Into<Vec<u8>>) -> Response<replay::WireBody> {
    Response::builder()
        .status(status)
        .header("content-type", "application/json")
        .body(replay::full(body.into()))
        .unwrap()
}
/// A step of an answer sent as it goes.
#[derive(Clone)]
enum Step {
    Data(&'static [u8]),
    /// Waits for the test to say go on.
    Gate(Arc<Notify>),
    /// Waits as long, in milliseconds.
    Pause(u64),
    /// The connection is cut.
    Cut,
}
fn streamed(content_type: &str, steps: Vec<Step>) -> Response<replay::WireBody> {
    let body = StreamBody::new(async_stream::try_stream! {
        for step in steps {
            match step {
                Step::Data(bytes) => {
                    yield Frame::data(Bytes::from_static(bytes));
                }
                Step::Gate(gate) => gate.notified().await,
                Step::Pause(ms) => tokio::time::sleep(Duration::from_millis(ms)).await,
                Step::Cut => Err(std::io::Error::other("fixture cut off"))?,
            }
        }
    });
    Response::builder()
        .header("content-type", content_type)
        .body(body.boxed_unsync())
        .unwrap()
}
fn file(id: &str, extra: Value) -> Vec<u8> {
    let mut file = json!({
        "id": id, "object": "file", "bytes": 12, "created_at": 1762790000,
        "filename": "fixture.pdf", "purpose": "user_data"
    });
    for (key, value) in extra.as_object().unwrap() {
        file[key] = value.clone();
    }
    serde_json::to_vec(&file).unwrap()
}

impl Fixture {
    async fn ask(
        &self,
        method: reqwest::Method,
        path: &str,
        content_type: &str,
        body: &[u8],
    ) -> reqwest::Response {
        let token = self.gateway.0.inner.lock().store.local_token.clone();
        reqwest::Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(8))
            .build()
            .unwrap()
            .request(
                method,
                format!(
                    "http://127.0.0.1:{}{path}",
                    self.gateway.listener_view().port
                ),
            )
            .bearer_auth(token)
            .header("content-type", content_type)
            .body(body.to_vec())
            .send()
            .await
            .unwrap()
    }
    /// A request answered in full: its status and what came back.
    async fn answered(
        &self,
        method: reqwest::Method,
        path: &str,
        content_type: &str,
        body: &[u8],
    ) -> (u16, Bytes) {
        let response = self.ask(method, path, content_type, body).await;
        let status = response.status().as_u16();
        (status, response.bytes().await.unwrap_or_default())
    }
    /// A conversation that names `files`.
    async fn converse(&self, files: &[&str]) -> u16 {
        let mut content = vec![json!({"type": "text", "text": "fixture"})];
        content.extend(
            files
                .iter()
                .map(|id| json!({"type": "file", "file_id": id})),
        );
        let body = json!({
            "model": models::FLASH,
            "messages": [{"role": "user", "content": content}]
        });
        self.answered(
            reqwest::Method::POST,
            "/v1/chat/completions",
            "application/json",
            &serde_json::to_vec(&body).unwrap(),
        )
        .await
        .0
    }
    fn alter(&self, edit: Edit) -> View {
        self.gateway
            .edit(edit, &self.gateway.view().revision, self.home.path())
            .unwrap()
    }
    /// Failures the test asks for one after the other open no circuit.
    fn forgiving(&self) {
        let mut settings = self.gateway.view().settings;
        settings.failure_threshold = 10;
        settings.transient_failure_threshold = 10;
        self.alter(Edit::Settings { settings });
    }
    /// The provider at `index` set to `abilities`.
    fn set_abilities(&self, index: usize, abilities: Value) {
        let provider = &self.gateway.view().providers[index];
        let form = json!({
            "op": "saveDshProvider", "id": provider.id, "baseUrl": provider.base_url,
            "token": "", "protocol": "chat_completions", "abilities": abilities
        });
        self.alter(serde_json::from_value(form).unwrap());
    }
    /// The requests recorded, once there are `count` of them and each has
    /// ended.
    async fn settled(&self, count: usize) -> Vec<Record> {
        tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                let rows = self
                    .usage
                    .query(|s| Ok(s.logs(&Filter::default())?.rows))
                    .unwrap();
                if rows.len() >= count && rows.iter().all(|row| row.final_attempt().is_some()) {
                    break rows;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("the requests were not recorded")
    }
}
fn of(records: &[Record], operation: Operation) -> Vec<&crate::usage::model::Attempt> {
    records
        .iter()
        .filter_map(Record::final_attempt)
        .filter(|attempt| attempt.operation == operation)
        .collect()
}

#[tokio::test]
async fn ocr_hands_on_its_keepalives_at_once_and_is_charged_by_the_pages_read() {
    let gate = Arc::new(Notify::new());
    let held = gate.clone();
    let vendors = Vendors::new(1, move |asked| match asked.path.as_str() {
        OCR => streamed(
            "application/json",
            vec![
                Step::Data(b"\n"),
                Step::Gate(held.clone()),
                Step::Data(b"\n"),
                Step::Data(READ),
            ],
        ),
        _ => success(),
    })
    .await;
    let fixture = Fixture::new(&vendors.bases(), false).await;
    let form = multipart(&[("purpose", b"text_recognition"), ("file", b"%PDF-fixture")]);
    let mut response = fixture
        .ask(reqwest::Method::POST, OCR, MULTIPART, &form)
        .await;
    assert_eq!(response.status(), 200);
    // The first newline comes while the provider still holds the result.
    let first = tokio::time::timeout(Duration::from_secs(3), response.chunk())
        .await
        .expect("the keepalive was held back")
        .unwrap()
        .unwrap();
    assert_eq!(&first[..], b"\n");
    gate.notify_one();
    let mut rest = Vec::new();
    while let Some(chunk) = response.chunk().await.unwrap() {
        rest.extend_from_slice(&chunk);
    }
    assert_eq!(rest, [b"\n".as_slice(), READ].concat());
    // The form went on as it came, to the provider's own address for OCR.
    let sent = vendors.asked.lock()[0].clone();
    assert_eq!((sent.path.as_str(), sent.body), (OCR, form));
    assert_eq!(
        sent.authorization.as_deref(),
        Some("Bearer fixture-upstream")
    );
    let records = fixture.settled(1).await;
    let attempt = of(&records, Operation::Ocr)[0];
    assert_eq!(attempt.outcome, "success");
    assert_eq!(attempt.tool_use.as_ref().unwrap().pages, Some(2));
    // The tokens it reports are for reference alone.
    assert_eq!(attempt.tokens.total(), None);
    let price = attempt.price.as_ref().unwrap();
    assert_eq!(price.version, "ocr-v1");
    assert_eq!(price.cost, "0.00045");
    assert_eq!(price.rates["cost_per_1000_pages"], "0.225");
    assert_eq!(
        price.basis,
        Some(
            json!({"operation": "ocr", "unit": "page", "quantity": 2, "per": 1000, "cost_per_1000_pages": "0.225"})
        )
    );
    fixture.gateway.stop().await.unwrap();
}

#[tokio::test]
async fn ocr_is_never_sent_twice_and_asr_is_when_nothing_came_back() {
    let calls = Arc::new(AtomicUsize::new(0));
    let count = calls.clone();
    let vendors = Vendors::new(2, move |asked| {
        let call = count.fetch_add(1, Ordering::SeqCst);
        match (asked.provider, asked.path.as_str()) {
            // An error in the result, after the first newline.
            (0, OCR) if call == 0 => streamed(
                "application/json",
                vec![Step::Data(b"\n"), Step::Data(FAILED)],
            ),
            // Cut off once the first newline is on its way.
            (0, OCR) if call == 1 => streamed(
                "application/json",
                vec![Step::Data(b"\n"), Step::Pause(100), Step::Cut],
            ),
            // Nothing comes in time to say whether the request arrived.
            (0, OCR) => later(1500, json(200, READ)),
            (0, ASR) => later(
                1500,
                json(
                    200,
                    br#"{"request_id":"asr-fixture","text":"hi","duration_ms":1000}"#.to_vec(),
                ),
            ),
            (_, ASR) => json(
                200,
                br#"{"request_id":"asr-fixture","text":"hi","duration_ms":1000}"#.to_vec(),
            ),
            _ => json(200, READ),
        }
    })
    .await;
    let fixture = Fixture::new(&vendors.bases(), false).await;
    fixture.forgiving();
    let form = multipart(&[("purpose", b"text_recognition"), ("file", b"%PDF-fixture")]);
    let (status, body) = fixture
        .answered(reqwest::Method::POST, OCR, MULTIPART, &form)
        .await;
    assert_eq!(
        (status, &body[..]),
        (200, [b"\n".as_slice(), FAILED].concat().as_slice())
    );
    // Once the first newline is handed on, the request stays where it is,
    // cut off as it was.
    let response = fixture
        .ask(reqwest::Method::POST, OCR, MULTIPART, &form)
        .await;
    assert_eq!(response.status(), 200);
    assert!(response.bytes().await.is_err());
    // Nothing came, and the provider may be reading the pages all the same.
    let (status, _) = fixture
        .answered(reqwest::Method::POST, OCR, MULTIPART, &form)
        .await;
    assert_eq!(status, 504);
    // Speech written down is asked of the next provider.
    let audio = multipart(&[("file", b"fixture-audio")]);
    let (status, body) = fixture
        .answered(reqwest::Method::POST, ASR, MULTIPART, &audio)
        .await;
    assert_eq!(status, 200, "{body:?}");
    assert_eq!(
        vendors.asked(),
        [
            asked(0, "POST", OCR),
            asked(0, "POST", OCR),
            asked(0, "POST", OCR),
            asked(0, "POST", ASR),
            asked(1, "POST", ASR),
        ]
    );
    let records = fixture.settled(4).await;
    let read = of(&records, Operation::Ocr);
    assert_eq!(read.len(), 3);
    for attempt in read {
        assert_ne!(attempt.outcome, "success");
        assert_eq!(attempt.price, None);
    }
    fixture.gateway.stop().await.unwrap();
}

/// A provider that reads each request to its end and hangs up without a
/// word: its address, and how many requests it took in.
async fn hanging_up() -> (String, Arc<AtomicUsize>) {
    use tokio::io::AsyncReadExt;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}/v1", listener.local_addr().unwrap());
    let taken = Arc::new(AtomicUsize::new(0));
    let count = taken.clone();
    tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            let mut head = Vec::new();
            let mut byte = [0u8; 1];
            while !head.ends_with(b"\r\n\r\n") {
                match stream.read(&mut byte).await {
                    Ok(1) => head.push(byte[0]),
                    _ => break,
                }
            }
            let head = String::from_utf8_lossy(&head).to_ascii_lowercase();
            let length = head
                .lines()
                .find_map(|line| line.strip_prefix("content-length:"))
                .and_then(|value| value.trim().parse::<usize>().ok())
                .unwrap_or(0);
            let mut body = vec![0; length];
            if head.starts_with("post ") && stream.read_exact(&mut body).await.is_ok() {
                count.fetch_add(1, Ordering::SeqCst);
            }
        }
    });
    (base, taken)
}

#[tokio::test]
async fn a_page_cut_off_once_it_may_have_arrived_is_never_sent_again() {
    let vendors = Vendors::new(1, |asked| match asked.path.as_str() {
        ASR => json(
            200,
            br#"{"request_id":"asr-fixture","text":"hi","duration_ms":1000}"#.to_vec(),
        ),
        _ => json(200, READ),
    })
    .await;
    let next = vendors.bases()[0].clone();
    let (cut, taken) = hanging_up().await;
    let form = multipart(&[("purpose", b"text_recognition"), ("file", b"%PDF-fixture")]);
    // Before another provider, alone, and in endless mode: the provider that
    // took the page in has the one attempt, and the client the failure.
    for (bases, endless) in [
        (vec![cut.clone(), next.clone()], false),
        (vec![cut.clone()], false),
        (vec![cut.clone(), next.clone()], true),
    ] {
        let fixture = Fixture::new(&bases, false).await;
        fixture.forgiving();
        if endless {
            endless_settings(&fixture, RetryClass::Normal, None);
        }
        let before = taken.load(Ordering::SeqCst);
        let (status, body) = fixture
            .answered(reqwest::Method::POST, OCR, MULTIPART, &form)
            .await;
        assert_eq!(status, 502, "{bases:?} {endless} {body:?}");
        assert_eq!(
            taken.load(Ordering::SeqCst) - before,
            1,
            "{bases:?} {endless}"
        );
        fixture.gateway.stop().await.unwrap();
    }
    assert!(vendors.asked().is_empty());
    // Speech, which may arrive twice, goes on to the next provider; so does
    // a page that never left, its connection refused.
    let refused = {
        let socket = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}/v1", socket.local_addr().unwrap());
        drop(socket);
        base
    };
    let audio = multipart(&[("file", b"fixture-audio")]);
    for (first, path, body) in [(cut.clone(), ASR, &audio), (refused, OCR, &form)] {
        let fixture = Fixture::new(&[first, next.clone()], false).await;
        fixture.forgiving();
        // Windows takes about two seconds to refuse a connection to a closed
        // loopback port, longer than the fixture's one second for headers:
        // the refusal, not the wait, is what is told here.
        let mut settings = fixture.gateway.view().settings;
        settings.first_byte_seconds = 30;
        fixture.alter(Edit::Settings { settings });
        let (status, answer) = fixture
            .answered(reqwest::Method::POST, path, MULTIPART, body)
            .await;
        assert_eq!(status, 200, "{path} {answer:?}");
        fixture.gateway.stop().await.unwrap();
    }
    assert_eq!(
        vendors.asked(),
        [asked(0, "POST", ASR), asked(0, "POST", OCR)]
    );
}

#[tokio::test]
async fn tts_relays_audio_as_it_comes_and_charges_the_characters_asked_for() {
    let gate = Arc::new(Notify::new());
    let held = gate.clone();
    let vendors = Vendors::new(1, move |asked| match asked.path.as_str() {
        TTS => streamed(
            "audio/wav",
            vec![
                Step::Data(&AUDIO[..4]),
                Step::Gate(held.clone()),
                Step::Data(&AUDIO[4..]),
            ],
        ),
        _ => success(),
    })
    .await;
    let fixture = Fixture::new(&vendors.bases(), false).await;
    let mut response = fixture
        .ask(reqwest::Method::POST, TTS, "application/json", SPEECH)
        .await;
    assert_eq!(response.status(), 200);
    assert_eq!(response.headers()["content-type"], "audio/wav");
    let first = tokio::time::timeout(Duration::from_secs(3), response.chunk())
        .await
        .expect("the audio was held back")
        .unwrap()
        .unwrap();
    assert_eq!(&first[..], &AUDIO[..4]);
    gate.notify_one();
    let mut rest = Vec::new();
    while let Some(chunk) = response.chunk().await.unwrap() {
        rest.extend_from_slice(&chunk);
    }
    assert_eq!(rest, &AUDIO[4..]);
    assert_eq!(vendors.asked.lock()[0].body, SPEECH);
    let records = fixture.settled(1).await;
    let attempt = of(&records, Operation::Tts)[0];
    assert_eq!(attempt.outcome, "success");
    assert_eq!(attempt.tool_use.as_ref().unwrap().characters, Some(10));
    let price = attempt.price.as_ref().unwrap();
    assert_eq!(
        (price.version.as_str(), price.cost.as_str()),
        ("tts-v1", "0.000225")
    );
    assert_eq!(price.rates["cost_per_10000_characters"], "0.225");
    assert_eq!(price.basis.as_ref().unwrap()["quantity"], 10);
    // Speech streamed in over a WebSocket, or asked for by any other method,
    // finds no provider.
    let (status, _) = fixture
        .answered(reqwest::Method::GET, TTS, "application/json", b"")
        .await;
    assert_eq!(status, 503);
    assert_eq!(vendors.asked().len(), 1);
    fixture.gateway.stop().await.unwrap();
}

#[tokio::test]
async fn speech_that_is_json_empty_or_cut_off_is_a_failure_and_costs_nothing() {
    let calls = Arc::new(AtomicUsize::new(0));
    let count = calls.clone();
    let vendors = Vendors::new(1, move |_| match count.fetch_add(1, Ordering::SeqCst) {
        // A body that says it is JSON is DeepSeek's report of an error.
        0 => json(200, br#"{"detail":"fixture"}"#.to_vec()),
        1 => streamed("audio/wav", vec![]),
        _ => streamed(
            "audio/wav",
            vec![Step::Data(AUDIO), Step::Pause(100), Step::Cut],
        ),
    })
    .await;
    let fixture = Fixture::new(&vendors.bases(), false).await;
    fixture.forgiving();
    let (status, body) = fixture
        .answered(reqwest::Method::POST, TTS, "application/json", SPEECH)
        .await;
    assert_eq!(
        (status, &body[..]),
        (200, br#"{"detail":"fixture"}"#.as_slice())
    );
    let (status, body) = fixture
        .answered(reqwest::Method::POST, TTS, "application/json", SPEECH)
        .await;
    assert_eq!((status, body.len()), (200, 0));
    // Cut off once audio was on its way: what came is the client's, and the
    // speech is not whole.
    let response = fixture
        .ask(reqwest::Method::POST, TTS, "application/json", SPEECH)
        .await;
    assert_eq!(response.status(), 200);
    let _ = response.bytes().await;
    assert_eq!(vendors.asked().len(), 3);
    let records = fixture.settled(3).await;
    let spoken = of(&records, Operation::Tts);
    assert_eq!(spoken.len(), 3);
    for attempt in spoken {
        assert_eq!(attempt.outcome, "failure", "{attempt:?}");
        assert_eq!(attempt.price, None);
    }
    fixture.gateway.stop().await.unwrap();
}

#[tokio::test]
async fn asr_is_charged_by_the_second_and_unpriced_without_a_length() {
    let calls = Arc::new(AtomicUsize::new(0));
    let count = calls.clone();
    let vendors = Vendors::new(1, move |_| match count.fetch_add(1, Ordering::SeqCst) {
        0 => json(
            200,
            br#"{"request_id":"asr-fixture","text":"hi","duration_ms":3200}"#.to_vec(),
        ),
        1 => json(200, br#"{"request_id":"asr-fixture","text":"hi"}"#.to_vec()),
        _ => json(200, FAILED),
    })
    .await;
    let fixture = Fixture::new(&vendors.bases(), false).await;
    fixture.forgiving();
    let audio = multipart(&[("file", b"fixture-audio")]);
    // An error under a success, read before anything was handed on, is the
    // provider's failure: the client is told so by the gateway.
    for status in [200, 200, 502] {
        assert_eq!(
            fixture
                .answered(reqwest::Method::POST, ASR, MULTIPART, &audio)
                .await
                .0,
            status
        );
    }
    let records = fixture.settled(3).await;
    let heard = of(&records, Operation::Asr);
    let priced: Vec<_> = heard.iter().filter_map(|a| a.price.as_ref()).collect();
    assert_eq!(priced.len(), 1);
    // 3.2 seconds are charged as 4, at 0.058 dollars an hour.
    assert_eq!(priced[0].cost, "0.000064444444");
    assert_eq!(priced[0].rates["cost_per_hour"], "0.058");
    assert_eq!(
        priced[0].basis,
        Some(
            json!({"operation": "asr", "unit": "second", "quantity": 4, "per": 3600, "cost_per_hour": "0.058", "duration_ms": 3200})
        )
    );
    // Without its length the speech was heard, and is kept unpriced.
    let unpriced: Vec<_> = heard
        .iter()
        .filter(|a| a.outcome == "success" && a.price.is_none())
        .collect();
    assert_eq!(unpriced.len(), 1);
    assert_eq!(heard.iter().filter(|a| a.outcome == "failure").count(), 1);
    fixture.gateway.stop().await.unwrap();
}

#[tokio::test]
async fn a_file_stays_with_the_provider_it_was_uploaded_to() {
    let past = u64::try_from(crate::storage::now_ms() / 1000 - 10).unwrap();
    let vendors = Vendors::new(2, move |asked| {
        match (asked.provider, asked.method.as_str(), asked.path.as_str()) {
            (0, "POST", "/v1/files") => json(200, file("file-api-one", json!({}))),
            (1, "POST", "/anthropic/v1/files") => {
                json(200, file("file-api-gone", json!({ "expires_at": past })))
            }
            (1, "POST", "/v1/files") => json(
                200,
                file("file-api-two", json!({"expires_at": 4102444800_u64})),
            ),
            (_, "GET", "/v1/files") => json(200, br#"{"object":"list","data":[]}"#.to_vec()),
            (_, "GET" | "DELETE", path) if path.starts_with("/v1/files/") => {
                json(200, file(path.trim_start_matches("/v1/files/"), json!({})))
            }
            _ => success(),
        }
    })
    .await;
    let fixture = Fixture::new(&vendors.bases(), false).await;
    let routed = |path: &str| {
        let token = fixture.gateway.0.inner.lock().store.local_token.clone();
        let mut headers = hyper::HeaderMap::new();
        headers.insert("authorization", format!("Bearer {token}").parse().unwrap());
        crate::gateway::listener::route(
            &path.parse::<hyper::Uri>().unwrap(),
            &headers,
            &fixture.gateway.0.registry,
        )
        .ok()
        .map(|(client, _)| client)
    };
    for path in [
        "/files",
        "/files/file-api-one",
        "/anthropic/v1/files",
        "/v1/files",
    ] {
        assert_eq!(routed(path), Some(crate::gateway::ClientId::Dsh), "{path}");
    }
    assert_eq!(routed("/filesystem"), None);
    let user = upload("user_data");
    assert_eq!(
        fixture
            .answered(reqwest::Method::POST, "/v1/files", MULTIPART, &user)
            .await
            .0,
        200
    );
    // The provider that has it is no longer the first of the queue.
    let view = fixture.gateway.view();
    fixture.alter(Edit::Reorder {
        ids: vec![view.providers[1].id.clone(), view.providers[0].id.clone()],
    });
    let get =
        |path: &'static str| fixture.answered(reqwest::Method::GET, path, "application/json", b"");
    assert_eq!(get("/files/file-api-one").await.0, 200);
    assert_eq!(fixture.converse(&["file-api-one"]).await, 200);
    assert_eq!(fixture.converse(&[]).await, 200);
    assert_eq!(get("/v1/files").await.0, 200);
    assert_eq!(
        vendors.asked(),
        [
            asked(0, "POST", "/v1/files"),
            asked(0, "GET", "/v1/files/file-api-one"),
            asked(0, "POST", "/v1/chat/completions"),
            asked(1, "POST", "/v1/chat/completions"),
            asked(1, "GET", "/v1/files"),
        ]
    );
    // What was never seen made goes nowhere.
    let (status, body) = get("/files/file-api-unknown").await;
    assert_eq!(status, 400);
    assert!(String::from_utf8_lossy(&body).contains("RESOURCE_UNAVAILABLE"));
    assert_eq!(fixture.converse(&["file-api-unknown"]).await, 400);
    // Two files of two providers cannot be named together.
    assert_eq!(
        fixture
            .answered(reqwest::Method::POST, "/files", MULTIPART, &user)
            .await
            .0,
        200
    );
    assert_eq!(
        fixture
            .gateway
            .0
            .resources
            .owner(Kind::DeepseekFile, "file-api-two")
            .map(|o| o.provider),
        Some(view.providers[1].id.clone())
    );
    assert_eq!(
        fixture.converse(&["file-api-one", "file-api-two"]).await,
        400
    );
    // A deleted file is gone, and so is one past its expiry.
    assert_eq!(
        fixture
            .answered(
                reqwest::Method::DELETE,
                "/v1/files/file-api-one",
                "application/json",
                b""
            )
            .await
            .0,
        200
    );
    assert_eq!(get("/files/file-api-one").await.0, 400);
    assert_eq!(
        fixture
            .answered(
                reqwest::Method::POST,
                "/anthropic/v1/files",
                MULTIPART,
                &user
            )
            .await
            .0,
        200
    );
    assert_eq!(get("/anthropic/v1/files/file-api-gone").await.0, 400);
    assert_eq!(
        vendors.asked()[5..],
        [
            asked(1, "POST", "/v1/files"),
            asked(0, "DELETE", "/v1/files/file-api-one"),
            asked(1, "POST", "/anthropic/v1/files"),
        ]
    );
    // Files kept are no usage of a model or a tool.
    assert!(fixture
        .usage
        .query(|s| Ok(s.logs(&Filter::default())?.rows))
        .unwrap()
        .iter()
        .filter_map(Record::final_attempt)
        .all(|attempt| attempt.operation == Operation::Model));
    fixture.gateway.stop().await.unwrap();
}

#[tokio::test]
async fn a_document_parsed_on_upload_is_charged_by_its_pages_and_never_sent_twice() {
    let calls = Arc::new(AtomicUsize::new(0));
    let count = calls.clone();
    let vendors = Vendors::new(2, move |asked| {
        let call = count.fetch_add(1, Ordering::SeqCst);
        match (asked.provider, call) {
            (0, 0) => json(
                200,
                file(
                    "file-api-doc",
                    json!({"purpose": "text_recognition", "page_count": 3}),
                ),
            ),
            (0, 1) => json(
                200,
                file(
                    "file-api-rich",
                    json!({"purpose": "rich_layout_recognition"}),
                ),
            ),
            // Parsing outlasts the wait for the answer's head.
            (0, _) => later(1500, json(200, file("file-api-late", json!({})))),
            _ => json(200, file("file-api-elsewhere", json!({}))),
        }
    })
    .await;
    let fixture = Fixture::new(&vendors.bases(), false).await;
    fixture.forgiving();
    let parsed = upload("text_recognition");
    for (form, status) in [
        (parsed.clone(), 200),
        (upload("rich_layout_recognition"), 200),
        (parsed.clone(), 504),
    ] {
        let (answered, body) = fixture
            .answered(reqwest::Method::POST, "/files", MULTIPART, &form)
            .await;
        assert_eq!(answered, status, "{body:?}");
    }
    assert_eq!(
        vendors.asked(),
        [
            asked(0, "POST", "/v1/files"),
            asked(0, "POST", "/v1/files"),
            asked(0, "POST", "/v1/files"),
        ]
    );
    assert_eq!(vendors.asked.lock()[0].body, parsed);
    // A parsed document is a file of its provider's like any other.
    assert_eq!(
        fixture
            .gateway
            .0
            .resources
            .owner(Kind::DeepseekFile, "file-api-doc")
            .map(|o| o.provider),
        Some(fixture.gateway.view().providers[0].id.clone())
    );
    let records = fixture.settled(3).await;
    let parses = of(&records, Operation::DocumentParse);
    assert_eq!(parses.len(), 3);
    let priced: Vec<_> = parses.iter().filter_map(|a| a.price.as_ref()).collect();
    assert_eq!(priced.len(), 1);
    assert_eq!(
        (priced[0].version.as_str(), priced[0].cost.as_str()),
        ("document-parse-v1", "0.000675")
    );
    assert_eq!(
        parses
            .iter()
            .filter(|a| a.outcome == "success" && a.price.is_none())
            .count(),
        1
    );
    fixture.gateway.stop().await.unwrap();
}

#[tokio::test]
async fn each_endpoint_goes_to_the_providers_that_serve_it() {
    let vendors = Vendors::new(2, |asked| match asked.path.as_str() {
        OCR => json(200, READ),
        TTS => streamed("audio/wav", vec![Step::Data(AUDIO)]),
        "/v1/files" => json(200, file("file-api-able", json!({}))),
        _ => success(),
    })
    .await;
    let fixture = Fixture::new(&vendors.bases(), false).await;
    fixture.set_abilities(0, json!({"tool_tts": "off", "files": "off"}));
    let form = multipart(&[("purpose", b"text_recognition"), ("file", b"%PDF-fixture")]);
    assert_eq!(
        fixture
            .answered(reqwest::Method::POST, OCR, MULTIPART, &form)
            .await
            .0,
        200
    );
    assert_eq!(
        fixture
            .answered(reqwest::Method::POST, TTS, "application/json", SPEECH)
            .await,
        (200, Bytes::from_static(AUDIO))
    );
    assert_eq!(
        fixture
            .answered(
                reqwest::Method::POST,
                "/files",
                MULTIPART,
                &upload("user_data")
            )
            .await
            .0,
        200
    );
    assert_eq!(
        vendors.asked(),
        [
            asked(0, "POST", OCR),
            asked(1, "POST", TTS),
            asked(1, "POST", "/v1/files"),
        ]
    );
    // With no provider to serve it, speech is refused here.
    fixture.set_abilities(1, json!({"tool_tts": "off"}));
    let (status, body) = fixture
        .answered(reqwest::Method::POST, TTS, "application/json", SPEECH)
        .await;
    assert_eq!(status, 503);
    assert!(String::from_utf8_lossy(&body).contains("NO_PROVIDER"));
    assert_eq!(vendors.asked().len(), 3);
    fixture.gateway.stop().await.unwrap();
}

#[tokio::test]
async fn a_deepseek_account_speaks_and_hears_for_dsh_as_its_login() {
    let vendor = Vendors::new(1, |asked| match asked.path.as_str() {
        TTS => streamed("audio/wav", vec![Step::Data(AUDIO)]),
        ASR => json(
            200,
            br#"{"request_id":"asr-fixture","text":"hi","duration_ms":1000}"#.to_vec(),
        ),
        _ => json(404, b"{}".to_vec()),
    })
    .await;
    let relay = Vendors::new(1, |asked| match asked.path.as_str() {
        OCR => json(200, READ),
        _ => success(),
    })
    .await;
    let fixture = Fixture::new(&relay.bases(), false).await;
    let home = fixture.home.path();
    *fixture.gateway.0.accounts.base.lock() = Some(vendor.servers[0].url(""));
    sign_in_dsh(home, Some("fixture-account-token"));
    let view = fixture.alter(
        serde_json::from_value(json!({
            "op": "saveDshProvider", "id": null, "baseUrl": "", "token": "",
            "protocol": "chat_completions", "kind": "deepseek_account"
        }))
        .unwrap(),
    );
    fixture.alter(Edit::Reorder {
        ids: vec![view.providers[1].id.clone(), view.providers[0].id.clone()],
    });
    assert_eq!(
        fixture
            .answered(reqwest::Method::POST, TTS, "application/json", SPEECH)
            .await,
        (200, Bytes::from_static(AUDIO))
    );
    let audio = multipart(&[("file", b"fixture-audio")]);
    assert_eq!(
        fixture
            .answered(reqwest::Method::POST, ASR, MULTIPART, &audio)
            .await
            .0,
        200
    );
    // OCR is not the account's.
    let form = multipart(&[("purpose", b"text_recognition"), ("file", b"%PDF-fixture")]);
    assert_eq!(
        fixture
            .answered(reqwest::Method::POST, OCR, MULTIPART, &form)
            .await
            .0,
        200
    );
    let sent = vendor.asked.lock().clone();
    assert_eq!(
        sent.iter().map(|a| a.path.as_str()).collect::<Vec<_>>(),
        [TTS, ASR]
    );
    for asked in &sent {
        assert_eq!(asked.token.as_deref(), Some("fixture-account-token"));
        assert_eq!(asked.authorization, None);
    }
    assert_eq!(sent[0].body, SPEECH);
    assert_eq!(sent[1].body, audio);
    assert_eq!(relay.asked(), [asked(0, "POST", OCR)]);
    // The account is charged by the call, as DeepSeek prices it.
    let records = fixture.settled(3).await;
    let spoken = of(&records, Operation::Tts)[0];
    assert_eq!(spoken.price.as_ref().unwrap().cost, "0.000225");
    assert!(!spoken.subscription);
    fixture.gateway.stop().await.unwrap();
}
