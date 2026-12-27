//! DSH's DeepSeek account as a provider: it takes the client's tools alone,
//! as the login DSH holds, and never a key. Logins are fixtures; DeepSeek
//! and the relay beside it are loopback upstreams.
use super::*;
use crate::gateway::account::tests::sign_in_dsh;
use std::sync::atomic::{AtomicU16, Ordering};

const SEARCH: &str = "/v1/tools/search";
const FOUND: &[u8] = br#"{"results":[{"url":"https://example.invalid/","title":"fixture","snippet":"fixture","date":""}]}"#;

/// What an upstream was sent: the path, and every credential with it.
#[derive(Clone, Debug, PartialEq)]
struct Seen {
    path: String,
    token: Option<String>,
    authorization: Option<String>,
    platform: Option<String>,
}
type Log = Arc<Mutex<Vec<Seen>>>;
async fn upstream(
    status: Arc<AtomicU16>,
) -> (crate::gateway::grok_protocol_tests::LoopbackServer, Log) {
    let log = Log::default();
    let seen = log.clone();
    let server = server(move |request| {
        let (seen, status) = (seen.clone(), status.clone());
        async move {
            let header = |name: &str| {
                request
                    .headers()
                    .get(name)
                    .and_then(|v| v.to_str().ok())
                    .map(str::to_owned)
            };
            let entry = Seen {
                path: request.uri().path().to_owned(),
                token: header("x-dsh-auth-token"),
                authorization: header("authorization"),
                platform: header("x-client-platform"),
            };
            let path = entry.path.clone();
            seen.lock().push(entry);
            let _ = request.into_body().collect().await;
            match status.load(Ordering::SeqCst) {
                200 if path == SEARCH => Response::builder()
                    .header("content-type", "application/json")
                    .body(replay::full(FOUND))
                    .unwrap(),
                200 => success(),
                // DeepSeek's code for a login it no longer takes.
                400 => Response::builder()
                    .status(400)
                    .header("content-type", "application/json")
                    .body(replay::full(br#"{"code":40003,"msg":"fixture"}"#.to_vec()))
                    .unwrap(),
                status => Response::builder()
                    .status(status)
                    .header("content-type", "application/json")
                    .body(replay::full(
                        br#"{"error":{"message":"fixture authentication failed","type":"authentication_error"}}"#
                            .to_vec(),
                    ))
                    .unwrap(),
            }
        }
    })
    .await;
    (server, log)
}
impl Fixture {
    async fn search(&self) -> u16 {
        let token = self.gateway.0.inner.lock().store.local_token.clone();
        let response = reqwest::Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(8))
            .build()
            .unwrap()
            .post(format!(
                "http://127.0.0.1:{}{SEARCH}",
                self.gateway.listener_view().port
            ))
            .bearer_auth(token)
            .header("content-type", "application/json")
            .body(r#"{"query":"fixture","count":5}"#)
            .send()
            .await
            .unwrap();
        let status = response.status().as_u16();
        let _ = response.bytes().await;
        status
    }
    fn account_status(&self) -> crate::gateway::account::AccountStatus {
        self.gateway
            .view()
            .providers
            .into_iter()
            .find_map(|p| p.account)
            .unwrap()
    }
}

#[tokio::test]
async fn a_deepseek_account_takes_dshs_tools_alone_as_its_login_and_stops_once_turned_away() {
    let answer = Arc::new(AtomicU16::new(200));
    let (vendor, sent) = upstream(answer.clone()).await;
    let (relay, relayed) = upstream(Arc::new(AtomicU16::new(200))).await;
    let fixture = Fixture::new(&[relay.url("/v1")], false).await;
    let home = fixture.home.path();
    *fixture.gateway.0.accounts.base.lock() = Some(vendor.url(""));
    let edit = |edit: Edit| {
        fixture
            .gateway
            .edit(edit, &fixture.gateway.view().revision, home)
            .unwrap()
    };
    // One failure of the account's is not to keep it out of what follows.
    let mut settings = fixture.gateway.view().settings;
    settings.failure_threshold = 10;
    settings.transient_failure_threshold = 10;
    edit(Edit::Settings { settings });
    // Signed out, with a key of a provider's in DSH's credentials.
    sign_in_dsh(home, None);
    let view = edit(
        serde_json::from_value(json!({
            "op": "saveDshProvider", "id": null, "baseUrl": "", "token": "",
            "protocol": "chat_completions", "kind": "deepseek_account"
        }))
        .unwrap(),
    );
    let account = view.providers[1].clone();
    assert_eq!(
        account.kind,
        Some(crate::gateway::model::ProviderKind::DeepseekAccount)
    );
    assert_eq!(account.name, "DeepSeek 账号");
    let relay_id = view.providers[0].id.clone();
    edit(Edit::Reorder {
        ids: vec![account.id.clone(), relay_id],
    });
    let status = fixture.account_status();
    assert!(!status.available);
    assert_eq!(
        status.message.as_deref(),
        Some(crate::gateway::account::DEEPSEEK_SIGNED_OUT)
    );
    // Signed out, the account is passed over: the key is never sent in its place.
    assert_eq!(fixture.search().await, 200);
    assert!(sent.lock().is_empty());
    assert_eq!(relayed.lock().len(), 1);

    sign_in_dsh(home, Some("fixture-account-token"));
    assert!(fixture.account_status().available);
    assert_eq!(fixture.search().await, 200);
    assert_eq!(
        sent.lock().clone(),
        vec![Seen {
            path: SEARCH.into(),
            token: Some("fixture-account-token".into()),
            authorization: None,
            platform: Some(crate::gateway::account::platform().into()),
        }]
    );
    // A conversation is not the account's.
    let response = fixture.request(models::FLASH, false).await;
    assert_eq!(response.status(), 200);
    let _ = response.bytes().await;
    assert_eq!(sent.lock().len(), 1);
    assert_eq!(relayed.lock().last().unwrap().path, "/v1/chat/completions");

    // Turned away by DeepSeek with its code 40003, the login is sent no
    // more, and the user is told where to sign in again.
    answer.store(400, Ordering::SeqCst);
    fixture.search().await;
    assert_eq!(sent.lock().len(), 2);
    let status = fixture.account_status();
    assert!(!status.available);
    assert_eq!(
        status.message.as_deref(),
        Some(crate::gateway::account::DEEPSEEK_SIGNED_OUT)
    );
    answer.store(200, Ordering::SeqCst);
    assert_eq!(fixture.search().await, 200);
    assert_eq!(sent.lock().len(), 2);
    // Signed in again in DSH, it takes the tools once more.
    sign_in_dsh(home, Some("fixture-account-token-again"));
    assert!(fixture.account_status().available);
    assert_eq!(fixture.search().await, 200);
    assert_eq!(
        sent.lock().last().unwrap().token.as_deref(),
        Some("fixture-account-token-again")
    );
    // So with DeepSeek's 401; the next login DSH holds is the one sent,
    // once the provider's health lets it be asked again.
    answer.store(401, Ordering::SeqCst);
    fixture.search().await;
    assert_eq!(sent.lock().len(), 4);
    assert!(!fixture.account_status().available);
    sign_in_dsh(home, Some("fixture-account-token-third"));
    assert!(fixture.account_status().available);
    let login = fixture.gateway.route(&account.id).unwrap().login().unwrap();
    assert_eq!(
        login.unwrap().identity(),
        crate::storage::digest(b"fixture-account-token-third")
    );
    for seen in sent.lock().iter() {
        assert_eq!(seen.path, SEARCH);
        assert_eq!(seen.authorization, None);
    }
    for seen in relayed.lock().iter() {
        assert_eq!(seen.token, None);
        assert_eq!(
            seen.authorization.as_deref(),
            Some("Bearer fixture-upstream")
        );
    }
    fixture.gateway.stop().await.unwrap();
}

#[tokio::test]
async fn a_login_dsh_took_up_while_the_one_before_was_turned_away_is_sent() {
    let home = Arc::new(Mutex::new(PathBuf::new()));
    let sent = Arc::new(Mutex::new(Vec::<String>::new()));
    let (seen, signed_in) = (sent.clone(), home.clone());
    // DeepSeek turns the first login away, and DSH is signed in again before
    // the answer comes.
    let vendor = server(move |request| {
        let (seen, home) = (seen.clone(), signed_in.lock().clone());
        async move {
            let token = request
                .headers()
                .get("x-dsh-auth-token")
                .map(|token| token.to_str().unwrap().to_owned());
            let _ = request.into_body().collect().await;
            seen.lock().extend(token.clone());
            if token.as_deref() == Some("fixture-account-token") {
                sign_in_dsh(&home, Some("fixture-account-token-again"));
                return Response::builder()
                    .status(401)
                    .header("content-type", "application/json")
                    .body(replay::full(br#"{"code":40003,"msg":"fixture"}"#.to_vec()))
                    .unwrap();
            }
            Response::builder()
                .header("content-type", "application/json")
                .body(replay::full(FOUND))
                .unwrap()
        }
    })
    .await;
    let fixture = Fixture::new(&[vendor.url("/v1")], false).await;
    *fixture.gateway.0.accounts.base.lock() = Some(vendor.url(""));
    *home.lock() = fixture.home.path().to_owned();
    let relay = fixture.gateway.view().providers[0].id.clone();
    let edit = |edit: Edit| {
        fixture
            .gateway
            .edit(edit, &fixture.gateway.view().revision, fixture.home.path())
            .unwrap()
    };
    let mut settings = fixture.gateway.view().settings;
    settings.failure_threshold = 10;
    settings.transient_failure_threshold = 10;
    edit(Edit::Settings { settings });
    let view = edit(
        serde_json::from_value(json!({
            "op": "saveDshProvider", "id": null, "baseUrl": "", "token": "",
            "protocol": "chat_completions", "kind": "deepseek_account"
        }))
        .unwrap(),
    );
    let account = view.providers[1].id.clone();
    edit(Edit::Reorder {
        ids: vec![account.clone(), relay],
    });
    sign_in_dsh(fixture.home.path(), Some("fixture-account-token"));
    fixture.search().await;
    assert_eq!(sent.lock().clone(), ["fixture-account-token"]);
    assert!(fixture.account_status().available);
    let login = fixture.gateway.route(&account).unwrap().login().unwrap();
    assert_eq!(
        login.unwrap().identity(),
        crate::storage::digest(b"fixture-account-token-again")
    );
    fixture.gateway.stop().await.unwrap();
}
