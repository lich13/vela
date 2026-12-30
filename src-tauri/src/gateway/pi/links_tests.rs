//! pi linked to other platforms' gateways, through loopback gateways and
//! upstreams; every key, name and address here is a fixture.
use super::super::document::{Models, NODE};
use super::super::files::{CUT, MODELS_FILE, SETTINGS_FILE};
use super::*;
use crate::gateway::model::PI_LINK_KEY_NAME;
use crate::gateway::test_support::{
    digest, form, hand_out_key,
    loopback::{next_data_frame, serve},
};
use futures_util::{SinkExt, StreamExt};
use http_body_util::BodyExt;
use serde_json::{json, Value};
use std::{sync::Arc, time::Duration};

const CODEX_CONFIG: &str = "model_provider = 'custom'\n[model_providers.custom]\nbase_url = 'https://codex-original.example.invalid/v1'\nexperimental_bearer_token = 'fixture-original-codex-token'\nwire_api = 'responses'\n";
const SETTINGS: &str = "{\n  \"theme\": \"dark\",\n  \"defaultProvider\": \"anthropic\",\n  \"defaultModel\": \"claude-fixture\",\n  \"enabledModels\": [\n    \"anthropic/*\"\n  ]\n}\n";
const RESPONSES: &str = r#"{"id":"resp_fixture","object":"response","model":"c-one","status":"completed","output":[],"usage":{"input_tokens":1,"output_tokens":1}}"#;
const RESPONSES_FIRST: &str = r#"{"model":"c-one","input":[{"role":"developer","content":"fixture"},{"role":"user","content":"fixture"}]}"#;
const RESPONSES_LATER: &str = r#"{"model":"c-one","input":[{"role":"user","content":"fixture"},{"role":"assistant","content":"fixture"},{"role":"user","content":"fixture"}]}"#;
const MESSAGES: &str = r#"{"id":"msg_fixture","type":"message","role":"assistant","model":"m","content":[],"stop_reason":"end_turn","usage":{"input_tokens":1,"output_tokens":1}}"#;
/// What a relay answers a request whose client is not Codex's own.
const GATED: &str = r#"{"error":{"message":"This account only allows Codex official clients","type":"forbidden_error"}}"#;
const PI_AGENT: &str = "pi/1.10.0 (darwin; node/v24.0.0; arm64)";
const CODEX_AGENT: &str = "Codex Desktop/0.1.2 (fixture; arm64)";
const CODEX_ORIGINATOR: &str = "Codex Desktop";
const INSTALLATION_ID: &str = "11111111-2222-4333-8444-555555555555";
/// What pi sends with a request for a response beside its key.
const PI_HEADERS: &[(&str, &str)] = &[
    ("user-agent", PI_AGENT),
    ("session-id", "fixture-pi-session"),
    ("x-client-request-id", "fixture-pi-session"),
    ("x-stainless-lang", "js"),
];

struct Fixture {
    temp: tempfile::TempDir,
    codex: Gateway,
    claude: Gateway,
    pi: Gateway,
    /// pi's directory.
    home: PathBuf,
    codex_home: PathBuf,
}
impl Fixture {
    fn pi_edit(&self, edit: Value) -> Result<View> {
        let edit: Edit = serde_json::from_value(edit).unwrap();
        self.pi.edit(edit, &self.pi.view().revision, &self.home)
    }
    fn codex_edit(&self, edit: Edit) -> Result<View> {
        self.codex
            .edit(edit, &self.codex.view().revision, &self.codex_home)
    }
    /// A provider of pi's that serves `models`.
    fn add_pi(&self, models: &[&str]) {
        let view = self
            .pi_edit(json!({
                "op": "savePiProvider",
                "name": "own",
                "baseUrl": "https://own.example.invalid/v1",
                "token": "fixture-upstream",
                "protocol": "responses",
            }))
            .unwrap();
        let id = view.providers.last().unwrap().id.clone();
        self.pi_edit(json!({"op": "modelsProvider", "id": id, "allowedModels": models}))
            .unwrap();
    }
    /// A provider of Codex's at `base` that serves `models`, with `fields`
    /// over the form's; answers its id.
    fn add_codex(&self, base: &str, models: &[&str], fields: Value) -> String {
        let n = self.codex.view().providers.len();
        let mut edit =
            json!({"name": format!("codex-{n}"), "baseUrl": base, "token": "fixture-upstream"});
        edit.as_object_mut()
            .unwrap()
            .extend(fields.as_object().unwrap().clone());
        let view = self.codex_edit(form(edit)).unwrap();
        let id = view.providers.last().unwrap().id.clone();
        let models = serde_json::from_value(
            json!({"op": "modelsProvider", "id": id, "allowedModels": models}),
        )
        .unwrap();
        self.codex_edit(models).unwrap();
        id
    }
    async fn start(&self) -> Result<View> {
        let view = self.pi.start(&self.pi.view().revision, &self.home).await;
        self.pi.sync_catalog().await.unwrap();
        view
    }
    async fn link(&self, client: ClientId, enabled: bool) -> Result<View> {
        self.pi
            .set_pi_link(client, enabled, &self.pi.view().revision)
            .await
    }
    fn file(&self, name: &str) -> Option<String> {
        std::fs::read_to_string(self.home.join(name)).ok()
    }
    fn node(&self, name: &str) -> Option<Value> {
        Models::parse(&self.file(MODELS_FILE)?)
            .unwrap()
            .node(name)
            .cloned()
    }
    /// The keys `gateway` holds for pi's links.
    fn linked_keys(&self, gateway: &Gateway) -> Vec<model::EntryKey> {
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
    fn info(&self) -> PiGatewayInfo {
        self.pi.view().pi.unwrap()
    }
    fn link_info(&self, client: ClientId) -> PiLinkInfo {
        self.info()
            .links
            .into_iter()
            .find(|link| link.client_id == client)
            .unwrap()
    }
    fn settings(&self) -> Value {
        serde_json::from_str(&self.file(SETTINGS_FILE).unwrap()).unwrap()
    }
    fn port(&self) -> u16 {
        self.pi.view().listener.port
    }
    /// Codex's identity, as its gateway records it from a request of
    /// Codex's own in its directory; with `installed`, Codex's installation
    /// has an id there too.
    fn codex_identity(&self, installed: bool) {
        if installed {
            std::fs::write(self.codex_home.join("installation_id"), INSTALLATION_ID).unwrap();
        }
        self.codex.observe_home(&self.codex_home);
        let mut headers = hyper::HeaderMap::new();
        for (name, value) in [
            ("user-agent", CODEX_AGENT),
            ("originator", CODEX_ORIGINATOR),
            ("session-id", "fixture-codex-session"),
            ("thread-id", "fixture-codex-thread"),
        ] {
            headers.insert(name, value.parse().unwrap());
        }
        self.codex.remember_test_identity(&headers);
    }
    async fn send(
        &self,
        path: &str,
        token: &str,
        headers: &[(&str, &str)],
        body: &Value,
    ) -> reqwest::Response {
        let mut request = reqwest::Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(15))
            .build()
            .unwrap()
            .post(format!("http://127.0.0.1:{}{path}", self.port()))
            .bearer_auth(token)
            .json(body);
        for (name, value) in headers {
            request = request.header(*name, *value);
        }
        request.send().await.unwrap()
    }
}

async fn fixture() -> Fixture {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().join("pi-home");
    std::fs::create_dir_all(&home).unwrap();
    let codex_home = temp.path().join("codex-home");
    std::fs::create_dir_all(&codex_home).unwrap();
    std::fs::write(codex_home.join("config.toml"), CODEX_CONFIG).unwrap();
    let codex = Gateway::new(temp.path().join("data")).unwrap();
    let claude = codex.companion(temp.path().join("data/claude")).unwrap();
    let pi = codex.pi_companion(temp.path().join("data/pi")).unwrap();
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
        pi,
        home,
        codex_home,
    };
    f.pi_edit(json!({"op": "mode", "mode": "auto"})).unwrap();
    f.codex_edit(Edit::Mode {
        mode: "auto".into(),
    })
    .unwrap();
    f
}

/// The gateways opened again on the same data, as Vela opens them when it
/// starts: Codex's, Claude Code's and pi's, in that order.
fn reopen(f: &Fixture) -> (Gateway, Gateway, Gateway) {
    let data = f.temp.path().join("data");
    let codex = Gateway::new(data.clone()).unwrap();
    let claude = codex.companion(data.join("claude")).unwrap();
    let pi = codex.pi_companion(data.join("pi")).unwrap();
    (codex, claude, pi)
}

#[tokio::test]
async fn a_link_hands_out_a_key_of_its_own_and_writes_its_node_beside_pi_s_own() {
    let f = fixture().await;
    f.add_pi(&["p-one"]);
    f.add_codex(
        "https://codex.example.invalid/v1",
        &["c-one", "c-two"],
        json!({}),
    );
    f.start().await.unwrap();
    f.link(ClientId::Codex, true).await.unwrap();

    let keys = f.linked_keys(&f.codex);
    assert_eq!(keys.len(), 1);
    let key = keys[0].clone();
    assert!(key.id.starts_with("pi-link-codex-"), "{}", key.id);
    assert_eq!(key.name, PI_LINK_KEY_NAME);
    let listed = f.codex.view().entry_keys;
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].origin, Some(ClientId::Pi));

    let node = f.node("vela-codex").unwrap();
    let address = format!("http://127.0.0.1:{}/v1", f.port());
    assert_eq!(node["name"], "Vela (Codex)");
    assert_eq!(node["baseUrl"], address.as_str());
    assert_eq!(node["api"], "openai-responses");
    assert_eq!(node["apiKey"], key.token.as_str());
    assert_eq!(node["compat"], json!({"sendSessionAffinityHeaders": true}));
    let ids: Vec<_> = node["models"]
        .as_array()
        .unwrap()
        .iter()
        .map(|model| {
            assert_eq!(model["api"], "openai-responses");
            assert_eq!(model["baseUrl"], address.as_str());
            model["id"].as_str().unwrap().to_owned()
        })
        .collect();
    assert_eq!(ids, ["c-one", "c-two"]);
    assert_eq!(f.node(NODE).unwrap()["name"], "Vela");

    let link = f.link_info(ClientId::Codex);
    assert!(link.enabled && !link.key_missing && !link.target_running);
    assert_eq!(link.node_name, "vela-codex");
    assert_eq!(link.node, PiNodeState::Managed);
    assert_eq!(link.models.len(), 2);
    assert!(!f.link_info(ClientId::Claude).enabled);
    let data = f.temp.path().join("data");
    assert_eq!(
        crate::gateway::pi::issued_link_keys(&data),
        [(ClientId::Codex, key.id.clone())]
    );

    // What the gateway serves follows it into the node.
    f.add_codex("https://more.example.invalid/v1", &["c-three"], json!({}));
    f.pi.sync_catalog().await.unwrap();
    let models = f.node("vela-codex").unwrap()["models"].clone();
    assert!(models
        .as_array()
        .unwrap()
        .iter()
        .any(|model| model["id"] == "c-three"));

    // Taken back: the node goes, then the key; pi's own node stays.
    f.link(ClientId::Codex, false).await.unwrap();
    assert_eq!(f.node("vela-codex"), None);
    assert!(f.node(NODE).is_some());
    assert!(f.linked_keys(&f.codex).is_empty());
    assert!(!f.link_info(ClientId::Codex).enabled);

    // Linked again, with a key of a new id: what held the old one is not let
    // in again with it.
    f.link(ClientId::Codex, true).await.unwrap();
    let again = f.linked_keys(&f.codex)[0].clone();
    assert_ne!(again.id, key.id);
    assert_eq!(
        crate::gateway::pi::issued_link_keys(&data),
        [
            (ClientId::Codex, key.id.clone()),
            (ClientId::Codex, again.id.clone())
        ]
    );
    // A Responses WebSocket checks the id it came in with before each turn.
    assert!(crate::gateway::websocket::key_held(&f.codex, Some(&key.id)).is_err());
    assert!(crate::gateway::websocket::key_held(&f.codex, Some(&again.id)).is_ok());

    // The node follows pi's gateway: out while it is off, back as it starts,
    // with the key the link has.
    f.pi.stop().await.unwrap();
    assert_eq!(f.file(MODELS_FILE), None);
    assert!(f.link_info(ClientId::Codex).enabled);
    assert_eq!(f.linked_keys(&f.codex), std::slice::from_ref(&again));
    f.start().await.unwrap();
    assert_eq!(
        f.node("vela-codex").unwrap()["apiKey"],
        again.token.as_str()
    );
    f.pi.stop().await.unwrap();
}

#[tokio::test]
async fn a_link_s_key_changes_with_the_link_alone() {
    let f = fixture().await;
    let (mine, _) = hand_out_key(&f.codex, &f.codex_home, PI_LINK_KEY_NAME);
    // Linked while pi's gateway is off: the key is there, the node not yet.
    f.link(ClientId::Codex, true).await.unwrap();
    assert_eq!(f.file(MODELS_FILE), None);
    let key = f.linked_keys(&f.codex)[0].clone();
    assert_eq!(key.name, format!("{PI_LINK_KEY_NAME} 2"));
    for edit in [
        Edit::SaveEntryKey {
            id: Some(key.id.clone()),
            name: "mine".into(),
        },
        Edit::DeleteEntryKey { id: key.id.clone() },
    ] {
        let refused = f.codex_edit(edit).err().unwrap();
        assert_eq!(refused.code, code::CONFLICT);
    }
    assert_eq!(f.linked_keys(&f.codex), std::slice::from_ref(&key));
    // The user's own key stays the user's.
    f.codex_edit(Edit::DeleteEntryKey { id: mine }).unwrap();

    // A request with it is pi's, come through Codex's gateway.
    let mut headers = hyper::HeaderMap::new();
    headers.insert(
        "authorization",
        format!("Bearer {}", key.token).parse().unwrap(),
    );
    let uri: hyper::Uri = "/v1/responses".parse().unwrap();
    let (routed, _) =
        crate::gateway::listener::routed(&uri, &headers, &f.codex.0.registry).unwrap();
    assert_eq!(
        routed,
        crate::gateway::listener::Routed {
            client: ClientId::Codex,
            caller: ClientId::Pi
        }
    );
    // Only pi's gateway links, and only to another platform's.
    let refused = f
        .codex
        .set_pi_link(ClientId::Claude, true, &f.codex.view().revision)
        .await;
    assert_eq!(refused.err().unwrap().code, code::CLIENT);
    assert_eq!(
        f.link(ClientId::Pi, true).await.err().unwrap().code,
        code::CLIENT
    );
}

#[tokio::test]
async fn a_change_of_both_nodes_cut_off_is_finished_once_when_vela_opens_again() {
    for cut in 0..=1 {
        let f = fixture().await;
        f.add_pi(&["p-one"]);
        f.add_codex("https://codex.example.invalid/v1", &["c-one"], json!({}));
        f.link(ClientId::Codex, true).await.unwrap();
        // Starting writes both nodes in one edit of `models.json`.
        CUT.set(Some(cut));
        let started = f.start().await;
        CUT.set(None);
        assert_eq!(started.err().unwrap().message, "fixture: cut off");
        let pending = f.pi.0.inner.lock().store.pi.pending.clone().unwrap();
        assert_eq!(pending.files.keys().collect::<Vec<_>>(), [MODELS_FILE]);
        match &pending.files[MODELS_FILE].edit {
            files::FileEdit::Nodes { nodes, .. } => {
                assert_eq!(nodes.keys().collect::<Vec<_>>(), [NODE, "vela-codex"]);
            }
            other => panic!("{other:?}"),
        }
        assert_eq!(f.file(MODELS_FILE).is_some(), cut >= 1);
        let (_codex, _claude, again) = reopen(&f);
        let kept = again.0.inner.lock().store.pi.clone();
        assert_eq!(kept.pending, None, "cut {cut}");
        assert_eq!(
            kept.nodes.keys().collect::<Vec<_>>(),
            [NODE, "vela-codex"],
            "cut {cut}"
        );
        assert!(f.node(NODE).is_some(), "cut {cut}");
        assert!(f.node("vela-codex").is_some(), "cut {cut}");
    }
}

#[tokio::test]
async fn a_sync_once_a_link_s_node_is_out_does_not_write_it_back_for_its_key_to_go() {
    let f = fixture().await;
    f.add_pi(&["p-one"]);
    f.add_codex("https://codex.example.invalid/v1", &["c-one"], json!({}));
    f.start().await.unwrap();
    f.link(ClientId::Codex, true).await.unwrap();
    assert!(f.node("vela-codex").is_some());
    // A sync of pi's nodes comes once the node is out of `models.json` and
    // before Codex's gateway takes the key back.
    let synced = std::rc::Rc::new(std::cell::RefCell::new(None));
    let (pi, seen) = (f.pi.clone(), synced.clone());
    UNLINKED.set(Some(Box::new(move || {
        *seen.borrow_mut() = Some(pi.sync_pi());
    })));
    f.link(ClientId::Codex, false).await.unwrap();
    let synced = synced.borrow_mut().take().expect("the sync ran");
    assert!(!synced.unwrap());
    assert_eq!(f.node("vela-codex"), None);
    assert!(f.node(NODE).is_some());
    assert!(f.linked_keys(&f.codex).is_empty());
    assert!(!f
        .pi
        .0
        .inner
        .lock()
        .store
        .pi
        .nodes
        .contains_key("vela-codex"));
    let link = f.link_info(ClientId::Codex);
    assert!(!link.enabled);
    assert_eq!(link.node, PiNodeState::Absent);
}

#[tokio::test]
async fn a_node_waiting_with_a_key_taken_back_since_is_not_written() {
    let f = fixture().await;
    f.add_pi(&["p-one"]);
    f.add_codex("https://codex.example.invalid/v1", &["c-one"], json!({}));
    f.start().await.unwrap();
    // Cut off as the link's node is written: the link goes back off, and its
    // key with it, while the change waits to be finished.
    CUT.set(Some(0));
    let linked = f.link(ClientId::Codex, true).await;
    CUT.set(None);
    assert_eq!(linked.err().unwrap().message, "fixture: cut off");
    assert!(f.pi.0.inner.lock().store.pi.pending.is_some());
    assert!(f.linked_keys(&f.codex).is_empty());
    assert!(!f.link_info(ClientId::Codex).enabled);
    let (_codex, _claude, again) = reopen(&f);
    let kept = again.0.inner.lock().store.pi.clone();
    assert_eq!(kept.pending, None);
    assert!(!kept.nodes.contains_key("vela-codex"));
    assert!(kept.nodes.contains_key(NODE));
    assert_eq!(f.node("vela-codex"), None);
    assert!(f.node(NODE).is_some());
}

#[tokio::test]
async fn keys_are_brought_to_the_links_as_pi_s_gateway_opens_starts_and_stops() {
    let f = fixture().await;
    f.add_pi(&["p-one"]);
    f.add_codex("https://codex.example.invalid/v1", &["c-one"], json!({}));
    // A link whose key went is handed a new one as pi's gateway starts.
    f.link(ClientId::Codex, true).await.unwrap();
    let first = f.linked_keys(&f.codex)[0].clone();
    f.codex.revoke_link_keys(&[]).unwrap();
    assert!(f.link_info(ClientId::Codex).key_missing);
    f.start().await.unwrap();
    let second = f.linked_keys(&f.codex)[0].clone();
    assert_ne!(second.id, first.id);
    assert!(!f.link_info(ClientId::Codex).key_missing);
    assert_eq!(
        f.pi.0
            .inner
            .lock()
            .store
            .pi_links
            .get(ClientId::Codex)
            .unwrap()
            .key_id,
        second.id
    );
    assert_eq!(
        f.node("vela-codex").unwrap()["apiKey"],
        second.token.as_str()
    );
    assert_eq!(
        crate::gateway::pi::issued_link_keys(&f.temp.path().join("data")),
        [
            (ClientId::Codex, first.id),
            (ClientId::Codex, second.id.clone())
        ]
    );
    // As it stops, a key no link names goes, as one handed out by a link
    // cut off before it was kept.
    f.claude.issue_link_key().unwrap();
    f.pi.stop().await.unwrap();
    assert!(f.linked_keys(&f.claude).is_empty());
    assert_eq!(f.linked_keys(&f.codex), std::slice::from_ref(&second));
    // And as Vela opens.
    f.codex.issue_link_key().unwrap();
    assert_eq!(f.linked_keys(&f.codex).len(), 2);
    let (codex, _claude, _pi) = reopen(&f);
    assert_eq!(f.linked_keys(&codex), [second]);
}

#[tokio::test]
async fn someone_else_s_node_or_login_under_a_link_s_name_keeps_that_link_alone_out() {
    let f = fixture().await;
    f.add_pi(&["p-one"]);
    f.add_codex("https://codex.example.invalid/v1", &["c-one"], json!({}));
    let foreign = "{\"providers\": {\"vela-codex\": {\"baseUrl\": \"https://x.example.invalid\"}}}";
    std::fs::write(f.home.join(MODELS_FILE), foreign).unwrap();
    f.start().await.unwrap();
    // Linking writes nothing over it, and takes the link and its key back.
    let refused = f.link(ClientId::Codex, true).await.err().unwrap();
    assert_eq!(refused.code, code::CONFLICT);
    assert!(
        refused.message.contains("vela-codex"),
        "{}",
        refused.message
    );
    assert!(!f.link_info(ClientId::Codex).enabled);
    assert!(f.linked_keys(&f.codex).is_empty());
    assert_eq!(
        f.node("vela-codex").unwrap()["baseUrl"],
        "https://x.example.invalid"
    );
    // Linked while the gateway is off, the start leaves that node out alone.
    f.pi.stop().await.unwrap();
    f.link(ClientId::Codex, true).await.unwrap();
    f.start().await.unwrap();
    assert!(f.pi.view().running);
    assert_eq!(f.link_info(ClientId::Codex).node, PiNodeState::Foreign);
    assert!(f.node(NODE).is_some());
    f.pi.stop().await.unwrap();
    // A login of the node's name is told the same way.
    std::fs::write(f.home.join(MODELS_FILE), "{}").unwrap();
    std::fs::write(
        f.home.join("auth.json"),
        "{\"vela-codex\": {\"type\": \"api_key\"}}",
    )
    .unwrap();
    f.start().await.unwrap();
    let link = f.link_info(ClientId::Codex);
    assert!(link.auth_conflict);
    assert_eq!(f.node("vela-codex"), None);
    f.pi.stop().await.unwrap();
}

#[tokio::test]
async fn a_linked_platforms_node_changed_outside_is_told_of_though_pis_own_stands() {
    use crate::{
        gateway::{test_support::told, watched::Taken},
        notice::{Reason, State},
    };
    let f = fixture().await;
    let events = crate::events::Service::new(&f.temp.path().join("events"));
    f.pi.set_diagnostics(events);
    f.add_pi(&["p-one"]);
    f.add_codex("https://codex.example.invalid/v1", &["c-one"], json!({}));
    f.start().await.unwrap();
    f.link(ClientId::Codex, true).await.unwrap();
    let mut before = Taken::default();
    let mut look = || {
        f.pi.watch_client(&mut before);
        f.pi.watch_client(&mut before);
    };
    look();
    assert_eq!(told(&f.pi), []);

    let ours = f.file(MODELS_FILE).unwrap();
    let mut models: Value = serde_json::from_str(&ours).unwrap();
    let nodes = models["providers"].as_object_mut().unwrap();
    nodes.remove("vela-codex").unwrap();
    std::fs::write(f.home.join(MODELS_FILE), models.to_string()).unwrap();
    assert_eq!(f.info().node, PiNodeState::Managed);
    look();
    assert_eq!(told(&f.pi), [(Reason::ConfigTaken, State::Raised)]);
    std::fs::write(f.home.join(MODELS_FILE), ours).unwrap();
    look();
    assert_eq!(told(&f.pi), [(Reason::ConfigTaken, State::Cleared)]);
    f.pi.stop().await.unwrap();
}

#[tokio::test]
async fn a_link_counts_as_written_from_when_its_node_was_until_it_goes() {
    let f = fixture().await;
    f.add_pi(&["p-one"]);
    f.add_codex("https://codex.example.invalid/v1", &["c-one"], json!({}));
    let data = f.temp.path().join("data");
    let spans = || crate::gateway::pi::link_spans(&data);
    let foreign = "{\"providers\": {\"vela-codex\": {\"baseUrl\": \"https://x.example.invalid\"}}}";
    std::fs::write(f.home.join(MODELS_FILE), foreign).unwrap();
    f.start().await.unwrap();
    // Refused for someone else's node: a key was handed out, and no node
    // written.
    f.link(ClientId::Codex, true).await.err().unwrap();
    assert_eq!(crate::gateway::pi::issued_link_keys(&data).len(), 1);
    assert!(spans().is_empty());
    // Linked while the gateway is off, the start leaves that node out.
    f.pi.stop().await.unwrap();
    f.link(ClientId::Codex, true).await.unwrap();
    f.start().await.unwrap();
    assert_eq!(f.link_info(ClientId::Codex).node, PiNodeState::Foreign);
    assert!(spans().is_empty());
    // Once the node is the gateway's, from then on.
    f.pi.stop().await.unwrap();
    std::fs::write(f.home.join(MODELS_FILE), "{}").unwrap();
    let before = storage::now_ms();
    f.start().await.unwrap();
    assert!(f.node("vela-codex").is_some());
    let written = spans();
    assert_eq!(written.len(), 1);
    assert_eq!(written[0].0, ClientId::Codex);
    assert!(written[0].1 >= before && written[0].2.is_none());
    // The gateway stopped and started again: pi may still hold the node,
    // and the key is still there.
    f.pi.stop().await.unwrap();
    assert_eq!(spans(), written);
    f.start().await.unwrap();
    assert_eq!(spans(), written);
    // Taken back, it ends.
    f.link(ClientId::Codex, false).await.unwrap();
    let ended = spans();
    assert_eq!(ended.len(), 1);
    assert!(ended[0].2.is_some_and(|until| until >= written[0].1));
    f.pi.stop().await.unwrap();
}

#[test]
fn a_span_runs_from_its_node_s_writing_until_its_link_goes_or_has_another_key() {
    let mut tracked: Links = serde_json::from_value(json!({
        "on": [
            {"client": "codex", "keyId": "k-codex"},
            {"client": "claude", "keyId": "k-claude"},
        ],
        "issued": [
            {"client": "codex", "keyId": "k-codex", "at": 10},
            {"client": "claude", "keyId": "k-claude", "at": 20},
            {"client": "grok", "keyId": "k-grok", "at": 30},
        ],
        "written": [
            {"client": "claude", "keyId": "k-claude", "from": 40},
            {"client": "grok", "keyId": "k-grok", "from": 50},
        ],
    }))
    .unwrap();
    let of = |links: &Links| {
        links
            .written
            .iter()
            .map(|span| (span.client, span.from, span.until))
            .collect::<Vec<_>>()
    };
    // Tracked once: a link whose node is written now begins; one whose node
    // pi may still hold goes on; one that went ends.
    let nodes = BTreeMap::from([(
        ClientId::Codex.pi_node().to_owned(),
        Node::new(18_000, "gs_fixture", vec![]),
    )]);
    tracked.track(&nodes, 100);
    let once = [
        (ClientId::Claude, 40, None),
        (ClientId::Grok, 50, Some(100)),
        (ClientId::Codex, 100, None),
    ];
    assert_eq!(of(&tracked), once);
    let again: Links = serde_json::from_value(serde_json::to_value(&tracked).unwrap()).unwrap();
    assert_eq!(again, tracked);
    // Tracked again, nothing changes.
    tracked.track(&nodes, 200);
    assert_eq!(of(&tracked), once);
    // Another key: the span of the one before ends, and the new one's
    // begins.
    tracked.on[0].key_id = "k-codex-2".into();
    tracked.track(&nodes, 300);
    assert_eq!(
        of(&tracked),
        [
            (ClientId::Claude, 40, None),
            (ClientId::Grok, 50, Some(100)),
            (ClientId::Codex, 100, Some(300)),
            (ClientId::Codex, 300, None),
        ]
    );
}

#[tokio::test]
async fn the_default_model_is_chosen_by_its_node_and_goes_with_its_link() {
    let f = fixture().await;
    f.add_pi(&["same", "p-only"]);
    f.add_codex("https://codex.example.invalid/v1", &["same"], json!({}));
    std::fs::write(f.home.join(SETTINGS_FILE), SETTINGS).unwrap();
    f.start().await.unwrap();
    f.link(ClientId::Codex, true).await.unwrap();

    // The same model in two nodes: the one asked for is the one written.
    let view = f
        .pi_edit(json!({"op": "setPiDefault", "provider": "vela-codex", "model": "same"}))
        .unwrap();
    let info = view.pi.unwrap();
    assert_eq!(info.default_provider.as_deref(), Some("vela-codex"));
    assert_eq!(info.default_model.as_deref(), Some("same"));
    let settings = f.settings();
    assert_eq!(settings["defaultProvider"], "vela-codex");
    assert_eq!(settings["defaultModel"], "same");
    assert_eq!(
        settings["enabledModels"],
        json!(["anthropic/*", "vela-codex/*"])
    );
    // Moved to pi's own node, as asked with no node named: the pattern added
    // for the other goes, and one for `vela` comes.
    f.pi_edit(json!({"op": "setPiDefault", "model": "same"}))
        .unwrap();
    let settings = f.settings();
    assert_eq!(settings["defaultProvider"], "vela");
    assert_eq!(settings["enabledModels"], json!(["anthropic/*", "vela/*"]));
    // A model the node does not have, or a node not written, is refused.
    for (provider, model) in [("vela-codex", "p-only"), ("vela-claude", "same")] {
        let refused = f
            .pi_edit(json!({"op": "setPiDefault", "provider": provider, "model": model}))
            .err()
            .unwrap();
        assert_eq!(refused.code, code::MODELS, "{provider}");
    }

    // The default on a link's node goes when the link is taken back, and
    // what it replaced comes back.
    f.pi_edit(json!({"op": "setPiDefault", "provider": "vela-codex", "model": "same"}))
        .unwrap();
    f.link(ClientId::Codex, false).await.unwrap();
    assert_eq!(f.file(SETTINGS_FILE).unwrap(), SETTINGS);
    let info = f.info();
    assert_eq!((info.default_provider, info.default_model), (None, None));
    f.pi.stop().await.unwrap();
    f.start().await.unwrap();
    assert_eq!(f.file(SETTINGS_FILE).unwrap(), SETTINGS);
    f.pi.stop().await.unwrap();
}

/// An upstream that answers Responses after `delay`, streamed when asked,
/// and counts what it was sent.
async fn upstream(delay: Duration) -> (u16, Arc<parking_lot::Mutex<Vec<hyper::HeaderMap>>>) {
    let seen = Arc::new(parking_lot::Mutex::new(Vec::new()));
    let port = serve({
        let seen = seen.clone();
        move |request: hyper::Request<hyper::body::Incoming>| {
            let seen = seen.clone();
            async move {
                let (parts, body) = request.into_parts();
                let body = body.collect().await.unwrap().to_bytes();
                seen.lock().push(parts.headers);
                tokio::time::sleep(delay).await;
                let streamed = serde_json::from_slice::<Value>(&body)
                    .is_ok_and(|body| body["stream"] == true);
                let (kind, text): (&str, String) = if streamed {
                    ("text/event-stream", format!("event: response.completed\ndata: {{\"type\":\"response.completed\",\"response\":{RESPONSES}}}\n\n"))
                } else {
                    ("application/json", RESPONSES.into())
                };
                hyper::Response::builder()
                    .header(hyper::header::CONTENT_TYPE, kind)
                    .body(replay::full(text))
                    .unwrap()
            }
        }
    })
    .await;
    (port, seen)
}

#[tokio::test]
async fn pi_s_requests_through_a_link_are_answered_as_pi_s_own() {
    let f = fixture().await;
    f.add_pi(&["p-one"]);
    let (slow, _) = upstream(Duration::from_millis(1500)).await;
    f.add_codex(
        &format!("http://127.0.0.1:{slow}/v1"),
        &["c-one"],
        json!({"endlessMode": true}),
    );
    f.start().await.unwrap();
    f.link(ClientId::Codex, true).await.unwrap();
    f.link(ClientId::Claude, true).await.unwrap();
    let codex_key = f.linked_keys(&f.codex)[0].token.clone();
    let claude_key = f.linked_keys(&f.claude)[0].token.clone();
    assert!(!f.link_info(ClientId::Claude).target_running);

    // The gateway linked to is off: pi is told in words it stops on, in the
    // shape of its protocol.
    let ask = json!({"model": "c-one", "input": "fixture"});
    let response = f.send("/v1/responses", &codex_key, &[], &ask).await;
    assert_eq!(response.status(), 503);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["error"]["code"], code::STOPPED);
    let message = body["error"]["message"].as_str().unwrap();
    assert!(message.starts_with("out of budget: "), "{message}");
    let messages = json!({"model": "m", "max_tokens": 16, "messages": [{"role": "user", "content": "fixture"}]});
    let response = f.send("/v1/messages", &claude_key, &[], &messages).await;
    assert_eq!(response.status(), 503);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["type"], "error");
    let message = body["error"]["message"].as_str().unwrap();
    assert!(message.starts_with("out of budget: "), "{message}");
    // Codex's own request is told as before.
    let own = f.codex.0.inner.lock().store.local_token.clone();
    let response = f.send("/v1/responses", &own, &[], &ask).await;
    let body: Value = response.json().await.unwrap();
    assert!(!body["error"]["message"]
        .as_str()
        .unwrap()
        .starts_with("out of budget"));

    // Endless mode opens pi's Responses stream at once and keeps it alive
    // with comments, which pi reads past; Codex's own is kept alive as before.
    f.codex
        .start(&f.codex.view().revision, &f.codex_home)
        .await
        .unwrap();
    assert!(f.link_info(ClientId::Codex).target_running);
    let streamed = json!({"model": "c-one", "stream": true, "input": "fixture"});
    let started = std::time::Instant::now();
    let mut response = f.send("/v1/responses", &codex_key, &[], &streamed).await;
    assert_eq!(response.status(), 200);
    let first = tokio::time::timeout(Duration::from_secs(5), response.chunk())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert!(started.elapsed() < Duration::from_millis(1400));
    assert_eq!(first.as_ref(), b": keepalive\n\n");
    let rest = String::from_utf8(response.bytes().await.unwrap().to_vec()).unwrap();
    assert!(rest.contains("response.completed"), "{rest}");
    f.codex.stop().await.unwrap();
    f.pi.stop().await.unwrap();
}

#[tokio::test]
async fn a_new_conversation_of_pi_s_through_a_link_goes_where_new_ones_go() {
    let f = fixture().await;
    let (first_port, first) = upstream(Duration::ZERO).await;
    let (second_port, second) = upstream(Duration::ZERO).await;
    f.add_codex(
        &format!("http://127.0.0.1:{first_port}/v1"),
        &["c-one"],
        json!({}),
    );
    let taker = f.add_codex(
        &format!("http://127.0.0.1:{second_port}/v1"),
        &["c-one"],
        json!({}),
    );
    f.codex_edit(Edit::TakeoverProvider {
        id: taker.clone(),
        handoff_after_compaction: None,
        take_new_threads: Some(true),
    })
    .unwrap();
    // Sent upstream as the Codex recorded, which leaves where it is kept alone.
    f.codex_identity(true);
    f.codex
        .start(&f.codex.view().revision, &f.codex_home)
        .await
        .unwrap();
    f.link(ClientId::Codex, true).await.unwrap();
    let key = f.linked_keys(&f.codex)[0].token.clone();
    for body in [RESPONSES_FIRST, RESPONSES_LATER] {
        let body: Value = serde_json::from_str(body).unwrap();
        let response = f
            .send("/v1/responses", &key, &[("session-id", "fixture-s")], &body)
            .await;
        assert_eq!(response.status(), 200);
        let _ = response.bytes().await;
    }
    assert_eq!((first.lock().len(), second.lock().len()), (0, 2));
    for sent in second.lock().iter() {
        assert_eq!(sent["user-agent"], CODEX_AGENT);
        assert_eq!(sent["thread-id"], "fixture-s");
    }
    // Kept by the session pi names, in its protocol, as pi's own gateway keeps it.
    let owner = f
        .codex
        .0
        .compaction
        .owner(&digest(&format!("responses\n{}", digest("fixture-s"))));
    assert_eq!(owner, Some(taker));
    f.codex.stop().await.unwrap();
}

/// A Responses WebSocket opened on Codex's gateway with `token`, or `None`
/// when the gateway does not let it in.
async fn websocket(f: &Fixture, token: &str) -> Option<yawc::TcpWebSocket> {
    let request = yawc::HttpRequest::builder().header("authorization", format!("Bearer {token}"));
    let url = format!("ws://127.0.0.1:{}/v1/responses", f.port());
    tokio::time::timeout(
        Duration::from_secs(5),
        yawc::WebSocket::connect(url.parse().unwrap()).with_request(request),
    )
    .await
    .expect("fixture gateway did not answer the handshake")
    .ok()
}

#[tokio::test]
async fn a_websocket_of_a_link_taken_back_is_not_let_on_by_the_link_made_again() {
    let f = fixture().await;
    f.add_codex("https://codex.example.invalid/v1", &["c-one"], json!({}));
    f.codex
        .start(&f.codex.view().revision, &f.codex_home)
        .await
        .unwrap();
    f.link(ClientId::Codex, true).await.unwrap();
    let first = f.linked_keys(&f.codex)[0].clone();
    let mut socket = websocket(&f, &first.token).await.unwrap();
    socket
        .send(yawc::Frame::ping(b"fixture-idle".to_vec()))
        .await
        .unwrap();
    let pong = tokio::time::timeout(Duration::from_secs(5), socket.next())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(pong.opcode(), yawc::OpCode::Pong);

    // Taken back and made again at once: the connection made with the first
    // key ends at its next turn, though the link holds a key again.
    f.link(ClientId::Codex, false).await.unwrap();
    f.link(ClientId::Codex, true).await.unwrap();
    let second = f.linked_keys(&f.codex)[0].clone();
    assert_ne!(second.id, first.id);
    let create = r#"{"type":"response.create","model":"c-one","input":"fixture"}"#;
    socket.send(yawc::Frame::text(create)).await.unwrap();
    let closed = next_data_frame(&mut socket, Duration::from_secs(5)).await;
    assert_eq!(closed.opcode(), yawc::OpCode::Close);
    assert_eq!(closed.close_code().map(u16::from), Some(1008));
    assert_eq!(closed.close_reason().unwrap(), Some(code::LOCAL_AUTH));
    assert!(websocket(&f, &first.token).await.is_none());
    assert!(websocket(&f, &second.token).await.is_some());
    f.codex.stop().await.unwrap();
}

/// Each request an upstream was sent: its path, headers and body.
type Sent = Arc<parking_lot::Mutex<Vec<(String, hyper::HeaderMap, bytes::Bytes)>>>;

/// An upstream that keeps what it is sent. With `gated`, it lets in only
/// what Codex's official clients send, as a relay that asks for every
/// signal it checks does: their agent, a header of Codex's, the session,
/// the thread, and the installation in a request for a response.
async fn recorder(gated: bool) -> (u16, Sent) {
    let sent = Sent::default();
    let port = serve({
        let sent = sent.clone();
        move |request: hyper::Request<hyper::body::Incoming>| {
            let sent = sent.clone();
            async move {
                let (parts, body) = request.into_parts();
                let body = body.collect().await.unwrap().to_bytes();
                let path = parts.uri.path().to_owned();
                let headers = parts.headers;
                sent.lock()
                    .push((path.clone(), headers.clone(), body.clone()));
                let agent = headers
                    .get("user-agent")
                    .and_then(|v| v.to_str().ok())
                    .unwrap_or_default();
                let official =
                    agent.starts_with("codex_cli_rs/") || agent.starts_with("Codex Desktop/");
                let engine = headers
                    .keys()
                    .any(|key| key.as_str().starts_with("x-codex-"));
                let installed = serde_json::from_slice::<Value>(&body).is_ok_and(|body| {
                    body["client_metadata"]["x-codex-installation-id"].is_string()
                });
                let whole = official
                    && engine
                    && headers.contains_key("session-id")
                    && headers.contains_key("thread-id")
                    && installed;
                let (status, text) = if gated && !whole {
                    (403, GATED)
                } else if path.ends_with("/messages") {
                    (200, MESSAGES)
                } else {
                    (200, RESPONSES)
                };
                hyper::Response::builder()
                    .status(status)
                    .header(hyper::header::CONTENT_TYPE, "application/json")
                    .body(replay::full(text))
                    .unwrap()
            }
        }
    })
    .await;
    (port, sent)
}

/// A request for a response as pi sends one: the system prompt in its input,
/// its session as the cache's key, and metadata of its own.
fn pi_body() -> Value {
    json!({
        "model": "c-one",
        "input": [
            {"role": "developer", "content": "fixture"},
            {"role": "user", "content": "fixture"},
        ],
        "store": false,
        "prompt_cache_key": "fixture-pi-session",
        "client_metadata": {"fixture-kept": "kept"},
    })
}

#[tokio::test]
async fn pi_through_a_link_passes_a_gate_for_codex_alone_as_the_codex_recorded() {
    let f = fixture().await;
    let (port, sent) = recorder(true).await;
    f.add_codex(
        &format!("http://127.0.0.1:{port}/v1"),
        &["c-one"],
        json!({}),
    );
    f.codex_identity(true);
    f.codex
        .start(&f.codex.view().revision, &f.codex_home)
        .await
        .unwrap();
    f.link(ClientId::Codex, true).await.unwrap();
    assert!(!f.link_info(ClientId::Codex).identity_missing);
    let key = f.linked_keys(&f.codex)[0].token.clone();

    for path in ["/v1/responses", "/v1/responses/compact"] {
        let response = f.send(path, &key, PI_HEADERS, &pi_body()).await;
        assert_eq!(response.status(), 200, "{path}");
        let _ = response.bytes().await;
        let (seen, headers, body) = sent.lock().last().cloned().unwrap();
        assert_eq!(seen, path, "{path}");
        // The agent, the originator and the installation are those recorded.
        assert_eq!(headers["user-agent"], CODEX_AGENT);
        assert_eq!(headers["originator"], CODEX_ORIGINATOR);
        assert_eq!(headers["x-codex-installation-id"], INSTALLATION_ID);
        // The thread is pi's session, never the session or thread recorded.
        assert_eq!(headers["session-id"], "fixture-pi-session");
        assert_eq!(headers["thread-id"], "fixture-pi-session");
        // The rest of pi's request goes as it came, in the provider's key.
        assert_eq!(headers["x-client-request-id"], "fixture-pi-session");
        assert_eq!(headers["x-stainless-lang"], "js");
        assert_eq!(headers["authorization"], "Bearer fixture-upstream");
        assert_eq!(headers["content-length"], body.len().to_string().as_str());
        // The installation joins pi's metadata; nothing else of the body
        // changes, the input and the cache's key among it.
        let mut expected = pi_body();
        expected["client_metadata"]["x-codex-installation-id"] = json!(INSTALLATION_ID);
        assert_eq!(serde_json::from_slice::<Value>(&body).unwrap(), expected);
    }
    assert_eq!(sent.lock().len(), 2);
    // pi's requests are no record of Codex's.
    assert_eq!(f.codex.successful_user_agent().unwrap(), CODEX_AGENT);
    f.codex.stop().await.unwrap();
}

#[tokio::test]
async fn pi_through_a_link_goes_as_it_came_where_no_whole_identity_was_recorded() {
    let f = fixture().await;
    let (port, sent) = recorder(true).await;
    f.add_codex(
        &format!("http://127.0.0.1:{port}/v1"),
        &["c-one"],
        json!({}),
    );
    f.codex
        .start(&f.codex.view().revision, &f.codex_home)
        .await
        .unwrap();
    f.link(ClientId::Codex, true).await.unwrap();
    assert!(f.link_info(ClientId::Codex).identity_missing);
    // Linked to no other platform, no other row tells of it.
    assert!(!f.link_info(ClientId::Claude).identity_missing);
    let key = f.linked_keys(&f.codex)[0].token.clone();

    // The relay's refusal is pi's, as it was.
    let response = f.send("/v1/responses", &key, PI_HEADERS, &pi_body()).await;
    assert_eq!(response.status(), 403);
    let text = response.text().await.unwrap();
    assert!(
        text.contains("This account only allows Codex official clients"),
        "{text}"
    );
    let sent = sent.lock().clone();
    assert!(!sent.is_empty());
    for (_, headers, body) in &sent {
        assert_eq!(headers["user-agent"], PI_AGENT);
        for name in ["originator", "x-codex-installation-id", "thread-id"] {
            assert!(!headers.contains_key(name), "{name}");
        }
        assert_eq!(body.as_ref(), serde_json::to_vec(&pi_body()).unwrap());
    }

    // Codex's identity without its installation's id is none either; with
    // it, it is whole.
    f.codex_identity(false);
    assert!(f.link_info(ClientId::Codex).identity_missing);
    f.codex_identity(true);
    assert!(!f.link_info(ClientId::Codex).identity_missing);
    f.codex.stop().await.unwrap();
}

#[tokio::test]
async fn codex_s_own_request_goes_as_it_came_beside_the_identity_pi_is_sent_with() {
    let f = fixture().await;
    let (port, sent) = recorder(false).await;
    f.add_codex(
        &format!("http://127.0.0.1:{port}/v1"),
        &["c-one"],
        json!({}),
    );
    f.codex_identity(true);
    f.codex
        .start(&f.codex.view().revision, &f.codex_home)
        .await
        .unwrap();
    f.link(ClientId::Codex, true).await.unwrap();
    let own = f.codex.0.inner.lock().store.local_token.clone();
    let body = json!({"model": "c-one", "input": "fixture"});
    let headers = [
        ("user-agent", "codex_cli_rs/0.2.0 (fixture-own)"),
        ("originator", "codex_cli_rs"),
        ("session-id", "fixture-own-session"),
    ];
    let response = f.send("/v1/responses", &own, &headers, &body).await;
    assert_eq!(response.status(), 200);
    let _ = response.bytes().await;
    let (_, seen, sent_body) = sent.lock()[0].clone();
    assert_eq!(seen["user-agent"], "codex_cli_rs/0.2.0 (fixture-own)");
    assert_eq!(seen["originator"], "codex_cli_rs");
    assert_eq!(seen["session-id"], "fixture-own-session");
    for name in ["x-codex-installation-id", "thread-id"] {
        assert!(!seen.contains_key(name), "{name}");
    }
    assert_eq!(sent_body.as_ref(), serde_json::to_vec(&body).unwrap());
    f.codex.stop().await.unwrap();
}

#[tokio::test]
async fn pi_s_request_too_large_to_hold_goes_through_a_link_as_it_streams_with_the_identity() {
    let f = fixture().await;
    let (port, sent) = recorder(false).await;
    f.add_codex(
        &format!("http://127.0.0.1:{port}/v1"),
        &["c-one"],
        json!({}),
    );
    f.codex_identity(true);
    f.codex
        .start(&f.codex.view().revision, &f.codex_home)
        .await
        .unwrap();
    f.link(ClientId::Codex, true).await.unwrap();
    let key = f.linked_keys(&f.codex)[0].token.clone();
    // Past what is held in memory, the body is sent on as it came: the
    // installation goes in the headers alone.
    let mut body = pi_body();
    body["input"][1]["content"] = json!("x".repeat(3 * 1024 * 1024));
    let response = f.send("/v1/responses", &key, PI_HEADERS, &body).await;
    assert_eq!(response.status(), 200);
    let _ = response.bytes().await;
    let (_, headers, sent_body) = sent.lock()[0].clone();
    assert_eq!(sent_body.as_ref(), serde_json::to_vec(&body).unwrap());
    assert_eq!(headers["user-agent"], CODEX_AGENT);
    assert_eq!(headers["originator"], CODEX_ORIGINATOR);
    assert_eq!(headers["x-codex-installation-id"], INSTALLATION_ID);
    assert_eq!(headers["thread-id"], "fixture-pi-session");
    f.codex.stop().await.unwrap();
}

#[tokio::test]
async fn pi_s_request_that_is_no_json_goes_through_a_link_as_it_came_beside_the_identity() {
    let f = fixture().await;
    let (port, sent) = recorder(false).await;
    // A provider of every model: a body that cannot be read names none.
    f.codex_edit(form(json!({
        "name": "codex-any",
        "baseUrl": format!("http://127.0.0.1:{port}/v1"),
        "token": "fixture-upstream",
    })))
    .unwrap();
    f.codex_identity(true);
    f.codex
        .start(&f.codex.view().revision, &f.codex_home)
        .await
        .unwrap();
    f.link(ClientId::Codex, true).await.unwrap();
    let key = f.linked_keys(&f.codex)[0].token.clone();
    let mut request = reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(15))
        .build()
        .unwrap()
        .post(format!("http://127.0.0.1:{}/v1/responses", f.port()))
        .bearer_auth(&key)
        .header("content-type", "application/json")
        .body("fixture: no json");
    for (name, value) in PI_HEADERS {
        request = request.header(*name, *value);
    }
    let response = request.send().await.unwrap();
    assert_eq!(response.status(), 200);
    let _ = response.bytes().await;
    let (_, headers, body) = sent.lock()[0].clone();
    assert_eq!(body.as_ref(), b"fixture: no json");
    assert_eq!(headers["content-length"], "16");
    assert_eq!(headers["user-agent"], CODEX_AGENT);
    assert_eq!(headers["x-codex-installation-id"], INSTALLATION_ID);
    f.codex.stop().await.unwrap();
}

#[tokio::test]
async fn pi_through_a_link_to_claude_code_goes_with_the_agent_recorded_and_nothing_else() {
    let f = fixture().await;
    let (port, sent) = recorder(false).await;
    let claude_home = f.temp.path().join("claude-home");
    std::fs::create_dir_all(&claude_home).unwrap();
    std::fs::write(
        claude_home.join("settings.json"),
        "{\n  \"env\": {\n    \"ANTHROPIC_BASE_URL\": \"https://claude-original.example.invalid\",\n    \"ANTHROPIC_AUTH_TOKEN\": \"fixture-original-claude-token\"\n  }\n}\n",
    )
    .unwrap();
    f.claude
        .edit(
            form(json!({
                "name": "claude",
                "baseUrl": format!("http://127.0.0.1:{port}"),
                "token": "fixture-upstream",
            })),
            &f.claude.view().revision,
            &claude_home,
        )
        .unwrap();
    f.claude
        .remember_test_user_agent(b"claude-cli/2.1.0 (external, cli)");
    // Run for pi alone, which links pi to it.
    f.claude
        .set_pi_only(true, &f.claude.view().revision, &claude_home)
        .await
        .unwrap();
    assert!(!f.link_info(ClientId::Claude).identity_missing);
    let key = f.linked_keys(&f.claude)[0].token.clone();
    let body = json!({
        "model": "m",
        "max_tokens": 16,
        "messages": [{"role": "user", "content": "fixture"}],
    });
    let headers = [
        ("user-agent", PI_AGENT),
        ("x-session-affinity", "fixture-pi-session"),
        ("anthropic-version", "2023-06-01"),
        ("x-stainless-lang", "js"),
    ];
    let response = f.send("/v1/messages", &key, &headers, &body).await;
    assert_eq!(response.status(), 200);
    let _ = response.bytes().await;
    let (_, seen, sent_body) = sent.lock()[0].clone();
    assert_eq!(seen["user-agent"], "claude-cli/2.1.0 (external, cli)");
    assert_eq!(seen["x-session-affinity"], "fixture-pi-session");
    assert_eq!(seen["anthropic-version"], "2023-06-01");
    assert_eq!(seen["x-stainless-lang"], "js");
    for name in ["originator", "x-codex-installation-id", "thread-id"] {
        assert!(!seen.contains_key(name), "{name}");
    }
    assert_eq!(sent_body.as_ref(), serde_json::to_vec(&body).unwrap());
    f.claude
        .set_pi_only(false, &f.claude.view().revision, &claude_home)
        .await
        .unwrap();
}

#[tokio::test]
async fn a_chatgpt_account_sends_pi_through_a_link_as_the_codex_recorded() {
    let f = fixture().await;
    let (port, sent) = recorder(false).await;
    *f.codex.0.accounts.base.lock() = Some(format!("http://127.0.0.1:{port}/backend-api/codex"));
    crate::gateway::account::tests::save_vault(
        &f.temp.path().join("data"),
        &[("first", "alpha", crate::storage::now_secs() + 3600)],
    );
    f.codex_edit(form(json!({"kind": "chatgpt_account", "account": "first"})))
        .unwrap();
    f.codex_identity(true);
    f.codex
        .start(&f.codex.view().revision, &f.codex_home)
        .await
        .unwrap();
    f.link(ClientId::Codex, true).await.unwrap();
    let key = f.linked_keys(&f.codex)[0].token.clone();
    // pi's request as it comes, with no metadata of its own.
    let mut asked = pi_body();
    asked.as_object_mut().unwrap().remove("client_metadata");
    let response = f.send("/v1/responses", &key, PI_HEADERS, &asked).await;
    assert_eq!(response.status(), 200);
    let _ = response.bytes().await;
    let (path, headers, body) = sent.lock()[0].clone();
    assert_eq!(path, "/backend-api/codex/responses");
    // The agent and the originator go as one client's: never pi's agent
    // beside the originator a login puts in where there is none.
    assert_eq!(headers["user-agent"], CODEX_AGENT);
    assert_eq!(headers["originator"], CODEX_ORIGINATOR);
    assert_eq!(headers["x-codex-installation-id"], INSTALLATION_ID);
    assert_eq!(headers["chatgpt-account-id"], "workspace-alpha");
    asked["client_metadata"] = json!({"x-codex-installation-id": INSTALLATION_ID});
    assert_eq!(serde_json::from_slice::<Value>(&body).unwrap(), asked);
    f.codex.stop().await.unwrap();
}
