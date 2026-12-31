use super::*;
use crate::gateway::Edit;
use bytes::Bytes;
use http_body_util::{BodyExt, Full};
use hyper::{body::Incoming, Request as HttpRequest, Response};
use hyper_util::rt::TokioIo;
use std::{future::Future, time::Duration};

const INSTALLATION_ID: &str = "11111111-2222-4333-8444-555555555555";
const SESSION_ID: &str = "fixture-private-session";
const THREAD_ID: &str = "fixture-private-thread";

pub(super) fn fixture() -> (tempfile::TempDir, Service) {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("installation_id"), INSTALLATION_ID).unwrap();
    let codex = Gateway::new(dir.path().join("codex")).unwrap();
    codex.observe_home(dir.path());
    let claude = codex.companion(dir.path().join("claude")).unwrap();
    let grok = codex.grok_companion(dir.path().join("grok")).unwrap();
    let dsh = codex.dsh_companion(dir.path().join("dsh")).unwrap();
    let pi = codex.pi_companion(dir.path().join("pi")).unwrap();
    let usage = crate::usage::Service::new(dir.path());
    for gateway in [&codex, &claude, &grok, &dsh, &pi] {
        gateway.set_usage(usage.clone());
    }
    let service = Service::new(dir.path(), [codex, claude, grok, dsh, pi]).unwrap();
    service
        .0
        .clock
        .store(now(), std::sync::atomic::Ordering::SeqCst);
    (dir, service)
}
fn seed_catalog(service: &Service, id: &str, models: &[&str]) {
    let endpoint = service
        .gateway(ClientId::Codex)
        .unwrap()
        .test_endpoint(id, None)
        .unwrap();
    let mut data = service.0.data.lock();
    let mut next = data.saved.clone();
    next.models.insert(
        Service::models_key(ClientId::Codex, id, &endpoint),
        Models {
            models: models
                .iter()
                .map(|id| Model {
                    id: (*id).into(),
                    name: (*id).into(),
                })
                .collect(),
            default_model: models[0].into(),
            fetched_at: Some(service.now()),
            ..Default::default()
        },
    );
    service.save(&mut data, next).unwrap();
}
fn business_requests(service: &Service, provider: &str, count: usize, at: i64) {
    use crate::usage::model::{Attempt, Record};
    let records: Vec<_> = (0..120)
        .map(|i| {
            let time = at - if i < count { 1000 } else { 3_700_000 };
            Record {
                id: format!("fixture-{provider}-{i}"),
                client: "codex".into(),
                source: "proxy".into(),
                started_at: time,
                finished_at: Some(time),
                completed: true,
                attempts: vec![Attempt {
                    id: format!("fixture-attempt-{i}"),
                    provider: Some(provider.into()),
                    started_at: time,
                    status: Some(200),
                    outcome: "success".into(),
                    ..Default::default()
                }],
                ..Default::default()
            }
        })
        .collect();
    service
        .gateway(ClientId::Codex)
        .unwrap()
        .test_usage()
        .query(|store| store.write_batch(&records, None))
        .unwrap();
}

pub(super) async fn server<F, Fut>(handler: F) -> u16
where
    F: Fn(HttpRequest<Incoming>) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = Response<Full<Bytes>>> + Send + 'static,
{
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let handler = Arc::new(handler);
    tokio::spawn(async move {
        while let Ok((socket, _)) = listener.accept().await {
            let handler = handler.clone();
            tokio::spawn(async move {
                let service = hyper::service::service_fn(move |request| {
                    let handler = handler.clone();
                    async move { Ok::<_, std::convert::Infallible>(handler(request).await) }
                });
                let _ = hyper::server::conn::http1::Builder::new()
                    .serve_connection(TokioIo::new(socket), service)
                    .with_upgrades()
                    .await;
            });
        }
    });
    port
}
pub(super) fn response(
    status: u16,
    content: &str,
    body: impl Into<Bytes>,
) -> Response<Full<Bytes>> {
    Response::builder()
        .status(status)
        .header("content-type", content)
        .body(Full::new(body.into()))
        .unwrap()
}
pub(super) fn add(
    service: &Service,
    home: &Path,
    client: ClientId,
    port: u16,
    protocol: &str,
) -> String {
    let gateway = service.gateway(client).unwrap();
    let args = json!({"op":match client { ClientId::Grok => "saveGrokProvider", ClientId::Dsh => "saveDshProvider", _ => "saveProvider" },
        "baseUrl":format!("http://127.0.0.1:{port}/deployment/v1"),"token":"fixture-test-token","name":"Fixture provider","protocol":protocol});
    gateway
        .edit(
            serde_json::from_value(args).unwrap(),
            &gateway.view().revision,
            home,
        )
        .unwrap();
    gateway.view().providers.last().unwrap().id.clone()
}
pub(super) fn ua(service: &Service, client: ClientId) {
    if client == ClientId::Codex {
        identity(
            service.gateway(client).unwrap(),
            b"fixture-business/1.0 exact  UA",
            "fixture-business",
        );
    } else {
        service
            .gateway(client)
            .unwrap()
            .remember_test_user_agent(b"fixture-business/1.0 exact  UA");
    }
}
fn identity(gateway: &Gateway, raw: &[u8], originator: &str) {
    let mut headers = hyper::HeaderMap::new();
    headers.insert(
        "user-agent",
        hyper::header::HeaderValue::from_bytes(raw).unwrap(),
    );
    headers.insert("originator", originator.parse().unwrap());
    headers.insert("session-id", SESSION_ID.parse().unwrap());
    headers.insert("thread-id", THREAD_ID.parse().unwrap());
    gateway.remember_test_identity(&headers);
}
fn request(service: &Service, client: ClientId, id: &str) -> Request {
    Request {
        client_id: client,
        provider_id: id.into(),
        expected_revision: service.gateway(client).unwrap().view().revision,
        model: "fixture-model".into(),
        endpoint: None,
        kind: Kind::Connection,
        concurrency: 1,
        prompt: None,
        tokenizer: false,
    }
}
pub(super) async fn completed(service: &Service, id: &str) -> Detail {
    let mut events = service.subscribe();
    tokio::time::timeout(Duration::from_secs(12), async {
        loop {
            let detail = service.detail(id).unwrap();
            if detail.job.terminal() && !service.0.data.lock().cancel.contains_key(id) {
                return detail;
            }
            let _ = events.recv().await;
        }
    })
    .await
    .expect("fixture test did not finish")
}
/// A job's summary and each group's report keep only the candidates shown.
fn assert_shown_results(job: &Job) {
    for report in std::iter::once(&job.report).chain(job.groups.iter().map(|g| &g.report)) {
        assert_eq!(
            report.as_ref().unwrap()["results"]
                .as_array()
                .unwrap()
                .len(),
            5
        );
    }
}
fn bulky_job(id: &str, status: &str, error_bytes: usize) -> Job {
    serde_json::from_value(json!({
        "id":id,"clientId":"codex","providerId":"fixture-provider","providerName":"Fixture",
        "providerVersion":"fixture-version","kind":"fingerprint","mode":"text",
        "requestedModel":"gpt-6-sol","forwardedModel":"gpt-6-sol","status":status,
        "createdAt":1,"elapsedMs":1,"automatic":true,"canRetry":false,
        "error":"x".repeat(error_bytes),"groups":[]
    }))
    .unwrap()
}
#[test]
fn an_oversized_state_sheds_its_oldest_finished_jobs_instead_of_refusing_every_write() {
    let (dir, service) = fixture();
    let mut data = service.0.data.lock();
    let mut next = data.saved.clone();
    // The oldest job is still running: it stays, however old.
    next.jobs
        .push(bulky_job("fixture-running", "running", 1 << 20));
    for index in 0..34 {
        next.jobs
            .push(bulky_job(&format!("fixture-{index}"), "completed", 1 << 20));
    }
    service.save(&mut data, next).unwrap();
    let path = dir.path().join("provider-tests.json");
    assert!(std::fs::metadata(&path).unwrap().len() <= STATE_LIMIT);
    let ids: Vec<_> = data.saved.jobs.iter().map(|j| j.id.clone()).collect();
    assert_eq!(ids[0], "fixture-running");
    assert_eq!(ids.last().unwrap(), "fixture-33");
    // Only the oldest finished jobs went, and only as many as had to.
    let first: usize = ids[1]["fixture-".len()..].parse().unwrap();
    assert!(first > 0);
    assert_eq!(ids.len(), 1 + 34 - first);
    let mut fuller = data.saved.clone();
    fuller.jobs.insert(
        1,
        bulky_job(&format!("fixture-{}", first - 1), "completed", 1 << 20),
    );
    assert!(serde_json::to_vec(&fuller).unwrap().len() as u64 > STATE_LIMIT);
    // What was written is what later writes build on.
    let same = data.saved.clone();
    service.save(&mut data, same).unwrap();
}
#[test]
fn interrupting_jobs_at_start_sheds_old_ones_when_the_state_would_outgrow_its_file() {
    let (dir, service) = fixture();
    let path = dir.path().join("provider-tests.json");
    let mut saved = Persisted::default();
    saved
        .jobs
        .push(bulky_job("fixture-oldest", "completed", 1 << 20));
    for index in 0..30 {
        saved
            .jobs
            .push(bulky_job(&format!("fixture-{index}"), "completed", 1 << 20));
    }
    saved.jobs.push(bulky_job("fixture-running", "running", 0));
    // A file a few bytes under its limit, which marking the running job
    // interrupted would take past it.
    let size = serde_json::to_vec(&saved).unwrap().len() as u64;
    saved.jobs[30]
        .error
        .as_mut()
        .unwrap()
        .push_str(&"x".repeat((STATE_LIMIT - size - 8) as usize));
    let bytes = serde_json::to_vec(&saved).unwrap();
    assert_eq!(bytes.len() as u64, STATE_LIMIT - 8);
    std::fs::write(&path, bytes).unwrap();
    let reopened = Service::new(dir.path(), service.0.gateways.clone()).unwrap();
    let data = reopened.0.data.lock();
    assert_eq!(data.saved.jobs.len(), 31);
    assert!(data.saved.jobs.iter().all(|j| j.id != "fixture-oldest"));
    assert_eq!(data.saved.jobs[30].status, "interrupted");
    assert!(std::fs::metadata(&path).unwrap().len() <= STATE_LIMIT);
}
#[tokio::test]
async fn a_client_without_a_gateway_is_refused_instead_of_panicking() {
    // The fixture hands over no Antigravity gateway.
    let (_dir, service) = fixture();
    let client = ClientId::Agy;
    let refused = |error: AppError| {
        assert_eq!(error.code, crate::errors::code::PROVIDER_TEST);
        assert_eq!(error.message, "该客户端未接入供应商测试");
    };
    refused(service.state(client, "missing").err().unwrap());
    let request = Request {
        client_id: client,
        provider_id: "missing".into(),
        expected_revision: String::new(),
        model: "fixture-model".into(),
        endpoint: None,
        kind: Kind::Connection,
        concurrency: 1,
        prompt: None,
        tokenizer: false,
    };
    refused(service.start(request).err().unwrap());
    let models = service.models(client, "missing", "", None, false).await;
    refused(models.err().unwrap());
    assert!(service.0.data.lock().saved.jobs.is_empty());
}
#[test]
fn collector_matches_reference_fixtures() {
    let fixture: Value = serde_json::from_str(include_str!("fixtures/collector.json")).unwrap();
    for case in fixture["isolated_answer_cases"].as_array().unwrap() {
        assert_eq!(
            fingerprint_stream::isolated_answer(case["input"].as_str().unwrap()),
            case["expected_answer"].as_str().unwrap(),
            "{}",
            case["id"]
        );
    }
    for case in fixture["collector_cases"].as_array().unwrap() {
        let mut collector = fingerprint_stream::Collector::new();
        let mut failure = None;
        for item in case["events"].as_array().unwrap() {
            if let Err(error) = collector.accept(
                &item["event"],
                item["name"].as_str().unwrap_or(""),
                item["whole"].as_bool().unwrap_or(false),
            ) {
                failure = Some(error);
                break;
            }
        }
        let actual = json!({"error":failure.map(|e|json!({"code":e.code,"retryable":e.retryable})),"text":collector.text(),"completed":collector.completed,
            "returned_model":collector.returned_model,"recognized":collector.recognized,"protocol":collector.protocol,"end_reason":collector.end_reason,"metadata":collector.metadata});
        assert_eq!(actual, case["expected"], "{}", case["id"]);
    }
}

#[tokio::test]
async fn native_connection_protocols_keep_ua_mapping_and_business_accounting_separate() {
    for (client, protocol, path) in [
        (ClientId::Codex, "responses", "/responses"),
        (ClientId::Claude, "messages", "/messages"),
        (ClientId::Grok, "chat_completions", "/chat/completions"),
        (ClientId::Dsh, "chat_completions", "/chat/completions"),
    ] {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let capture = seen.clone();
        let port=server(move |r| { let capture=capture.clone(); async move {
            let headers=r.headers().clone(); let path=r.uri().path().to_owned();
            let body=r.into_body().collect().await.unwrap().to_bytes();
            capture.lock().push((path,headers,serde_json::from_slice::<Value>(&body).unwrap()));
            response(200,"application/json",json!({"id":"fixture-response","model":"fixture-returned","status":"completed","output_text":"fixture private output","usage":{"input_tokens":2,"output_tokens":1}}).to_string())
        }}).await;
        let (dir, service) = fixture();
        let id = add(&service, dir.path(), client, port, protocol);
        assert!(service.start(request(&service, client, &id)).is_err());
        ua(&service, client);
        if client == ClientId::Dsh {
            let gateway = service.gateway(client).unwrap();
            gateway.edit(serde_json::from_value(json!({"op":"dshModelsProvider","id":id,"mapping":{"fixture-model":"fixture-mapped"}})).unwrap(), &gateway.view().revision, dir.path()).unwrap();
        }
        let mut custom = request(&service, client, &id);
        custom.prompt = Some("fixture greeting\n第二行".into());
        service.set_prompt(custom.prompt.clone().unwrap()).unwrap();
        let job = service.start(custom).unwrap();
        let result = completed(&service, &job.id).await;
        assert_eq!(result.job.status, "completed", "{:?}", result.job.error);
        assert_eq!(
            result.job.returned_model.as_deref(),
            Some("fixture-returned")
        );
        let seen = seen.lock();
        assert_eq!(seen.len(), 1);
        assert!(seen[0].0.ends_with(path));
        let messages = if protocol == "responses" {
            "input"
        } else {
            "messages"
        };
        assert_eq!(
            seen[0].2[messages][0]["content"][0]["text"],
            "fixture greeting\n第二行"
        );
        let reopened = Service::new(dir.path(), service.0.gateways.clone()).unwrap();
        assert_eq!(
            reopened.state(client, &id).unwrap().connection_prompt,
            "fixture greeting\n第二行"
        );
        assert_eq!(seen[0].1["user-agent"], "fixture-business/1.0 exact  UA");
        if client == ClientId::Codex {
            assert_eq!(seen[0].1["originator"], "fixture-business");
            assert_eq!(seen[0].1["x-codex-installation-id"], INSTALLATION_ID);
            assert_eq!(seen[0].1["session-id"], SESSION_ID);
            assert_eq!(seen[0].1["thread-id"], THREAD_ID);
            assert_eq!(
                seen[0].2["client_metadata"]["x-codex-installation-id"],
                INSTALLATION_ID
            );
        } else {
            assert!(!seen[0].1.contains_key("originator"));
            assert!(!seen[0].1.contains_key("x-codex-installation-id"));
            assert!(!seen[0].1.contains_key("session-id"));
            assert!(seen[0].2.get("client_metadata").is_none());
        }
        assert_eq!(
            seen[0].2["model"],
            if client == ClientId::Dsh {
                "fixture-mapped"
            } else {
                "fixture-model"
            }
        );
        if client == ClientId::Dsh {
            assert_eq!(seen[0].2["max_tokens"], 256);
            assert!(seen[0].2.get("max_completion_tokens").is_none());
        }
        if protocol == "messages" {
            assert_eq!(seen[0].1["x-api-key"], "fixture-test-token");
            assert!(seen[0].1.contains_key("anthropic-version"));
        }
        assert!(service
            .gateway(ClientId::Codex)
            .unwrap()
            .detection_request_counts(service.now())
            .unwrap()
            .is_empty());
        let saved = std::fs::read_to_string(dir.path().join("provider-tests.json")).unwrap();
        assert!(!saved.contains("fixture private output"));
        assert!(!saved.contains("fixture-test-token"));
        assert!(!saved.contains("fixture-business"));
        assert!(!saved.contains("fixture input"));
    }
}
#[tokio::test]
async fn claude_on_vertex_is_tested_at_the_model_address_with_a_google_key() {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let capture = seen.clone();
    let port = server(move |r| {
        let capture = capture.clone();
        async move {
            let headers = r.headers().clone();
            let path = r.uri().path().to_owned();
            let body = r.into_body().collect().await.unwrap().to_bytes();
            capture.lock().push((path, headers, serde_json::from_slice::<Value>(&body).unwrap()));
            response(200,"application/json",json!({"id":"fixture-response","model":"fixture-returned","status":"completed","output_text":"fixture output","usage":{"input_tokens":2,"output_tokens":1}}).to_string())
        }
    })
    .await;
    let (dir, service) = fixture();
    let gateway = service.gateway(ClientId::Claude).unwrap();
    let publisher = "/v1/projects/fixture/locations/global/publishers/anthropic";
    let args = json!({"op":"saveProvider","baseUrl":format!("http://127.0.0.1:{port}{publisher}"),"token":"fixture-test-token","name":"Fixture provider"});
    gateway
        .edit(
            serde_json::from_value(args).unwrap(),
            &gateway.view().revision,
            dir.path(),
        )
        .unwrap();
    let id = gateway.view().providers.last().unwrap().id.clone();
    ua(&service, ClientId::Claude);
    let job = service
        .start(request(&service, ClientId::Claude, &id))
        .unwrap();
    let result = completed(&service, &job.id).await;
    assert_eq!(result.job.status, "completed", "{:?}", result.job.error);
    {
        let seen = seen.lock();
        assert_eq!(seen.len(), 1);
        assert_eq!(
            seen[0].0,
            format!("{publisher}/models/fixture-model:streamRawPredict")
        );
        assert_eq!(seen[0].1["x-goog-api-key"], "fixture-test-token");
        assert!(!seen[0].1.contains_key("x-api-key"));
        assert!(!seen[0].1.contains_key("authorization"));
        assert!(seen[0].2.get("model").is_none());
        assert_eq!(seen[0].2["anthropic_version"], "vertex-2023-10-16");
        assert_eq!(seen[0].2["stream"], true);
    }
    // Vertex AI lists no models to a key: nothing is asked.
    let models = service
        .models(ClientId::Claude, &id, &gateway.view().revision, None, true)
        .await
        .unwrap();
    assert_eq!(
        models.error.as_deref(),
        Some("Vertex AI 没有模型目录接口，请在白名单填写模型 ID")
    );
    assert_eq!(seen.lock().len(), 1);
    // It has names of its own for them, and the platform's default is none.
    assert_eq!(models.connection_model.as_deref(), Some(""));
    let mut default = request(&service, ClientId::Claude, &id);
    default.model.clear();
    assert_eq!(
        service.start(default.clone()).err().unwrap().message,
        "没有可用的默认模型，请选择或填写测试模型"
    );
    whitelist(
        &service,
        dir.path(),
        ClientId::Claude,
        &id,
        &["fixture-allowed"],
    );
    default.expected_revision = gateway.view().revision;
    assert_eq!(
        service.start(default).unwrap().requested_model,
        "fixture-allowed"
    );
}
fn whitelist(service: &Service, home: &Path, client: ClientId, id: &str, models: &[&str]) {
    let gateway = service.gateway(client).unwrap();
    gateway
        .edit(
            Edit::ModelsProvider {
                id: id.into(),
                allowed_models: Some(models.iter().map(|m| (*m).into()).collect()),
            },
            &gateway.view().revision,
            home,
        )
        .unwrap();
}
#[tokio::test]
async fn a_test_with_no_model_picked_tells_beforehand_what_it_asks_for() {
    let port =
        server(|_| async { response(200, "application/json", r#"{"output_text":"ok"}"#) }).await;
    let (dir, service) = fixture();
    let id = add(&service, dir.path(), ClientId::Codex, port, "responses");
    ua(&service, ClientId::Codex);
    let told_and_asked = || async {
        let mut r = request(&service, ClientId::Codex, &id);
        r.model.clear();
        let told = service
            .models(ClientId::Codex, &id, &r.expected_revision, None, false)
            .await
            .unwrap()
            .connection_model;
        let job = service.start(r).unwrap();
        completed(&service, &job.id).await;
        assert_eq!(told.as_deref(), Some(job.requested_model.as_str()));
        job.requested_model
    };
    assert_eq!(
        told_and_asked().await,
        connection::default_model(ClientId::Codex)
    );
    // The first it is sent that holds a conversation.
    whitelist(
        &service,
        dir.path(),
        ClientId::Codex,
        &id,
        &["fixture-image", "fixture-chat"],
    );
    assert_eq!(told_and_asked().await, "fixture-chat");
    seed_catalog(&service, &id, &["fixture-listed"]);
    assert_eq!(told_and_asked().await, "fixture-listed");
    assert!(
        !std::fs::read_to_string(dir.path().join("provider-tests.json"))
            .unwrap()
            .contains("connectionModel")
    );
}
#[tokio::test]
async fn what_is_asked_for_by_default_is_told_as_the_provider_is_asked_for_it() {
    let (dir, service) = fixture();
    let id = add(&service, dir.path(), ClientId::Dsh, 1, "chat_completions");
    ua(&service, ClientId::Dsh);
    let gateway = service.gateway(ClientId::Dsh).unwrap();
    let mapping =
        json!({"op":"dshModelsProvider","id":id,"mapping":{"deepseek-v4-pro":"fixture-upstream"}});
    gateway
        .edit(
            serde_json::from_value(mapping).unwrap(),
            &gateway.view().revision,
            dir.path(),
        )
        .unwrap();
    let mut r = request(&service, ClientId::Dsh, &id);
    r.model.clear();
    let told = service
        .models(ClientId::Dsh, &id, &r.expected_revision, None, false)
        .await
        .unwrap();
    let job = service.start(r).unwrap();
    assert_eq!(job.requested_model, "deepseek-v4-pro");
    assert_eq!(job.forwarded_model, "fixture-upstream");
    assert_eq!(told.connection_model.as_deref(), Some("fixture-upstream"));
}
#[tokio::test]
async fn an_address_that_ends_as_vertex_ai_s_do_is_its_own_in_another_protocol() {
    let list = r#"{"data":[{"id":"fixture-listed"}]}"#;
    let port = server(move |_| async move { response(200, "application/json", list) }).await;
    let (dir, service) = fixture();
    let gateway = service.gateway(ClientId::Codex).unwrap();
    let relay = json!({"op":"saveProvider","baseUrl":format!("http://127.0.0.1:{port}/v1/publishers/google"),"token":"fixture-test-token"});
    gateway
        .edit(
            serde_json::from_value(relay).unwrap(),
            &gateway.view().revision,
            dir.path(),
        )
        .unwrap();
    ua(&service, ClientId::Codex);
    let view = gateway.view();
    let models = |refresh| {
        service.models(
            ClientId::Codex,
            &view.providers[0].id,
            &view.revision,
            None,
            refresh,
        )
    };
    assert_eq!(
        models(false).await.unwrap().connection_model.as_deref(),
        Some(connection::default_model(ClientId::Codex))
    );
    let listed = models(true).await.unwrap();
    assert_eq!(listed.error, None);
    assert_eq!(listed.models[0].id, "fixture-listed");
}
#[tokio::test]
async fn a_gemini_relay_with_no_list_of_its_own_is_asked_for_the_one_under_v1() {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let capture = seen.clone();
    let port = server(move |r| {
        let capture = capture.clone();
        async move {
            let uri = r.uri().to_string();
            let key = r.headers().get("authorization").cloned();
            capture
                .lock()
                .push((uri.clone(), r.headers().contains_key("x-goog-api-key")));
            let (status, body) = if uri != "/relay/v1/models" {
                (404, json!({"error":{"message":"Invalid URL"}}))
            } else if key.as_ref().and_then(|v| v.to_str().ok())
                != Some("Bearer fixture-test-token")
            {
                (401, json!({"error":{"message":"fixture: no key"}}))
            } else {
                (
                    200,
                    // Every model the relay has, one of them under the key.
                    json!({"data":[
                        {"id":"gemini-b","display_name":"fixture-test-token"},
                        {"id":"gemini-a"},
                        {"id":"claude-fixture"},
                        {"id":"maker/gemini-c"},
                        {"id":"gemini-fixture-test-token"}
                    ],"success":true}),
                )
            };
            response(status, "application/json", body.to_string())
        }
    })
    .await;
    let dir = tempfile::tempdir().unwrap();
    let codex = Gateway::new(dir.path().join("codex")).unwrap();
    let agy = codex.agy_companion(dir.path().join("antigravity")).unwrap();
    let service = Service::new(dir.path(), [codex, agy]).unwrap();
    let gateway = service.gateway(ClientId::Agy).unwrap();
    let args = json!({"op":"saveProvider","baseUrl":format!("http://127.0.0.1:{port}/relay/v1beta"),"token":"fixture-test-token","name":"Fixture provider"});
    gateway
        .edit(
            serde_json::from_value(args).unwrap(),
            &gateway.view().revision,
            dir.path(),
        )
        .unwrap();
    let id = gateway.view().providers.last().unwrap().id.clone();
    ua(&service, ClientId::Agy);
    let models = service
        .models(ClientId::Agy, &id, &gateway.view().revision, None, true)
        .await
        .unwrap();
    assert_eq!(models.error, None);
    assert_eq!(
        models
            .models
            .iter()
            .map(|m| (m.id.as_str(), m.name.as_str()))
            .collect::<Vec<_>>(),
        [("gemini-a", "gemini-a"), ("gemini-b", "gemini-b")]
    );
    assert_eq!(
        *seen.lock(),
        [
            ("/relay/v1beta/models?pageSize=1000".to_owned(), true),
            ("/relay/v1/models".to_owned(), false)
        ]
    );
}
#[tokio::test]
async fn global_prompt_survives_failure_and_restart_across_clients() {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let capture = seen.clone();
    let port = server(move |r| {
        let capture = capture.clone();
        async move {
            let body = r.into_body().collect().await.unwrap().to_bytes();
            let value: Value = serde_json::from_slice(&body).unwrap();
            capture
                .lock()
                .push(value["input"][0]["content"][0]["text"].clone());
            response(
                403,
                "application/json",
                r#"{"error":{"message":"fixture denied"}}"#,
            )
        }
    })
    .await;
    let (dir, service) = fixture();
    let id = add(&service, dir.path(), ClientId::Codex, port, "responses");
    let other = add(&service, dir.path(), ClientId::Codex, port, "responses");
    let claude = add(&service, dir.path(), ClientId::Claude, port, "messages");
    ua(&service, ClientId::Codex);
    let revision = service.state(ClientId::Codex, &id).unwrap().revision;
    let mut custom = request(&service, ClientId::Codex, &id);
    custom.prompt = Some("fixture remembered prompt".into());
    service.set_prompt(custom.prompt.clone().unwrap()).unwrap();
    let job = service.start(custom).unwrap();
    assert_eq!(completed(&service, &job.id).await.job.status, "failed");
    let job = service
        .start(request(&service, ClientId::Codex, &id))
        .unwrap();
    completed(&service, &job.id).await;
    assert_eq!(*seen.lock(), vec![json!("fixture remembered prompt"); 2]);
    let reopened = Service::new(dir.path(), service.0.gateways.clone()).unwrap();
    let state = reopened.state(ClientId::Codex, &id).unwrap();
    assert_eq!(state.connection_prompt, "fixture remembered prompt");
    assert_eq!(state.revision, revision);
    assert!(reopened.detail(&job.id).unwrap().output.is_none());
    assert_eq!(
        reopened
            .state(ClientId::Codex, &other)
            .unwrap()
            .connection_prompt,
        "fixture remembered prompt"
    );
    assert_eq!(
        reopened
            .state(ClientId::Claude, &claude)
            .unwrap()
            .connection_prompt,
        "fixture remembered prompt"
    );

    let path = dir.path().join("provider-tests.json");
    let mut legacy: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    legacy.as_object_mut().unwrap().remove("connectionPrompt");
    std::fs::write(&path, legacy.to_string()).unwrap();
    let legacy = Service::new(dir.path(), service.0.gateways.clone()).unwrap();
    assert_eq!(
        legacy
            .state(ClientId::Codex, &id)
            .unwrap()
            .connection_prompt,
        DEFAULT_CONNECTION_PROMPT
    );
    assert_eq!(legacy.state(ClientId::Codex, &id).unwrap().jobs.len(), 2);
}

#[tokio::test]
async fn empty_prompts_and_failed_atomic_saves_never_dispatch_or_replace_saved_prompts() {
    let hits = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let calls = hits.clone();
    let port = server(move |_| {
        calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        async {
            response(
                200,
                "application/json",
                r#"{"output_text":"fixture reply"}"#,
            )
        }
    })
    .await;
    let (dir, service) = fixture();
    let id = add(&service, dir.path(), ClientId::Codex, port, "responses");
    ua(&service, ClientId::Codex);
    let mut custom = request(&service, ClientId::Codex, &id);
    custom.prompt = Some(" \n\t ".into());
    assert!(service
        .start(custom.clone())
        .err()
        .unwrap()
        .message
        .contains("测试文案"));
    assert!(service.state(ClientId::Codex, &id).unwrap().jobs.is_empty());
    assert_eq!(hits.load(std::sync::atomic::Ordering::SeqCst), 0);
    custom.prompt = Some("fixture saved prompt".into());
    assert!(service.set_prompt(" \n\t ".into()).is_err());
    service.set_prompt(custom.prompt.clone().unwrap()).unwrap();
    let job = service.start(custom.clone()).unwrap();
    assert_eq!(completed(&service, &job.id).await.job.status, "completed");
    let path = dir.path().join("provider-tests.json");
    let mut externally_changed = std::fs::read_to_string(&path).unwrap();
    externally_changed.push(' ');
    std::fs::write(&path, &externally_changed).unwrap();
    custom.prompt = Some("fixture unsaved prompt".into());
    assert!(service.start(custom).is_err());
    tokio::task::yield_now().await;
    assert_eq!(hits.load(std::sync::atomic::Ordering::SeqCst), 1);
    assert_eq!(service.state(ClientId::Codex, &id).unwrap().jobs.len(), 1);
    assert_eq!(
        service
            .state(ClientId::Codex, &id)
            .unwrap()
            .connection_prompt,
        "fixture saved prompt"
    );
    assert_eq!(std::fs::read_to_string(&path).unwrap(), externally_changed);
}

#[tokio::test]
async fn catalog_is_manual_persistent_and_keeps_previous_success_on_failure() {
    let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let hits = calls.clone();
    let port = server(move |request| { let hits = hits.clone(); async move {
        assert!(request.uri().path().ends_with("/models"));
        let n = hits.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        match n {
            0 => response(200, "application/json", r#"{"models":[{"slug":"fixture-model"},{"slug":"fixture-other"},{"slug":"fixture-image"}]}"#),
            1 => response(503, "text/plain", "fixture directory unavailable"),
            _ => response(200, "application/json", r#"{"data":[]}"#),
        }
    }}).await;
    let (dir, service) = fixture();
    let id = add(&service, dir.path(), ClientId::Codex, port, "responses");
    let gateway = service.gateway(ClientId::Codex).unwrap();
    assert!(service
        .models(ClientId::Codex, &id, &gateway.view().revision, None, false)
        .await
        .unwrap()
        .models
        .is_empty());
    assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 0);
    ua(&service, ClientId::Codex);
    gateway
        .edit(
            Edit::ModelsProvider {
                id: id.clone(),
                allowed_models: Some(vec!["fixture-model".into()]),
            },
            &gateway.view().revision,
            dir.path(),
        )
        .unwrap();
    let models = service
        .models(ClientId::Codex, &id, &gateway.view().revision, None, true)
        .await
        .unwrap();
    assert_eq!(models.models.len(), 2);
    let reloaded = Service::new(dir.path(), service.0.gateways.clone()).unwrap();
    assert_eq!(
        reloaded
            .models(ClientId::Codex, &id, &gateway.view().revision, None, false)
            .await
            .unwrap()
            .models
            .len(),
        2
    );
    assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 1);
    let failed = reloaded
        .models(ClientId::Codex, &id, &gateway.view().revision, None, true)
        .await
        .unwrap();
    assert_eq!(failed.models.len(), 2);
    assert!(failed.error.is_some());
    assert_eq!(
        failed.error_detail.unwrap().body,
        "fixture directory unavailable"
    );
    assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 2);
    let saved = std::fs::read_to_string(dir.path().join("provider-tests.json")).unwrap();
    assert!(!saved.contains("fixture directory unavailable"));
    assert!(reloaded
        .models(ClientId::Codex, &id, &gateway.view().revision, None, false)
        .await
        .unwrap()
        .error
        .is_none());
    let empty = reloaded
        .models(ClientId::Codex, &id, &gateway.view().revision, None, true)
        .await
        .unwrap();
    assert!(empty.error.is_none());
    assert!(empty.models.is_empty());
    assert!(empty.default_model.is_empty());
    assert!(empty.fetched_at.is_some());
    let restarted = Service::new(dir.path(), service.0.gateways.clone()).unwrap();
    assert!(restarted
        .models(ClientId::Codex, &id, &gateway.view().revision, None, false)
        .await
        .unwrap()
        .models
        .is_empty());
    assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 3);
}
#[tokio::test]
async fn cancellation_restart_retires_appointments_and_preserves_history() {
    let port = server(|r| async {
        let _ = r.into_body().collect().await;
        tokio::time::sleep(Duration::from_secs(60)).await;
        response(200, "application/json", "{}")
    })
    .await;
    let (dir, service) = fixture();
    let id = add(&service, dir.path(), ClientId::Codex, port, "responses");
    ua(&service, ClientId::Codex);
    let job = service
        .start(request(&service, ClientId::Codex, &id))
        .unwrap();
    service.cancel(&job.id).unwrap();
    assert_eq!(completed(&service, &job.id).await.job.status, "cancelled");
    let path = dir.path().join("provider-tests.json");
    let mut saved: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    saved["jobs"][0]["status"] = json!("running");
    saved["jobs"][0]["canRetry"] = json!(true);
    saved["jobs"][0]["mode"] = json!("image");
    saved["history"] = json!([saved["jobs"][0].clone()]);
    std::fs::write(&path, serde_json::to_vec(&saved).unwrap()).unwrap();
    let reloaded = Service::new(dir.path(), service.0.gateways.clone()).unwrap();
    let state = reloaded.state(ClientId::Codex, &id).unwrap();
    assert_eq!(state.jobs[0].status, "interrupted");
    assert_eq!(state.jobs[0].mode, Mode::Image);
    assert!(!state.jobs[0].can_retry);
    // The copy of each job an older version kept apart is read past, and gone
    // from the file once it is written again.
    let rewritten: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    assert!(rewritten.get("history").is_none());
    reloaded.tick(now(), false).unwrap();
    assert_eq!(reloaded.state(ClientId::Codex, &id).unwrap().jobs.len(), 1);
}
#[test]
fn smart_tiers_and_config_versions() {
    for (count, want) in [
        (0, None),
        (1, Some(30)),
        (2, Some(30)),
        (3, Some(25)),
        (9, Some(25)),
        (10, Some(20)),
        (29, Some(20)),
        (30, Some(15)),
        (59, Some(15)),
        (60, Some(10)),
        (119, Some(10)),
        (120, Some(5)),
    ] {
        assert_eq!(scheduler::smart_interval(count, 5), want);
        assert_eq!(
            scheduler::smart_interval(count, 17),
            want.map(|v| v.max(17))
        );
    }
    assert_eq!(scheduler::smart_interval(1000, 20), Some(20));
    let (dir, service) = fixture();
    let id = add(&service, dir.path(), ClientId::Codex, 1, "responses");
    seed_catalog(&service, &id, &[DEFAULT_DETECTION_MODEL]);
    let state = service.state(ClientId::Codex, &id).unwrap();
    assert!(!state.detection.enabled);
    assert_eq!(state.detection.mode, "smart");
    let mut config = state.detection;
    config.interval_minutes = 0;
    assert!(service
        .set_detection(ClientId::Codex, &id, config.clone(), &state.revision)
        .is_err());
    config.interval_minutes = 15;
    config.enabled = true;
    service
        .set_detection(ClientId::Codex, &id, config, &state.revision)
        .unwrap();
    assert!(service
        .clear_mark(ClientId::Codex, &id, &state.revision)
        .is_err());
}
/// A model the samples of `lm_sample` fall short of: they read as Claude
/// Haiku, a downgrade of this one and of no GPT model.
const DOWNGRADED_MODEL: &str = "claude-opus-4.8";
/// Three groups a round, for the tests that count them. One is the default.
fn three_samples(service: &Service) {
    service
        .set_platform(
            ClientId::Codex,
            PlatformSettings {
                lm_detector_samples: 3,
                ..Default::default()
            },
        )
        .unwrap();
}
pub(super) fn fingerprint_response(text: &str) -> Response<Full<Bytes>> {
    response(
        200,
        "text/event-stream",
        format!(
            "data: {}\n\n",
            json!({"type":"response.completed","response":{"model":"fixture-returned","status":"completed","output":[{"type":"message","content":[{"type":"output_text","text":text}]}]}})
        ),
    )
}
/// Queues the provider and runs one scheduled round on it, asking for a model
/// the samples of `lm_sample` read as a downgrade of.
pub(super) async fn automatic_downgrade_round(service: &Service, id: &str) -> Detail {
    let gateway = service.gateway(ClientId::Codex).unwrap();
    if !gateway.test_candidates().unwrap()[0].queued {
        gateway
            .edit(
                Edit::QueueProvider {
                    id: id.into(),
                    queued: true,
                },
                &gateway.view().revision,
                service.0.path.parent().unwrap(),
            )
            .unwrap();
    }
    seed_catalog(service, id, &[DOWNGRADED_MODEL]);
    let state = service.state(ClientId::Codex, id).unwrap();
    let mut detection = state.detection;
    detection.enabled = true;
    detection.mode = "fixed".into();
    detection.model = DOWNGRADED_MODEL.into();
    detection.interval_minutes = 1;
    service
        .set_detection(ClientId::Codex, id, detection, &state.revision)
        .unwrap();
    service
        .0
        .data
        .lock()
        .saved
        .detection_timing
        .get_mut(&scope_key(ClientId::Codex, id))
        .unwrap()
        .anchor_at = Some(service.now() - 60_000);
    let mut request = fingerprint_request(service, id, 1);
    request.model = DOWNGRADED_MODEL.into();
    seed_catalog(service, id, &[DOWNGRADED_MODEL]);
    let job = service.start_job(request, true).unwrap();
    completed(service, &job.id).await
}
pub(super) fn fingerprint_request(service: &Service, id: &str, concurrency: usize) -> Request {
    let mut request = request(service, ClientId::Codex, id);
    request.kind = Kind::Fingerprint;
    request.model = "gpt-6-sol".into();
    request.concurrency = concurrency;
    seed_catalog(service, id, &[&request.model]);
    request
}
fn scheduled_fingerprint(service: &Service, home: &Path, id: &str) -> Job {
    let gateway = service.gateway(ClientId::Codex).unwrap();
    gateway
        .edit(
            Edit::QueueProvider {
                id: id.into(),
                queued: true,
            },
            &gateway.view().revision,
            home,
        )
        .unwrap();
    seed_catalog(service, id, &["gpt-6-sol"]);
    let state = service.state(ClientId::Codex, id).unwrap();
    let detection = Detection {
        enabled: true,
        mode: "fixed".into(),
        interval_minutes: 1,
        model: "gpt-6-sol".into(),
        ..state.detection
    };
    service
        .set_detection(ClientId::Codex, id, detection, &state.revision)
        .unwrap();
    let at = service.now();
    service.tick(at, false).unwrap();
    service.tick(at + 60_000, false).unwrap();
    service
        .state(ClientId::Codex, id)
        .unwrap()
        .jobs
        .into_iter()
        .find(|job| job.automatic)
        .unwrap()
}

#[tokio::test]
async fn remembered_connection_prompts_do_not_change_manual_or_scheduled_challenges() {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let capture = seen.clone();
    let port = server(move |r| {
        let capture = capture.clone();
        async move {
            let body = r.into_body().collect().await.unwrap().to_bytes();
            let value: Value = serde_json::from_slice(&body).unwrap();
            // A connection test sends its prompt in parts, a challenge as one string.
            let content = &value["input"][0]["content"];
            let text = content[0]["text"].as_str().or(content.as_str()).unwrap();
            capture.lock().push(text.to_owned());
            if text == "fixture saved greeting" {
                response(
                    200,
                    "application/json",
                    r#"{"output_text":"fixture reply"}"#,
                )
            } else {
                fingerprint_response(&lm_sample(0))
            }
        }
    })
    .await;
    let (dir, service) = fixture();
    let id = add(&service, dir.path(), ClientId::Codex, port, "responses");
    ua(&service, ClientId::Codex);
    let mut connection = request(&service, ClientId::Codex, &id);
    connection.prompt = Some("fixture saved greeting".into());
    service
        .set_prompt(connection.prompt.clone().unwrap())
        .unwrap();
    let job = service.start(connection).unwrap();
    completed(&service, &job.id).await;
    let mut manual = fingerprint_request(&service, &id, 1);
    manual.prompt = Some("fixture ignored fingerprint prompt".into());
    let manual = service.start(manual).unwrap();
    assert_eq!(
        completed(&service, &manual.id).await.job.status,
        "completed"
    );
    let automatic = scheduled_fingerprint(&service, dir.path(), &id);
    assert_eq!(
        completed(&service, &automatic.id).await.job.status,
        "completed"
    );
    assert_eq!(
        service
            .state(ClientId::Codex, &id)
            .unwrap()
            .connection_prompt,
        "fixture saved greeting"
    );
    let seen = seen.lock();
    assert!(seen.len() >= 3);
    for challenge in &seen[1..] {
        // Every language of the challenge names the range's upper end.
        assert!(challenge.contains("355"));
        assert!(!challenge.contains("fixture"));
    }
}

#[tokio::test]
async fn strict_client_gate_accepts_local_identity_for_every_codex_test_path() {
    for (user_agent, originator) in [
        ("codex_cli_rs/0.1.2 (fixture; arm64)", "codex_cli_rs"),
        (
            "Codex Desktop/0.1.2 (fixture; arm64) exact  spaces",
            "Codex Desktop",
        ),
    ] {
        let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let hits = calls.clone();
        let port = server(move |r| {
            let hits = hits.clone();
            async move {
                hits.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                // All configured fingerprint signals are ANDed by Sub2API.
                let ua = r.headers().get("user-agent").unwrap().to_str().unwrap();
                let official = ua.starts_with("codex_cli_rs/0.1.2")
                    || ua.starts_with("Codex Desktop/0.1.2");
                let engine = r.headers().keys().any(|key| key.as_str().starts_with("x-codex-"));
                let session = r.headers().get("session-id").is_some_and(|v| v == SESSION_ID);
                let thread = r.headers().get("thread-id").is_some_and(|v| v == THREAD_ID);
                if !official || !engine || !session || !thread {
                    return response(403, "application/json", r#"{"error":{"message":"This account only allows Codex official clients","type":"forbidden_error"}}"#);
                }
                assert_eq!(ua, user_agent);
                assert_eq!(r.headers()["originator"], originator);
                assert_eq!(r.headers()["x-codex-installation-id"], INSTALLATION_ID);
                assert_eq!(r.headers()["authorization"], "Bearer fixture-test-token");
                if r.uri().path().ends_with("/models") {
                    response(200, "application/json", r#"{"data":[{"id":"gpt-6-sol"}]}"#)
                } else {
                    let body = r.into_body().collect().await.unwrap().to_bytes();
                    let body: Value = serde_json::from_slice(&body).unwrap();
                    if body["client_metadata"]["x-codex-installation-id"] != INSTALLATION_ID {
                        return response(403, "application/json", r#"{"error":{"message":"This account only allows Codex official clients"}}"#);
                    }
                    fingerprint_response(&lm_sample(0))
                }
            }
        }).await;
        let (dir, service) = fixture();
        let id = add(&service, dir.path(), ClientId::Codex, port, "responses");
        let gateway = service.gateway(ClientId::Codex).unwrap();
        identity(gateway, user_agent.as_bytes(), originator);
        let target = gateway.test_target(&id, None).unwrap();
        let old = reqwest::Client::builder()
            .no_proxy()
            .build()
            .unwrap()
            .post(target.url("/v1/responses").unwrap())
            .header("user-agent", user_agent)
            .json(&json!({}))
            .send()
            .await
            .unwrap();
        assert_eq!(old.status(), 403);
        for missing in ["session-id", "thread-id", "client_metadata"] {
            let mut headers = target.headers.clone();
            headers.remove(missing);
            let body = if missing == "client_metadata" {
                json!({})
            } else {
                json!({"client_metadata": target.codex_metadata().unwrap()})
            };
            let rejected = reqwest::Client::builder()
                .no_proxy()
                .build()
                .unwrap()
                .post(target.url("/v1/responses").unwrap())
                .headers(headers)
                .json(&body)
                .send()
                .await
                .unwrap();
            assert_eq!(rejected.status(), 403, "missing {missing}");
        }
        let models = service
            .models(ClientId::Codex, &id, &gateway.view().revision, None, true)
            .await
            .unwrap();
        assert!(models.error.is_none());
        assert_eq!(models.models[0].id, "gpt-6-sol");
        let connection = service
            .start(request(&service, ClientId::Codex, &id))
            .unwrap();
        assert_eq!(
            completed(&service, &connection.id).await.job.status,
            "completed"
        );
        let fingerprint = service
            .start(fingerprint_request(&service, &id, 1))
            .unwrap();
        assert_eq!(
            completed(&service, &fingerprint.id).await.job.status,
            "completed"
        );
        let automatic = scheduled_fingerprint(&service, dir.path(), &id);
        assert_eq!(
            completed(&service, &automatic.id).await.job.status,
            "completed"
        );
        assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 8);
        let state = service.state(ClientId::Codex, &id).unwrap();
        assert!(state.degraded.is_empty());
        assert!(gateway.test_candidates().unwrap()[0].queued);
        assert_eq!(gateway.successful_user_agent().unwrap(), user_agent);
        assert!(gateway
            .detection_request_counts(service.now())
            .unwrap()
            .is_empty());
        let saved = std::fs::read_to_string(dir.path().join("provider-tests.json")).unwrap();
        assert!(!saved.contains(INSTALLATION_ID));
        assert!(!saved.contains(user_agent));
        assert!(!saved.contains(SESSION_ID));
        assert!(!saved.contains(THREAD_ID));
    }
}

#[tokio::test]
async fn codex_identity_reads_selected_home_and_blocks_invalid_data_without_network() {
    let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let hits = calls.clone();
    let port = server(move |_| {
        let hits = hits.clone();
        async move {
            hits.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            response(200, "application/json", "{}")
        }
    })
    .await;
    let (dir, service) = fixture();
    let id = add(&service, dir.path(), ClientId::Codex, port, "responses");
    let gateway = service.gateway(ClientId::Codex).unwrap();
    identity(gateway, b"Codex Desktop/0.1.2 (fixture)", "Codex Desktop");
    seed_catalog(&service, &id, &["fixture-model"]);
    let selected = dir.path().join("selected-codex");
    std::fs::create_dir(&selected).unwrap();
    gateway.observe_home(&selected);
    assert!(gateway
        .test_target(&id, None)
        .err()
        .unwrap()
        .message
        .contains("正常 Codex 请求"));
    identity(gateway, b"Codex Desktop/0.1.2 (fixture)", "Codex Desktop");
    let file = selected.join("installation_id");
    let missing = gateway.test_target(&id, None).err().unwrap().message;
    assert!(missing.contains("未找到 Codex installation_id"));
    assert!(!file.exists());
    let selected_id = "aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee";
    let raw = format!("{selected_id}\n");
    std::fs::write(&file, &raw).unwrap();
    let target = gateway.test_target(&id, None).unwrap();
    assert_eq!(target.headers["x-codex-installation-id"], selected_id);
    assert_eq!(target.headers["originator"], "Codex Desktop");
    assert_eq!(std::fs::read_to_string(&file).unwrap(), raw);
    for invalid in [vec![], b"not-a-uuid".to_vec(), vec![0xff], vec![b'x'; 129]] {
        std::fs::write(&file, &invalid).unwrap();
        let error = service
            .start(request(&service, ClientId::Codex, &id))
            .err()
            .unwrap();
        assert!(error.message.contains("installation_id"));
        assert!(service
            .models(ClientId::Codex, &id, &gateway.view().revision, None, true)
            .await
            .is_err());
        let cached = service
            .models(ClientId::Codex, &id, &gateway.view().revision, None, false)
            .await
            .unwrap();
        assert_eq!(cached.models[0].id, "fixture-model");
        assert_eq!(std::fs::read(&file).unwrap(), invalid);
    }
    std::fs::remove_file(&file).unwrap();
    std::fs::create_dir(&file).unwrap();
    assert!(gateway
        .test_target(&id, None)
        .err()
        .unwrap()
        .message
        .contains("无法读取 Codex installation_id"));
    std::fs::remove_dir(&file).unwrap();
    std::fs::write(&file, selected_id).unwrap();
    for invalid in [
        b"missing-version".as_slice(),
        b"/0.1.2",
        b"codex_cli_rs/",
        b"codex\tcli/0.1.2",
    ] {
        identity(gateway, invalid, "codex_cli_rs");
        assert!(gateway
            .test_target(&id, None)
            .err()
            .unwrap()
            .message
            .contains("User-Agent 格式无效"));
    }
    assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 0);
}

#[tokio::test]
async fn client_restrictions_keep_complete_redacted_errors_without_retry_or_degradation() {
    let error = json!({"error":{"message":format!("This account only allows Codex official clients; {INSTALLATION_ID}; {SESSION_ID}; {THREAD_ID}; fixture-test-token; fixture end-marker"),"type":"forbidden_error"}});
    let stream = format!(
        "event: response.failed\ndata: {}\n\n",
        json!({"type":"response.failed","response":{"status":"failed","error":error["error"]}})
    );
    for (status, mime, body) in [
        (403, "application/json", format!("{error}{stream}")),
        (200, "application/json", error.to_string()),
        (200, "text/event-stream", stream),
    ] {
        let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let hits = calls.clone();
        let port = server(move |_| {
            let hits = hits.clone();
            let body = body.clone();
            async move {
                hits.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                response(status, mime, body)
            }
        })
        .await;
        let (dir, service) = fixture();
        let id = add(&service, dir.path(), ClientId::Codex, port, "responses");
        ua(&service, ClientId::Codex);
        three_samples(&service);
        let gateway = service.gateway(ClientId::Codex).unwrap();
        let models = service
            .models(ClientId::Codex, &id, &gateway.view().revision, None, true)
            .await
            .unwrap();
        assert!(models.error.is_some());
        let detail = models.error_detail.unwrap();
        assert_eq!(detail.http_status, Some(status));
        assert!(detail.message.starts_with(errors::CLIENT_RESTRICTED));
        assert!(detail.body.contains("fixture end-marker"));
        assert!(!detail.body.contains(INSTALLATION_ID));
        let connection = service
            .start(request(&service, ClientId::Codex, &id))
            .unwrap();
        let done = completed(&service, &connection.id).await;
        assert_eq!(done.job.error.as_deref(), Some(errors::CLIENT_RESTRICTED));
        let detail = done.output.unwrap().error.unwrap();
        assert_eq!(detail.http_status, Some(status));
        assert!(detail.message.starts_with(errors::CLIENT_RESTRICTED));
        assert!(detail.body.contains("fixture end-marker"));
        assert!(!detail.body.contains(INSTALLATION_ID));
        assert!(!detail.body.contains("fixture-test-token"));
        assert!(!detail.truncated);
        let manual = service
            .start(fingerprint_request(&service, &id, 1))
            .unwrap();
        completed(&service, &manual.id).await;
        let automatic = scheduled_fingerprint(&service, dir.path(), &id);
        for job_id in [manual.id, automatic.id] {
            let done = completed(&service, &job_id).await;
            assert_eq!(done.job.status, "failed");
            assert_eq!(done.job.error.as_deref(), Some(errors::CLIENT_RESTRICTED));
            assert!(!done.job.can_retry);
            assert!(done.job.report.is_none());
            assert_eq!(done.job.groups.iter().map(|g| g.attempts).sum::<usize>(), 1);
            assert!(done.job.groups.iter().all(|g| !g.retryable));
            let detail = &done.output.as_ref().unwrap().group_errors[&0];
            assert_eq!(detail.http_status, Some(status));
            assert!(detail.message.starts_with(errors::CLIENT_RESTRICTED));
            assert!(detail.body.contains("fixture end-marker"));
            let serialized = serde_json::to_string(&done).unwrap();
            assert!(!serialized.contains(INSTALLATION_ID));
            assert!(!serialized.contains("fixture-test-token"));
            assert!(!serialized.contains(SESSION_ID));
            assert!(!serialized.contains(THREAD_ID));
            assert!(service.retry(&job_id).is_err());
        }
        assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 4);
        assert!(service
            .state(ClientId::Codex, &id)
            .unwrap()
            .degraded
            .is_empty());
        assert!(gateway.test_candidates().unwrap()[0].queued);
        let saved = std::fs::read_to_string(dir.path().join("provider-tests.json")).unwrap();
        assert!(!saved.contains(INSTALLATION_ID));
        assert!(!saved.contains("fixture end-marker"));
    }
    assert_eq!(
        fingerprint_stream::failure(
            403,
            &json!({"error":{"message":"fixture permission denied"}})
        )
        .code,
        "auth_or_quota"
    );
}

#[tokio::test]
async fn fingerprint_completes_all_three_groups_at_either_concurrency() {
    for concurrency in [1, 3] {
        let hits = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let count = hits.clone();
        let barrier = Arc::new(tokio::sync::Barrier::new(concurrency));
        let port = server(move |r| {
            let count = count.clone();
            let barrier = barrier.clone();
            async move {
                let _ = r.into_body().collect().await.unwrap();
                let n = count.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                barrier.wait().await;
                fingerprint_response(&lm_sample(n))
            }
        })
        .await;
        let (dir, service) = fixture();
        let id = add(&service, dir.path(), ClientId::Codex, port, "responses");
        ua(&service, ClientId::Codex);
        three_samples(&service);
        let job = service
            .start(fingerprint_request(&service, &id, concurrency))
            .unwrap();
        let detail = completed(&service, &job.id).await;
        assert_eq!(detail.job.status, "completed");
        assert_eq!(hits.load(std::sync::atomic::Ordering::SeqCst), 3);
        assert!(detail.job.completion_reason.is_none());
        assert_eq!(detail.job.report.as_ref().unwrap()["used_outputs"], 3);
        assert!(detail.job.groups.iter().all(|g| g.attempts == 1));
        assert_shown_results(&detail.job);
        assert!(service
            .state(ClientId::Codex, &id)
            .unwrap()
            .degraded
            .is_empty());
        assert_eq!(
            service
                .gateway(ClientId::Codex)
                .unwrap()
                .detection_request_counts(service.now())
                .unwrap()
                .get(&id)
                .copied()
                .unwrap_or(0),
            0
        );
    }
}
#[tokio::test]
async fn failed_groups_retry_without_replaying_successful_groups() {
    let hits = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let count = hits.clone();
    let port = server(move |r| {
        let count = count.clone();
        async move {
            assert_eq!(r.headers()["user-agent"], "fixture-business/1.0 exact  UA");
            assert_eq!(r.headers()["originator"], "fixture-business");
            assert_eq!(r.headers()["x-codex-installation-id"], INSTALLATION_ID);
            assert_eq!(r.headers()["session-id"], SESSION_ID);
            assert_eq!(r.headers()["thread-id"], THREAD_ID);
            let body = r.into_body().collect().await.unwrap().to_bytes();
            assert_eq!(
                serde_json::from_slice::<Value>(&body).unwrap()["client_metadata"]
                    ["x-codex-installation-id"],
                INSTALLATION_ID
            );
            let n = count.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            fingerprint_response(&if n < 2 {
                "1, 2, 3".into()
            } else {
                lm_sample(n % 3)
            })
        }
    })
    .await;
    let (dir, service) = fixture();
    let id = add(&service, dir.path(), ClientId::Codex, port, "responses");
    ua(&service, ClientId::Codex);
    three_samples(&service);
    let job = service
        .start(fingerprint_request(&service, &id, 1))
        .unwrap();
    let before = completed(&service, &job.id).await;
    assert!(before.job.can_retry);
    let original_version = before.job.resource_version.clone();
    let original_challenges = {
        let data = service.0.data.lock();
        assert!(
            data.contexts[&job.id].lm.is_none(),
            "idle retry context must not hold the bank in RAM"
        );
        data.contexts[&job.id].challenges.clone()
    };
    assert!(service.0.lm.lock().is_none());
    assert_eq!(before.job.groups[2].status, "completed");
    let output = before.output.unwrap().groups[&2].clone();
    // A later business request must not change the identity of this job's retry.
    identity(
        service.gateway(ClientId::Codex).unwrap(),
        b"fixture-new/2.0",
        "fixture-new",
    );
    // A failed `retry()` must also drop the bank it loaded to compare versions.
    {
        let mut data = service.0.data.lock();
        data.saved
            .jobs
            .iter_mut()
            .find(|j| j.id == job.id)
            .unwrap()
            .resource_version = json!({"revision":"ffffffffffffffffffffffffffffffffffffffff"});
    }
    assert!(service.retry(&job.id).is_err());
    assert!(
        service.0.lm.lock().is_none(),
        "failed retry must not leave the bank pinned in idle RAM"
    );
    {
        let mut data = service.0.data.lock();
        data.saved
            .jobs
            .iter_mut()
            .find(|j| j.id == job.id)
            .unwrap()
            .resource_version = original_version.clone();
    }
    service.retry(&job.id).unwrap();
    assert_eq!(
        service
            .0
            .data
            .lock()
            .contexts
            .get(&job.id)
            .map(|c| c.challenges.clone()),
        Some(original_challenges)
    );
    let after = completed(&service, &job.id).await;
    assert_eq!(after.job.groups[2].attempts, 1);
    assert_eq!(after.output.unwrap().groups[&2], output);
    assert!(hits.load(std::sync::atomic::Ordering::SeqCst) > 3);
    assert!(after.job.groups[0].attempts > 1);
    assert_eq!(
        after.job.report.as_ref().unwrap()["bank_version"],
        original_version
    );
    assert!(!after.job.can_retry);
    assert!(!service.0.data.lock().contexts.contains_key(&job.id));
}
#[tokio::test]
async fn automatic_summary_dequeues_and_manual_tests_never_change_queue() {
    let port = server(|r| async {
        let _ = r.into_body().collect().await.unwrap();
        fingerprint_response(&lm_sample(0))
    })
    .await;
    let (dir, service) = fixture();
    let id = add(&service, dir.path(), ClientId::Codex, port, "responses");
    ua(&service, ClientId::Codex);
    let gateway = service.gateway(ClientId::Codex).unwrap();
    gateway
        .edit(
            Edit::QueueProvider {
                id: id.clone(),
                queued: true,
            },
            &gateway.view().revision,
            dir.path(),
        )
        .unwrap();
    // What the samples read as is a downgrade of the model asked for.
    let downgraded = || {
        let mut request = fingerprint_request(&service, &id, 1);
        request.model = DOWNGRADED_MODEL.into();
        seed_catalog(&service, &id, &[DOWNGRADED_MODEL]);
        request
    };
    let manual = service.start(downgraded()).unwrap();
    let manual = completed(&service, &manual.id).await;
    assert_eq!(
        manual.job.report.as_ref().unwrap()["disposition"],
        "downgrade"
    );
    assert!(service
        .state(ClientId::Codex, &id)
        .unwrap()
        .degraded
        .is_empty());
    assert!(gateway.test_candidates().unwrap()[0].queued);
    let result = automatic_downgrade_round(&service, &id).await;
    let job = &result.job;
    assert!(result.job.completion_reason.is_none());
    assert_eq!(
        result.job.groups.iter().map(|g| g.attempts).sum::<usize>(),
        1
    );
    assert!(!gateway.test_candidates().unwrap()[0].queued);
    let state = service.state(ClientId::Codex, &id).unwrap();
    assert!(state.degraded[&id].queue_removed);
    assert!(service.detail(&job.id).unwrap().job.report.is_some());
    {
        let mut data = service.0.data.lock();
        let mut next = data.saved.clone();
        next.jobs.retain(|j| j.id != job.id);
        service.save(&mut data, next).unwrap();
        assert!(!data.outputs.contains_key(&job.id));
    }
    assert!(service.detail(&job.id).is_err());
    service
        .clear_mark(ClientId::Codex, &id, &state.revision)
        .unwrap();
    assert!(!gateway.test_candidates().unwrap()[0].queued);
    assert!(service
        .state(ClientId::Codex, &id)
        .unwrap()
        .degraded
        .is_empty());
    let manual = service
        .start(fingerprint_request(&service, &id, 1))
        .unwrap();
    assert_eq!(
        completed(&service, &manual.id).await.job.status,
        "completed"
    );
    assert!(!gateway.test_candidates().unwrap()[0].queued);
}
#[tokio::test]
async fn a_provider_has_one_job_and_queued_cancellation_does_not_dispatch() {
    let hits = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let count = hits.clone();
    let port = server(move |_| {
        let count = count.clone();
        async move {
            count.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            response(200, "application/json", r#"{"output_text":"fixture"}"#)
        }
    })
    .await;
    let (dir, service) = fixture();
    let id = add(&service, dir.path(), ClientId::Codex, port, "responses");
    ua(&service, ClientId::Codex);
    let permit = service.0.jobs.clone().acquire_many_owned(2).await.unwrap();
    let request = request(&service, ClientId::Codex, &id);
    let job = service.start(request.clone()).unwrap();
    assert!(service.start(request).is_err());
    assert!(service.0.data.lock().contexts[&job.id].lm.is_none());
    service.cancel(&job.id).unwrap();
    assert_eq!(completed(&service, &job.id).await.job.status, "cancelled");
    assert!(!service.0.data.lock().contexts.contains_key(&job.id));
    assert!(service.detail(&job.id).unwrap().output.is_some());
    drop(permit);
    assert_eq!(hits.load(std::sync::atomic::Ordering::SeqCst), 0);
}
#[tokio::test]
async fn detection_resets_after_sleep_and_exits_without_accumulating_periods() {
    let (dir, service) = fixture();
    let id = add(&service, dir.path(), ClientId::Codex, 1, "responses");
    ua(&service, ClientId::Codex);
    let gateway = service.gateway(ClientId::Codex).unwrap();
    gateway
        .edit(
            Edit::QueueProvider {
                id: id.clone(),
                queued: true,
            },
            &gateway.view().revision,
            dir.path(),
        )
        .unwrap();
    seed_catalog(&service, &id, &[DEFAULT_DETECTION_MODEL]);
    let state = service.state(ClientId::Codex, &id).unwrap();
    let mut detection = state.detection;
    detection.enabled = true;
    service
        .set_detection(ClientId::Codex, &id, detection.clone(), &state.revision)
        .unwrap();
    let at = service.now();
    service.tick(at, false).unwrap();
    assert_eq!(
        service
            .state(ClientId::Codex, &id)
            .unwrap()
            .detection_status[0]
            .status,
        "idle"
    );
    detection.mode = "fixed".into();
    detection.interval_minutes = 5;
    service
        .set_detection(
            ClientId::Codex,
            &id,
            detection,
            &service.state(ClientId::Codex, &id).unwrap().revision,
        )
        .unwrap();
    service.tick(at, false).unwrap();
    assert_eq!(
        service
            .state(ClientId::Codex, &id)
            .unwrap()
            .detection_status[0]
            .next_at,
        Some(at + 300_000)
    );
    service.tick(at + 3_600_000, true).unwrap();
    assert!(service.state(ClientId::Codex, &id).unwrap().jobs.is_empty());
    assert_eq!(
        service
            .state(ClientId::Codex, &id)
            .unwrap()
            .detection_status[0]
            .next_at,
        Some(at + 3_900_000)
    );
    gateway
        .edit(
            Edit::QueueProvider {
                id: id.clone(),
                queued: false,
            },
            &gateway.view().revision,
            dir.path(),
        )
        .unwrap();
    service.tick(at + 3_900_000, false).unwrap();
    assert!(service.state(ClientId::Codex, &id).unwrap().jobs.is_empty());
    gateway
        .edit(
            Edit::QueueProvider {
                id: id.clone(),
                queued: true,
            },
            &gateway.view().revision,
            dir.path(),
        )
        .unwrap();
    service.tick(at + 4_200_000, false).unwrap();
    assert_eq!(
        service
            .state(ClientId::Codex, &id)
            .unwrap()
            .detection_status[0]
            .next_at,
        Some(at + 4_500_000)
    );
    let permit = service.0.jobs.clone().acquire_many_owned(2).await.unwrap();
    service.tick(at + 4_500_000, false).unwrap();
    let idjob = service.state(ClientId::Codex, &id).unwrap().jobs[0]
        .id
        .clone();
    gateway
        .edit(
            Edit::QueueProvider {
                id: id.clone(),
                queued: false,
            },
            &gateway.view().revision,
            dir.path(),
        )
        .unwrap();
    service.tick(at + 4_500_001, false).unwrap();
    assert_eq!(completed(&service, &idjob).await.job.status, "cancelled");
    drop(permit);
}

#[tokio::test]
async fn a_search_taker_connection_uses_ordinary_chat_and_streamed_text() {
    let port = server(|request| async {
        assert!(request.uri().path().ends_with("/responses"));
        let body: Value = serde_json::from_slice(&request.into_body().collect().await.unwrap().to_bytes()).unwrap();
        assert!(body.get("tools").is_none());
        assert_eq!(body["input"][0]["content"][0]["type"], "input_text");
        assert_eq!(body["stream"], true);
        response(200, "text/event-stream", concat!(
            "data: {\"type\":\"response.output_text.delta\",\"delta\":\"Hello\"}\n\n",
            "data: {\"type\":\"response.completed\",\"response\":{\"model\":\"fixture-returned\",\"status\":\"completed\"}}\n\n"
        ))
    }).await;
    let (dir, service) = fixture();
    let id = add(&service, dir.path(), ClientId::Codex, port, "responses");
    ua(&service, ClientId::Codex);
    let gateway = service.gateway(ClientId::Codex).unwrap();
    let previous = gateway.view();
    gateway
        .edit(
            Edit::SaveProvider {
                delegate: crate::gateway::DelegateEdit {
                    take_web_search: Some(true),
                    ..Default::default()
                },
                id: Some(id.clone()),
                base_url: format!("http://127.0.0.1:{port}/v1"),
                token: String::new(),
                quota_access_token: None,
                name: None,
                end_on_message_stop: None,
                filter_count_tokens: None,
                buffer_complete_response: None,
                endless_mode: None,
                upstream_retry_seconds: None,
                normal_retry_seconds: None,
                risk_codes: None,
                retry_intensity: None,
                limit_retry_seconds: None,
                limit_rest_seconds: None,
                quota_off: None,
            },
            &previous.revision,
            dir.path(),
        )
        .unwrap();
    assert!(gateway.view().providers[0].take_web_search);
    let job = service
        .start(request(&service, ClientId::Codex, &id))
        .unwrap();
    let detail = completed(&service, &job.id).await;
    assert_eq!(detail.job.mode, Mode::Text);
    assert_eq!(detail.job.status, "completed");
    assert_eq!(detail.output.unwrap().text, "Hello");
    assert_eq!(
        detail.job.returned_model.as_deref(),
        Some("fixture-returned")
    );
    assert_eq!(
        gateway
            .detection_request_counts(now())
            .unwrap()
            .get(&id)
            .copied()
            .unwrap_or(0),
        0
    );
    // A provider that takes searches is an ordinary one as well.
    assert!(service.start(fingerprint_request(&service, &id, 1)).is_ok());
}

#[tokio::test]
async fn defaults_use_each_provider_catalog_and_missing_catalog_uses_platform_default() {
    let (dir, service) = fixture();
    ua(&service, ClientId::Codex);
    let mut ids = vec![];
    for name in ["fixture-alpha", "fixture-beta"] {
        let port = server(move |r| async move {
            if r.uri().path().ends_with("/models") {
                response(
                    200,
                    "application/json",
                    json!({"data":[{"id":name}]}).to_string(),
                )
            } else {
                let body: Value =
                    serde_json::from_slice(&r.into_body().collect().await.unwrap().to_bytes())
                        .unwrap();
                assert_eq!(body["model"], name);
                response(200, "application/json", r#"{"output_text":"Hello"}"#)
            }
        })
        .await;
        ids.push(add(
            &service,
            dir.path(),
            ClientId::Codex,
            port,
            "responses",
        ));
    }
    for id in &ids {
        service
            .models(
                ClientId::Codex,
                id,
                &service.gateway(ClientId::Codex).unwrap().view().revision,
                None,
                true,
            )
            .await
            .unwrap();
    }
    for (id, name) in ids.iter().zip(["fixture-alpha", "fixture-beta"]) {
        let mut r = request(&service, ClientId::Codex, id);
        r.model.clear();
        let job = service.start(r).unwrap();
        assert_eq!(job.requested_model, name);
        assert_eq!(completed(&service, &job.id).await.job.status, "completed");
    }
    service.0.data.lock().saved.models.clear();
    let permit = service.0.jobs.clone().acquire_many_owned(2).await.unwrap();
    let mut r = request(&service, ClientId::Codex, &ids[0]);
    r.model.clear();
    let job = service.start(r).unwrap();
    assert_eq!(
        job.requested_model,
        connection::default_model(ClientId::Codex)
    );
    service.cancel(&job.id).unwrap();
    completed(&service, &job.id).await;
    drop(permit);
}

#[tokio::test]
async fn last_manual_models_stay_per_provider_across_restart_and_ignore_scheduled_rounds() {
    let port = server(|_| async { fingerprint_response(&lm_sample(0)) }).await;
    let (dir, service) = fixture();
    let id = add(&service, dir.path(), ClientId::Codex, port, "responses");
    let other = add(&service, dir.path(), ClientId::Codex, port, "responses");
    ua(&service, ClientId::Codex);
    let last = |service: &Service, id: &str| {
        let last = service.state(ClientId::Codex, id).unwrap().last_models;
        (last.connection, last.fingerprint)
    };
    assert_eq!(last(&service, &id), (String::new(), String::new()));

    for provider in [&id, &other] {
        let job = service
            .start(request(&service, ClientId::Codex, provider))
            .unwrap();
        completed(&service, &job.id).await;
        assert_eq!(last(&service, provider).0, "fixture-model");
    }
    // The default choice is kept as picked; only the job records what it resolved to.
    let mut default = request(&service, ClientId::Codex, &other);
    default.model.clear();
    let job = service.start(default).unwrap();
    assert_eq!(
        job.requested_model,
        connection::default_model(ClientId::Codex)
    );
    completed(&service, &job.id).await;
    assert_eq!(last(&service, &other), (String::new(), String::new()));

    let mut manual = fingerprint_request(&service, &id, 1);
    manual.model = "fixture-manual".into();
    seed_catalog(&service, &id, &[&manual.model]);
    let manual = service.start(manual).unwrap();
    completed(&service, &manual.id).await;
    let automatic = scheduled_fingerprint(&service, dir.path(), &id);
    assert_eq!(automatic.requested_model, "gpt-6-sol");
    completed(&service, &automatic.id).await;

    let reopened = Service::new(dir.path(), service.0.gateways.clone()).unwrap();
    assert_eq!(
        last(&reopened, &id),
        ("fixture-model".into(), "fixture-manual".into())
    );
    assert_eq!(last(&reopened, &other), (String::new(), String::new()));
}

#[tokio::test]
async fn ordinary_chat_rejects_empty_and_incomplete_responses() {
    for (mime, body) in [
        ("application/json", r#"{"output":[]}"#),
        (
            "text/event-stream",
            "data: {\"type\":\"response.output_text.delta\",\"delta\":\"partial\"}\n\n",
        ),
        ("application/json", r#"{"error":{"message":"fixture"}}"#),
    ] {
        let port = server(move |_| async move { response(200, mime, body) }).await;
        let (dir, service) = fixture();
        let id = add(&service, dir.path(), ClientId::Codex, port, "responses");
        ua(&service, ClientId::Codex);
        let job = service
            .start(request(&service, ClientId::Codex, &id))
            .unwrap();
        assert_eq!(completed(&service, &job.id).await.job.status, "failed");
    }
}

pub(super) fn enable_detection(service: &Service, home: &Path, id: &str, mode: &str, minimum: u32) {
    enable_detection_of(service, home, id, mode, minimum, "gpt-6-sol");
}
fn enable_detection_of(
    service: &Service,
    home: &Path,
    id: &str,
    mode: &str,
    minimum: u32,
    model: &str,
) {
    let gateway = service.gateway(ClientId::Codex).unwrap();
    gateway
        .edit(
            Edit::QueueProvider {
                id: id.into(),
                queued: true,
            },
            &gateway.view().revision,
            home,
        )
        .unwrap();
    seed_catalog(service, id, &[model]);
    let state = service.state(ClientId::Codex, id).unwrap();
    service
        .set_detection(
            ClientId::Codex,
            id,
            Detection {
                enabled: true,
                mode: mode.into(),
                model: model.into(),
                interval_minutes: 1,
                min_interval_minutes: minimum,
                ..Default::default()
            },
            &state.revision,
        )
        .unwrap();
}
fn status(service: &Service, id: &str) -> DetectionStatus {
    service.state(ClientId::Codex, id).unwrap().detection_status[0].clone()
}
#[tokio::test]
async fn smart_schedule_is_independent_durable_and_sampling_does_not_move_deadlines() {
    let (dir, service) = fixture();
    let a = add(&service, dir.path(), ClientId::Codex, 1, "responses");
    let b = add(&service, dir.path(), ClientId::Codex, 2, "responses");
    let gateway = service.gateway(ClientId::Codex).unwrap();
    gateway
        .edit(
            Edit::Mode {
                mode: "auto".into(),
            },
            &gateway.view().revision,
            dir.path(),
        )
        .unwrap();
    let at = service.now();
    ua(&service, ClientId::Codex);
    business_requests(&service, &a, 1, at);
    business_requests(&service, &b, 120, at);
    enable_detection(&service, dir.path(), &a, "smart", 5);
    enable_detection(&service, dir.path(), &b, "smart", 17);
    service.tick(at, false).unwrap();
    assert_eq!(status(&service, &a).recent_requests, Some(1));
    assert_eq!(status(&service, &a).interval_minutes, Some(30));
    assert_eq!(status(&service, &a).next_at, Some(at + 1_800_000));
    assert_eq!(status(&service, &b).recent_requests, Some(120));
    assert_eq!(status(&service, &b).interval_minutes, Some(17));
    let b_version = service.state(ClientId::Codex, &b).unwrap().revision;
    let b_due = status(&service, &b).next_at;
    let a_version = service.state(ClientId::Codex, &a).unwrap().revision;
    business_requests(&service, &a, 65, at + 60_000);
    service.tick(at + 60_000, false).unwrap();
    assert_eq!(status(&service, &a).interval_minutes, Some(10));
    assert_eq!(status(&service, &a).next_at, Some(at + 600_000));
    assert_eq!(
        service.state(ClientId::Codex, &a).unwrap().revision,
        a_version
    );
    let mut config = service.state(ClientId::Codex, &a).unwrap().detection;
    config.min_interval_minutes = 20;
    service
        .set_detection(ClientId::Codex, &a, config, &a_version)
        .unwrap();
    service.tick(at + 61_000, false).unwrap();
    assert_eq!(status(&service, &a).next_at, Some(at + 1_200_000));
    assert_eq!(status(&service, &b).next_at, b_due);
    assert_eq!(
        service.state(ClientId::Codex, &b).unwrap().revision,
        b_version
    );
    let restored = Service::new(dir.path(), service.0.gateways.clone()).unwrap();
    restored.tick(at + 62_000, false).unwrap();
    assert_eq!(status(&restored, &a).next_at, Some(at + 1_200_000));
    assert_eq!(status(&restored, &a).recent_requests, Some(65));
    assert_eq!(status(&restored, &b).next_at, b_due);
    business_requests(&restored, &a, 0, at + 122_000);
    restored.tick(at + 122_000, false).unwrap();
    assert_eq!(status(&restored, &a).status, "idle");
    assert_eq!(status(&restored, &a).next_at, None);
    business_requests(&restored, &a, 3, at + 182_000);
    restored.tick(at + 182_000, false).unwrap();
    assert_eq!(
        status(&restored, &a).next_at,
        Some(at + 182_000 + 1_500_000)
    );
}
#[tokio::test]
async fn queued_smart_work_rechecks_calls_before_dispatch_without_using_cooldown() {
    let (dir, service) = fixture();
    let id = add(&service, dir.path(), ClientId::Codex, 1, "responses");
    ua(&service, ClientId::Codex);
    let at = service.now();
    business_requests(&service, &id, 120, at);
    enable_detection(&service, dir.path(), &id, "smart", 5);
    let permit = service.0.jobs.clone().acquire_many_owned(2).await.unwrap();
    service.tick(at + 300_000, false).unwrap();
    let job = service.state(ClientId::Codex, &id).unwrap().jobs[0].clone();
    assert_eq!(job.status, "queued");
    business_requests(&service, &id, 0, at + 300_000);
    drop(permit);
    let result = completed(&service, &job.id).await;
    assert_eq!(result.job.status, "cancelled");
    assert!(result.job.started_at.is_none());
    assert!(
        service.0.data.lock().saved.detection_timing[&scope_key(ClientId::Codex, &id)]
            .last_started_at
            .is_none()
    );
    service.tick(at + 301_000, false).unwrap();
    assert_eq!(status(&service, &id).status, "idle");
}
#[tokio::test]
async fn started_work_survives_idle_sampling_and_cooldown_uses_start_not_completion() {
    let entered = Arc::new(tokio::sync::Notify::new());
    let release = Arc::new(tokio::sync::Notify::new());
    let incoming = entered.clone();
    let gate = release.clone();
    let first = Arc::new(std::sync::atomic::AtomicBool::new(true));
    let port = server(move |r| {
        let first = first.clone();
        let incoming = incoming.clone();
        let gate = gate.clone();
        async move {
            let _ = r.into_body().collect().await;
            if first.swap(false, std::sync::atomic::Ordering::SeqCst) {
                incoming.notify_one();
                gate.notified().await;
            }
            fingerprint_response(&lm_sample(0))
        }
    })
    .await;
    let (dir, service) = fixture();
    let at = service.now();
    let id = add(&service, dir.path(), ClientId::Codex, port, "responses");
    ua(&service, ClientId::Codex);
    business_requests(&service, &id, 120, at);
    enable_detection(&service, dir.path(), &id, "smart", 5);
    service.tick(at + 300_000, false).unwrap();
    tokio::time::timeout(Duration::from_secs(5), entered.notified())
        .await
        .unwrap();
    let job = service.state(ClientId::Codex, &id).unwrap().jobs[0].clone();
    assert_eq!(job.started_at, Some(at + 300_000));
    business_requests(&service, &id, 0, at + 420_000);
    service.tick(at + 420_000, false).unwrap();
    assert_eq!(service.detail(&job.id).unwrap().job.status, "running");
    assert_eq!(status(&service, &id).cooldown_until, Some(at + 600_000));
    release.notify_one();
    let ended = completed(&service, &job.id).await;
    assert_eq!(ended.job.status, "completed");
    assert_eq!(
        service.0.data.lock().saved.detection_timing[&scope_key(ClientId::Codex, &id)].anchor_at,
        ended.job.completed_at
    );
    assert_eq!(
        service.0.data.lock().saved.detection_timing[&scope_key(ClientId::Codex, &id)]
            .last_started_at,
        job.started_at
    );
    let restored = Service::new(dir.path(), service.0.gateways.clone()).unwrap();
    restored.tick(at + 421_000, false).unwrap();
    assert_eq!(status(&restored, &id).cooldown_until, Some(at + 600_000));
    assert_eq!(status(&restored, &id).status, "idle");
}
#[tokio::test]
async fn fixed_period_below_five_minutes_still_obeys_dispatch_cooldown() {
    let port = server(|r| async {
        let _ = r.into_body().collect().await;
        fingerprint_response(&lm_sample(0))
    })
    .await;
    let (dir, service) = fixture();
    let at = service.now();
    let id = add(&service, dir.path(), ClientId::Codex, port, "responses");
    ua(&service, ClientId::Codex);
    enable_detection(&service, dir.path(), &id, "fixed", 5);
    service.tick(at + 60_000, false).unwrap();
    let job = service.state(ClientId::Codex, &id).unwrap().jobs[0].clone();
    assert_eq!(completed(&service, &job.id).await.job.status, "completed");
    service.tick(at + 120_000, false).unwrap();
    assert_eq!(status(&service, &id).next_at, Some(at + 360_000));
    assert_eq!(service.state(ClientId::Codex, &id).unwrap().jobs.len(), 1);
    let state = service.state(ClientId::Codex, &id).unwrap();
    let mut config = state.detection;
    config.interval_minutes = 10;
    service
        .set_detection(ClientId::Codex, &id, config.clone(), &state.revision)
        .unwrap();
    service.tick(at + 121_000, false).unwrap();
    assert_eq!(status(&service, &id).next_at, Some(at + 660_000));
    config.interval_minutes = 1;
    let revision = service.state(ClientId::Codex, &id).unwrap().revision;
    service
        .set_detection(ClientId::Codex, &id, config, &revision)
        .unwrap();
    service.tick(at + 122_000, false).unwrap();
    assert_eq!(status(&service, &id).next_at, Some(at + 360_000));
    let permit = service.0.jobs.clone().acquire_many_owned(2).await.unwrap();
    service.tick(at + 359_999, false).unwrap();
    assert_eq!(service.state(ClientId::Codex, &id).unwrap().jobs.len(), 1);
    service.tick(at + 360_000, false).unwrap();
    let next = service.state(ClientId::Codex, &id).unwrap().jobs[0].clone();
    assert_ne!(next.id, job.id);
    service.cancel(&next.id).unwrap();
    completed(&service, &next.id).await;
    drop(permit);
}
#[tokio::test]
async fn statistics_failure_is_not_zero_and_never_dispatches() {
    let (dir, service) = fixture();
    let at = service.now();
    let id = add(&service, dir.path(), ClientId::Codex, 1, "responses");
    enable_detection(&service, dir.path(), &id, "smart", 5);
    let connection = rusqlite::Connection::open(dir.path().join("usage/usage.sqlite")).unwrap();
    let kind: String = connection
        .query_row(
            "SELECT type FROM sqlite_master WHERE name='records'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    connection
        .execute_batch(&format!(
            "DROP {} records",
            if kind == "view" { "VIEW" } else { "TABLE" }
        ))
        .unwrap();
    service.tick(at + 600_000, false).unwrap();
    let status = status(&service, &id);
    assert_eq!(status.status, "statsUnavailable");
    assert!(status.recent_requests.is_none());
    assert!(status.next_at.is_none());
    assert!(status.error.unwrap().contains("用量数据库操作失败"));
    assert!(service.state(ClientId::Codex, &id).unwrap().jobs.is_empty());
}
#[test]
fn deleting_a_provider_with_detection_on_lets_the_scheduler_rest_and_drops_what_was_kept_for_it() {
    let (dir, service) = fixture();
    let id = add(&service, dir.path(), ClientId::Codex, 1, "responses");
    let other = add(&service, dir.path(), ClientId::Codex, 2, "responses");
    enable_detection(&service, dir.path(), &id, "fixed", 5);
    seed_catalog(&service, &other, &["gpt-6-sol"]);
    {
        let mut data = service.0.data.lock();
        let mut next = data.saved.clone();
        let mut job = bulky_job("fixture-finished", "completed", 0);
        job.provider_id = id.clone();
        next.jobs.push(job);
        next.last_models
            .insert(scope_key(ClientId::Codex, &id), LastModels::default());
        service.save(&mut data, next).unwrap();
    }
    service.tick(service.now(), false).unwrap();
    let gateway = service.gateway(ClientId::Codex).unwrap();
    gateway
        .edit(
            Edit::DeleteProvider { id: id.clone() },
            &gateway.view().revision,
            dir.path(),
        )
        .unwrap();
    assert!(!service.sync_disabled_if_idle());
    service.tick(service.now() + 1_000, false).unwrap();
    assert!(service.sync_disabled_if_idle());
    let data = service.0.data.lock();
    let saved = &data.saved;
    let kept = |key: &String| key.contains(&id);
    assert!(!saved.detection.keys().any(kept));
    assert!(!saved.detection_timing.keys().any(kept));
    assert!(!saved.models.keys().any(kept));
    assert!(saved.jobs.is_empty());
    assert!(saved.last_models.is_empty());
    assert!(saved.models.keys().any(|key| key.contains(&other)));
    assert!(saved
        .detection_timing
        .contains_key(&scope_key(ClientId::Codex, &other)));
}
#[test]
fn an_automatic_round_that_cannot_start_waits_before_it_is_tried_again() {
    let (dir, service) = fixture();
    let id = add(&service, dir.path(), ClientId::Codex, 1, "responses");
    // No Codex request has gone through the gateway: no round can start.
    enable_detection(&service, dir.path(), &id, "fixed", 5);
    let at = service.now() + 61_000;
    service.tick(at, false).unwrap();
    assert!(status(&service, &id).error.is_some());
    assert!(service.state(ClientId::Codex, &id).unwrap().jobs.is_empty());
    assert_eq!(service.next_due_sleep(at), Duration::from_secs(60));
}
#[tokio::test]
async fn a_round_that_failed_to_start_waits_its_minute_while_another_round_runs() {
    let (dir, service) = fixture();
    let id = add(&service, dir.path(), ClientId::Codex, 1, "responses");
    let other = add(&service, dir.path(), ClientId::Codex, 2, "responses");
    // No Codex request has gone through the gateway: no round can start.
    enable_detection(&service, dir.path(), &id, "fixed", 5);
    {
        let mut data = service.0.data.lock();
        let mut next = data.saved.clone();
        let mut job = bulky_job("fixture-running", "running", 0);
        job.provider_id = other.clone();
        job.started_at = Some(service.now());
        next.jobs.push(job);
        service.save(&mut data, next).unwrap();
    }
    let at = service.now() + 61_000;
    service.tick(at, false).unwrap();
    assert!(status(&service, &id).error.is_some());
    // The other round wakes the scheduler every five seconds.
    assert_eq!(service.next_due_sleep(at), Duration::from_secs(5));
    // A round could start now, but not before its minute is out.
    ua(&service, ClientId::Codex);
    service.tick(at + 5_000, false).unwrap();
    assert!(service.state(ClientId::Codex, &id).unwrap().jobs.is_empty());
    assert!(status(&service, &id).error.is_some());
    service.tick(at + 60_000, false).unwrap();
    assert!(!service.state(ClientId::Codex, &id).unwrap().jobs.is_empty());
}
#[test]
fn a_round_that_failed_to_start_is_tried_again_in_a_minute_though_others_are_due_later() {
    let (dir, service) = fixture();
    let id = add(&service, dir.path(), ClientId::Codex, 1, "responses");
    let other = add(&service, dir.path(), ClientId::Codex, 2, "responses");
    let gateway = service.gateway(ClientId::Codex).unwrap();
    gateway
        .edit(
            Edit::Mode {
                mode: "auto".into(),
            },
            &gateway.view().revision,
            dir.path(),
        )
        .unwrap();
    // No Codex request has gone through the gateway: no round can start.
    enable_detection(&service, dir.path(), &id, "fixed", 5);
    enable_detection(&service, dir.path(), &other, "fixed", 5);
    let state = service.state(ClientId::Codex, &other).unwrap();
    service
        .set_detection(
            ClientId::Codex,
            &other,
            Detection {
                interval_minutes: 30,
                ..state.detection
            },
            &state.revision,
        )
        .unwrap();
    let at = service.now() + 61_000;
    service.tick(at, false).unwrap();
    assert!(status(&service, &id).error.is_some());
    assert!(status(&service, &other)
        .next_at
        .is_some_and(|due| due - at > 1_700_000));
    assert_eq!(service.next_due_sleep(at), Duration::from_secs(60));
}
#[tokio::test]
async fn endpoint_selection_is_fixed_and_catalogs_are_isolated() {
    let primary = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let hits = primary.clone();
    let primary_port = server(move |_| {
        let hits = hits.clone();
        async move {
            hits.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            response(
                200,
                "application/json",
                r#"{"data":[{"id":"fixture-primary"}]}"#,
            )
        }
    })
    .await;
    let auxiliary = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let hits = auxiliary.clone();
    let auxiliary_port = server(move |r| {
        let hits = hits.clone();
        async move {
            hits.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            if r.uri().path().ends_with("/models") {
                response(
                    200,
                    "application/json",
                    r#"{"data":[{"id":"fixture-auxiliary"}]}"#,
                )
            } else {
                response(
                    503,
                    "application/json",
                    r#"{"error":{"message":"fixture auxiliary failed"}}"#,
                )
            }
        }
    })
    .await;
    let (dir, service) = fixture();
    let id = add(
        &service,
        dir.path(),
        ClientId::Codex,
        primary_port,
        "responses",
    );
    ua(&service, ClientId::Codex);
    let gateway = service.gateway(ClientId::Codex).unwrap();
    let endpoint = format!("http://127.0.0.1:{auxiliary_port}/deployment/v1");
    gateway
        .edit(
            serde_json::from_value(json!({"op":"endpointsProvider","id":id,"baseUrls":[endpoint]}))
                .unwrap(),
            &gateway.view().revision,
            dir.path(),
        )
        .unwrap();
    let before = gateway.view().revision;
    let a = service
        .models(ClientId::Codex, &id, &before, None, true)
        .await
        .unwrap();
    let b = service
        .models(ClientId::Codex, &id, &before, Some(&endpoint), true)
        .await
        .unwrap();
    assert_eq!(a.default_model, "fixture-primary");
    assert_eq!(b.default_model, "fixture-auxiliary");
    let mut request = request(&service, ClientId::Codex, &id);
    request.model.clear();
    request.endpoint = Some(endpoint.clone());
    let job = service.start(request.clone()).unwrap();
    assert_eq!(job.requested_model, "fixture-auxiliary");
    assert_eq!(job.endpoint, Some(endpoint.clone()));
    let result = completed(&service, &job.id).await;
    assert_eq!(result.job.status, "failed");
    assert!(result
        .output
        .unwrap()
        .error
        .unwrap()
        .body
        .contains("fixture auxiliary failed"));
    assert_eq!(primary.load(std::sync::atomic::Ordering::SeqCst), 1);
    assert_eq!(auxiliary.load(std::sync::atomic::Ordering::SeqCst), 2);
    assert_eq!(gateway.view().revision, before);
    request.endpoint = Some("http://127.0.0.1:1/unconfigured".into());
    assert!(service
        .start(request.clone())
        .err()
        .unwrap()
        .message
        .contains("未配置"));
    let cached = service
        .models(ClientId::Codex, &id, &before, None, false)
        .await
        .unwrap();
    assert_eq!(cached.default_model, "fixture-primary");
    let permit = service.0.jobs.clone().acquire_many_owned(2).await.unwrap();
    request.endpoint = Some(endpoint);
    let queued = service.start(request).unwrap();
    gateway
        .edit(
            Edit::EndpointsProvider {
                id: id.clone(),
                base_urls: vec![],
            },
            &gateway.view().revision,
            dir.path(),
        )
        .unwrap();
    drop(permit);
    let stopped = completed(&service, &queued.id).await;
    assert!(stopped.job.started_at.is_none());
    assert!(stopped.job.error.unwrap().contains("未配置"));
    assert_eq!(primary.load(std::sync::atomic::Ordering::SeqCst), 1);
    assert_eq!(auxiliary.load(std::sync::atomic::Ordering::SeqCst), 2);
}
#[tokio::test]
async fn connection_errors_keep_complete_body_for_all_protocols_and_do_not_persist_it() {
    use crate::events::ErrorBasis;
    for (client, protocol, status, basis, mime, body) in [
        (ClientId::Codex, "responses", 400, Some(ErrorBasis::InvalidRequest), "application/json", json!({"error":{"message":format!("fixture detail {} end-marker fixture-test-token", "x".repeat(40_000)),"code":"bad_model","api_key":"fixture-secret"}}).to_string()),
        (ClientId::Claude, "messages", 200, Some(ErrorBasis::Capacity), "text/event-stream", "event: error\ndata: {\"type\":\"error\",\"error\":{\"type\":\"overloaded_error\",\"message\":\"fixture messages failure end-marker\"}}\n\n".into()),
        (ClientId::Grok, "chat_completions", 503, None, "text/html", "<h1>fixture upstream failed end-marker</h1>".into()),
        (ClientId::Dsh, "chat_completions", 200, None, "application/json", "{\"error\":{\"message\":\"fixture embedded failure end-marker\"}}".into()),
    ] {
        let port = server(move |_| { let body = body.clone(); async move { response(status, mime, body) }}).await;
        let (dir, service) = fixture(); let id = add(&service, dir.path(), client, port, protocol); ua(&service, client);
        let job = service.start(request(&service, client, &id)).unwrap();
        let done = completed(&service, &job.id).await;
        assert_eq!(done.job.status, "failed");
        let detail = done.output.unwrap().error.unwrap();
        assert_eq!(detail.http_status, Some(status)); assert!(detail.body.contains("end-marker")); assert!(!detail.truncated);
        assert!(!detail.body.contains("fixture-test-token")); assert!(!detail.body.contains("fixture-secret"));
        let saved = std::fs::read_to_string(dir.path().join("provider-tests.json")).unwrap(); assert!(!saved.contains("end-marker"));
        assert_eq!(detail.error_basis, basis);
        // What it was refused with outlives what was answered.
        let restarted = Service::new(dir.path(), service.0.gateways.clone()).unwrap();
        let kept = restarted.detail(&job.id).unwrap();
        assert!(kept.output.is_none());
        assert_eq!((kept.job.http_status, kept.job.error_basis), (Some(status), basis));
    }
}
#[tokio::test]
async fn interrupted_response_keeps_network_reason_and_redacted_partial_body() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = tokio::spawn(async move {
        for _ in 0..2 {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut request = vec![];
            loop {
                let mut chunk = [0; 4096];
                let count = socket.read(&mut chunk).await.unwrap();
                assert!(count > 0);
                request.extend_from_slice(&chunk[..count]);
                if let Some(end) = request.windows(4).position(|bytes| bytes == b"\r\n\r\n") {
                    let headers = String::from_utf8_lossy(&request[..end]).to_ascii_lowercase();
                    let length = headers
                        .lines()
                        .find_map(|line| {
                            line.strip_prefix("content-length:")?
                                .trim()
                                .parse::<usize>()
                                .ok()
                        })
                        .unwrap_or(0);
                    if request.len() >= end + 4 + length {
                        break;
                    }
                }
            }
            socket.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 500\r\nConnection: close\r\n\r\n{\"error\":\"fixture partial fixture-test-token").await.unwrap();
            socket.shutdown().await.unwrap();
        }
    });
    let (dir, service) = fixture();
    let id = add(&service, dir.path(), ClientId::Codex, port, "responses");
    ua(&service, ClientId::Codex);
    seed_catalog(&service, &id, &["fixture-model"]);
    let models = service
        .models(
            ClientId::Codex,
            &id,
            &service.gateway(ClientId::Codex).unwrap().view().revision,
            None,
            true,
        )
        .await
        .unwrap();
    assert_eq!(models.models[0].id, "fixture-model");
    let job = service
        .start(request(&service, ClientId::Codex, &id))
        .unwrap();
    let done = completed(&service, &job.id).await;
    assert_eq!(done.job.status, "failed");
    for detail in [
        models.error_detail.unwrap(),
        done.output.unwrap().error.unwrap(),
    ] {
        assert_eq!(detail.http_status, Some(200));
        assert!(detail.truncated);
        assert!(detail.message.contains("body"));
        assert!(detail.body.contains("fixture partial"));
        assert!(!detail.body.contains("fixture-test-token"));
    }
    server.await.unwrap();
    assert!(
        !std::fs::read_to_string(dir.path().join("provider-tests.json"))
            .unwrap()
            .contains("fixture partial")
    );
}
#[tokio::test]
async fn fingerprint_errors_retain_plain_http_and_stream_errors_per_group() {
    for (status, mime, body) in [
        (401, "text/plain", format!("fixture authentication {} end-marker fixture-test-token", "x".repeat(40_000))),
        (200, "text/event-stream", "data: {\"type\":\"response.failed\",\"response\":{\"error\":{\"code\":\"invalid_api_key\",\"message\":\"fixture embedded end-marker\"}}}\n\n".into()),
        (200, "text/html", "<h1>fixture failure end-marker</h1>".into()),
        (200, "text/event-stream", "data: fixture malformed event end-marker\n\n".into()),
    ] {
        let port = server(move |_| { let body = body.clone(); async move { response(status, mime, body) }}).await;
        let (dir, service) = fixture(); let id = add(&service, dir.path(), ClientId::Codex, port, "responses"); ua(&service, ClientId::Codex);
        three_samples(&service);
        let job = service.start(fingerprint_request(&service, &id, 1)).unwrap(); let done = completed(&service, &job.id).await;
        assert_eq!(done.job.status, "failed");
        let output = done.output.unwrap();
        assert_eq!(output.group_errors.len(), 3);
        for detail in output.group_errors.values() { assert_eq!(detail.http_status, Some(status)); assert!(detail.body.contains("end-marker")); assert!(!detail.body.contains("fixture-test-token")); }
        assert!(!std::fs::read_to_string(dir.path().join("provider-tests.json")).unwrap().contains("end-marker"));
    }
}
#[tokio::test]
async fn manual_detection_changes_prevent_old_automatic_disposition() {
    let entered = Arc::new(tokio::sync::Notify::new());
    let incoming = entered.clone();
    let gate = Arc::new(tokio::sync::Notify::new());
    let wait = gate.clone();
    let port = server(move |_| {
        let incoming = incoming.clone();
        let wait = wait.clone();
        async move {
            incoming.notify_one();
            wait.notified().await;
            fingerprint_response(&lm_sample(0))
        }
    })
    .await;
    let (dir, service) = fixture();
    let at = service.now();
    let id = add(&service, dir.path(), ClientId::Codex, port, "responses");
    ua(&service, ClientId::Codex);
    enable_detection_of(&service, dir.path(), &id, "fixed", 5, DOWNGRADED_MODEL);
    service.tick(at + 60_000, false).unwrap();
    tokio::time::timeout(Duration::from_secs(5), entered.notified())
        .await
        .unwrap();
    let state = service.state(ClientId::Codex, &id).unwrap();
    let job = state.jobs[0].clone();
    let mut detection = state.detection;
    detection.enabled = false;
    service
        .set_detection(ClientId::Codex, &id, detection, &state.revision)
        .unwrap();
    gate.notify_waiters();
    let result = completed(&service, &job.id).await;
    assert_eq!(result.job.status, "cancelled");
    assert!(service
        .state(ClientId::Codex, &id)
        .unwrap()
        .degraded
        .is_empty());
    assert!(
        service
            .gateway(ClientId::Codex)
            .unwrap()
            .test_candidates()
            .unwrap()[0]
            .queued
    );
}
#[tokio::test]
async fn aggregate_downgrade_is_guarded_and_marked_providers_never_recheck() {
    let (dir, service) = fixture();
    let at = service.now();
    let id = add(&service, dir.path(), ClientId::Codex, 1, "responses");
    ua(&service, ClientId::Codex);
    enable_detection(&service, dir.path(), &id, "fixed", 5);
    let permit = service.0.jobs.clone().acquire_many_owned(2).await.unwrap();
    service.tick(at + 60_000, false).unwrap();
    let job = service.state(ClientId::Codex, &id).unwrap().jobs[0].clone();
    let report = downgrade_report();
    service
        .update(&job.id, |job, _| {
            for group in &mut job.groups {
                group.status = "completed".into();
                group.report = Some(report.clone().into());
            }
            job.report = Some(report.into());
        })
        .unwrap();
    service.apply_degradation(&job.id);
    assert!(service.state(ClientId::Codex, &id).unwrap().degraded[&id].queue_removed);
    service.cancel(&job.id).unwrap();
    completed(&service, &job.id).await;
    drop(permit);
    let gateway = service.gateway(ClientId::Codex).unwrap();
    gateway
        .edit(
            Edit::QueueProvider {
                id: id.clone(),
                queued: true,
            },
            &gateway.view().revision,
            dir.path(),
        )
        .unwrap();
    let jobs = service.state(ClientId::Codex, &id).unwrap().jobs.len();
    service.tick(at + 3_600_000, false).unwrap();
    assert_eq!(status(&service, &id).status, "degraded");
    assert_eq!(
        service.state(ClientId::Codex, &id).unwrap().jobs.len(),
        jobs
    );
}

/// What one sample reports when it reads as the model every GPT model is
/// downgraded to.
fn downgrade_report() -> Value {
    json!({"prediction":downgrade::LEGACY_TARGET,"prediction_name":downgrade::LEGACY_TARGET,"used_outputs":1,"probability":null,"decision":"partial"})
}
fn seed_client_catalog(service: &Service, client: ClientId, id: &str, model: &str) {
    let endpoint = service
        .gateway(client)
        .unwrap()
        .test_endpoint(id, None)
        .unwrap();
    let mut data = service.0.data.lock();
    let mut next = data.saved.clone();
    next.models.insert(
        Service::models_key(client, id, &endpoint),
        Models {
            models: vec![Model {
                id: model.into(),
                name: model.into(),
            }],
            default_model: model.into(),
            fetched_at: Some(service.now()),
            ..Default::default()
        },
    );
    service.save(&mut data, next).unwrap();
}
pub(super) fn lm_sample(index: usize) -> String {
    let fixture: Value = serde_json::from_str(include_str!("fixtures/lm-analyze.json")).unwrap();
    fixture["cases"][0]["outputs"][index]["text"]
        .as_str()
        .unwrap()
        .into()
}
pub(super) fn protocol_response(protocol: &str, text: &str, usage: Value) -> Response<Full<Bytes>> {
    let value = match protocol {
        "messages" => {
            json!({"type":"message","model":"fixture-returned","content":[{"type":"thinking","thinking":"hidden fixture"},{"type":"text","text":text}],"stop_reason":"end_turn","usage":usage})
        }
        "chat_completions" => {
            json!({"model":"fixture-returned","choices":[{"index":0,"message":{"content":text},"finish_reason":"stop"}],"usage":usage})
        }
        _ => {
            json!({"object":"response","model":"fixture-returned","status":"completed","output_text":text,"usage":usage})
        }
    };
    response(200, "application/json", value.to_string())
}
#[tokio::test]
async fn lm_single_and_three_samples_use_all_four_native_protocols_and_keep_snapshots() {
    for (client, protocol) in [
        (ClientId::Codex, "responses"),
        (ClientId::Claude, "messages"),
        (ClientId::Grok, "chat_completions"),
        (ClientId::Dsh, "chat_completions"),
    ] {
        let bodies = Arc::new(Mutex::new(Vec::new()));
        let captured = bodies.clone();
        let hits = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let count = hits.clone();
        let port = server(move |r| {
            let captured = captured.clone();
            let count = count.clone();
            async move {
                let n = count.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                let path = r.uri().path().to_owned();
                let headers = r.headers().clone();
                let body: Value =
                    serde_json::from_slice(&r.into_body().collect().await.unwrap().to_bytes())
                        .unwrap();
                captured.lock().push((path, headers, body));
                protocol_response(protocol, &lm_sample(n % 3), json!({}))
            }
        })
        .await;
        let (dir, service) = fixture();
        let id = add(&service, dir.path(), client, port, protocol);
        ua(&service, client);
        seed_client_catalog(&service, client, &id, "fixture-model");
        if client == ClientId::Dsh {
            let g = service.gateway(client).unwrap();
            g.edit(serde_json::from_value(json!({"op":"dshModelsProvider","id":id,"mapping":{"fixture-model":"deepseek-v4-pro"}})).unwrap(),&g.view().revision,dir.path()).unwrap();
        }
        for samples in [1, 3] {
            service
                .set_platform(
                    client,
                    PlatformSettings {
                        lm_detector_samples: samples,
                        ..PlatformSettings::default()
                    },
                )
                .unwrap();
            let permits = service.0.jobs.clone().acquire_many_owned(2).await.unwrap();
            let mut req = request(&service, client, &id);
            req.kind = Kind::Fingerprint;
            req.concurrency = 3;
            let job = service.start(req).unwrap();
            assert_eq!(job.sample_count, samples);
            let resource = service.lm_resource_for(false).unwrap();
            {
                let data = service.0.data.lock();
                let context = &data.contexts[&job.id];
                assert!(Arc::ptr_eq(context.lm.as_ref().unwrap(), &resource));
                // Not asked for, the tokenizer bank is not loaded.
                assert!(resource.tokenizer.is_none());
            }
            // Reloading the shared cache cannot replace a queued job's resource.
            *service.0.lm.lock() = None;
            assert!(!Arc::ptr_eq(&service.lm_resource().unwrap(), &resource));
            assert_eq!(job.resource_version, resource.version());
            // Settings changed after a job was queued are for the next one.
            service
                .set_platform(
                    client,
                    PlatformSettings {
                        lm_detector_samples: 4 - samples,
                        ..PlatformSettings::default()
                    },
                )
                .unwrap();
            assert_eq!(
                service.0.data.lock().contexts[&job.id].request.concurrency,
                samples
            );
            drop(permits);
            let done = completed(&service, &job.id).await;
            assert_eq!(done.job.status, "completed", "{:?}", done.job.error);
            assert_eq!(done.job.report.as_ref().unwrap()["used_outputs"], samples);
            assert!(done.job.groups.iter().all(|g| g.status == "completed"));
            assert_shown_results(&done.job);
            assert_eq!(
                done.job.report.as_ref().unwrap()["bank_version"],
                job.resource_version
            );
            assert!(!service.0.data.lock().contexts.contains_key(&job.id));
            if samples == 1 {
                assert!(done.job.report.as_ref().unwrap()["probability"].is_null());
                assert_eq!(done.job.report.as_ref().unwrap()["initial"], true);
            }
            assert!(service.state(client, &id).unwrap().degraded.is_empty());
        }
        assert_eq!(hits.load(std::sync::atomic::Ordering::SeqCst), 4);
        for (path, headers, body) in bodies.lock().iter() {
            assert!(path.ends_with(match protocol {
                "messages" => "/messages",
                "chat_completions" => "/chat/completions",
                _ => "/responses",
            }));
            assert_eq!(headers["user-agent"], "fixture-business/1.0 exact  UA");
            if protocol == "messages" {
                assert_eq!(body["max_tokens"], 8192);
            }
            if client == ClientId::Dsh {
                assert_eq!(body["model"], "deepseek-v4-pro");
            }
            if client == ClientId::Codex {
                assert_eq!(
                    body["client_metadata"]["x-codex-installation-id"],
                    INSTALLATION_ID
                );
            }
        }
    }
}
#[tokio::test]
async fn scheduled_single_sample_dequeues_but_partial_three_does_not() {
    for samples in [1, 3] {
        let hits = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let count = hits.clone();
        let port = server(move |_| {
            let count = count.clone();
            async move {
                let n = count.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                protocol_response(
                    "messages",
                    &if n == 0 { lm_sample(0) } else { "1, 2".into() },
                    json!({}),
                )
            }
        })
        .await;
        let (dir, service) = fixture();
        let client = ClientId::Claude;
        let id = add(&service, dir.path(), client, port, "messages");
        ua(&service, client);
        let g = service.gateway(client).unwrap();
        g.edit(
            Edit::QueueProvider {
                id: id.clone(),
                queued: true,
            },
            &g.view().revision,
            dir.path(),
        )
        .unwrap();
        seed_client_catalog(&service, client, &id, "claude-opus-4.8");
        service
            .set_platform(
                client,
                PlatformSettings {
                    lm_detector_samples: samples,
                    ..PlatformSettings::default()
                },
            )
            .unwrap();
        let state = service.state(client, &id).unwrap();
        service
            .set_detection(
                client,
                &id,
                Detection {
                    enabled: true,
                    model: "claude-opus-4.8".into(),
                    mode: "fixed".into(),
                    interval_minutes: 1,
                    ..state.detection
                },
                &state.revision,
            )
            .unwrap();
        let at = service.now();
        service.tick(at, false).unwrap();
        service.tick(at + 60_000, false).unwrap();
        let job = service.state(client, &id).unwrap().jobs[0].clone();
        let done = completed(&service, &job.id).await;
        assert_eq!(done.job.report.as_ref().unwrap()["used_outputs"], 1);
        let state = service.state(client, &id).unwrap();
        assert_eq!(state.degraded.is_empty(), samples == 3);
        assert_eq!(g.test_candidates().unwrap()[0].queued, samples == 3);
        if samples == 1 {
            assert!(state.degraded[&id].probability.is_none());
        }
        assert!(service.state(ClientId::Codex, &id).is_err());
    }
}

#[tokio::test]
async fn lm_mixed_evidence_only_dequeues_automatic_jobs_in_their_own_platform() {
    for client in [
        ClientId::Codex,
        ClientId::Claude,
        ClientId::Grok,
        ClientId::Dsh,
    ] {
        let (dir, service) = fixture();
        let protocol = if client == ClientId::Claude {
            "messages"
        } else if client == ClientId::Codex {
            "responses"
        } else {
            "chat_completions"
        };
        let id = add(&service, dir.path(), client, 1, protocol);
        ua(&service, client);
        let gateway = service.gateway(client).unwrap();
        let requested = if client == ClientId::Dsh {
            "fixture-mapped-model"
        } else {
            "gpt-6-sol"
        };
        if client == ClientId::Dsh {
            gateway.edit(serde_json::from_value(json!({"op":"dshModelsProvider","id":id,"mapping":{(requested):"gpt-6-sol"}})).unwrap(), &gateway.view().revision, dir.path()).unwrap();
        }
        gateway
            .edit(
                Edit::QueueProvider {
                    id: id.clone(),
                    queued: true,
                },
                &gateway.view().revision,
                dir.path(),
            )
            .unwrap();
        seed_client_catalog(&service, client, &id, requested);
        service
            .set_platform(
                client,
                PlatformSettings {
                    lm_detector_samples: 3,
                    ..PlatformSettings::default()
                },
            )
            .unwrap();
        let state = service.state(client, &id).unwrap();
        service
            .set_detection(
                client,
                &id,
                Detection {
                    enabled: true,
                    model: requested.into(),
                    mode: "fixed".into(),
                    ..state.detection
                },
                &state.revision,
            )
            .unwrap();
        let permits = service.0.jobs.clone().acquire_many_owned(2).await.unwrap();
        for automatic in [false, true] {
            let mut req = request(&service, client, &id);
            req.kind = Kind::Fingerprint;
            req.model = requested.into();
            let job = service.start_job(req, automatic).unwrap();
            assert_eq!(job.forwarded_model, "gpt-6-sol");
            let report = |model: &str, count| json!({"prediction":model,"prediction_name":model,"used_outputs":count,"probability":null,"decision":if count == 1 {"partial"} else {"scored"}});
            service
                .update(&job.id, |job, _| {
                    job.report = Some(report("gpt-6-sol", 3).into());
                    for group in &mut job.groups {
                        group.status = "completed".into();
                        group.report = Some(
                            report(
                                if group.index == 1 {
                                    "grok-4.7"
                                } else {
                                    "gpt-6-sol"
                                },
                                1,
                            )
                            .into(),
                        );
                    }
                    job.groups[0].report = Some(report("fixture-unknown", 1).into());
                })
                .unwrap();
            service.apply_degradation(&job.id);
            assert!(service.state(client, &id).unwrap().degraded.is_empty());
            assert!(gateway.test_candidates().unwrap()[0].queued);
            service
                .update(&job.id, |job, _| {
                    job.groups[0].report = Some(report("gpt-6-sol", 1).into())
                })
                .unwrap();
            service.apply_degradation(&job.id);
            let state = service.state(client, &id).unwrap();
            assert_eq!(state.degraded.is_empty(), !automatic);
            assert_eq!(gateway.test_candidates().unwrap()[0].queued, !automatic);
            if automatic {
                let mark = &state.degraded[&id];
                assert!(mark.queue_removed);
                assert_eq!(mark.predicted_model, "gpt-6-sol");
                assert!(matches!(mark.basis, Some(DegradationBasis::SampleFamily)));
                assert_eq!(mark.group_indexes, vec![2]);
                assert_eq!(
                    service
                        .0
                        .data
                        .lock()
                        .saved
                        .degraded
                        .keys()
                        .cloned()
                        .collect::<Vec<_>>(),
                    vec![scope_key(client, &id)]
                );
            }
            service.cancel(&job.id).unwrap();
            completed(&service, &job.id).await;
        }
        drop(permits);
    }
}
#[tokio::test]
async fn tokenizer_reads_late_usage_and_preserves_zero_and_message_cache_counts() {
    for (protocol,body,expected) in [
        ("chat_completions","data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"OK\"},\"finish_reason\":\"stop\"}]}\n\ndata: {\"choices\":[],\"usage\":{\"prompt_tokens\":0}}\n\ndata: [DONE]\n\n",Some(0)),
        ("messages","event: message_start\ndata: {\"type\":\"message_start\",\"message\":{\"model\":\"fixture\",\"usage\":{\"input_tokens\":2,\"cache_read_input_tokens\":7,\"cache_creation_input_tokens\":3}}}\n\nevent: content_block_start\ndata: {\"type\":\"content_block_start\",\"index\":0,\"content_block\":{\"type\":\"thinking\",\"thinking\":\"hidden\"}}\n\nevent: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"index\":1,\"delta\":{\"type\":\"text_delta\",\"text\":\"OK\"}}\n\nevent: message_delta\ndata: {\"type\":\"message_delta\",\"usage\":{\"input_tokens\":null},\"delta\":{\"stop_reason\":\"end_turn\"}}\n\nevent: message_stop\ndata: {\"type\":\"message_stop\"}\n\n",Some(12)),
        ("responses","data: {\"type\":\"response.completed\",\"response\":{\"status\":\"completed\",\"output_text\":\"OK\",\"usage\":{\"input_tokens\":17}}}\n\n",Some(17)),
        ("responses","data: {\"type\":\"response.completed\",\"response\":{\"status\":\"completed\",\"output_text\":\"OK\"}}\n\n",None),
    ] {
        let port=server(move |_|async move{response(200,"text/event-stream",body)}).await;
        let target=fingerprint_stream::Target{url:format!("http://127.0.0.1:{port}"),vertex:None,headers:Default::default(),model:"fixture".into(),protocol:protocol.into(),client_metadata:None};
        let mut diag=json!({});
        let (text,_)=fingerprint_stream::execute_body(&target,&target.lm_payload("fixture").unwrap(),&target.client().unwrap(),None,&mut diag,true).await.unwrap();
        assert_eq!(text,"OK");assert_eq!(diag["input_tokens"].as_i64(),expected);
    }
}
#[tokio::test]
async fn tokenizer_failure_leaves_numeric_result_and_is_not_replayed_by_group_retry() {
    let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let seen = calls.clone();
    let port = server(move |_| {
        let seen = seen.clone();
        async move {
            let n = seen.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            let text = if n == 0 { lm_sample(0) } else { "OK".into() };
            protocol_response("responses", &text, json!({}))
        }
    })
    .await;
    let (dir, service) = fixture();
    let id = add(&service, dir.path(), ClientId::Codex, port, "responses");
    ua(&service, ClientId::Codex);
    seed_client_catalog(&service, ClientId::Codex, &id, "fixture-model");
    let mut req = request(&service, ClientId::Codex, &id);
    req.kind = Kind::Fingerprint;
    req.tokenizer = true;
    let job = service.start(req).unwrap();
    let done = completed(&service, &job.id).await;
    assert_eq!(done.job.status, "completed");
    assert_eq!(done.job.report.unwrap()["used_outputs"], 1);
    assert_eq!(done.job.tokenizer_result.unwrap()["status"], "failed");
    assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 2);
    assert!(!done.job.can_retry);
}
#[test]
fn non_v3_or_corrupt_schema_is_backed_up_and_reset_while_keeping_scoped_revisions() {
    let (dir, service) = fixture();
    let id = add(&service, dir.path(), ClientId::Codex, 1, "responses");
    let path = dir.path().join("provider-tests.json");
    let old_bytes = br#"{"schema":2,"jobs":[]}"#;
    std::fs::write(&path, old_bytes).unwrap();
    let restored = Service::new(dir.path(), service.0.gateways.clone()).unwrap();
    let state = restored.state(ClientId::Codex, &id).unwrap();
    assert_eq!(state.connection_prompt, DEFAULT_CONNECTION_PROMPT);
    assert!(dir
        .path()
        .join(format!(
            "provider-tests.json.corrupt-{}",
            storage::digest(old_bytes)
        ))
        .exists());
    let saved = &restored.0.data.lock().saved;
    assert_eq!(saved.schema, 3);
    let mut next = saved.clone();
    next.detection.insert(
        scope_key(ClientId::Claude, &id),
        Detection {
            model: "claude-opus-4.8".into(),
            ..Detection::for_client(ClientId::Claude)
        },
    );
    assert_eq!(
        config_revision(saved, ClientId::Codex, &id),
        config_revision(&next, ClientId::Codex, &id)
    );
    assert_ne!(
        config_revision(saved, ClientId::Claude, &id),
        config_revision(&next, ClientId::Claude, &id)
    );
}

#[tokio::test]
async fn automatic_identity_change_prevents_disposition_and_dequeue_failure_keeps_mark() {
    let (dir, service) = fixture();
    let at = service.now();
    let id = add(&service, dir.path(), ClientId::Codex, 1, "responses");
    ua(&service, ClientId::Codex);
    enable_detection(&service, dir.path(), &id, "fixed", 5);
    let permits = service.0.jobs.clone().acquire_many_owned(2).await.unwrap();
    service.tick(at + 60_000, false).unwrap();
    let job = service.state(ClientId::Codex, &id).unwrap().jobs[0].clone();
    let report = downgrade_report();
    service
        .update(&job.id, |job, _| {
            for group in &mut job.groups {
                group.status = "completed".into();
                group.report = Some(report.clone().into());
            }
            job.report = Some(report.into());
        })
        .unwrap();
    identity(
        service.gateway(ClientId::Codex).unwrap(),
        b"fixture-changed/2.0",
        "fixture-changed",
    );
    service.apply_degradation(&job.id);
    assert!(service
        .state(ClientId::Codex, &id)
        .unwrap()
        .degraded
        .is_empty());
    ua(&service, ClientId::Codex);
    let path = dir.path().join("codex/gateway.json");
    let mut raw = std::fs::read(&path).unwrap();
    raw.push(b' ');
    std::fs::write(&path, raw).unwrap();
    service.apply_degradation(&job.id);
    let state = service.state(ClientId::Codex, &id).unwrap();
    let mark = &state.degraded[&id];
    assert!(!mark.queue_removed);
    assert!(mark.error.is_some());
    assert!(
        service
            .gateway(ClientId::Codex)
            .unwrap()
            .test_candidates()
            .unwrap()[0]
            .queued
    );
    service.cancel(&job.id).unwrap();
    completed(&service, &job.id).await;
    drop(permits);
}

#[test]
fn detection_controls_and_marks_are_isolated_for_identical_provider_ids() {
    let (dir, service) = fixture();
    let id = add(&service, dir.path(), ClientId::Codex, 1, "responses");
    add(&service, dir.path(), ClientId::Claude, 2, "messages");
    let path = dir.path().join("claude/gateway.json");
    let mut raw: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    raw["providers"][0]["id"] = id.clone().into();
    std::fs::write(&path, raw.to_string()).unwrap();
    let codex = Gateway::new(dir.path().join("codex")).unwrap();
    codex.observe_home(dir.path());
    let claude = codex.companion(dir.path().join("claude")).unwrap();
    let grok = codex.grok_companion(dir.path().join("grok")).unwrap();
    let dsh = codex.dsh_companion(dir.path().join("dsh")).unwrap();
    let pi = codex.pi_companion(dir.path().join("pi")).unwrap();
    let service = Service::new(dir.path(), [codex, claude, grok, dsh, pi]).unwrap();
    let codex = service.state(ClientId::Codex, &id).unwrap();
    let claude = service.state(ClientId::Claude, &id).unwrap();
    assert!(claude.detection.model.is_empty());
    assert!(!claude.detection.enabled);
    service
        .set_detection(
            ClientId::Claude,
            &id,
            Detection {
                model: "claude-opus-4.8".into(),
                ..claude.detection
            },
            &claude.revision,
        )
        .unwrap();
    assert_eq!(
        service.state(ClientId::Codex, &id).unwrap().revision,
        codex.revision
    );
    {
        let mut data = service.0.data.lock();
        let mut next = data.saved.clone();
        for client in [ClientId::Codex, ClientId::Claude] {
            next.degraded.insert(
                scope_key(client, &id),
                Degradation {
                    provider_id: id.clone(),
                    requested_model: "fixture".into(),
                    predicted_model: "fixture".into(),
                    probability: None,
                    verdict_mode: VerdictMode::Strict,
                    degraded_model_id: default_degraded_model_id(),
                    queue_removed: false,
                    basis: None,
                    group_indexes: vec![],
                    error: None,
                },
            );
        }
        service.save(&mut data, next).unwrap();
    }
    let state = service.state(ClientId::Claude, &id).unwrap();
    service
        .clear_mark(ClientId::Claude, &id, &state.revision)
        .unwrap();
    assert!(service
        .state(ClientId::Claude, &id)
        .unwrap()
        .degraded
        .is_empty());
    assert!(!service
        .state(ClientId::Codex, &id)
        .unwrap()
        .degraded
        .is_empty());
}

#[test]
fn business_counts_are_isolated_for_each_client_with_the_same_provider_id() {
    use crate::usage::model::{Attempt, Record};
    let (_dir, service) = fixture();
    let at = service.now();
    let clients = [
        ClientId::Codex,
        ClientId::Claude,
        ClientId::Grok,
        ClientId::Dsh,
    ];
    let mut records = Vec::new();
    for (index, client) in clients.iter().enumerate() {
        for n in 0..=index {
            records.push(Record {
                id: format!("fixture-{}-{n}", client_key(*client)),
                client: client_key(*client).into(),
                source: "proxy".into(),
                started_at: at - 1000,
                finished_at: Some(at - 999),
                completed: true,
                attempts: vec![Attempt {
                    id: format!("fixture-attempt-{index}-{n}"),
                    provider: Some("fixture-shared".into()),
                    started_at: at - 1000,
                    status: Some(200),
                    outcome: "success".into(),
                    ..Default::default()
                }],
                ..Default::default()
            });
        }
    }
    service
        .gateway(ClientId::Codex)
        .unwrap()
        .test_usage()
        .query(|store| store.write_batch(&records, None))
        .unwrap();
    for (index, client) in clients.iter().enumerate() {
        assert_eq!(
            service
                .gateway(*client)
                .unwrap()
                .detection_request_counts(at)
                .unwrap()["fixture-shared"],
            (index + 1) as u64
        );
    }
}

#[tokio::test]
async fn cancelling_tokenizer_keeps_numeric_ranking_and_stops_following_requests() {
    let called = Arc::new(tokio::sync::Notify::new());
    let notify = called.clone();
    let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let seen = calls.clone();
    let port = server(move |_| {
        let notify = notify.clone();
        let seen = seen.clone();
        async move {
            let n = seen.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            if n == 0 {
                protocol_response("responses", &lm_sample(0), json!({}))
            } else {
                notify.notify_one();
                std::future::pending::<Response<Full<Bytes>>>().await
            }
        }
    })
    .await;
    let (dir, service) = fixture();
    let id = add(&service, dir.path(), ClientId::Codex, port, "responses");
    ua(&service, ClientId::Codex);
    seed_client_catalog(&service, ClientId::Codex, &id, "fixture-model");
    let mut req = request(&service, ClientId::Codex, &id);
    req.kind = Kind::Fingerprint;
    req.tokenizer = true;
    let job = service.start(req).unwrap();
    tokio::time::timeout(Duration::from_secs(10), called.notified())
        .await
        .unwrap();
    service.cancel(&job.id).unwrap();
    let done = completed(&service, &job.id).await;
    assert_eq!(done.job.status, "cancelled");
    assert_eq!(done.job.report.unwrap()["used_outputs"], 1);
    assert_eq!(done.job.tokenizer_result.unwrap()["status"], "cancelled");
    assert!(!service.0.data.lock().contexts.contains_key(&job.id));
    assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 2);
}

#[tokio::test]
async fn tokenizer_completes_serial_probes_with_two_controls_and_bounded_requests() {
    let bundle: Value = serde_json::from_reader(flate2::read::GzDecoder::new(
        include_bytes!("../../resources/lm-detector/bundle.json.gz").as_slice(),
    ))
    .unwrap();
    let bank = &bundle["tokenizer"];
    let prefix = bank["wrapper"]["prefix"].as_str().unwrap();
    let suffix = bank["wrapper"]["suffix"].as_str().unwrap();
    let mut counts = HashMap::from([(format!("{prefix}{suffix}"), 20i64)]);
    for (i, probe) in bank["probes"].as_array().unwrap().iter().enumerate() {
        counts.insert(
            format!("{prefix}{}{suffix}", probe["text"].as_str().unwrap()),
            20 + bank["classes"][0]["counts"][i].as_i64().unwrap(),
        );
    }
    let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let seen = calls.clone();
    let counts = Arc::new(counts);
    let port = server(move |r| {
        let seen = seen.clone();
        let counts = counts.clone();
        async move {
            let n = seen.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            if n == 0 {
                return protocol_response("responses", &lm_sample(0), json!({}));
            }
            assert!(n <= 22, "tokenizer exceeded its request bound");
            let body: Value =
                serde_json::from_slice(&r.into_body().collect().await.unwrap().to_bytes()).unwrap();
            let prompt = body["input"][0]["content"].as_str().unwrap();
            protocol_response("responses", "OK", json!({"input_tokens":counts[prompt]}))
        }
    })
    .await;
    let (dir, service) = fixture();
    let id = add(&service, dir.path(), ClientId::Codex, port, "responses");
    ua(&service, ClientId::Codex);
    seed_client_catalog(&service, ClientId::Codex, &id, "fixture-model");
    let mut req = request(&service, ClientId::Codex, &id);
    req.kind = Kind::Fingerprint;
    req.tokenizer = true;
    let job = service.start(req).unwrap();
    let done = completed(&service, &job.id).await;
    assert_eq!(done.job.status, "completed");
    assert_eq!(done.job.report.unwrap()["used_outputs"], 1);
    let result = done.job.tokenizer_result.unwrap();
    assert_eq!(result["status"], "completed");
    let steps = result["steps"].as_array().unwrap();
    assert!((6..=22).contains(&steps.len()));
    assert_eq!(steps.iter().filter(|s| s["probe"].is_null()).count(), 2);
    assert!(steps.first().unwrap()["probe"].is_null() && steps.last().unwrap()["probe"].is_null());
    assert_eq!(result["verdict"]["top"]["id"], "o200k");
    assert_eq!(
        calls.load(std::sync::atomic::Ordering::SeqCst),
        steps.len() + 1
    );
}

#[tokio::test]
async fn running_and_queued_jobs_share_a_bank_that_a_reload_does_not_replace() {
    let gate = Arc::new(Semaphore::new(0));
    let called = Arc::new(tokio::sync::Notify::new());
    let mut ports = vec![];
    for _ in 0..2 {
        let gate = gate.clone();
        let called = called.clone();
        ports.push(
            server(move |_| {
                let gate = gate.clone();
                let called = called.clone();
                async move {
                    called.notify_one();
                    gate.acquire().await.unwrap().forget();
                    fingerprint_response(&lm_sample(0))
                }
            })
            .await,
        );
    }
    let (dir, service) = fixture();
    let ids: Vec<_> = ports
        .into_iter()
        .map(|port| add(&service, dir.path(), ClientId::Codex, port, "responses"))
        .collect();
    ua(&service, ClientId::Codex);
    let permit = service.0.jobs.clone().acquire_owned().await.unwrap();
    let first = service
        .start(fingerprint_request(&service, &ids[0], 1))
        .unwrap();
    tokio::time::timeout(Duration::from_secs(10), called.notified())
        .await
        .unwrap();
    let second = service
        .start(fingerprint_request(&service, &ids[1], 1))
        .unwrap();
    let old = {
        let data = service.0.data.lock();
        assert_eq!(
            data.saved
                .jobs
                .iter()
                .find(|j| j.id == first.id)
                .unwrap()
                .status,
            "running"
        );
        assert_eq!(
            data.saved
                .jobs
                .iter()
                .find(|j| j.id == second.id)
                .unwrap()
                .status,
            "queued"
        );
        let first_bank = data.contexts[&first.id].lm.as_ref().unwrap();
        let second_bank = data.contexts[&second.id].lm.as_ref().unwrap();
        assert!(Arc::ptr_eq(first_bank, second_bank));
        Arc::downgrade(first_bank)
    };
    // The bank read again, as after an update, is another one.
    *service.0.lm.lock() = None;
    assert!(!Arc::ptr_eq(
        &service.lm_resource_for(false).unwrap(),
        &old.upgrade().unwrap()
    ));
    *service.0.lm.lock() = None;
    drop(permit);
    gate.add_permits(2);
    for job in [&first, &second] {
        let done = completed(&service, &job.id).await;
        assert_eq!(done.job.status, "completed");
        assert_eq!(
            done.job.report.as_ref().unwrap()["bank_version"],
            job.resource_version
        );
        assert!(!service.0.data.lock().contexts.contains_key(&job.id));
        assert!(!done.output.unwrap().groups.is_empty());
    }
    assert!(old.upgrade().is_none());
}

#[test]
fn scheduler_notifies_once_for_changes_and_skips_identical_ticks() {
    let (dir, service) = fixture();
    for client in [
        ClientId::Codex,
        ClientId::Claude,
        ClientId::Grok,
        ClientId::Dsh,
    ] {
        add(&service, dir.path(), client, 1, "chat_completions");
    }
    let mut events = service.subscribe();
    service.tick(service.now(), false).unwrap();
    assert!(events.try_recv().is_ok());
    assert!(matches!(
        events.try_recv(),
        Err(broadcast::error::TryRecvError::Empty)
    ));
    service.tick(service.now() + 5_000, false).unwrap();
    assert!(matches!(
        events.try_recv(),
        Err(broadcast::error::TryRecvError::Empty)
    ));
}

#[tokio::test]
async fn lm_retry_retains_its_resource_and_releases_context_after_success() {
    let hits = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let count = hits.clone();
    let port = server(move |_| {
        let count = count.clone();
        async move {
            let n = count.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            protocol_response(
                "responses",
                &if n == 0 {
                    "1, 2, 3".into()
                } else {
                    lm_sample(0)
                },
                json!({}),
            )
        }
    })
    .await;
    let (dir, service) = fixture();
    let id = add(&service, dir.path(), ClientId::Codex, port, "responses");
    ua(&service, ClientId::Codex);
    seed_client_catalog(&service, ClientId::Codex, &id, "fixture-model");
    let mut req = request(&service, ClientId::Codex, &id);
    req.kind = Kind::Fingerprint;
    let initial_lm = Arc::downgrade(&service.lm_resource().unwrap());
    let job = service.start(req).unwrap();
    assert!(completed(&service, &job.id).await.job.can_retry);
    let original_challenges = {
        let data = service.0.data.lock();
        assert!(
            data.contexts[&job.id].lm.is_none(),
            "idle retry context must not hold LM Detector resource in RAM"
        );
        data.contexts[&job.id].challenges.clone()
    };
    assert!(service.0.lm.lock().is_none());
    assert!(
        initial_lm.upgrade().is_none(),
        "LM Detector resource must be dropped from RAM once job becomes idle"
    );

    // If `retry()` fails (e.g. bank version mismatch), `self.0.lm` may not
    // remain pinned in idle RAM.
    {
        let mut data = service.0.data.lock();
        data.saved
            .jobs
            .iter_mut()
            .find(|j| j.id == job.id)
            .unwrap()
            .resource_version = json!({"revision":"0000000000000000000000000000000000000000"});
    }
    assert!(service.retry(&job.id).is_err());
    assert!(
        service.0.lm.lock().is_none(),
        "failed retry must release temporarily loaded bank resources when idle"
    );
    {
        let mut data = service.0.data.lock();
        data.saved
            .jobs
            .iter_mut()
            .find(|j| j.id == job.id)
            .unwrap()
            .resource_version = job.resource_version.clone();
    }

    service.retry(&job.id).unwrap();
    assert_eq!(
        service
            .0
            .data
            .lock()
            .contexts
            .get(&job.id)
            .map(|c| c.challenges.clone()),
        Some(original_challenges)
    );
    // A retry without the tokenizer reloads no tokenizer bank either.
    assert!(service.0.data.lock().contexts[&job.id]
        .lm
        .as_ref()
        .unwrap()
        .tokenizer
        .is_none());
    let done = completed(&service, &job.id).await;
    assert_eq!(done.job.status, "completed");
    assert_eq!(
        done.job.report.as_ref().unwrap()["bank_version"],
        job.resource_version
    );
    assert!(done.output.is_some());
    assert!(!service.0.data.lock().contexts.contains_key(&job.id));
    assert!(service.0.lm.lock().is_none());
}

#[test]
fn populates_disabled_detection_status_at_startup_and_when_providers_change_while_all_disabled() {
    let (dir, service) = fixture();
    let first = add(&service, dir.path(), ClientId::Codex, 18080, "responses");

    // Before the first scheduler tick, state() already synthesizes "disabled" instead of empty status.
    assert!(service.0.data.lock().detection_status.is_empty());
    let initial = service.state(ClientId::Codex, &first).unwrap();
    assert_eq!(initial.detection_status.len(), 1);
    assert_eq!(initial.detection_status[0].status, "disabled");

    // Idle scheduler checks keep it so, with no change to announce.
    let mut events = service.subscribe();
    assert!(service.sync_disabled_if_idle());
    assert!(service.sync_disabled_if_idle());
    assert!(events.try_recv().is_err());
    let idle = service.state(ClientId::Codex, &first).unwrap();
    assert_eq!(idle.detection_status.len(), 1);
    assert_eq!(idle.detection_status[0].status, "disabled");

    // A provider added while all detections remain disabled is "disabled" too.
    let second = add(&service, dir.path(), ClientId::Claude, 18081, "messages");
    assert!(service.sync_disabled_if_idle());
    let added = service.state(ClientId::Claude, &second).unwrap();
    assert_eq!(added.detection_status.len(), 1);
    assert_eq!(added.detection_status[0].status, "disabled");

    // Statuses a round left behind give way to the same once all is idle again.
    service.tick(service.now(), false).unwrap();
    assert!(!service.0.data.lock().detection_status.is_empty());
    let mut events = service.subscribe();
    assert!(service.sync_disabled_if_idle());
    assert!(events.try_recv().is_ok());
    assert_eq!(
        service
            .state(ClientId::Codex, &first)
            .unwrap()
            .detection_status[0]
            .status,
        "disabled"
    );
}

#[test]
fn caps_retained_terminal_outputs_and_retry_contexts_while_preserving_job_summaries_and_active_jobs(
) {
    let (dir, service) = fixture();
    let id = add(&service, dir.path(), ClientId::Claude, 18081, "messages");
    ua(&service, ClientId::Claude);
    let target = service
        .gateway(ClientId::Claude)
        .unwrap()
        .test_target_at(&id, None, None)
        .unwrap();
    let req = request(&service, ClientId::Claude, &id);
    let make_context = || Context {
        request: req.clone(),
        target: target.clone(),
        challenges: vec![],
        lm: None,
        sample_count: 1,
        detection_revision: None,
    };

    let mut data = service.0.data.lock();
    let mut next = data.saved.clone();
    for index in 0..200 {
        let job_id = format!("terminal-{index}");
        let retryable = index < 40;
        next.jobs.push(Job {
            id: job_id.clone(),
            client_id: ClientId::Claude,
            provider_id: id.clone(),
            provider_name: "Fixture".into(),
            provider_version: target.version.clone(),
            endpoint: Some(target.base_url.clone()),
            kind: Kind::Connection,
            mode: Mode::Text,
            requested_model: "gpt-6-luna".into(),
            forwarded_model: "gpt-6-luna".into(),
            returned_model: None,
            status: if retryable { "failed" } else { "completed" }.into(),
            created_at: index as i64,
            started_at: Some(index as i64),
            completed_at: Some(index as i64 + 1),
            elapsed_ms: 10,
            first_byte_ms: Some(5),
            http_status: None,
            error_basis: None,
            error: None,
            report: None,
            groups: vec![],
            automatic: false,
            can_retry: retryable,
            completion_reason: None,
            sample_count: 1,
            resource_version: Value::Null,
            tokenizer: false,
            tokenizer_result: None,
            verdict_mode: VerdictMode::Strict,
            degraded_model_id: default_degraded_model_id(),
        });
        data.outputs.insert(
            job_id.clone(),
            Output {
                text: "x".repeat(16 * 1024),
                ..Default::default()
            },
        );
        if retryable {
            data.contexts.insert(job_id, make_context());
        }
    }
    let active_id = "active-running".to_owned();
    next.jobs.push(Job {
        id: active_id.clone(),
        client_id: ClientId::Claude,
        provider_id: id.clone(),
        provider_name: "Fixture".into(),
        provider_version: target.version.clone(),
        endpoint: Some(target.base_url.clone()),
        kind: Kind::Connection,
        mode: Mode::Text,
        requested_model: "gpt-6-luna".into(),
        forwarded_model: "gpt-6-luna".into(),
        returned_model: None,
        status: "running".into(),
        created_at: 300,
        started_at: Some(300),
        completed_at: None,
        elapsed_ms: 0,
        first_byte_ms: None,
        http_status: None,
        error_basis: None,
        error: None,
        report: None,
        groups: vec![],
        automatic: false,
        can_retry: false,
        completion_reason: None,
        sample_count: 1,
        resource_version: Value::Null,
        tokenizer: false,
        tokenizer_result: None,
        verdict_mode: VerdictMode::Strict,
        degraded_model_id: default_degraded_model_id(),
    });
    data.outputs.insert(active_id.clone(), Output::default());
    data.contexts.insert(active_id.clone(), make_context());

    let before_output_bytes: usize = data.outputs.values().map(|o| o.text.len()).sum();
    assert_eq!(before_output_bytes, 200 * 16 * 1024);
    assert_eq!(data.contexts.len(), 41);

    service.save(&mut data, next).unwrap();

    let after_output_bytes: usize = data.outputs.values().map(|o| o.text.len()).sum();
    assert_eq!(
        after_output_bytes,
        MAX_RETAINED_TERMINAL_OUTPUTS * 16 * 1024
    );

    // All 200 terminal job summaries + 1 active job remain persisted.
    assert_eq!(data.saved.jobs.len(), 201);
    // In-memory outputs keep the active job + newest 64 terminal jobs (136..200), evicting 0..136.
    assert_eq!(data.outputs.len(), MAX_RETAINED_TERMINAL_OUTPUTS + 1);
    assert!(data.outputs.contains_key(&active_id));
    assert!(!data.outputs.contains_key("terminal-135"));
    assert!(data.outputs.contains_key("terminal-136"));
    assert!(data.outputs.contains_key("terminal-199"));

    // In-memory retry contexts keep the active job + newest 16 retryable jobs (24..40).
    // Persisted summaries keep their original `can_retry` flag untouched on disk,
    // while `state()` and `detail()` project `can_retry` from retained in-memory contexts.
    assert_eq!(data.contexts.len(), MAX_RETAINED_RETRY_CONTEXTS + 1);
    assert!(data.contexts.contains_key(&active_id));
    for evicted in 0..24 {
        let key = format!("terminal-{evicted}");
        assert!(!data.contexts.contains_key(&key));
        let saved_job = data.saved.jobs.iter().find(|j| j.id == key).unwrap();
        assert!(saved_job.can_retry);
    }
    for retained in 24..40 {
        let key = format!("terminal-{retained}");
        assert!(data.contexts.contains_key(&key));
        let saved_job = data.saved.jobs.iter().find(|j| j.id == key).unwrap();
        assert!(saved_job.can_retry);
    }
    drop(data);

    let projected = service.state(ClientId::Claude, &id).unwrap();
    for evicted in 0..24 {
        let key = format!("terminal-{evicted}");
        assert!(!service.detail(&key).unwrap().job.can_retry);
        assert!(
            !projected
                .jobs
                .iter()
                .find(|j| j.id == key)
                .unwrap()
                .can_retry
        );
    }
    for retained in 24..40 {
        let key = format!("terminal-{retained}");
        assert!(service.detail(&key).unwrap().job.can_retry);
        assert!(
            projected
                .jobs
                .iter()
                .find(|j| j.id == key)
                .unwrap()
                .can_retry
        );
    }

    // Noisy automatic detections on a second provider must not evict the first provider's
    // newest manual output or retry context.
    let second = add(&service, dir.path(), ClientId::Claude, 18082, "messages");
    let mut data = service.0.data.lock();
    let mut next = data.saved.clone();
    let protected_manual_id = "provider-a-manual-retryable".to_owned();
    next.jobs.push(Job {
        id: protected_manual_id.clone(),
        client_id: ClientId::Claude,
        provider_id: id.clone(),
        provider_name: "Fixture A".into(),
        provider_version: target.version.clone(),
        endpoint: Some(target.base_url.clone()),
        kind: Kind::Connection,
        mode: Mode::Text,
        requested_model: "gpt-6-luna".into(),
        forwarded_model: "gpt-6-luna".into(),
        returned_model: None,
        status: "failed".into(),
        created_at: 400,
        started_at: Some(400),
        completed_at: Some(401),
        elapsed_ms: 10,
        first_byte_ms: Some(5),
        http_status: None,
        error_basis: None,
        error: None,
        report: None,
        groups: vec![],
        automatic: false,
        can_retry: true,
        completion_reason: None,
        sample_count: 1,
        resource_version: Value::Null,
        tokenizer: false,
        tokenizer_result: None,
        verdict_mode: VerdictMode::Strict,
        degraded_model_id: default_degraded_model_id(),
    });
    data.outputs.insert(
        protected_manual_id.clone(),
        Output {
            text: "manual-output".into(),
            ..Default::default()
        },
    );
    data.contexts
        .insert(protected_manual_id.clone(), make_context());

    for index in 0..80 {
        let auto_id = format!("provider-b-auto-{index}");
        next.jobs.push(Job {
            id: auto_id.clone(),
            client_id: ClientId::Claude,
            provider_id: second.clone(),
            provider_name: "Fixture B".into(),
            provider_version: target.version.clone(),
            endpoint: Some(target.base_url.clone()),
            kind: Kind::Fingerprint,
            mode: Mode::Text,
            requested_model: "gpt-6-luna".into(),
            forwarded_model: "gpt-6-luna".into(),
            returned_model: None,
            status: "failed".into(),
            created_at: 500 + index as i64,
            started_at: Some(500 + index as i64),
            completed_at: Some(501 + index as i64),
            elapsed_ms: 10,
            first_byte_ms: Some(5),
            http_status: None,
            error_basis: None,
            error: None,
            report: None,
            groups: vec![],
            automatic: true,
            can_retry: true,
            completion_reason: None,
            sample_count: 1,
            resource_version: Value::Null,
            tokenizer: false,
            tokenizer_result: None,
            verdict_mode: VerdictMode::Strict,
            degraded_model_id: default_degraded_model_id(),
        });
        data.outputs.insert(
            auto_id.clone(),
            Output {
                text: "auto-output".into(),
                ..Default::default()
            },
        );
        data.contexts.insert(auto_id, make_context());
    }
    service.save(&mut data, next).unwrap();
    assert_eq!(data.outputs.len(), MAX_RETAINED_TERMINAL_OUTPUTS + 1);
    assert_eq!(data.contexts.len(), MAX_RETAINED_RETRY_CONTEXTS + 1);
    drop(data);

    let protected = service.detail(&protected_manual_id).unwrap();
    assert!(protected.job.can_retry);
    assert_eq!(
        protected.output.as_ref().map(|o| o.text.as_str()),
        Some("manual-output")
    );
}

#[test]
fn offline_lm_payloads_preserve_sdk_protocol_defaults() {
    for (protocol, expected) in [
        (
            "responses",
            json!({"model":"fixture-model","input":[{"role":"user","content":"fixture prompt"}],"stream":true,"store":false,"client_metadata":{"fixture":"value"}}),
        ),
        (
            "messages",
            json!({"model":"fixture-model","messages":[{"role":"user","content":"fixture prompt"}],"max_tokens":8192,"stream":true}),
        ),
        (
            "chat_completions",
            json!({"model":"fixture-model","messages":[{"role":"user","content":"fixture prompt"}],"stream":true,"stream_options":{"include_usage":true}}),
        ),
    ] {
        let mut target = fingerprint_stream::Target {
            url: "https://example.invalid".into(),
            vertex: None,
            headers: Default::default(),
            model: " fixture-model ".into(),
            protocol: protocol.into(),
            client_metadata: Some(json!({"fixture":"value"})),
        };
        assert_eq!(target.lm_payload("fixture prompt").unwrap(), expected);
        target.model = " ".into();
        assert!(target.lm_payload("fixture prompt").is_err());
    }
}

#[test]
fn relaxed_verdict_mode_validates_target_model_and_active_bank_support() {
    let (dir, service) = fixture();
    let id = add(&service, dir.path(), ClientId::Codex, 18089, "responses");
    ua(&service, ClientId::Codex);
    seed_catalog(&service, &id, &["gpt-6-sol"]);

    assert!(service
        .set_platform(
            ClientId::Codex,
            PlatformSettings {
                verdict_mode: VerdictMode::Relaxed,
                degraded_model_id: "   ".into(),
                ..PlatformSettings::default()
            },
        )
        .is_err());

    service
        .set_platform(
            ClientId::Codex,
            PlatformSettings {
                verdict_mode: VerdictMode::Relaxed,
                degraded_model_id: "unrecognized-custom-model".into(),
                ..PlatformSettings::default()
            },
        )
        .unwrap();

    let err = service
        .start(fingerprint_request(&service, &id, 1))
        .err()
        .expect("unrecognized model in relaxed mode should be rejected");
    assert!(err.message.contains("当前检测库无法识别指定的降智模型"));
}

#[tokio::test]
async fn frozen_detection_cancels_queued_dispatch_and_restarts_the_interval() {
    for tick_while_frozen in [false, true] {
        let (dir, service) = fixture();
        let id = add(&service, dir.path(), ClientId::Codex, 1, "responses");
        ua(&service, ClientId::Codex);
        let at = service.now();
        enable_detection(&service, dir.path(), &id, "fixed", 5);
        let permit = service.0.jobs.clone().acquire_many_owned(2).await.unwrap();
        service.tick(at + 60_000, false).unwrap();
        let job = service.state(ClientId::Codex, &id).unwrap().jobs[0].clone();
        assert_eq!(job.status, "queued");
        let gate = service.gateway(ClientId::Codex).unwrap().freeze_gate();
        gate.set_selected(Some(ClientId::Codex), true).unwrap();
        if tick_while_frozen {
            service.tick(at + 65_000, false).unwrap();
        }
        drop(permit);
        let done = completed(&service, &job.id).await;
        assert_eq!(done.job.status, "cancelled");
        assert!(done.job.started_at.is_none());
        service.tick(at + 70_000, false).unwrap();
        assert_eq!(status(&service, &id).status, "frozen");
        assert_eq!(status(&service, &id).next_at, None);
        gate.set_selected(Some(ClientId::Codex), false).unwrap();
        service.tick(at + 600_000, false).unwrap();
        assert_eq!(status(&service, &id).status, "waiting");
        assert_eq!(status(&service, &id).next_at, Some(at + 660_000));
        assert_eq!(service.state(ClientId::Codex, &id).unwrap().jobs.len(), 1);
    }
}

#[tokio::test]
async fn freezing_keeps_started_detection_rounds_and_manual_tests_running() {
    let entered = Arc::new(tokio::sync::Notify::new());
    let release = Arc::new(Semaphore::new(0));
    let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let port = server({
        let entered = entered.clone();
        let release = release.clone();
        let calls = calls.clone();
        move |_| {
            let entered = entered.clone();
            let release = release.clone();
            let calls = calls.clone();
            async move {
                let n = calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                if n == 0 {
                    entered.notify_one();
                    release.acquire().await.unwrap().forget();
                }
                fingerprint_response(&lm_sample(0))
            }
        }
    })
    .await;
    let (dir, service) = fixture();
    let id = add(&service, dir.path(), ClientId::Codex, port, "responses");
    ua(&service, ClientId::Codex);
    let at = service.now();
    enable_detection(&service, dir.path(), &id, "fixed", 5);
    service.tick(at + 60_000, false).unwrap();
    tokio::time::timeout(Duration::from_secs(5), entered.notified())
        .await
        .unwrap();
    let job = service.state(ClientId::Codex, &id).unwrap().jobs[0].clone();
    service
        .gateway(ClientId::Codex)
        .unwrap()
        .freeze_gate()
        .set_selected(Some(ClientId::Codex), true)
        .unwrap();
    service.tick(at + 65_000, false).unwrap();
    assert_eq!(status(&service, &id).status, "running");
    release.add_permits(1);
    let done = completed(&service, &job.id).await;
    assert_eq!(done.job.status, "completed");
    assert_eq!(done.job.report.unwrap()["used_outputs"], 1);
    assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 1);
    let manual = service
        .start(fingerprint_request(&service, &id, 1))
        .unwrap();
    assert_eq!(
        completed(&service, &manual.id).await.job.status,
        "completed"
    );
    assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 2);
}

#[tokio::test]
async fn in_manual_mode_automatic_detection_skips_unselected_queued_providers() {
    let a_hits = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let b_hits = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let a_seen = a_hits.clone();
    let b_seen = b_hits.clone();
    let port_a = server(move |_| {
        a_seen.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        async { fingerprint_response(&lm_sample(0)) }
    })
    .await;
    let port_b = server(move |_| {
        b_seen.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        async { fingerprint_response(&lm_sample(0)) }
    })
    .await;
    let (dir, service) = fixture();
    let a = add(&service, dir.path(), ClientId::Codex, port_a, "responses");
    let b = add(&service, dir.path(), ClientId::Codex, port_b, "responses");
    ua(&service, ClientId::Codex);
    let gateway = service.gateway(ClientId::Codex).unwrap();
    gateway
        .edit(
            Edit::Select { id: a.clone() },
            &gateway.view().revision,
            dir.path(),
        )
        .unwrap();
    enable_detection(&service, dir.path(), &a, "fixed", 5);
    enable_detection(&service, dir.path(), &b, "fixed", 5);

    let at = service.now();
    service.tick(at, false).unwrap();
    assert_eq!(status(&service, &a).status, "waiting");
    assert_eq!(status(&service, &b).status, "outOfQueue");

    service.tick(at + 60_000, false).unwrap();
    let a_jobs = service.state(ClientId::Codex, &a).unwrap().jobs;
    assert_eq!(a_jobs.len(), 1);
    completed(&service, &a_jobs[0].id).await;
    assert!(a_hits.load(std::sync::atomic::Ordering::SeqCst) > 0);
    assert_eq!(
        service.state(ClientId::Codex, &b).unwrap().jobs.len(),
        0,
        "unselected manual-mode provider must not enqueue automatic detection jobs"
    );
    assert_eq!(b_hits.load(std::sync::atomic::Ordering::SeqCst), 0);
}

#[test]
fn a_state_file_from_before_modeltrace_was_removed_keeps_its_settings_and_history() {
    let (dir, service) = fixture();
    let id = add(&service, dir.path(), ClientId::Codex, 1, "responses");
    let path = dir.path().join("provider-tests.json");
    // A job as the version before wrote it, with the engine that ran it.
    let job = |job_id: &str, engine: &str| {
        json!({
            "id":job_id,"clientId":"codex","providerId":id,"providerName":"Fixture",
            "providerVersion":"fixture-version","endpoint":null,"kind":"fingerprint","mode":"text",
            "requestedModel":"gpt-6-sol","forwardedModel":"gpt-6-sol","returnedModel":null,
            "status":"completed","createdAt":1,"startedAt":1,"completedAt":2,"elapsedMs":1,
            "firstByteMs":null,"error":null,
            "report":{"prediction":"gpt-6-sol","used_outputs":3,"bank_version":{"revision":"fixture","analyzer_version":1}},
            "groups":[],"automatic":false,"canRetry":false,"completionReason":null,"engine":engine,
            "sampleCount":3,"resourceVersion":{"revision":"fixture"},"tokenizer":false,
            "tokenizerResult":null,"verdictMode":"strict","degradedModelId":"gpt-5.6-luna"
        })
    };
    let old = json!({
        "schema":3,
        "connectionPrompt":"fixture kept greeting",
        "platforms":{
            "codex":{"engine":"modelTrace","modelTraceSamples":3,"lmDetectorSamples":3,"verdictMode":"relaxed","degradedModelId":"gpt-5.6-luna"},
            "claude":{"engine":"lmDetector","modelTraceSamples":3,"lmDetectorSamples":1}
        },
        "jobs":[job("fixture-modeltrace-job", "modelTrace"), job("fixture-lm-job", "lmDetector")],
        "degraded":{(scope_key(ClientId::Codex, &id)):{
            "providerId":id,"requestedModel":"gpt-6-sol","predictedModel":"gpt-5.6-luna",
            "probability":0.9,"engine":"modelTrace","queueRemoved":true,"error":null
        }},
        "bank":{
            "version":{"revision":"fixture","sha256":"fixture","built_at":"2026-11-19T09:26:12.477882+00:00","analyzer_version":1},
            "checkedAt":1,"error":null,
            "provenance":{"core_blob":"fixture","challenge_blob":"fixture","bank_blob":"fixture"}
        },
        "lmBank":{"checkedAt":2,"updatedAt":null,"result":"up-to-date","error":null}
    });
    std::fs::write(&path, serde_json::to_vec(&old).unwrap()).unwrap();
    std::fs::write(dir.path().join("modeltrace-bank.json"), b"{}").unwrap();
    let reopened = Service::new(dir.path(), service.0.gateways.clone()).unwrap();
    // Not taken for a file it cannot read, which is set aside and replaced.
    assert!(std::fs::read_dir(dir.path()).unwrap().all(|entry| !entry
        .unwrap()
        .file_name()
        .to_string_lossy()
        .contains(".corrupt-")));
    // The bank the removed engine had downloaded goes.
    assert!(!dir.path().join("modeltrace-bank.json").exists());
    let state = reopened.state(ClientId::Codex, &id).unwrap();
    assert_eq!(state.connection_prompt, "fixture kept greeting");
    assert_eq!(state.platform.lm_detector_samples, 3);
    assert_eq!(state.platform.verdict_mode, VerdictMode::Relaxed);
    assert_eq!(state.platform.degraded_model_id, "gpt-5.6-luna");
    let jobs: Vec<_> = state.jobs.iter().map(|job| job.id.as_str()).collect();
    assert_eq!(jobs, ["fixture-lm-job", "fixture-modeltrace-job"]);
    assert_eq!(state.jobs[1].report.as_ref().unwrap()["used_outputs"], 3);
    assert!(state.degraded[&id].queue_removed);
    assert_eq!(state.banks["lmDetector"]["checkedAt"], 2);
    assert_eq!(
        reopened.state(ClientId::Claude, &id).err().map(|e| e.code),
        service.state(ClientId::Claude, &id).err().map(|e| e.code)
    );
    // The next save keeps the history and leaves out what is read no more.
    reopened.set_prompt("fixture new greeting".into()).unwrap();
    let saved = std::fs::read_to_string(&path).unwrap();
    assert!(saved.contains("fixture-modeltrace-job"));
    assert!(!saved.contains("modelTrace") && !saved.contains("\"bank\""));
    let again = Service::new(dir.path(), service.0.gateways.clone()).unwrap();
    assert_eq!(again.state(ClientId::Codex, &id).unwrap().jobs.len(), 2);
}

#[tokio::test]
async fn a_desktop_that_still_names_an_engine_is_answered_and_the_engine_is_read_past() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    std::fs::create_dir_all(root.join(".vela")).unwrap();
    let runtime = crate::runtime::Runtime::at(
        Arc::new(crate::runtime::Silent),
        root.to_path_buf(),
        root.join(".codex"),
    )
    .unwrap();
    // An update under way refuses another at once, before any network.
    runtime.provider_tests.0.data.lock().lm_updating = true;
    for engine in ["modelTrace", "lmDetector", "fixture-unknown"] {
        crate::rpc::call(
            &runtime,
            "provider_test_set_platform",
            json!({"clientId":"codex","platform":{
                "engine":engine,"modelTraceSamples":3,"lmDetectorSamples":3,
                "verdictMode":"strict","degradedModelId":"gpt-5.6-luna"
            }}),
        )
        .await
        .unwrap();
        let busy = crate::rpc::call(
            &runtime,
            "provider_test_update_bank",
            json!({"engine":engine}),
        )
        .await
        .unwrap_err();
        assert_eq!(busy.message, "指纹库正在更新");
    }
    let data = runtime.provider_tests.0.data.lock();
    assert_eq!(data.saved.platforms["codex"].lm_detector_samples, 3);
}
