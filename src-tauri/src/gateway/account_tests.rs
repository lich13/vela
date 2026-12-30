//! Account providers: logins read as they are saved and never renewed, sent
//! only where their vendor serves them. Every login here is a fixture, and
//! the vendors are loopback upstreams standing in at their addresses.
use super::*;
use crate::gateway::{
    model::Edit,
    replay,
    test_support::{
        form,
        loopback::{fixture, next_frame, start, update, ws_client, COMPLETED, CREATE, CREATED},
        provider_at,
        scoped::{server_in_scope, LoopbackServer},
    },
    ClientId, Gateway, View,
};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use futures_util::{SinkExt, StreamExt};
use http_body_util::BodyExt;
use serde_json::{json, Value};
use std::time::Duration;

const RESPONSES: &str = r#"{"id":"resp_fixture","object":"response","model":"fixture-model","status":"completed","output":[],"usage":{"input_tokens":1,"output_tokens":1}}"#;

fn now() -> u64 {
    crate::storage::now_secs()
}
/// An unsigned token with `claims`, as a saved login holds one.
fn jwt(claims: Value) -> String {
    format!("e30.{}.fixture", URL_SAFE_NO_PAD.encode(claims.to_string()))
}
/// `subject`'s ChatGPT login as Codex saves it, its access token ending at `exp`.
fn chatgpt_auth(subject: &str, exp: u64) -> Value {
    let workspace = format!("workspace-{subject}");
    let claims = |token: &str| {
        json!({
            "sub": subject,
            "email": format!("{subject}@example.invalid"),
            "exp": exp,
            "fixture": token,
            "https://api.openai.com/auth": {"chatgpt_account_id": workspace},
        })
    };
    json!({
        "auth_mode": "chatgpt",
        "tokens": {
            "account_id": workspace,
            "id_token": jwt(claims("id")),
            "access_token": jwt(claims("access")),
            "refresh_token": format!("fixture-refresh-{subject}"),
        },
    })
}
fn access_token(subject: &str, exp: u64) -> String {
    chatgpt_auth(subject, exp)["tokens"]["access_token"]
        .as_str()
        .unwrap()
        .to_owned()
}
/// Saves the account list under `data` with `logins`: each the saved
/// account's ID, whose login it is, and when its access token ends.
pub(in crate::gateway) fn save_vault(data: &Path, logins: &[(&str, &str, u64)]) {
    let profiles: Vec<_> = logins
        .iter()
        .map(|(id, subject, exp)| {
            json!({
                "id": id,
                "name": format!("Fixture {subject}"),
                "identity": format!("fixture-{subject}"),
                "kind": "chatgpt",
                "email": format!("{subject}@example.invalid"),
                "auth": chatgpt_auth(subject, *exp).to_string(),
                "updated_at": 1,
            })
        })
        .collect();
    let vault = json!({"schema": 1, "profiles": profiles});
    std::fs::write(
        crate::core::vault_path(data),
        serde_json::to_vec(&vault).unwrap(),
    )
    .unwrap();
}
/// Signs DSH at `home` in to the DeepSeek account of `token`, or out, as
/// DSH does: its records alone change, and a key kept for a provider stays
/// beside them.
pub(in crate::gateway) fn sign_in_dsh(home: &Path, token: Option<&str>) {
    let path = home.join(".credentials.yaml");
    let records = match token {
        Some(token) => format!(
            "records:\n  deepseek-account-platform/default:\n    kind: grant\n    payload: {{version: 1, issuer: 'https://platform.deepseek.com', token: {token}}}\n"
        ),
        None => "records: {}\n".into(),
    };
    let saved = std::fs::read_to_string(&path)
        .unwrap_or_else(|_| "version: 1\nrefs: {DEEPSEEK_API_KEY: fixture-provider-key}\n".into());
    let mut kept = String::new();
    let mut in_records = false;
    for line in saved.lines() {
        if line.starts_with("records:") {
            in_records = true;
        } else if in_records && line.starts_with(' ') {
            continue;
        } else {
            in_records = false;
            kept.push_str(line);
            kept.push('\n');
        }
    }
    std::fs::write(path, kept + &records).unwrap();
}
fn account(kind: ProviderKind, bound: Option<&str>) -> Provider {
    Provider {
        kind: Some(kind),
        account: bound.map(str::to_owned),
        ..provider_at("")
    }
}
fn chatgpt_secret(login: &Login) -> (String, String) {
    match &login.secret {
        Secret::Chatgpt {
            access_token,
            account_id,
        } => (access_token.clone(), account_id.clone()),
        Secret::Deepseek { .. } => panic!("a DeepSeek login where ChatGPT's was wanted"),
    }
}
fn deepseek_token(login: &Login) -> String {
    match &login.secret {
        Secret::Deepseek { token, .. } => token.clone(),
        Secret::Chatgpt { .. } => panic!("a ChatGPT login where DeepSeek's was wanted"),
    }
}

#[test]
fn only_the_paths_codex_sends_with_a_chatgpt_login_go_to_its_backend() {
    let dir = tempfile::tempdir().unwrap();
    let logins = Arc::new(Logins::default());
    let chatgpt = Source::of(
        &account(ProviderKind::ChatgptAccount, Some("first")),
        dir.path(),
        None,
        &logins,
    )
    .unwrap();
    for (path, upstream) in [
        ("/v1/responses?future=keep", "/responses?future=keep"),
        ("/responses", "/responses"),
        ("/v1/responses/compact", "/responses/compact"),
        ("/v1/alpha/search", "/alpha/search"),
        ("/v1/images/generations", "/images/generations"),
        ("/v1/images/edits", "/images/edits"),
        ("/v1/memories/trace_summarize", "/memories/trace_summarize"),
        (
            "/v1/models?client_version=0.0.0",
            "/models?client_version=0.0.0",
        ),
    ] {
        let uri: hyper::Uri = path.parse().unwrap();
        assert!(chatgpt.accepts(uri.path()), "{path}");
        assert_eq!(
            chatgpt.target(&uri).unwrap().to_string(),
            format!("{CHATGPT_BASE}{upstream}")
        );
    }
    for path in [
        "/v1/chat/completions",
        "/v1/embeddings",
        "/v1/files",
        "/v1/messages",
        "/v1/responses/resp_fixture",
        "/v1/responses/input_tokens",
        "/v1/tools/search",
        "/v1x/responses",
        "/v1",
    ] {
        assert!(!chatgpt.accepts(path), "{path}");
        assert!(chatgpt.target(&path.parse().unwrap()).is_err(), "{path}");
    }

    let deepseek = Source::of(
        &account(ProviderKind::DeepseekAccount, None),
        dir.path(),
        Some(dir.path()),
        &logins,
    )
    .unwrap();
    for tool in ["search", "fetch", "asr", "tts"] {
        let path = format!("/v1/tools/{tool}");
        assert!(deepseek.accepts(&path), "{path}");
        assert_eq!(
            deepseek.target(&path.parse().unwrap()).unwrap().to_string(),
            format!("{DEEPSEEK_BASE}{path}")
        );
    }
    for path in [
        "/v1/chat/completions",
        "/v1/messages",
        "/v1/files",
        "/v1/models",
        "/v1/tools/ocr",
        "/v1/tools/search/more",
        "/tools/search",
        "/v1/responses",
    ] {
        assert!(!deepseek.accepts(path), "{path}");
        assert!(deepseek.target(&path.parse().unwrap()).is_err(), "{path}");
    }
}

#[test]
fn a_login_goes_in_the_place_of_the_credential_the_client_sent() {
    let chatgpt = Login {
        identity: "fixture".into(),
        secret: Secret::Chatgpt {
            access_token: "fixture-access".into(),
            account_id: "fixture-workspace".into(),
        },
    };
    let mut headers = HeaderMap::new();
    for (name, value) in [
        ("authorization", "Bearer fixture-gateway-key"),
        ("x-api-key", "fixture-gateway-key"),
        ("x-goog-api-key", "fixture-gateway-key"),
        ("chatgpt-account-id", "fixture-client-workspace"),
        ("x-codex-turn-metadata", r#"{"turn_id":"fixture"}"#),
        ("x-codex-beta-features", "fixture"),
    ] {
        headers.insert(name, HeaderValue::from_static(value));
    }
    chatgpt.authenticate(&mut headers).unwrap();
    assert_eq!(headers["authorization"], "Bearer fixture-access");
    assert!(headers["authorization"].is_sensitive());
    assert_eq!(headers["chatgpt-account-id"], "fixture-workspace");
    assert_eq!(headers["originator"], ORIGINATOR);
    assert_eq!(headers["x-codex-turn-metadata"], r#"{"turn_id":"fixture"}"#);
    assert_eq!(headers["x-codex-beta-features"], "fixture");
    assert!(!headers.contains_key("x-api-key"));
    assert!(!headers.contains_key("x-goog-api-key"));
    // What the client names itself stays.
    let mut headers = HeaderMap::new();
    headers.insert("originator", HeaderValue::from_static("codex_exec"));
    chatgpt.authenticate(&mut headers).unwrap();
    assert_eq!(headers["originator"], "codex_exec");

    let deepseek = |version: Option<&str>| Login {
        identity: "fixture".into(),
        secret: Secret::Deepseek {
            token: "fixture-dsh-token".into(),
            version: version.map(str::to_owned),
        },
    };
    let mut headers = HeaderMap::new();
    headers.insert(
        "authorization",
        HeaderValue::from_static("Bearer fixture-gateway-key"),
    );
    headers.insert("x-client-version", HeaderValue::from_static("0.0.0"));
    deepseek(Some("1.2.3")).authenticate(&mut headers).unwrap();
    assert!(!headers.contains_key("authorization"));
    assert_eq!(headers["x-dsh-auth-token"], "fixture-dsh-token");
    assert!(headers["x-dsh-auth-token"].is_sensitive());
    assert_eq!(headers["x-client-platform"], platform());
    assert_eq!(headers["x-client-version"], "1.2.3");
    // A version not found is not made up.
    deepseek(None).authenticate(&mut headers).unwrap();
    assert!(!headers.contains_key("x-client-version"));
}

#[test]
fn a_chatgpt_account_sends_the_saved_login_it_is_bound_to_and_never_renews_it() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path();
    let later = now() + 3600;
    save_vault(data, &[("first", "alpha", later), ("second", "beta", 1)]);
    let saved = std::fs::read(crate::core::vault_path(data)).unwrap();
    let logins = Arc::new(Logins::default());
    let source = |bound: Option<&str>| {
        Source::of(
            &account(ProviderKind::ChatgptAccount, bound),
            data,
            None,
            &logins,
        )
        .unwrap()
    };
    let first = source(Some("first"));
    assert_eq!(
        chatgpt_secret(&first.login().unwrap()),
        (access_token("alpha", later), "workspace-alpha".into())
    );
    // An ended login is not sent, nor renewed: the list stays as it was.
    let second = source(Some("second"));
    assert_eq!(second.login().err(), Some(CHATGPT_EXPIRED));
    assert_eq!(source(Some("gone")).login().err(), Some(CHATGPT_MISSING));
    assert_eq!(source(None).login().err(), Some(CHATGPT_MISSING));
    assert_eq!(std::fs::read(crate::core::vault_path(data)).unwrap(), saved);
    let status = status(
        &account(ProviderKind::ChatgptAccount, Some("second")),
        &logins,
        data,
        None,
    )
    .unwrap();
    assert!(!status.available);
    assert_eq!(status.message.as_deref(), Some(CHATGPT_EXPIRED));
    assert_eq!(status.label, "Fixture beta（beta@example.invalid）");
    let view = view(ClientId::Codex, &logins, data, None).unwrap();
    assert_eq!(view.kinds, vec![ProviderKind::ChatgptAccount]);
    assert_eq!(
        view.chatgpt
            .iter()
            .map(|login| (login.id.clone().unwrap(), login.available))
            .collect::<Vec<_>>(),
        vec![("first".into(), true), ("second".into(), false)]
    );
    assert!(super::view(ClientId::Claude, &logins, data, None).is_none());

    // Signed in again where the login is kept, it is sent from the next
    // request on; taken off the list, it is sent no more.
    let renewed = now() + 7200;
    save_vault(
        data,
        &[("first", "alpha", later), ("second", "beta-again", renewed)],
    );
    assert_eq!(
        chatgpt_secret(&second.login().unwrap()),
        (
            access_token("beta-again", renewed),
            "workspace-beta-again".into()
        )
    );
    save_vault(data, &[("second", "beta-again", renewed)]);
    assert_eq!(first.login().err(), Some(CHATGPT_MISSING));
    std::fs::remove_file(crate::core::vault_path(data)).unwrap();
    assert_eq!(second.login().err(), Some(CHATGPT_MISSING));
}

#[test]
fn a_deepseek_account_sends_dshs_own_login_never_a_key_and_stops_once_turned_away() {
    let home = tempfile::tempdir().unwrap();
    let logins = Arc::new(Logins::default());
    let mut source = Source::of(
        &account(ProviderKind::DeepseekAccount, None),
        home.path(),
        Some(home.path()),
        &logins,
    )
    .unwrap();
    let deepseek = |login: &Logins| deepseek_status(login, Some(home.path()));
    // No credentials, and a key DSH keeps for a provider: neither is sent.
    assert_eq!(source.login().err(), Some(DEEPSEEK_SIGNED_OUT));
    sign_in_dsh(home.path(), None);
    assert_eq!(source.login().err(), Some(DEEPSEEK_SIGNED_OUT));
    assert_eq!(
        deepseek(&logins).message.as_deref(),
        Some(DEEPSEEK_SIGNED_OUT)
    );

    sign_in_dsh(home.path(), Some("fixture-account-token"));
    assert_eq!(
        deepseek_token(&source.login().unwrap()),
        "fixture-account-token"
    );
    assert!(deepseek(&logins).available);
    // Answers that say nothing of the login leave it.
    let login = source.login().unwrap();
    source.sent(&login);
    source.answered(500, None);
    source.answered(400, Some("40001"));
    assert!(source.login().is_ok());
    // DeepSeek's 401 ends it, until DSH holds another.
    source.answered(401, None);
    assert_eq!(source.login().err(), Some(DEEPSEEK_SIGNED_OUT));
    assert!(!deepseek(&logins).available);
    sign_in_dsh(home.path(), Some("fixture-account-token-again"));
    assert_eq!(
        deepseek_token(&source.login().unwrap()),
        "fixture-account-token-again"
    );
    // An answer to what was sent before leaves the login DSH holds now.
    source.answered(401, None);
    assert!(source.login().is_ok());
    // So does its code 40003 end the one that was sent.
    let login = source.login().unwrap();
    source.sent(&login);
    source.answered(400, Some("40003"));
    assert_eq!(source.login().err(), Some(DEEPSEEK_SIGNED_OUT));
    // A ChatGPT login ends only with its time.
    let dir = tempfile::tempdir().unwrap();
    let later = now() + 3600;
    save_vault(dir.path(), &[("first", "alpha", later)]);
    let mut chatgpt = Source::of(
        &account(ProviderKind::ChatgptAccount, Some("first")),
        dir.path(),
        None,
        &logins,
    )
    .unwrap();
    let login = chatgpt.login().unwrap();
    chatgpt.sent(&login);
    chatgpt.answered(401, Some("40003"));
    assert!(chatgpt.login().is_ok());
}

/// What a vendor or a relay was sent: its path and query, and the headers
/// that tell whose it was.
#[derive(Clone, Debug, Default)]
pub(in crate::gateway) struct Sent {
    path: String,
    pub(in crate::gateway) authorization: Option<String>,
    account_id: Option<String>,
    originator: Option<String>,
    metadata: Option<String>,
    pub(in crate::gateway) websocket: bool,
}
pub(in crate::gateway) type Log = Arc<parking_lot::Mutex<Vec<Sent>>>;
/// An upstream that answers Responses over HTTP and over WebSocket, and
/// keeps what it was sent.
pub(in crate::gateway) async fn upstream() -> (LoopbackServer, Log) {
    let log = Log::default();
    let seen = log.clone();
    let server = server_in_scope(move |mut request, tasks| {
        let seen = seen.clone();
        async move {
            let header = |name: &str| {
                request
                    .headers()
                    .get(name)
                    .and_then(|v| v.to_str().ok())
                    .map(str::to_owned)
            };
            let websocket = request.headers().contains_key("upgrade");
            seen.lock().push(Sent {
                path: request
                    .uri()
                    .path_and_query()
                    .map(|p| p.as_str().to_owned())
                    .unwrap_or_default(),
                authorization: header("authorization"),
                account_id: header("chatgpt-account-id"),
                originator: header("originator"),
                metadata: header("x-codex-turn-metadata"),
                websocket,
            });
            if !websocket {
                let _ = request.into_body().collect().await;
                return hyper::Response::builder()
                    .header("content-type", "application/json")
                    .body(replay::full(RESPONSES))
                    .unwrap();
            }
            let (response, upgrade) = yawc::WebSocket::upgrade(&mut request).unwrap();
            tasks.spawn(async move {
                let mut socket = upgrade.await.unwrap();
                while let Some(frame) = socket.next().await {
                    match frame.opcode() {
                        yawc::OpCode::Close => break,
                        yawc::OpCode::Text => {
                            for event in [CREATED, COMPLETED] {
                                if socket.send(yawc::Frame::text(event)).await.is_err() {
                                    return;
                                }
                            }
                        }
                        _ => {}
                    }
                }
            });
            response.map(|_| replay::empty())
        }
    })
    .await;
    (server, log)
}
fn local_token(gateway: &Gateway) -> String {
    gateway.0.inner.lock().store.local_token.clone()
}
pub(in crate::gateway) async fn post(
    gateway: &Gateway,
    path: &str,
    extra: &[(&str, &str)],
) -> reqwest::Response {
    let mut request = reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(15))
        .build()
        .unwrap()
        .post(format!(
            "http://127.0.0.1:{}{path}",
            gateway.view().listener.port
        ))
        .bearer_auth(local_token(gateway))
        .json(&json!({"model": "fixture-model", "input": "fixture", "messages": [{"role": "user", "content": "fixture"}]}));
    for (name, value) in extra {
        request = request.header(*name, *value);
    }
    crate::gateway::test_support::in_english(request.send().await.unwrap()).await
}
/// The next frame that is not a ping or a pong.
async fn next_event(socket: &mut yawc::TcpWebSocket) -> yawc::Frame {
    loop {
        let frame = next_frame(socket).await;
        if !matches!(frame.opcode(), yawc::OpCode::Ping | yawc::OpCode::Pong) {
            return frame;
        }
    }
}
pub(in crate::gateway) async fn turn(socket: &mut yawc::TcpWebSocket) {
    socket.send(yawc::Frame::text(CREATE)).await.unwrap();
    for event in [CREATED, COMPLETED] {
        assert_eq!(
            next_event(socket).await.payload().as_ref(),
            event.as_bytes()
        );
    }
}
pub(in crate::gateway) async fn refused_for_its_account(socket: &mut yawc::TcpWebSocket) {
    socket.send(yawc::Frame::text(CREATE)).await.unwrap();
    let closed = next_event(socket).await;
    assert_eq!(closed.opcode(), yawc::OpCode::Close);
    assert_eq!(closed.close_code().map(u16::from), Some(1008));
    assert_eq!(
        closed.close_reason().unwrap(),
        Some(crate::errors::code::ACCOUNT)
    );
}
/// A Codex gateway whose queue is a ChatGPT account bound to `first`, then
/// a relay: the vendor and the relay, with what each was sent.
async fn codex_with_account(later: u64) -> (tempfile::TempDir, Gateway, LoopbackServer, Log, Log) {
    let (vendor, sent) = upstream().await;
    let (relay, relayed) = upstream().await;
    let (dir, gateway) = fixture(vec![]).await;
    *gateway.0.accounts.base.lock() = Some(vendor.url("/backend-api/codex"));
    save_vault(dir.path(), &[("first", "alpha", later)]);
    update(
        &gateway,
        &dir,
        form(json!({"kind": "chatgpt_account", "account": "first", "name": "ChatGPT"})),
    );
    update(
        &gateway,
        &dir,
        form(json!({"baseUrl": relay.url("/v1"), "token": "fixture-relay-token"})),
    );
    // The relay stands for whatever else the queue holds.
    std::mem::forget(relay);
    (dir, gateway, vendor, sent, relayed)
}

#[tokio::test]
async fn a_chatgpt_account_takes_codexs_requests_to_its_backend_as_the_bound_login() {
    let later = now() + 3600;
    let (dir, gateway, _vendor, sent, relayed) = codex_with_account(later).await;
    let usage = crate::usage::Service::new(&dir.path().join("usage-data"));
    gateway.set_usage(usage.clone());
    // Neither the address nor the key the form came with is kept.
    let saved = gateway.0.inner.lock().store.providers[0].clone();
    assert_eq!(saved.kind, Some(ProviderKind::ChatgptAccount));
    assert_eq!((saved.base_url.as_str(), saved.token.as_str()), ("", ""));
    start(&gateway, &dir).await;

    let response = post(
        &gateway,
        "/v1/responses",
        &[
            ("x-codex-turn-metadata", r#"{"turn_id":"fixture"}"#),
            ("chatgpt-account-id", "fixture-client-workspace"),
        ],
    )
    .await;
    assert_eq!(response.status(), 200);
    let _ = response.bytes().await;
    let first = sent.lock()[0].clone();
    assert_eq!(first.path, "/backend-api/codex/responses");
    assert_eq!(
        first.authorization,
        Some(format!("Bearer {}", access_token("alpha", later)))
    );
    assert_eq!(first.account_id.as_deref(), Some("workspace-alpha"));
    assert_eq!(first.originator.as_deref(), Some(ORIGINATOR));
    assert_eq!(first.metadata.as_deref(), Some(r#"{"turn_id":"fixture"}"#));
    // Charged to the subscription.
    let record = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let rows = usage
                .query(|store| Ok(store.logs(&crate::usage::model::Filter::default())?.rows))
                .unwrap();
            if let Some(record) = rows.into_iter().find(|r| !r.attempts.is_empty()) {
                break record;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
    assert!(record.attempts[0].subscription);

    // What the backend does not serve goes to the relay and never to it.
    for path in ["/v1/chat/completions", "/v1/embeddings"] {
        let response = post(&gateway, path, &[]).await;
        assert_eq!(response.status(), 200, "{path}");
        let _ = response.bytes().await;
    }
    assert_eq!(sent.lock().len(), 1);
    assert_eq!(
        relayed
            .lock()
            .iter()
            .map(|sent| (sent.path.clone(), sent.authorization.clone()))
            .collect::<Vec<_>>(),
        vec![
            (
                "/v1/chat/completions".into(),
                Some("Bearer fixture-relay-token".into())
            ),
            (
                "/v1/embeddings".into(),
                Some("Bearer fixture-relay-token".into())
            ),
        ]
    );

    // Once its login ended, the account is passed over, and nothing renews it.
    save_vault(dir.path(), &[("first", "alpha", 1)]);
    let vault = std::fs::read(crate::core::vault_path(dir.path())).unwrap();
    let view = gateway.view();
    let status = view.providers[0].account.clone().unwrap();
    assert!(!status.available);
    assert_eq!(status.message.as_deref(), Some(CHATGPT_EXPIRED));
    let response = post(&gateway, "/v1/responses", &[]).await;
    assert_eq!(response.status(), 200);
    let _ = response.bytes().await;
    assert_eq!(sent.lock().len(), 1);
    assert_eq!(relayed.lock().len(), 3);
    assert_eq!(
        std::fs::read(crate::core::vault_path(dir.path())).unwrap(),
        vault
    );
    // Nor is one taken off the list.
    save_vault(dir.path(), &[("other", "beta", later)]);
    let status = gateway.view().providers[0].account.clone().unwrap();
    assert_eq!(status.message.as_deref(), Some(CHATGPT_MISSING));
    let response = post(&gateway, "/v1/responses", &[]).await;
    let _ = response.bytes().await;
    assert_eq!(sent.lock().len(), 1);
    // Its quota is not asked for with any key, nor its models of anyone.
    let id = view.providers[0].id.clone();
    assert_eq!(
        gateway.query_quota(&id, true).await.unwrap().state,
        "unsupported"
    );
    assert!(gateway
        .list_models(&id, false)
        .await
        .unwrap()
        .models
        .is_empty());
    gateway.stop().await.unwrap();
}

#[tokio::test]
async fn a_chatgpt_accounts_websocket_ends_once_its_login_changes_or_ends() {
    let later = now() + 3600;
    let (dir, gateway, _vendor, sent, _relayed) = codex_with_account(later).await;
    save_vault(
        dir.path(),
        &[("first", "alpha", later), ("second", "beta", later)],
    );
    start(&gateway, &dir).await;
    let mut socket = ws_client(&gateway, "fixture-session").await;
    turn(&mut socket).await;
    turn(&mut socket).await;
    {
        let sent = sent.lock();
        assert_eq!(sent.len(), 1, "two turns on one connection");
        assert!(sent[0].websocket);
        assert_eq!(sent[0].path, "/backend-api/codex/responses?future=keep");
        assert_eq!(
            sent[0].authorization,
            Some(format!("Bearer {}", access_token("alpha", later)))
        );
        assert_eq!(sent[0].account_id.as_deref(), Some("workspace-alpha"));
    }
    // Its login ended, the connection takes no other turn.
    save_vault(
        dir.path(),
        &[("first", "alpha", 1), ("second", "beta", later)],
    );
    refused_for_its_account(&mut socket).await;

    // Bound to another login, a connection opened as the first goes no
    // further; a new one opens as the other.
    save_vault(
        dir.path(),
        &[("first", "alpha", later), ("second", "beta", later)],
    );
    let mut socket = ws_client(&gateway, "fixture-session-again").await;
    turn(&mut socket).await;
    let id = gateway.view().providers[0].id.clone();
    update(
        &gateway,
        &dir,
        form(json!({"id": id, "kind": "chatgpt_account", "account": "second", "token": ""})),
    );
    refused_for_its_account(&mut socket).await;
    let mut socket = ws_client(&gateway, "fixture-session-other").await;
    turn(&mut socket).await;
    let last = sent.lock().last().cloned().unwrap();
    assert!(last.websocket);
    assert_eq!(
        last.authorization,
        Some(format!("Bearer {}", access_token("beta", later)))
    );
    assert_eq!(sent.lock().len(), 3);
    gateway.stop().await.unwrap();
}

#[tokio::test]
async fn an_account_is_kept_without_an_address_or_key_and_never_written_to_the_client() {
    let (dir, gateway) = fixture(vec![]).await;
    let home = dir.path();
    let original = std::fs::read_to_string(home.join("config.toml")).unwrap();
    save_vault(home, &[("first", "alpha", now() + 3600)]);
    let edit = |edit| gateway.edit(edit, &gateway.view().revision, home);
    let refused = |result: crate::storage::Result<View>| result.err().map(|e| e.message).unwrap();
    // Bound to a login the list holds, of the client it is for.
    assert_eq!(
        refused(edit(form(json!({"kind": "chatgpt_account"})))),
        "请选择要绑定的 ChatGPT 账号"
    );
    assert!(refused(edit(form(
        json!({"kind": "chatgpt_account", "account": "gone"})
    )))
    .contains("不在账号列表中"));
    assert_eq!(
        refused(edit(form(json!({"kind": "deepseek_account"})))),
        "所选账号类型不适用于此客户端"
    );
    assert!(refused(edit(form(json!({"account": "first"})))).contains("只有 ChatGPT 账号"));
    let view = edit(form(
        json!({"kind": "chatgpt_account", "account": "first", "baseUrl": "", "token": ""}),
    ))
    .unwrap();
    let id = view.providers[0].id.clone();
    assert_eq!(view.providers[0].kind, Some(ProviderKind::ChatgptAccount));
    assert_eq!(view.providers[0].name, ProviderKind::ChatgptAccount.label());
    assert!(view.providers[0].account.as_ref().unwrap().available);
    // A form that names no login, as one of an earlier version, keeps it.
    let view = edit(form(json!({"id": id, "token": "", "name": "ChatGPT"}))).unwrap();
    assert_eq!(
        gateway.0.inner.lock().store.providers[0].account.as_deref(),
        Some("first")
    );
    assert_eq!(view.providers[0].kind, Some(ProviderKind::ChatgptAccount));
    // Nor does a provider of an address and a key become an account, and
    // an account has no address to add others to.
    let relay = edit(form(json!({"baseUrl": "https://relay.example.invalid/v1"})))
        .unwrap()
        .providers[1]
        .id
        .clone();
    assert!(refused(edit(form(
        json!({"id": relay, "kind": "chatgpt_account", "account": "first", "token": ""})
    )))
    .contains("不能修改"));
    edit(Edit::DeleteProvider { id: relay }).unwrap();
    assert!(refused(edit(
        serde_json::from_value(
            json!({"op": "endpointsProvider", "id": id, "baseUrls": ["https://two.example.invalid/v1"]})
        )
        .unwrap()
    ))
    .contains("账号型供应商"));
    assert!(gateway.list_models(&id, false).await.is_ok());

    // A copy is an account too, here and on another instance.
    edit(Edit::DuplicateProvider { id: id.clone() }).unwrap();
    let other_dir = tempfile::tempdir().unwrap();
    let other = Gateway::new(other_dir.path().to_path_buf()).unwrap();
    other
        .edit(
            Edit::ImportCopy {
                copy: Box::new(gateway.provider_copy(&id).unwrap()),
            },
            &other.view().revision,
            other_dir.path(),
        )
        .unwrap();
    for copy in [&gateway.view().providers[1], &other.view().providers[0]] {
        assert_eq!(copy.kind, Some(ProviderKind::ChatgptAccount));
        assert_eq!(copy.base_url, "");
    }
    // Where the list holds no such login, the copy says so.
    assert_eq!(
        other.view().providers[0]
            .account
            .as_ref()
            .unwrap()
            .message
            .as_deref(),
        Some(CHATGPT_MISSING)
    );
    // A DeepSeek account goes to no client but DSH.
    let mut copy = gateway.provider_copy(&id).unwrap();
    copy.provider.kind = Some(ProviderKind::DeepseekAccount);
    assert_eq!(
        refused(other.edit(
            Edit::ImportCopy {
                copy: Box::new(copy)
            },
            &other.view().revision,
            other_dir.path(),
        )),
        "所选账号类型不适用于此客户端"
    );
    edit(Edit::DeleteProvider {
        id: gateway.view().providers[1].id.clone(),
    })
    .unwrap();

    // The port changes beside it, and nothing of it is written to the client.
    let mut settings = gateway.view().settings;
    let socket = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    settings.port = socket.local_addr().unwrap().port();
    drop(socket);
    edit(Edit::Settings { settings }).unwrap();
    edit(Edit::Mode {
        mode: "manual".into(),
    })
    .unwrap();
    edit(Edit::Select { id: id.clone() }).unwrap();
    assert_eq!(
        std::fs::read_to_string(home.join("config.toml")).unwrap(),
        original
    );
    start(&gateway, &dir).await;
    assert_ne!(
        std::fs::read_to_string(home.join("config.toml")).unwrap(),
        original
    );
    // With no provider of an address and a key to go back to, a stop puts
    // back what the start replaced, as does a quit.
    gateway.stop().await.unwrap();
    assert_eq!(
        std::fs::read_to_string(home.join("config.toml")).unwrap(),
        original
    );
    start(&gateway, &dir).await;
    gateway.stop_for_exit().await.unwrap();
    assert_eq!(
        std::fs::read_to_string(home.join("config.toml")).unwrap(),
        original
    );
    // Opened again, it is as it was saved: an account with no address or key.
    let raw: Value =
        serde_json::from_slice(&std::fs::read(home.join("gateway.json")).unwrap()).unwrap();
    let saved = &raw["providers"][0];
    assert_eq!(saved["kind"], "chatgpt_account");
    assert_eq!(saved["account"], "first");
    drop(gateway);
    let gateway = Gateway::new(home.to_path_buf()).unwrap();
    gateway.resume(home).await.unwrap();
    let view = gateway.view();
    assert!(view.running);
    assert_eq!(view.providers[0].kind, Some(ProviderKind::ChatgptAccount));
    assert!(view.providers[0].account.as_ref().unwrap().available);
    gateway.stop().await.unwrap();
    assert_eq!(
        std::fs::read_to_string(home.join("config.toml")).unwrap(),
        original
    );
}

#[tokio::test]
async fn a_stop_writes_back_the_provider_of_an_address_and_a_key_and_never_the_account() {
    let (dir, gateway) = fixture(vec![]).await;
    let home = dir.path();
    let original = std::fs::read_to_string(home.join("config.toml")).unwrap();
    save_vault(home, &[("first", "alpha", now() + 3600)]);
    update(
        &gateway,
        &dir,
        form(json!({"kind": "chatgpt_account", "account": "first"})),
    );
    update(
        &gateway,
        &dir,
        form(json!({"baseUrl": "https://relay.example.invalid/v1"})),
    );
    let account = gateway.view().providers[0].id.clone();
    // Chosen by hand, the account leaves the client as it was before the start.
    update(
        &gateway,
        &dir,
        Edit::Mode {
            mode: "manual".into(),
        },
    );
    update(&gateway, &dir, Edit::Select { id: account });
    start(&gateway, &dir).await;
    gateway.stop().await.unwrap();
    assert_eq!(
        std::fs::read_to_string(home.join("config.toml")).unwrap(),
        original
    );
    // In auto mode the queue's first provider of an address and a key is
    // written, though the account stands ahead of it.
    update(
        &gateway,
        &dir,
        Edit::Mode {
            mode: "auto".into(),
        },
    );
    start(&gateway, &dir).await;
    gateway.stop().await.unwrap();
    let config = std::fs::read_to_string(home.join("config.toml")).unwrap();
    assert!(config.contains("relay.example.invalid"), "{config}");
}
