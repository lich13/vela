//! A platform's gateway run for pi alone, through loopback gateways and
//! upstreams; every key, name and address here is a fixture.
use super::*;
use crate::gateway::model::EntryKey;
use crate::gateway::test_support::{form, hand_out_key, loopback::serve};
use http_body_util::BodyExt;
use serde_json::{json, Value};
use std::{sync::Arc, time::Duration};

const CODEX_CONFIG: &str = "model_provider = 'custom'\n[model_providers.custom]\nbase_url = 'https://codex-original.example.invalid/v1'\nexperimental_bearer_token = 'fixture-original-codex-token'\nwire_api = 'responses'\n";
const CLAUDE_SETTINGS: &str = "{\n  \"env\": {\n    \"ANTHROPIC_BASE_URL\": \"https://claude-original.example.invalid\",\n    \"ANTHROPIC_AUTH_TOKEN\": \"fixture-original-claude-token\"\n  }\n}\n";
const GROK_CONFIG: &str = "[models]\ndefault = 'relay'\n[model.relay]\nbase_url = 'https://grok-original.example.invalid/v1'\napi_key = 'fixture-original-grok-token'\n";
const RC: &str = "export KEPT=1\n";
const RESPONSES: &str = r#"{"id":"resp_fixture","object":"response","model":"c-one","status":"completed","output":[],"usage":{"input_tokens":1,"output_tokens":1}}"#;

struct Fixture {
    temp: tempfile::TempDir,
    codex: Gateway,
    claude: Gateway,
    agy: Gateway,
    grok: Gateway,
    dsh: Gateway,
    pi: Gateway,
}
impl Fixture {
    fn home(&self, client: ClientId) -> PathBuf {
        self.temp
            .path()
            .join(format!("{}-home", client.wire_name()))
    }
    fn gateway(&self, client: ClientId) -> &Gateway {
        match client {
            ClientId::Codex => &self.codex,
            ClientId::Claude => &self.claude,
            ClientId::Agy => &self.agy,
            ClientId::Grok => &self.grok,
            ClientId::Dsh => &self.dsh,
            ClientId::Pi => &self.pi,
        }
    }
    async fn pi_only(&self, client: ClientId, enabled: bool) -> Result<View> {
        let gateway = self.gateway(client);
        gateway
            .set_pi_only(enabled, &gateway.view().revision, &self.home(client))
            .await
    }
    async fn start(&self, client: ClientId) -> Result<View> {
        let gateway = self.gateway(client);
        gateway
            .start(&gateway.view().revision, &self.home(client))
            .await
    }
    fn edit(&self, client: ClientId, edit: Edit) -> View {
        let gateway = self.gateway(client);
        gateway
            .edit(edit, &gateway.view().revision, &self.home(client))
            .unwrap()
    }
    /// A provider of Codex's at `base` that serves `c-one`.
    fn add_codex(&self, base: &str) {
        let view = self.edit(
            ClientId::Codex,
            form(json!({"name": "codex", "baseUrl": base, "token": "fixture-upstream"})),
        );
        let id = view.providers.last().unwrap().id.clone();
        let models = json!({"op": "modelsProvider", "id": id, "allowedModels": ["c-one"]});
        self.edit(ClientId::Codex, serde_json::from_value(models).unwrap());
    }
    fn file(&self, client: ClientId, name: &str) -> Option<String> {
        std::fs::read_to_string(self.home(client).join(name)).ok()
    }
    /// The startup file bash reads, where the agy function goes.
    fn rc(&self) -> PathBuf {
        self.home(ClientId::Agy).join(if cfg!(target_os = "macos") {
            ".bash_profile"
        } else {
            ".bashrc"
        })
    }
    fn agy_environment(&self) -> PathBuf {
        self.temp.path().join("data/antigravity/agy.env")
    }
    fn journal(&self) -> PathBuf {
        self.temp.path().join("data/gateway-recovery.json")
    }
    /// The keys `gateway` holds for pi's links.
    fn linked_keys(&self, gateway: &Gateway) -> Vec<EntryKey> {
        gateway
            .0
            .inner
            .lock()
            .store
            .entry_keys
            .iter()
            .filter(|key| key.origin == Some(ClientId::Pi))
            .cloned()
            .collect()
    }
    fn link(&self, client: ClientId) -> crate::gateway::pi::PiLinkInfo {
        self.pi
            .view()
            .pi
            .unwrap()
            .links
            .into_iter()
            .find(|link| link.client_id == client)
            .unwrap()
    }
    fn own_token(&self, gateway: &Gateway) -> String {
        gateway.0.inner.lock().store.local_token.clone()
    }
    async fn send(&self, token: &str) -> reqwest::Response {
        let response = reqwest::Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(15))
            .build()
            .unwrap()
            .post(format!(
                "http://127.0.0.1:{}/v1/responses",
                self.codex.view().listener.port
            ))
            .bearer_auth(token)
            .json(&json!({"model": "c-one", "input": "fixture"}))
            .send()
            .await
            .unwrap();
        super::test_support::in_english(response).await
    }
    /// A Responses WebSocket opened on Codex's gateway with `token`, or
    /// `None` when the gateway does not let it in.
    async fn websocket(&self, token: &str) -> Option<yawc::TcpWebSocket> {
        let request =
            yawc::HttpRequest::builder().header("authorization", format!("Bearer {token}"));
        let url = format!(
            "ws://127.0.0.1:{}/v1/responses",
            self.codex.view().listener.port
        );
        tokio::time::timeout(
            Duration::from_secs(5),
            yawc::WebSocket::connect(url.parse().unwrap()).with_request(request),
        )
        .await
        .expect("fixture gateway did not answer the handshake")
        .ok()
    }
}

async fn fixture() -> Fixture {
    let temp = tempfile::tempdir().unwrap();
    let data = temp.path().join("data");
    let codex = Gateway::new(data.clone()).unwrap();
    let claude = codex.companion(data.join("claude")).unwrap();
    let agy = codex.agy_companion(data.join("antigravity")).unwrap();
    let grok = codex.grok_companion(data.join("grok")).unwrap();
    let dsh = codex.dsh_companion(data.join("dsh")).unwrap();
    let pi = codex.pi_companion(data.join("pi")).unwrap();
    let free = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = free.local_addr().unwrap().port();
    drop(free);
    codex
        .set_listener_port(port, &codex.listener_view().revision)
        .unwrap();
    let f = Fixture {
        temp,
        codex,
        claude,
        agy,
        grok,
        dsh,
        pi,
    };
    for client in std::iter::once(ClientId::Pi).chain(PI_LINKABLE) {
        std::fs::create_dir_all(f.home(client)).unwrap();
    }
    std::fs::write(f.home(ClientId::Codex).join("config.toml"), CODEX_CONFIG).unwrap();
    std::fs::write(
        f.home(ClientId::Claude).join("settings.json"),
        CLAUDE_SETTINGS,
    )
    .unwrap();
    std::fs::write(f.home(ClientId::Grok).join("config.toml"), GROK_CONFIG).unwrap();
    std::fs::write(f.rc(), RC).unwrap();
    f.edit(
        ClientId::Codex,
        Edit::Mode {
            mode: "auto".into(),
        },
    );
    f
}

/// An upstream that answers Responses after `delay`, and counts what it was sent.
async fn upstream(delay: Duration) -> (u16, Arc<parking_lot::Mutex<usize>>) {
    let seen = Arc::new(parking_lot::Mutex::new(0));
    let port = serve({
        let seen = seen.clone();
        move |request: hyper::Request<hyper::body::Incoming>| {
            let seen = seen.clone();
            async move {
                let _ = request.into_body().collect().await;
                *seen.lock() += 1;
                tokio::time::sleep(delay).await;
                hyper::Response::builder()
                    .header(hyper::header::CONTENT_TYPE, "application/json")
                    .body(crate::gateway::replay::full(RESPONSES))
                    .unwrap()
            }
        }
    })
    .await;
    (port, seen)
}

#[tokio::test]
async fn run_for_pi_alone_each_platform_takes_nothing_of_its_client_over() {
    let f = fixture().await;
    // Codex's and Grok's pickers would list the queue's models were they
    // taken over.
    for client in [ClientId::Codex, ClientId::Grok] {
        f.edit(client, Edit::ModelCatalog { enabled: true });
    }
    let mut clients = vec![
        ClientId::Codex,
        ClientId::Claude,
        ClientId::Grok,
        ClientId::Dsh,
    ];
    if cfg!(all(unix, feature = "desktop")) {
        clients.push(ClientId::Agy);
    }
    for client in clients.iter().copied() {
        let view = f.pi_only(client, true).await.unwrap();
        assert!(view.pi_only && !view.running, "{client:?}");
        assert_eq!(view.error, None, "{client:?}");
        assert!(view.listener.running_clients.contains(&client));
        // pi is linked to it, with a key of its own.
        assert!(f.link(client).enabled, "{client:?}");
        assert!(f.link(client).target_running, "{client:?}");
        assert_eq!(f.linked_keys(f.gateway(client)).len(), 1, "{client:?}");
        // Pressed again, it is as it was.
        let again = f.pi_only(client, true).await.unwrap();
        assert!(again.pi_only);
        assert_eq!(f.linked_keys(f.gateway(client)).len(), 1);
    }
    f.codex.sync_catalog().await.unwrap();
    f.grok.sync_catalog().await.unwrap();
    assert_eq!(
        f.file(ClientId::Codex, "config.toml").as_deref(),
        Some(CODEX_CONFIG)
    );
    assert_eq!(f.file(ClientId::Codex, "vela-models.json"), None);
    assert_eq!(
        f.file(ClientId::Claude, "settings.json").as_deref(),
        Some(CLAUDE_SETTINGS)
    );
    assert_eq!(
        f.file(ClientId::Grok, "config.toml").as_deref(),
        Some(GROK_CONFIG)
    );
    assert_eq!(std::fs::read_to_string(f.rc()).unwrap(), RC);
    assert!(!f.agy_environment().exists());
    assert!(f.agy.view().agy_shell.is_none());
    // DSH needs no profile attached to run so, and none is written.
    assert_eq!(std::fs::read_dir(f.home(ClientId::Dsh)).unwrap().count(), 0);
    assert!(!f.journal().exists());
    // Grok's configuration is not imported over a run for pi alone.
    let refused = f
        .grok
        .preview_grok_import_with_env(&f.home(ClientId::Grok), None, false, &|_| None)
        .err()
        .unwrap();
    assert_eq!(refused.message, "Grok 网关正仅为 pi 运行，请先停用再导入");

    // Turned off, each stops; pi's link stays, and so do the client's files.
    for client in clients.iter().copied() {
        let view = f.pi_only(client, false).await.unwrap();
        assert!(!view.pi_only && !view.running, "{client:?}");
        assert!(!view.listener.running_clients.contains(&client));
        assert!(f.link(client).enabled && !f.link(client).target_running);
        assert!(!f.gateway(client).wants_pi_only());
    }
    assert_eq!(
        f.file(ClientId::Codex, "config.toml").as_deref(),
        Some(CODEX_CONFIG)
    );
    assert_eq!(
        f.file(ClientId::Claude, "settings.json").as_deref(),
        Some(CLAUDE_SETTINGS)
    );
    assert_eq!(
        f.file(ClientId::Grok, "config.toml").as_deref(),
        Some(GROK_CONFIG)
    );
    assert_eq!(std::fs::read_to_string(f.rc()).unwrap(), RC);
}

#[tokio::test]
async fn run_for_pi_alone_the_gateway_serves_the_keys_of_pi_s_links_and_nothing_else() {
    let f = fixture().await;
    let (port, seen) = upstream(Duration::ZERO).await;
    f.add_codex(&format!("http://127.0.0.1:{port}/v1"));
    let (mine_id, mine) = hand_out_key(&f.codex, &f.home(ClientId::Codex), "mine");
    f.pi_only(ClientId::Codex, true).await.unwrap();
    let key = f.linked_keys(&f.codex)[0].clone();

    // The client's own token and its other keys are refused as a stopped
    // gateway refuses them, and are sent nowhere.
    for token in [f.own_token(&f.codex), mine.clone()] {
        let response = f.send(&token).await;
        assert_eq!(response.status(), 503);
        let body: Value = response.json().await.unwrap();
        assert_eq!(body["error"]["code"], code::PI_ONLY);
        assert_eq!(
            body["error"]["message"],
            "The Codex gateway is on for pi alone."
        );
    }
    assert_eq!(*seen.lock(), 0);
    let response = f.send(&key.token).await;
    assert_eq!(response.status(), 200);
    let _ = response.bytes().await;
    assert_eq!(*seen.lock(), 1);

    // Nor does a Responses WebSocket open with them, or take a turn.
    assert!(f.websocket(&f.own_token(&f.codex)).await.is_none());
    assert!(f.websocket(&mine).await.is_none());
    assert_eq!(
        crate::gateway::websocket::key_held(&f.codex, None),
        Err((1013, code::PI_ONLY))
    );
    assert_eq!(
        crate::gateway::websocket::key_held(&f.codex, Some(&mine_id)),
        Err((1013, code::PI_ONLY))
    );
    assert_eq!(
        crate::gateway::websocket::key_held(&f.codex, Some(&key.id)),
        Ok(())
    );
    f.pi_only(ClientId::Codex, false).await.unwrap();
}

#[tokio::test]
async fn a_run_for_pi_alone_turns_to_the_client_s_own_and_back_where_it_runs() {
    let f = fixture().await;
    let (port, _) = upstream(Duration::from_millis(800)).await;
    let base = format!("http://127.0.0.1:{port}/v1");
    f.add_codex(&base);
    f.pi_only(ClientId::Codex, true).await.unwrap();
    let key = f.linked_keys(&f.codex)[0].token.clone();
    let address = f.codex.view().address;

    // Taken over where it runs: the file names the gateway, every request is
    // served, and pi's request in flight ends as it began.
    let pending = {
        let f_key = key.clone();
        let port = f.codex.view().listener.port;
        tokio::spawn(async move {
            reqwest::Client::builder()
                .no_proxy()
                .build()
                .unwrap()
                .post(format!("http://127.0.0.1:{port}/v1/responses"))
                .bearer_auth(f_key)
                .json(&json!({"model": "c-one", "input": "fixture"}))
                .send()
                .await
                .unwrap()
                .status()
        })
    };
    tokio::time::sleep(Duration::from_millis(200)).await;
    let view = f.start(ClientId::Codex).await.unwrap();
    assert!(view.running && !view.pi_only);
    assert_eq!(pending.await.unwrap(), 200);
    let config = f.file(ClientId::Codex, "config.toml").unwrap();
    assert!(config.contains(&address), "{config}");
    assert!(f.journal().exists());
    assert_eq!(f.send(&f.own_token(&f.codex)).await.status(), 200);

    // Back to pi alone: the file is given back as a stop gives it back, and
    // the gateway runs on.
    let pending = {
        let port = f.codex.view().listener.port;
        let key = key.clone();
        tokio::spawn(async move {
            reqwest::Client::builder()
                .no_proxy()
                .build()
                .unwrap()
                .post(format!("http://127.0.0.1:{port}/v1/responses"))
                .bearer_auth(key)
                .json(&json!({"model": "c-one", "input": "fixture"}))
                .send()
                .await
                .unwrap()
                .status()
        })
    };
    tokio::time::sleep(Duration::from_millis(200)).await;
    let view = f.pi_only(ClientId::Codex, true).await.unwrap();
    assert!(view.pi_only && !view.running);
    assert_eq!(view.error, None);
    assert_eq!(pending.await.unwrap(), 200);
    let config = f.file(ClientId::Codex, "config.toml").unwrap();
    assert!(!config.contains(&address), "{config}");
    assert!(config.contains(&base), "{config}");
    assert!(!f.journal().exists());
    assert_eq!(f.send(&f.own_token(&f.codex)).await.status(), 503);
    assert_eq!(f.send(&key).await.status(), 200);
    assert!(view.listener.running_clients.contains(&ClientId::Codex));

    // Turned off, nothing of Codex's is written again.
    f.pi_only(ClientId::Codex, false).await.unwrap();
    assert_eq!(f.file(ClientId::Codex, "config.toml").unwrap(), config);
}

#[tokio::test]
async fn claude_s_settings_go_back_as_a_stop_puts_them_when_its_run_turns_to_pi_alone() {
    let f = fixture().await;
    let original: Value = serde_json::from_str(CLAUDE_SETTINGS).unwrap();
    let settings = || -> Value {
        serde_json::from_str(&f.file(ClientId::Claude, "settings.json").unwrap()).unwrap()
    };
    f.start(ClientId::Claude).await.unwrap();
    let address = f.claude.view().address;
    assert_eq!(settings()["env"]["ANTHROPIC_BASE_URL"], address.as_str());
    assert_eq!(settings()["env"]["CLAUDE_CODE_GATEWAY_HINT_HEADERS"], "1");
    let view = f.pi_only(ClientId::Claude, true).await.unwrap();
    assert!(view.pi_only && !view.running);
    assert_eq!(settings(), original);
    assert!(!f
        .temp
        .path()
        .join("data/claude/gateway-recovery.json")
        .exists());
    // Taken over again where it runs.
    let view = f.start(ClientId::Claude).await.unwrap();
    assert!(view.running && !view.pi_only);
    assert_eq!(settings()["env"]["ANTHROPIC_BASE_URL"], address.as_str());
    f.claude.stop().await.unwrap();
    assert_eq!(settings(), original);
}

#[cfg(all(unix, feature = "desktop"))]
#[tokio::test]
async fn antigravity_s_function_comes_with_its_own_run_alone_and_goes_with_it() {
    let f = fixture().await;
    f.pi_only(ClientId::Agy, true).await.unwrap();
    assert_eq!(std::fs::read_to_string(f.rc()).unwrap(), RC);
    assert!(!f.agy_environment().exists());
    let view = f.start(ClientId::Agy).await.unwrap();
    assert!(view.running && !view.pi_only);
    assert!(view.agy_shell.is_some());
    assert!(std::fs::read_to_string(f.rc())
        .unwrap()
        .contains("# >>> vela agy >>>"));
    assert!(f.agy_environment().exists());
    let view = f.pi_only(ClientId::Agy, true).await.unwrap();
    assert!(view.pi_only && view.agy_shell.is_none());
    assert_eq!(std::fs::read_to_string(f.rc()).unwrap(), RC);
    assert!(!f.agy_environment().exists());
    assert!(view.listener.running_clients.contains(&ClientId::Agy));
    f.pi_only(ClientId::Agy, false).await.unwrap();
    assert_eq!(std::fs::read_to_string(f.rc()).unwrap(), RC);
}

#[tokio::test]
async fn a_run_for_pi_alone_comes_back_so_after_a_quit_and_not_after_a_stop() {
    let f = fixture().await;
    f.pi_only(ClientId::Codex, true).await.unwrap();
    f.codex.stop_for_exit().await.unwrap();
    assert!(!f.codex.view().pi_only && f.codex.wants_pi_only());
    let saved: Value = serde_json::from_str(
        &std::fs::read_to_string(f.temp.path().join("data/gateway.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(saved["piOnly"], true);
    assert_ne!(saved["resume"]["desired"], true);

    // Opened again, the gateway comes back for pi alone, the file untouched.
    let data = f.temp.path().join("data");
    let codex = Gateway::new(data.clone()).unwrap();
    let _pi = codex.pi_companion(data.join("pi")).unwrap();
    codex.resume(&f.home(ClientId::Codex)).await.unwrap();
    let view = codex.view();
    assert!(view.pi_only && !view.running);
    assert_eq!(
        f.file(ClientId::Codex, "config.toml").as_deref(),
        Some(CODEX_CONFIG)
    );
    // Turned off by the user, it stays off at the next start.
    codex
        .set_pi_only(false, &view.revision, &f.home(ClientId::Codex))
        .await
        .unwrap();
    assert!(!codex.wants_pi_only());
    drop(codex);
    let codex = Gateway::new(data).unwrap();
    codex.resume(&f.home(ClientId::Codex)).await.unwrap();
    assert!(!codex.view().pi_only && !codex.view().running);
}

#[tokio::test]
async fn dsh_runs_for_pi_alone_with_no_profile_and_pi_s_node_follows_the_platform() {
    let f = fixture().await;
    f.pi.start(&f.pi.view().revision, &f.home(ClientId::Pi))
        .await
        .unwrap();
    let view = f.pi_only(ClientId::Dsh, true).await.unwrap();
    assert!(view.pi_only);
    // DSH's own start needs a profile; the run for pi alone goes on.
    assert!(f.start(ClientId::Dsh).await.is_err());
    assert!(f.dsh.view().pi_only);
    f.pi.sync_catalog().await.unwrap();
    let models = f.file(ClientId::Pi, "models.json").unwrap();
    assert!(models.contains("vela-dsh"), "{models}");
    let token = &f.linked_keys(&f.dsh)[0].token;
    assert!(models.contains(token.as_str()));
    f.pi_only(ClientId::Dsh, false).await.unwrap();
    f.pi.stop().await.unwrap();
}

#[tokio::test]
async fn only_a_platform_pi_links_to_runs_for_pi_alone_and_a_stale_page_is_refused() {
    let f = fixture().await;
    let refused = f.pi_only(ClientId::Pi, true).await.err().unwrap();
    assert_eq!(refused.code, code::CLIENT);
    let refused = f
        .codex
        .set_pi_only(true, "stale", &f.home(ClientId::Codex))
        .await
        .err()
        .unwrap();
    assert_eq!(refused.code, code::CONFLICT);
    assert!(!f.codex.view().pi_only);
    // Turning off a run that is not is nothing.
    let view = f.pi_only(ClientId::Codex, false).await.unwrap();
    assert!(!view.running && !view.pi_only);
    assert!(!f.link(ClientId::Codex).enabled);
    // A server has no Antigravity gateway.
    let agy = f.pi_only(ClientId::Agy, true).await;
    if cfg!(feature = "desktop") {
        agy.unwrap();
        f.pi_only(ClientId::Agy, false).await.unwrap();
    } else {
        assert_eq!(agy.err().unwrap().code, code::CLIENT);
    }
}

/// A ChatGPT account of Codex's serves pi's link while Codex runs in
/// official mode, whichever of the two came first and after a quit; the
/// client's own run stays refused as official mode refuses it.
#[tokio::test]
async fn a_chatgpt_account_serves_pi_beside_official_mode_whichever_came_first() {
    for official_first in [true, false] {
        let f = fixture().await;
        let data = f.temp.path().join("data");
        let home = f.home(ClientId::Codex);
        let (port, seen) = upstream(Duration::ZERO).await;
        let base = format!("http://127.0.0.1:{port}/backend-api/codex");
        *f.codex.0.accounts.base.lock() = Some(base.clone());
        crate::gateway::account::tests::save_vault(
            &data,
            &[("first", "alpha", crate::storage::now_secs() + 3600)],
        );
        f.edit(
            ClientId::Codex,
            form(json!({"kind": "chatgpt_account", "account": "first"})),
        );
        let official = || {
            let config = std::fs::read(home.join("config.toml")).unwrap();
            crate::official::enable_with_switch(
                &data,
                &home,
                "first",
                &crate::storage::revision(Some(&config)),
                || Ok(()),
            )
            .unwrap();
        };
        if official_first {
            official();
            let refused = f.start(ClientId::Codex).await.err().unwrap();
            assert_eq!(refused.code, code::OFFICIAL_MODE);
        }
        f.pi_only(ClientId::Codex, true).await.unwrap();
        if !official_first {
            official();
        }
        assert!(crate::official::blocks_gateway(&data));
        let key = f.linked_keys(&f.codex)[0].clone();
        let response = f.send(&key.token).await;
        assert_eq!(response.status(), 200, "{official_first}");
        let _ = response.bytes().await;
        assert_eq!(*seen.lock(), 1);
        let response = f.send(&f.own_token(&f.codex)).await;
        assert_eq!(response.status(), 503);
        assert_eq!(*seen.lock(), 1);

        // After a quit the app resumes the run for pi alone beside official
        // mode, and the account serves pi again.
        f.codex.stop_for_exit().await.unwrap();
        let codex = Gateway::new(data.clone()).unwrap();
        let _pi = codex.pi_companion(data.join("pi")).unwrap();
        *codex.0.accounts.base.lock() = Some(base);
        assert!(codex.wants_pi_only());
        codex.resume(&home).await.unwrap();
        assert!(codex.view().pi_only);
        let response = reqwest::Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(15))
            .build()
            .unwrap()
            .post(format!(
                "http://127.0.0.1:{}/v1/responses",
                codex.view().listener.port
            ))
            .bearer_auth(&key.token)
            .json(&json!({"model": "c-one", "input": "fixture"}))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 200, "{official_first}");
        let _ = response.bytes().await;
        assert_eq!(*seen.lock(), 2);
        codex
            .set_pi_only(false, &codex.view().revision, &home)
            .await
            .unwrap();
    }
}
