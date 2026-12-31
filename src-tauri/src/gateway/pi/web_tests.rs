//! pi's web search through the gateways pi is linked to, through loopback
//! gateways; every key, name and address here is a fixture.
use super::super::document::NODE;
use super::super::files::CUT;
use super::*;
use crate::gateway::test_support::form;
use serde_json::json;

const CODEX_CONFIG: &str = "model_provider = 'custom'\n[model_providers.custom]\nbase_url = 'https://codex-original.example.invalid/v1'\nexperimental_bearer_token = 'fixture-original-codex-token'\nwire_api = 'responses'\n";
const GROK_CONFIG: &str = "[models]\ndefault = 'relay'\n[model.relay]\nbase_url = 'https://grok-original.example.invalid/v1'\napi_key = 'fixture-original-grok-token'\n";

struct Fixture {
    temp: tempfile::TempDir,
    codex: Gateway,
    agy: Gateway,
    grok: Gateway,
    dsh: Gateway,
    pi: Gateway,
}
impl Fixture {
    /// The user's home, where pi's own directory is the one pi looks in
    /// by itself.
    fn user(&self) -> PathBuf {
        self.temp.path().join("user")
    }
    fn home(&self, client: ClientId) -> PathBuf {
        match client {
            ClientId::Pi => self.user().join(".pi").join("agent"),
            _ => self
                .temp
                .path()
                .join(format!("{}-home", client.wire_name())),
        }
    }
    fn gateway(&self, client: ClientId) -> &Gateway {
        match client {
            ClientId::Codex => &self.codex,
            ClientId::Agy => &self.agy,
            ClientId::Grok => &self.grok,
            ClientId::Dsh => &self.dsh,
            ClientId::Pi => &self.pi,
            ClientId::Claude => unreachable!("no Claude Code here"),
        }
    }
    fn edit(&self, client: ClientId, edit: Edit) -> Result<View> {
        let gateway = self.gateway(client);
        gateway.edit(edit, &gateway.view().revision, &self.home(client))
    }
    fn edit_json(&self, client: ClientId, edit: Value) -> Result<View> {
        self.edit(client, serde_json::from_value(edit).unwrap())
    }
    /// pi's web search through the gateway on or off, with `models`.
    fn search(&self, on: bool, models: Value) -> Result<View> {
        self.edit_json(
            ClientId::Pi,
            json!({"op": "setPiWeb", "enabled": on, "models": models}),
        )
    }
    /// A provider of `client`'s that serves `models`.
    fn add(&self, client: ClientId, edit: Edit, models: &[&str]) {
        let view = self.edit(client, edit).unwrap();
        let id = view.providers.last().unwrap().id.clone();
        self.edit_json(
            client,
            json!({"op": "modelsProvider", "id": id, "allowedModels": models}),
        )
        .unwrap();
    }
    fn add_grok(&self, name: &str, protocol: Protocol, models: &[&str]) {
        let edit = Edit::SaveGrokProvider {
            messages_auth: None,
            buffer_complete_response: None,
            delegate: Default::default(),
            quota_access_token: None,
            id: None,
            base_url: format!("https://{name}.example.invalid/v1"),
            token: "fixture-upstream".into(),
            name: Some(name.into()),
            protocol,
            quota_off: None,
        };
        self.add(ClientId::Grok, edit, models);
    }
    async fn start(&self) {
        self.pi
            .start(&self.pi.view().revision, &self.home(ClientId::Pi))
            .await
            .unwrap();
        self.pi.sync_catalog().await.unwrap();
    }
    async fn link(&self, client: ClientId, enabled: bool) -> Result<View> {
        self.pi
            .set_pi_link(client, enabled, &self.pi.view().revision)
            .await
    }
    /// The platforms linked to here: Antigravity only where Vela has it.
    fn linkable(&self) -> Vec<ClientId> {
        let mut out = vec![ClientId::Codex, ClientId::Grok, ClientId::Dsh];
        if cfg!(feature = "desktop") {
            out.push(ClientId::Agy);
        }
        out
    }
    fn path(&self) -> PathBuf {
        self.home(ClientId::Pi).join(FILE)
    }
    fn text(&self) -> Option<String> {
        std::fs::read_to_string(self.path()).ok()
    }
    fn web(&self) -> Option<Value> {
        Some(serde_json::from_str(&self.text()?).unwrap())
    }
    fn put(&self, value: &Value) {
        let text = format!("{}\n", serde_json::to_string_pretty(value).unwrap());
        std::fs::write(self.path(), text).unwrap();
    }
    fn info(&self) -> PiWebInfo {
        self.pi.view().pi.unwrap().web.unwrap()
    }
    fn backend(&self, backend: Backend) -> PiWebBackend {
        self.info()
            .backends
            .into_iter()
            .find(|b| b.backend == backend)
            .unwrap()
    }
    /// The key `client`'s gateway handed out for pi's link.
    fn token(&self, client: ClientId) -> String {
        let s = self.gateway(client).0.inner.lock();
        let mut keys = s
            .store
            .entry_keys
            .iter()
            .filter(|key| key.origin == Some(ClientId::Pi));
        let key = keys.next().map(|key| key.token.clone());
        assert!(keys.next().is_none());
        key.unwrap_or_default()
    }
    fn origin(&self) -> String {
        format!("http://127.0.0.1:{}", self.pi.view().listener.port)
    }
    fn kept(&self) -> Option<Written> {
        self.pi.0.inner.lock().store.pi.web.clone()
    }
}

async fn fixture() -> Fixture {
    let temp = tempfile::tempdir().unwrap();
    let data = temp.path().join("data");
    let codex = Gateway::new(data.clone()).unwrap();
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
        agy,
        grok,
        dsh,
        pi,
    };
    for client in [
        ClientId::Pi,
        ClientId::Codex,
        ClientId::Agy,
        ClientId::Grok,
        ClientId::Dsh,
    ] {
        std::fs::create_dir_all(f.home(client)).unwrap();
    }
    std::fs::write(f.home(ClientId::Codex).join("config.toml"), CODEX_CONFIG).unwrap();
    std::fs::write(f.home(ClientId::Grok).join("config.toml"), GROK_CONFIG).unwrap();
    // pi-web-access, installed as pi installs its packages.
    let package = f.home(ClientId::Pi).join("npm/node_modules").join(PACKAGE);
    std::fs::create_dir_all(&package).unwrap();
    std::fs::write(
        package.join("package.json"),
        "{\"name\": \"pi-web-access\"}\n",
    )
    .unwrap();
    for client in [ClientId::Codex, ClientId::Agy, ClientId::Grok] {
        f.edit(
            client,
            Edit::Mode {
                mode: "auto".into(),
            },
        )
        .unwrap();
    }
    f.add(
        ClientId::Codex,
        form(json!({"name": "codex", "baseUrl": "https://codex.example.invalid/v1", "token": "fixture-upstream"})),
        &["c-one", "c-two"],
    );
    f.add_grok("grok-responses", Protocol::Responses, &["g-one"]);
    f.add_grok("grok-chat", Protocol::ChatCompletions, &["g-chat"]);
    f.add(
        ClientId::Agy,
        form(json!({"name": "agy", "baseUrl": "https://agy.example.invalid", "token": "fixture-upstream"})),
        &["a-one"],
    );
    f
}

/// The gateways opened again on the same data, as Vela opens them.
fn reopen(f: &Fixture) -> Gateway {
    let data = f.temp.path().join("data");
    let codex = Gateway::new(data.clone()).unwrap();
    let _agy = codex.agy_companion(data.join("antigravity")).unwrap();
    let _grok = codex.grok_companion(data.join("grok")).unwrap();
    let _dsh = codex.dsh_companion(data.join("dsh")).unwrap();
    codex.pi_companion(data.join("pi")).unwrap()
}

/// Writing again as a page before what was confirmed was sent asks it.
fn rewrite_all() -> Edit {
    Edit::RewritePiNode {
        nodes: None,
        models: None,
        web: None,
    }
}

/// What the gateway's providers come before in `searchRouting`, as linked.
fn ours(f: &Fixture, without: &[&str]) -> Vec<Value> {
    let mut names = vec!["deepseek", "openai", "xai"];
    if f.linkable().contains(&ClientId::Agy) {
        names.push("gemini");
    }
    names
        .into_iter()
        .filter(|name| !without.contains(name))
        .map(Value::from)
        .collect()
}

#[tokio::test]
async fn pi_s_web_search_goes_through_each_link_and_comes_back_as_it_was() {
    let f = fixture().await;
    let user = json!({
        "provider": "brave",
        "braveApiKey": "fixture-brave",
        "openaiApiKey": "fixture-user-openai",
        "openaiSearchModel": "user-model",
        "searchRouting": {
            "providers": ["Brave", "openai"],
            "fallbackOn": ["quota", "domain-miss"],
            "timeoutMs": 5000,
        },
    });
    f.put(&user);
    // pi is logged in to Codex and to OpenAI, which pi-web-access would
    // otherwise search with first.
    std::fs::write(
        f.home(ClientId::Pi).join("auth.json"),
        json!({
            "openai-codex": {"type": "oauth", "access": "fixture-codex-login"},
            "openai": {"type": "api_key", "key": "fixture-openai-login"},
        })
        .to_string(),
    )
    .unwrap();
    f.start().await;
    for client in f.linkable() {
        f.link(client, true).await.unwrap();
    }
    // Not asked for yet: the file is the user's.
    let info = f.info();
    assert!(!info.enabled);
    assert_eq!(info.file, PiNodeState::Absent);
    assert_eq!(info.path, f.path().to_string_lossy());
    assert_eq!(info.backends.len(), f.linkable().len());
    assert_eq!(f.web(), Some(user.clone()));

    f.search(true, json!({})).unwrap();
    let web = f.web().unwrap();
    let origin = f.origin();
    let responses = format!("{origin}/v1/responses");
    assert_eq!(web["deepseekBaseUrl"], origin.as_str());
    assert_eq!(web["deepseekApiKey"], f.token(ClientId::Dsh).as_str());
    assert_eq!(web["openaiResponsesUrl"], responses.as_str());
    assert_eq!(web["openaiApiKey"], f.token(ClientId::Codex).as_str());
    assert_eq!(web["openaiSearchModel"], "c-one");
    // Neither pi's logins nor its current model are searched with.
    assert_eq!(web["openaiSearchProviders"], json!([]));
    assert_eq!(web["xaiResponsesUrl"], responses.as_str());
    assert_eq!(web["xaiApiKey"], f.token(ClientId::Grok).as_str());
    assert_eq!(web["xaiSearchModel"], "g-one");
    assert_eq!(web["xaiSearchTools"], json!(["web_search", "x_search"]));
    if f.linkable().contains(&ClientId::Agy) {
        assert_eq!(web["geminiBaseUrl"], origin.as_str());
        assert_eq!(web["geminiApiKey"], f.token(ClientId::Agy).as_str());
        assert_eq!(web["searchModel"], "a-one");
    }
    let mut providers = ours(&f, &[]);
    providers.push("Brave".into());
    let mut fallback: Vec<Value> = FALLBACK.into_iter().map(Value::from).collect();
    fallback.push("domain-miss".into());
    assert_eq!(
        web["searchRouting"],
        json!({
            "providers": providers,
            "fallbackOn": fallback,
            "timeoutMs": 5000,
            "useCurrentModel": false,
        })
    );
    // The provider pinned by hand, which `searchRouting` would give way to.
    assert!(web.get("provider").is_none());
    assert_eq!(web["braveApiKey"], "fixture-brave");

    let info = f.info();
    assert!(info.enabled);
    assert_eq!(info.file, PiNodeState::Managed);
    assert!(info.path_overrides.is_empty());
    let codex = f.backend(Backend::Openai);
    assert_eq!(codex.client_id, ClientId::Codex);
    assert_eq!(codex.models, ["c-one", "c-two"]);
    assert_eq!(codex.model.as_deref(), Some("c-one"));
    assert!(codex.written && codex.skipped.is_none() && codex.overrides.is_empty());
    // Grok Build's models that speak Responses alone.
    let grok = f.backend(Backend::Xai);
    assert_eq!(grok.models, ["g-one"]);
    let dsh = f.backend(Backend::Deepseek);
    assert!(dsh.models.is_empty() && dsh.model.is_none() && dsh.written);

    // Another model chosen.
    f.search(true, json!({"openai": "c-two"})).unwrap();
    assert_eq!(f.web().unwrap()["openaiSearchModel"], "c-two");
    assert_eq!(
        f.pi.0
            .inner
            .lock()
            .store
            .pi_web
            .models
            .get(&Backend::Openai),
        Some(&"c-two".to_owned())
    );

    // A link taken back takes its provider's keys alone with it.
    f.link(ClientId::Grok, false).await.unwrap();
    let web = f.web().unwrap();
    for key in [
        "xaiResponsesUrl",
        "xaiApiKey",
        "xaiSearchModel",
        "xaiSearchTools",
    ] {
        assert!(web.get(key).is_none(), "{key}");
    }
    let mut providers = ours(&f, &["xai"]);
    providers.push("Brave".into());
    assert_eq!(web["searchRouting"]["providers"], json!(providers));
    assert_eq!(web["openaiApiKey"], f.token(ClientId::Codex).as_str());
    assert!(f.info().backends.iter().all(|b| b.backend != Backend::Xai));

    // Codex's link taken back puts the user's own key and model back; linked
    // again, its new key goes in.
    let first = f.token(ClientId::Codex);
    f.link(ClientId::Codex, false).await.unwrap();
    let web = f.web().unwrap();
    assert_eq!(web["openaiApiKey"], "fixture-user-openai");
    assert_eq!(web["openaiSearchModel"], "user-model");
    assert!(web.get("openaiResponsesUrl").is_none());
    assert!(web.get("openaiSearchProviders").is_none());
    f.link(ClientId::Codex, true).await.unwrap();
    let second = f.token(ClientId::Codex);
    assert_ne!(first, second);
    let web = f.web().unwrap();
    assert_eq!(web["openaiApiKey"], second.as_str());
    assert_eq!(web["openaiSearchModel"], "c-two");

    // pi's gateway stopped: back as it was, the wish kept.
    f.pi.stop().await.unwrap();
    assert_eq!(f.web(), Some(user.clone()));
    assert_eq!(f.kept(), None);
    assert!(f.info().enabled);
    // Started again: written again.
    f.start().await;
    assert_eq!(f.web().unwrap()["openaiApiKey"], second.as_str());
    // Off: back as it was.
    f.search(false, json!({"openai": "c-two"})).unwrap();
    assert_eq!(f.web(), Some(user));
    assert_eq!(f.kept(), None);
    assert_eq!(f.info().file, PiNodeState::Absent);
    f.pi.stop().await.unwrap();
}

#[tokio::test]
async fn a_file_the_gateway_made_goes_with_it_and_nothing_is_written_while_it_is_off() {
    let f = fixture().await;
    f.link(ClientId::Codex, true).await.unwrap();
    // Asked for while pi's gateway is off: kept, not written.
    f.search(true, json!({})).unwrap();
    assert!(f.pi.0.inner.lock().store.pi_web.on);
    assert_eq!(f.text(), None);
    f.start().await;
    let web = f.web().unwrap();
    assert_eq!(web["openaiApiKey"], f.token(ClientId::Codex).as_str());
    assert!(f.kept().unwrap().made);
    f.search(false, json!({})).unwrap();
    assert_eq!(f.text(), None);
    // On again, and off with the gateway.
    f.search(true, json!({})).unwrap();
    assert!(f.text().is_some());
    f.pi.stop().await.unwrap();
    assert_eq!(f.text(), None);
}

#[tokio::test]
async fn keys_changed_outside_are_left_until_written_again() {
    let f = fixture().await;
    f.put(&json!({"openaiSearchModel": "user-model"}));
    f.start().await;
    f.link(ClientId::Codex, true).await.unwrap();
    f.search(true, json!({})).unwrap();
    let mut web = f.web().unwrap();
    web["openaiSearchModel"] = "mine".into();
    f.put(&web);
    // A sync leaves it, and the view tells.
    f.pi.sync_catalog().await.unwrap();
    assert_eq!(f.web(), Some(web.clone()));
    assert_eq!(f.info().file, PiNodeState::Modified);
    // Another model is refused, and not kept.
    let refused = f.search(true, json!({"openai": "c-two"})).err().unwrap();
    assert_eq!(refused.code, code::CONFLICT);
    assert!(
        refused.message.contains("web-search.json"),
        "{}",
        refused.message
    );
    assert!(f.pi.0.inner.lock().store.pi_web.models.is_empty());
    // Linking another platform meanwhile leaves the file too.
    f.link(ClientId::Dsh, true).await.unwrap();
    assert!(f.web().unwrap().get("deepseekApiKey").is_none());
    let dsh = f.backend(Backend::Deepseek);
    assert!(!dsh.written);
    // Written again on request, over what was changed.
    f.edit(ClientId::Pi, rewrite_all()).unwrap();
    let web = f.web().unwrap();
    assert_eq!(web["openaiSearchModel"], "c-one");
    assert_eq!(web["deepseekApiKey"], f.token(ClientId::Dsh).as_str());
    assert_eq!(f.info().file, PiNodeState::Managed);
    // Nothing changed outside: nothing to write again.
    let none = f.edit(ClientId::Pi, rewrite_all()).err().unwrap();
    assert_eq!(none.code, code::STATE);
    // What the key held before it was first written comes back.
    f.pi.stop().await.unwrap();
    assert_eq!(f.web(), Some(json!({"openaiSearchModel": "user-model"})));
    // A key changed outside stays as it is as the gateway stops; the rest
    // goes back.
    f.start().await;
    let mut web = f.web().unwrap();
    web["openaiSearchModel"] = "mine".into();
    f.put(&web);
    f.pi.stop().await.unwrap();
    assert_eq!(f.web(), Some(json!({"openaiSearchModel": "mine"})));
    assert_eq!(f.kept(), None);
}

#[tokio::test]
async fn writing_again_writes_over_what_was_confirmed_alone_as_it_was_read() {
    let f = fixture().await;
    f.start().await;
    f.link(ClientId::Codex, true).await.unwrap();
    f.search(true, json!({})).unwrap();
    let models = f.home(ClientId::Pi).join("models.json");
    let change = |name: &str, key: &str| {
        let mut doc: Value =
            serde_json::from_str(&std::fs::read_to_string(&models).unwrap()).unwrap();
        doc["providers"][name]["apiKey"] = key.into();
        std::fs::write(&models, doc.to_string()).unwrap();
    };
    let info = || f.pi.view().pi.unwrap();
    let rewrite = |nodes: &[&str], models: Option<String>, web: Option<String>| {
        f.edit(
            ClientId::Pi,
            Edit::RewritePiNode {
                nodes: Some(nodes.iter().map(|name| (*name).to_owned()).collect()),
                models,
                web,
            },
        )
    };
    let refused = |result: Result<View>| {
        let error = result.err().unwrap();
        assert_eq!(error.code, code::CONFLICT, "{}", error.message);
    };
    // Codex's node is confirmed; pi's own is changed meanwhile.
    change("vela-codex", "fixture-mine");
    let seen = info().models_revision;
    assert!(seen.is_some());
    change(NODE, "fixture-mine");
    let before = std::fs::read_to_string(&models).unwrap();
    refused(rewrite(&["vela-codex"], seen, None));
    assert_eq!(std::fs::read_to_string(&models).unwrap(), before);
    // Both confirmed, and the file changed again since.
    let seen = info().models_revision;
    change("vela-codex", "fixture-mine-again");
    refused(rewrite(&[NODE, "vela-codex"], seen, None));
    // As read: both written again, web-search.json as it was.
    let web = f.text();
    let seen = info().models_revision;
    rewrite(&[NODE, "vela-codex"], seen, None).unwrap();
    let pi = info();
    assert_eq!(pi.node, PiNodeState::Managed);
    assert!(pi
        .links
        .iter()
        .all(|link| link.node != PiNodeState::Modified));
    assert_eq!(f.text(), web);

    // web-search.json confirmed; pi's node changed meanwhile.
    let mut doc = f.web().unwrap();
    doc["openaiSearchModel"] = "mine".into();
    f.put(&doc);
    let seen = info().web.unwrap().revision;
    assert!(seen.is_some());
    change(NODE, "fixture-mine");
    refused(rewrite(&[], None, seen));
    assert_eq!(f.web(), Some(doc.clone()));
    // The node alone confirmed, while web-search.json is held too.
    let pi = info();
    refused(rewrite(&[NODE], pi.models_revision.clone(), None));
    // Both, as read.
    rewrite(&[NODE], pi.models_revision, pi.web.unwrap().revision).unwrap();
    assert_eq!(f.web().unwrap()["openaiSearchModel"], "c-one");
    assert_eq!(info().node, PiNodeState::Managed);
    assert_eq!(f.info().file, PiNodeState::Managed);
    // A page before what was confirmed was sent writes every one over.
    change("vela-codex", "fixture-mine");
    f.put(&doc);
    f.edit(ClientId::Pi, rewrite_all()).unwrap();
    assert_eq!(f.web().unwrap()["openaiSearchModel"], "c-one");
    assert!(info()
        .links
        .iter()
        .all(|link| link.node != PiNodeState::Modified));
    f.pi.stop().await.unwrap();
}

#[tokio::test]
async fn a_link_taken_back_while_keys_are_held_puts_its_own_back_and_leaves_what_was_changed() {
    let f = fixture().await;
    let user = json!({
        "deepseekBaseUrl": "https://deepseek.example.invalid",
        "searchRouting": {"providers": ["brave"]},
    });
    f.put(&user);
    f.start().await;
    f.link(ClientId::Codex, true).await.unwrap();
    f.link(ClientId::Dsh, true).await.unwrap();
    f.search(true, json!({})).unwrap();
    // Codex's model changed outside: the gateway writes no more.
    let mut web = f.web().unwrap();
    assert_eq!(web["deepseekApiKey"], f.token(ClientId::Dsh).as_str());
    web["openaiSearchModel"] = "mine".into();
    f.put(&web);
    assert_eq!(f.info().file, PiNodeState::Modified);
    // DSH taken back: its keys go back as they were, and the routing goes
    // on without it; what was changed stays, and so does Codex's.
    f.link(ClientId::Dsh, false).await.unwrap();
    let web = f.web().unwrap();
    assert_eq!(web["deepseekBaseUrl"], "https://deepseek.example.invalid");
    assert!(web.get("deepseekApiKey").is_none());
    assert_eq!(
        web["searchRouting"]["providers"],
        json!(["openai", "brave"])
    );
    assert_eq!(web["openaiSearchModel"], "mine");
    assert_eq!(web["openaiApiKey"], f.token(ClientId::Codex).as_str());
    assert_eq!(f.token(ClientId::Dsh), "");
    let kept = f.kept().unwrap();
    assert!(!kept.holds(Backend::Deepseek) && kept.holds(Backend::Openai));
    assert!(kept.keys.keys().all(|key| !key.starts_with("deepseek")));
    assert_eq!(f.info().file, PiNodeState::Modified);
    // Stopped: the rest goes back, what was changed stays.
    f.pi.stop().await.unwrap();
    let mut back = user.clone();
    back["openaiSearchModel"] = "mine".into();
    assert_eq!(f.web(), Some(back));

    // Changed outside was a key of the provider taken back alone: that key
    // stays, the rest of it goes back, and the gateway writes on.
    let f = fixture().await;
    f.put(&user);
    f.start().await;
    f.link(ClientId::Codex, true).await.unwrap();
    f.link(ClientId::Dsh, true).await.unwrap();
    f.search(true, json!({})).unwrap();
    let mut web = f.web().unwrap();
    web["deepseekApiKey"] = "fixture-mine".into();
    f.put(&web);
    f.link(ClientId::Dsh, false).await.unwrap();
    let web = f.web().unwrap();
    assert_eq!(web["deepseekBaseUrl"], "https://deepseek.example.invalid");
    assert_eq!(web["deepseekApiKey"], "fixture-mine");
    assert_eq!(
        web["searchRouting"]["providers"],
        json!(["openai", "brave"])
    );
    assert_eq!(f.info().file, PiNodeState::Managed);
    f.search(true, json!({"openai": "c-two"})).unwrap();
    assert_eq!(f.web().unwrap()["openaiSearchModel"], "c-two");
    f.pi.stop().await.unwrap();
}

#[tokio::test]
async fn a_change_cut_off_is_finished_as_vela_opens_and_not_with_a_key_taken_back() {
    // Cut off as the gateway starts, once `models.json` is written.
    let f = fixture().await;
    f.link(ClientId::Codex, true).await.unwrap();
    f.search(true, json!({})).unwrap();
    CUT.set(Some(1));
    let started =
        f.pi.start(&f.pi.view().revision, &f.home(ClientId::Pi))
            .await;
    CUT.set(None);
    assert_eq!(started.err().unwrap().message, "fixture: cut off");
    assert_eq!(f.text(), None);
    let pending = f.pi.0.inner.lock().store.pi.pending.clone().unwrap();
    let name = f.path().to_string_lossy().into_owned();
    assert!(
        pending.files.contains_key(&name),
        "{:?}",
        pending.files.keys()
    );
    let again = reopen(&f);
    let kept = again.0.inner.lock().store.clone();
    assert_eq!(kept.pi.pending, None);
    assert!(kept.pi_web.on);
    assert_eq!(
        f.web().unwrap()["openaiApiKey"],
        f.token(ClientId::Codex).as_str()
    );
    assert!(kept.pi.web.unwrap().holds(Backend::Openai));

    // Cut off as a link is written, which takes the link and its key back
    // with it: what waits for the file is not written.
    let f = fixture().await;
    f.start().await;
    f.search(true, json!({})).unwrap();
    assert_eq!(f.text(), None);
    CUT.set(Some(1));
    let linked = f.link(ClientId::Codex, true).await;
    CUT.set(None);
    assert_eq!(linked.err().unwrap().message, "fixture: cut off");
    assert_eq!(f.token(ClientId::Codex), "");
    let pending = f.pi.0.inner.lock().store.pi.pending.clone().unwrap();
    assert!(pending
        .files
        .contains_key(&f.path().to_string_lossy().into_owned()));
    let again = reopen(&f);
    let kept = again.0.inner.lock().store.pi.clone();
    assert_eq!(kept.pending, None);
    assert_eq!(kept.web, None);
    assert_eq!(f.text(), None);
}

#[tokio::test]
async fn variables_that_take_the_place_of_what_is_written_are_told() {
    let f = fixture().await;
    std::fs::write(
        f.user().join(".zshrc"),
        "export OPENAI_API_KEY=fixture\n# export DEEPSEEK_API_KEY=fixture\nexport XDG_CONFIG_HOME=\"$HOME/.config\"\n",
    )
    .unwrap();
    std::fs::create_dir_all(f.user().join(".config/fish")).unwrap();
    std::fs::write(
        f.user().join(".config/fish/config.fish"),
        "set -gx XAI_API_KEY fixture\nset -g PI_DEEPSEEK_BASE_URL fixture\n",
    )
    .unwrap();
    SEEN.with(|seen| {
        *seen.borrow_mut() = Seen {
            vars: BTreeMap::from([(
                "GOOGLE_GEMINI_BASE_URL".into(),
                "https://example.invalid".into(),
            )]),
            home: Some(f.user()),
        }
    });
    f.start().await;
    for client in f.linkable() {
        f.link(client, true).await.unwrap();
    }
    // Not told until asked for.
    assert!(f.info().backends.iter().all(|b| b.overrides.is_empty()));
    f.search(true, json!({})).unwrap();
    let info = f.info();
    SEEN.with(|seen| *seen.borrow_mut() = Seen::default());
    // pi's own directory is the one it looks in by itself, and pi-web-access
    // looks there too, unless the shell's `XDG_CONFIG_HOME` points it away.
    assert_eq!(
        info.path,
        "~/.pi/agent/web-search.json".replace('/', std::path::MAIN_SEPARATOR_STR)
    );
    let shell: &[&str] = if cfg!(windows) {
        &[]
    } else {
        &["XDG_CONFIG_HOME"]
    };
    assert_eq!(info.path_overrides, shell);
    assert!(f.text().is_some());
    let overrides = |backend| {
        info.backends
            .iter()
            .find(|b| b.backend == backend)
            .unwrap()
            .overrides
            .clone()
    };
    if cfg!(windows) {
        assert!(overrides(Backend::Openai).is_empty());
    } else {
        assert_eq!(overrides(Backend::Openai), ["OPENAI_API_KEY"]);
        assert_eq!(overrides(Backend::Xai), ["XAI_API_KEY"]);
    }
    assert!(overrides(Backend::Deepseek).is_empty());
    if f.linkable().contains(&ClientId::Agy) {
        assert_eq!(overrides(Backend::Gemini), ["GOOGLE_GEMINI_BASE_URL"]);
    }
    f.pi.stop().await.unwrap();
}

#[tokio::test]
async fn without_pi_web_access_there_is_nothing_to_send_through_the_gateway() {
    let f = fixture().await;
    std::fs::remove_dir_all(f.home(ClientId::Pi).join("npm")).unwrap();
    f.start().await;
    f.link(ClientId::Codex, true).await.unwrap();
    assert_eq!(f.pi.view().pi.unwrap().web, None);
    let refused = f.search(true, json!({})).err().unwrap();
    assert_eq!(refused.code, code::STATE);
    assert!(!f.pi.0.inner.lock().store.pi_web.on);
    assert_eq!(f.text(), None);
    // Named among pi's packages, it is there.
    std::fs::write(
        f.home(ClientId::Pi).join("settings.json"),
        "{\n  \"packages\": [\"npm:pi-web-access@0.48.0\"]\n}\n",
    )
    .unwrap();
    assert!(f.pi.view().pi.unwrap().web.is_some());
    f.search(true, json!({})).unwrap();
    assert!(f.web().unwrap().get("openaiApiKey").is_some());
    f.pi.stop().await.unwrap();
}

#[tokio::test]
async fn providers_pi_web_access_is_not_let_use_are_left_out() {
    let f = fixture().await;
    f.put(&json!({"webSearch": {"allowedProviders": ["openai", "brave"]}}));
    f.start().await;
    f.link(ClientId::Codex, true).await.unwrap();
    f.link(ClientId::Grok, true).await.unwrap();
    f.search(true, json!({})).unwrap();
    let web = f.web().unwrap();
    assert!(web.get("openaiApiKey").is_some());
    assert!(web.get("xaiApiKey").is_none());
    assert_eq!(web["searchRouting"]["providers"], json!(["openai"]));
    let grok = f.backend(Backend::Xai);
    assert!(!grok.written);
    assert_eq!(
        grok.skipped.as_deref(),
        Some("webSearch.allowedProviders 未包含 xai")
    );
    f.pi.stop().await.unwrap();
    assert_eq!(
        f.web(),
        Some(json!({"webSearch": {"allowedProviders": ["openai", "brave"]}}))
    );
}

#[test]
fn the_routing_puts_the_gateway_s_providers_first_and_keeps_the_user_s() {
    let base = json!({
        "providers": ["Brave", " OpenAI ", "brave", 3],
        "fallbackOn": ["quota", "domain-miss", "off-topic"],
        "timeoutMs": 5000,
        "useCurrentModel": true,
    });
    let out = routing(Some(base), &["deepseek", "openai"]);
    assert_eq!(
        out,
        json!({
            "providers": ["deepseek", "openai", "Brave"],
            "fallbackOn": ["transient", "quota", "network", "empty", "invalid-response", "unsupported", "domain-miss"],
            "timeoutMs": 5000,
            "useCurrentModel": false,
        })
    );
    // With a judge to tell, off-topic answers go on too.
    let judged =
        json!({"providers": ["exa"], "fallbackOn": ["off-topic"], "offTopicModel": "fixture"});
    let out = routing(Some(judged), &["xai"]);
    assert_eq!(out["providers"], json!(["xai", "exa"]));
    assert_eq!(
        out["fallbackOn"].as_array().unwrap().last().unwrap(),
        "off-topic"
    );
    // None, or not an object: the gateway's alone.
    assert_eq!(
        routing(Some(json!("auto")), &["gemini"])["providers"],
        json!(["gemini"])
    );
}

#[test]
fn a_key_reads_back_as_pi_web_access_resolves_it() {
    // pi-web-access's own reading of a key that names no variable.
    let resolved = |config: &str| -> Option<String> {
        if config.starts_with("$$") || config.starts_with("$!") {
            return Some(config[1..].to_owned());
        }
        (!config.starts_with(['!', '$'])).then(|| config.to_owned())
    };
    for token in [
        "gs_fixture",
        "$HOME",
        "${HOME}",
        "!echo",
        "$!x",
        "$$",
        "a$b",
    ] {
        assert_eq!(
            resolved(&written_key(token)).as_deref(),
            Some(token),
            "{token}"
        );
    }
    assert_eq!(written_key("gs_fixture"), "gs_fixture");
}

#[test]
fn the_file_is_where_pi_web_access_looks_for_it() {
    let temp = tempfile::tempdir().unwrap();
    let user = temp.path().join("user");
    let agent = user.join(".pi/agent");
    let legacy = user.join(".pi");
    let xdg = temp.path().join("xdg");
    std::fs::create_dir_all(&agent).unwrap();
    let seen = |vars: &[(&str, &Path)]| Seen {
        vars: vars
            .iter()
            .map(|(name, value)| ((*name).to_owned(), value.to_string_lossy().into_owned()))
            .collect(),
        home: Some(user.clone()),
    };
    // pi's own directory, where none of the others holds the file.
    assert_eq!(web_path(&agent, &seen(&[])), agent.join(FILE));
    // Another directory of pi's is the one pi-web-access is pointed at too.
    let other = temp.path().join("other");
    assert_eq!(web_path(&other, &seen(&[])), other.join(FILE));
    assert_eq!(
        web_path(&agent, &seen(&[("PI_CODING_AGENT_DIR", &agent)])),
        agent.join(FILE)
    );
    // Under `XDG_CONFIG_HOME`, unless only `~/.pi` holds it.
    assert_eq!(
        web_path(&agent, &seen(&[("XDG_CONFIG_HOME", &xdg)])),
        xdg.join("pi").join(FILE)
    );
    std::fs::write(legacy.join(FILE), "{}").unwrap();
    assert_eq!(web_path(&agent, &seen(&[])), legacy.join(FILE));
    assert_eq!(
        web_path(&agent, &seen(&[("XDG_CONFIG_HOME", &xdg)])),
        legacy.join(FILE)
    );
    std::fs::create_dir_all(xdg.join("pi")).unwrap();
    std::fs::write(xdg.join("pi").join(FILE), "{}").unwrap();
    assert_eq!(
        web_path(&agent, &seen(&[("XDG_CONFIG_HOME", &xdg)])),
        xdg.join("pi").join(FILE)
    );
    std::fs::write(agent.join(FILE), "{}").unwrap();
    assert_eq!(web_path(&agent, &seen(&[])), agent.join(FILE));
    // With no home known, pi's own directory.
    assert_eq!(web_path(&agent, &Seen::default()), agent.join(FILE));
}

#[test]
fn a_shell_startup_file_s_exports_are_read_by_name_alone() {
    let names = exported(
        "export OPENAI_API_KEY=x\n  export -n FOO=1 XAI_API_KEY\nDEEPSEEK_API_KEY=x\n# export GEMINI_API_KEY=x\nset -gx GOOGLE_GEMINI_BASE_URL x\nset -g PI_DEEPSEEK_BASE_URL x\nset --export XDG_CONFIG_HOME x\nexport UNRELATED=1\n",
    );
    assert_eq!(
        names.into_iter().collect::<Vec<_>>(),
        [
            "GOOGLE_GEMINI_BASE_URL",
            "OPENAI_API_KEY",
            "XAI_API_KEY",
            "XDG_CONFIG_HOME"
        ]
    );
}

#[test]
fn the_plan_keeps_what_keys_held_before_and_puts_back_only_what_still_stands() {
    let path = Path::new("/fixture/web-search.json");
    let values =
        |model: &str| Backend::Openai.values("http://127.0.0.1:1", "gs_fixture", Some(model));
    let doc = parse(Some("{\"openaiSearchModel\": \"user-model\"}")).unwrap();
    let first = plan(
        &doc,
        true,
        path,
        None,
        &[(Backend::Openai, values("m-one"))],
        Mode::Sync,
    );
    let record = first.record.clone().unwrap();
    assert!(!record.made);
    assert_eq!(
        record.keys["openaiSearchModel"].before.as_deref(),
        Some("\"user-model\"")
    );
    let Some(FileEdit::Web { keys, made }) = &first.edit else {
        panic!("{first:?}");
    };
    let text = apply(keys, *made, Some("{\"openaiSearchModel\": \"user-model\"}"))
        .unwrap()
        .unwrap();
    let doc = parse(Some(&text)).unwrap();
    // Written as it is to be: nothing to do.
    let same = plan(
        &doc,
        true,
        path,
        Some(&record),
        &[(Backend::Openai, values("m-one"))],
        Mode::Sync,
    );
    assert_eq!(same.edit, None);
    assert_eq!(same.record.as_ref(), Some(&record));
    // Another model keeps what the key held before the first.
    let next = plan(
        &doc,
        true,
        path,
        Some(&record),
        &[(Backend::Openai, values("m-two"))],
        Mode::Sync,
    );
    assert_eq!(
        next.record.unwrap().keys["openaiSearchModel"]
            .before
            .as_deref(),
        Some("\"user-model\"")
    );
    // A key gone as the gateway starts is written again, not held.
    let gone = parse(Some("{}")).unwrap();
    let start = plan(
        &gone,
        true,
        path,
        Some(&record),
        &[(Backend::Openai, values("m-one"))],
        Mode::Start,
    );
    assert!(!start.held && start.edit.is_some());
    let sync = plan(
        &gone,
        true,
        path,
        Some(&record),
        &[(Backend::Openai, values("m-one"))],
        Mode::Sync,
    );
    assert!(sync.held && sync.edit.is_none());
    // Nothing wished: a key changed outside stays as it is, the rest goes
    // back to what it held before.
    let mut changed: Value = serde_json::from_str(&text).unwrap();
    changed["openaiSearchModel"] = "mine".into();
    let changed = parse(Some(&changed.to_string())).unwrap();
    let back = plan(&changed, true, path, Some(&record), &[], Mode::Sync);
    assert_eq!(back.record, None);
    let Some(FileEdit::Web { keys, .. }) = back.edit else {
        panic!("nothing put back");
    };
    let mut names: Vec<_> = keys.iter().map(|(key, _)| key.as_str()).collect();
    names.sort_unstable();
    assert_eq!(
        names,
        [
            "openaiApiKey",
            "openaiResponsesUrl",
            "openaiSearchProviders",
            "searchRouting"
        ]
    );
    assert!(keys.iter().all(|(_, value)| value.is_none()));
    assert_eq!(
        origin("http://127.0.0.1:18000/v1beta"),
        "http://127.0.0.1:18000"
    );
    assert_eq!(origin("http://127.0.0.1:18000"), "http://127.0.0.1:18000");
}
