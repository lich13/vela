use super::*;
use crate::gateway::model_list::{Custom, Operation};
use provider_protocol::Protocol;
use serde_json::json;

struct Fixture {
    temp: tempfile::TempDir,
    root: Gateway,
    pi: Gateway,
    home: PathBuf,
}
impl Fixture {
    fn edit(&self, edit: Value) -> Result<View> {
        let edit: Edit = serde_json::from_value(edit).unwrap();
        self.pi.edit(edit, &self.pi.view().revision, &self.home)
    }
    /// A provider of `protocol` that serves `models`; answers its id.
    fn add(&self, name: &str, protocol: &str, models: &[&str]) -> String {
        let view = self
            .edit(json!({
                "op": "savePiProvider",
                "name": name,
                "baseUrl": format!("https://{name}.example.invalid/v1"),
                "token": "fixture-upstream",
                "protocol": protocol,
            }))
            .unwrap();
        let id = view.providers.last().unwrap().id.clone();
        self.edit(json!({"op": "modelsProvider", "id": id, "allowedModels": models}))
            .unwrap();
        id
    }
    async fn start(&self) -> Result<View> {
        let view = self.pi.start(&self.pi.view().revision, &self.home).await;
        // What the edits before queued is done with.
        self.pi.sync_catalog().await.unwrap();
        view
    }
    fn info(&self) -> PiGatewayInfo {
        self.pi.view().pi.unwrap()
    }
    fn file(&self, name: &str) -> Option<String> {
        std::fs::read_to_string(self.home.join(name)).ok()
    }
    fn write(&self, name: &str, text: &str) {
        std::fs::write(self.home.join(name), text).unwrap();
    }
    fn port(&self) -> u16 {
        self.pi.view().listener.port
    }
    fn token(&self) -> String {
        self.pi.0.inner.lock().store.local_token.clone()
    }
    /// The node found in `models.json`.
    fn node(&self) -> Option<Value> {
        self.node_of(NODE)
    }
    /// The node `name` found in `models.json`.
    fn node_of(&self, name: &str) -> Option<Value> {
        Models::parse(&self.file(MODELS_FILE)?)
            .unwrap()
            .node(name)
            .cloned()
    }
    fn settings(&self) -> Value {
        serde_json::from_str(&self.file(SETTINGS_FILE).unwrap()).unwrap()
    }
}

async fn fixture() -> Fixture {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().join("pi-home");
    std::fs::create_dir_all(&home).unwrap();
    let root = Gateway::new(temp.path().join("data")).unwrap();
    let pi = root.pi_companion(temp.path().join("data/pi")).unwrap();
    let free = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = free.local_addr().unwrap().port();
    drop(free);
    root.set_listener_port(port, &root.listener_view().revision)
        .unwrap();
    Fixture {
        temp,
        root,
        pi,
        home,
    }
}

const COMMENTED: &str = "{\r\n  // mine\r\n  \"providers\": {\r\n    \"own\": {\"baseUrl\": \"https://own.example.invalid//v1\", \"api\": \"openai-completions\", \"apiKey\": \"fixture-own\", \"models\": [{\"id\": \"own-model\",},],}, // trailing\r\n  },\r\n}\r\n";

#[tokio::test]
async fn the_node_comes_with_the_gateway_and_goes_with_it_leaving_every_other_byte() {
    let f = fixture().await;
    // A new gateway of pi's sends to the whole queue.
    assert_eq!(f.pi.view().mode, "auto");
    f.add("resp", "responses", &["m-resp", "shared"]);
    f.add("msg", "messages", &["m-msg", "shared"]);
    f.add("gem", "gemini_native", &["m-gem"]);
    f.write(MODELS_FILE, COMMENTED);
    let view = f.start().await.unwrap();
    assert!(view.running);
    let port = f.port();
    let token = f.token();
    let model = |id: &str, api: &str, base: &str| json!({"id": id, "api": api, "baseUrl": format!("http://127.0.0.1:{port}{base}"), "input": ["text"]});
    assert_eq!(
        f.node().unwrap(),
        json!({
            "name": "Vela",
            "baseUrl": format!("http://127.0.0.1:{port}/v1"),
            "api": "openai-completions",
            "apiKey": token,
            "compat": {"sendSessionAffinityHeaders": true},
            "models": [
                model("m-resp", "openai-responses", "/v1"),
                // Of two protocols, the one of the first in the queue.
                model("shared", "openai-responses", "/v1"),
                model("m-msg", "anthropic-messages", ""),
                model("m-gem", "google-generative-ai", "/v1beta"),
            ],
        })
    );
    let written = f.file(MODELS_FILE).unwrap();
    assert!(written.contains("\r\n      \"name\": \"Vela\",\r\n"));
    // pi reads it as it reads the file: comments and trailing commas aside.
    let (blanked, blocks) = document::blank(&written);
    assert!(!blocks);
    let read: Value = serde_json::from_str(&blanked).unwrap();
    assert_eq!(read["providers"]["own"]["models"][0]["id"], "own-model");
    let info = f.info();
    assert_eq!(info.node, PiNodeState::Managed);
    assert!(!info.block_comments && !info.auth_conflict);
    assert_eq!(
        info.models
            .iter()
            .map(|m| (m.id.as_str(), m.protocol))
            .collect::<Vec<_>>(),
        [
            ("m-resp", Protocol::Responses),
            ("shared", Protocol::Responses),
            ("m-msg", Protocol::Messages),
            ("m-gem", Protocol::GeminiNative),
        ]
    );
    // A change of the queue reaches the node; the same node is not written again.
    let ids: Vec<String> = f.pi.view().providers.iter().map(|p| p.id.clone()).collect();
    f.edit(json!({"op": "reorder", "ids": [ids[1].clone(), ids[0].clone(), ids[2].clone()]}))
        .unwrap();
    assert!(f.pi.sync_catalog().await.unwrap());
    assert_eq!(f.node().unwrap()["models"][1]["api"], "anthropic-messages");
    assert!(!f.pi.sync_catalog().await.unwrap());
    // Off, the file is as it was, byte for byte.
    let view = f.pi.stop().await.unwrap();
    assert_eq!(view.error, None);
    assert_eq!(f.file(MODELS_FILE).unwrap(), COMMENTED);
    assert_eq!(f.info().node, PiNodeState::Absent);
    assert!(f.pi.0.inner.lock().store.pi.nodes.is_empty());
}

#[tokio::test]
async fn a_file_the_gateway_made_goes_once_nothing_else_is_in_it() {
    let f = fixture().await;
    f.add("resp", "responses", &["m-resp"]);
    f.start().await.unwrap();
    assert!(f
        .file(MODELS_FILE)
        .unwrap()
        .starts_with("{\n  \"providers\": {\n    \"vela\": {"));
    f.pi.stop().await.unwrap();
    assert_eq!(f.file(MODELS_FILE), None);
    // What the user added beside it keeps the file.
    f.start().await.unwrap();
    let made = f.file(MODELS_FILE).unwrap();
    f.write(MODELS_FILE, &made.replacen("{\n", "{\n  // mine\n", 1));
    f.pi.stop().await.unwrap();
    assert_eq!(
        f.file(MODELS_FILE).unwrap(),
        "{\n  // mine\n  \"providers\": {\n  }\n}\n"
    );
}

#[tokio::test]
async fn someone_else_s_node_or_login_keeps_the_gateway_off() {
    let f = fixture().await;
    f.add("resp", "responses", &["m-resp"]);
    let foreign = "{\"providers\": {\"vela\": {\"baseUrl\": \"https://x.example.invalid\"}}}";
    f.write(MODELS_FILE, foreign);
    assert_eq!(f.info().node, PiNodeState::Foreign);
    let error = f.start().await.err().unwrap();
    assert_eq!(error.code, code::CONFLICT);
    assert!(error.message.contains("vela 节点"));
    assert!(!f.pi.view().running);
    assert_eq!(f.file(MODELS_FILE).unwrap(), foreign);
    std::fs::remove_file(f.home.join(MODELS_FILE)).unwrap();
    // A login named `vela` would take the node's place.
    f.write(
        AUTH_FILE,
        "{\"vela\": {\"type\": \"api_key\", \"key\": \"fixture-key\"}}",
    );
    assert!(f.info().auth_conflict);
    let error = f.start().await.err().unwrap();
    assert_eq!(error.code, code::CONFLICT);
    assert!(error.message.contains("auth.json"));
    assert_eq!(f.file(MODELS_FILE), None);
    f.write(
        AUTH_FILE,
        "{\"anthropic\": {\"type\": \"api_key\", \"key\": \"fixture-key\"}}",
    );
    f.start().await.unwrap();
    assert!(!f.info().auth_conflict);
    // One made while the gateway runs is told.
    f.write(
        AUTH_FILE,
        "{\"vela\": {\"type\": \"api_key\", \"key\": \"fixture-key\"}}",
    );
    assert!(f.info().auth_conflict);
    // A file that cannot be read is never written.
    f.pi.stop().await.unwrap();
    std::fs::remove_file(f.home.join(AUTH_FILE)).unwrap();
    f.write(MODELS_FILE, "{\"providers\": {");
    let error = f.start().await.err().unwrap();
    assert_eq!(error.code, code::CONFIG);
    assert_eq!(f.file(MODELS_FILE).unwrap(), "{\"providers\": {");
    assert!(f.pi.view().config_warning.is_some());
}

#[tokio::test]
async fn a_node_changed_outside_is_left_until_the_user_has_it_written_again() {
    let f = fixture().await;
    f.add("resp", "responses", &["m-resp"]);
    f.start().await.unwrap();
    // Not to be written again while it stands as written.
    let error = f.edit(json!({"op": "rewritePiNode"})).err().unwrap();
    assert_eq!(error.code, code::STATE);
    let changed = f
        .file(MODELS_FILE)
        .unwrap()
        .replace("\"name\": \"Vela\"", "\"name\": \"Mine\"");
    f.write(MODELS_FILE, &changed);
    assert_eq!(f.info().node, PiNodeState::Modified);
    f.add("msg", "messages", &["m-msg"]);
    assert!(!f.pi.sync_catalog().await.unwrap());
    assert_eq!(f.file(MODELS_FILE).unwrap(), changed);
    // Taken out by hand is changed too.
    std::fs::remove_file(f.home.join(MODELS_FILE)).unwrap();
    assert_eq!(f.info().node, PiNodeState::Modified);
    f.write(MODELS_FILE, &changed);
    let view = f.edit(json!({"op": "rewritePiNode"})).unwrap();
    assert_eq!(view.pi.unwrap().node, PiNodeState::Managed);
    assert_eq!(f.node().unwrap()["name"], "Vela");
    assert_eq!(f.node().unwrap()["models"][1]["id"], "m-msg");
    // Changed again and the gateway turned off: the node stays, no more the gateway's.
    f.write(MODELS_FILE, &changed);
    f.pi.stop().await.unwrap();
    assert_eq!(f.file(MODELS_FILE).unwrap(), changed);
    assert_eq!(f.info().node, PiNodeState::Foreign);
}

#[tokio::test]
async fn a_node_taken_out_while_the_gateway_runs_stays_out_when_the_models_change() {
    let f = fixture().await;
    f.add("resp", "responses", &["m-resp"]);
    f.write(MODELS_FILE, COMMENTED);
    f.start().await.unwrap();
    assert_eq!(f.info().node, PiNodeState::Managed);
    // Taken out by hand: the file is as it was before the gateway.
    f.write(MODELS_FILE, COMMENTED);
    assert_eq!(f.info().node, PiNodeState::Modified);
    // A change of the queue that would change the node does not put it back.
    f.add("msg", "messages", &["m-msg"]);
    assert!(!f.pi.sync_catalog().await.unwrap());
    assert_eq!(f.file(MODELS_FILE).unwrap(), COMMENTED);
    assert_eq!(f.info().node, PiNodeState::Modified);
    // Only the user has it written again.
    let view = f.edit(json!({"op": "rewritePiNode"})).unwrap();
    assert_eq!(view.pi.unwrap().node, PiNodeState::Managed);
    assert_eq!(f.node().unwrap()["models"][1]["id"], "m-msg");
}

#[tokio::test]
async fn a_node_gone_while_vela_was_away_is_written_again_as_the_gateway_starts() {
    let f = fixture().await;
    f.add("resp", "responses", &["m-resp"]);
    f.write(MODELS_FILE, COMMENTED);
    f.start().await.unwrap();
    // What the store holds while the gateway runs, as a Vela that went
    // without turning it off leaves it.
    let kept = f.pi.0.inner.lock().store.pi.clone();
    assert!(kept.nodes.contains_key(NODE));
    f.pi.stop().await.unwrap();
    assert_eq!(f.file(MODELS_FILE).unwrap(), COMMENTED);
    {
        let mut s = f.pi.0.inner.lock();
        f.pi.save_pi(&mut s, kept).unwrap();
    }
    // The file no longer holds the node the store names: starting writes it.
    assert_eq!(f.info().node, PiNodeState::Absent);
    f.start().await.unwrap();
    assert_eq!(f.info().node, PiNodeState::Managed);
    assert_eq!(f.node().unwrap()["apiKey"], f.token());
    assert_eq!(f.node().unwrap()["models"][0]["id"], "m-resp");
}

/// Has `text` written into `models.json` once the next change of pi's files
/// has read them.
fn meanwhile(f: &Fixture, text: &str) {
    let (path, text) = (f.home.join(MODELS_FILE), text.to_owned());
    MEANWHILE.set(Some(Box::new(move || std::fs::write(path, text).unwrap())));
}

#[tokio::test]
async fn a_node_changed_after_it_was_found_as_written_is_neither_taken_out_nor_written_over() {
    let f = fixture().await;
    f.add("resp", "responses", &["m-one"]);
    f.start().await.unwrap();
    let written = f.file(MODELS_FILE).unwrap();
    let mine = written.replace("\"name\": \"Vela\"", "\"name\": \"Mine\"");
    // Turning off finds the node as written; the user's change comes before
    // it is taken out. The gateway stops all the same.
    meanwhile(&f, &mine);
    let view = f.pi.stop().await.unwrap();
    assert!(!view.running);
    assert_eq!(view.error, Some(changed().message));
    assert_eq!(f.file(MODELS_FILE).unwrap(), mine);
    assert_eq!(f.pi.0.inner.lock().store.pi.pending, None);
    // A change of the queue finds it as written; the user's comes before
    // it is written again.
    f.write(MODELS_FILE, &written);
    f.start().await.unwrap();
    f.add("msg", "messages", &["m-msg"]);
    meanwhile(&f, &mine);
    let error = f.pi.sync_catalog().await.err().unwrap();
    assert_eq!(error.code, code::CONFLICT);
    assert_eq!(f.file(MODELS_FILE).unwrap(), mine);
    assert_eq!(f.pi.0.inner.lock().store.pi.pending, None);
    assert_eq!(f.info().node, PiNodeState::Modified);
}

#[tokio::test]
async fn a_block_comment_is_told_and_the_node_written_all_the_same() {
    let f = fixture().await;
    f.add("resp", "responses", &["m-resp"]);
    let raw = "{\n  /* pi reads none of this */\n  \"providers\": {}\n}\n";
    f.write(MODELS_FILE, raw);
    assert!(f.info().block_comments);
    f.start().await.unwrap();
    let info = f.info();
    assert!(info.block_comments);
    assert_eq!(info.node, PiNodeState::Managed);
    f.pi.stop().await.unwrap();
    assert_eq!(
        f.file(MODELS_FILE).unwrap(),
        "{\n  /* pi reads none of this */\n  \"providers\": {\n  }\n}\n"
    );
}

#[tokio::test]
async fn the_models_are_those_requests_may_go_to() {
    let f = fixture().await;
    let resp = f.add("resp", "responses", &["m-resp", "shared"]);
    let msg = f.add("msg", "messages", &["m-msg", "shared"]);
    let chat = f.add("chat", "chat_completions", &["m-chat"]);
    f.edit(json!({"op": "queueProvider", "id": chat, "queued": false}))
        .unwrap();
    for id in ["typed", "m-chat"] {
        f.pi.edit_model_list(Operation::Add, id, None, Custom::default())
            .unwrap();
    }
    let ids = |models: Vec<nodes::Model>| {
        models
            .into_iter()
            .map(|m| (m.id, m.api))
            .collect::<Vec<_>>()
    };
    let pair = |id: &str, api: &str| (id.to_owned(), api.to_owned());
    // Automatic: the queue. A typed model goes by the first that allows it;
    // `m-chat` by none in the queue.
    assert_eq!(
        ids(f.pi.pi_models(1).unwrap()),
        [
            pair("m-resp", "openai-responses"),
            pair("shared", "openai-responses"),
            pair("m-msg", "anthropic-messages"),
        ]
    );
    f.edit(json!({"op": "modelsProvider", "id": msg, "allowedModels": null}))
        .unwrap();
    assert_eq!(
        ids(f.pi.pi_models(1).unwrap()).last().unwrap(),
        &pair("m-chat", "anthropic-messages")
    );
    // Manual: the one chosen, in the queue or not.
    f.edit(json!({"op": "mode", "mode": "manual"})).unwrap();
    f.edit(json!({"op": "select", "id": chat})).unwrap();
    assert_eq!(
        ids(f.pi.pi_models(1).unwrap()),
        [pair("m-chat", "openai-completions")]
    );
    f.edit(json!({"op": "select", "id": resp})).unwrap();
    assert_eq!(
        ids(f.pi.pi_models(1).unwrap()),
        [
            pair("m-resp", "openai-responses"),
            pair("shared", "openai-responses"),
        ]
    );
}

#[tokio::test]
async fn what_models_dev_and_the_user_tell_of_a_model_is_written() {
    let f = fixture().await;
    let usage = f.temp.path().join("usage-data");
    std::fs::create_dir_all(usage.join("usage")).unwrap();
    let index = json!({"schema": 1, "updated_at": 1, "providers": {"fixture": {"name": "Fixture", "models": {
        "m-full": {"reasoning": true, "limit": {"context": 200000, "output": 32000}, "input": ["text", "image", "pdf"],
            "cost": {"input": 1.25, "output": 10, "cache_read": 0.125, "cache_write": 1.5}},
        "m-part": {"reasoning": false, "limit": {"context": 64000}, "cost": {"input": 1, "output": 2, "cache_read": 0.5}}
    }}}});
    std::fs::write(usage.join("usage/models-dev-index.json"), index.to_string()).unwrap();
    f.pi.set_usage(crate::usage::Service::new(&usage));
    f.add("resp", "responses", &["m-full", "m-part", "m-none"]);
    f.pi.edit_model_list(
        Operation::Custom,
        "m-part",
        None,
        Custom {
            output: Some(8192),
            images: Some(true),
            ..Default::default()
        },
    )
    .unwrap();
    let models: Vec<Value> =
        f.pi.pi_models(1)
            .unwrap()
            .iter()
            .map(|m| serde_json::to_value(m).unwrap())
            .collect();
    assert_eq!(
        models[0],
        json!({"id": "m-full", "api": "openai-responses", "baseUrl": "http://127.0.0.1:1/v1",
            "contextWindow": 200000, "maxTokens": 32000, "reasoning": true, "input": ["text", "image"],
            "cost": {"input": 1.25, "output": 10, "cacheRead": 0.125, "cacheWrite": 1.5}})
    );
    // No cost without all four; the user's own values over models.dev's.
    assert_eq!(
        models[1],
        json!({"id": "m-part", "api": "openai-responses", "baseUrl": "http://127.0.0.1:1/v1",
            "contextWindow": 64000, "maxTokens": 8192, "reasoning": false, "input": ["text", "image"]})
    );
    assert_eq!(
        models[2],
        json!({"id": "m-none", "api": "openai-responses", "baseUrl": "http://127.0.0.1:1/v1", "input": ["text"]})
    );
    // Taken back out of the image.
    f.pi.edit_model_list(
        Operation::Custom,
        "m-full",
        None,
        Custom {
            images: Some(false),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(f.pi.pi_models(1).unwrap()[0].input, ["text"]);
    // Only pi's list keeps these two.
    f.root
        .edit_model_list(
            Operation::Custom,
            "m-full",
            None,
            Custom {
                output: Some(1),
                ..Default::default()
            },
        )
        .unwrap();
    assert!(f.root.0.model_list.snapshot().0.custom.is_empty());
}

const SETTINGS: &str = "{\n  \"theme\": \"dark\",\n  \"defaultProvider\": \"anthropic\",\n  \"defaultModel\": \"claude-fixture\",\n  \"enabledModels\": [\n    \"anthropic/*\"\n  ]\n}\n";

#[tokio::test]
async fn the_default_model_is_written_and_only_what_was_written_is_taken_back() {
    let f = fixture().await;
    f.add("resp", "responses", &["m-one", "m-two"]);
    f.write(SETTINGS_FILE, SETTINGS);
    // Only while the gateway runs, and only a model of the node.
    let error = f
        .edit(json!({"op": "setPiDefault", "model": "m-one"}))
        .err()
        .unwrap();
    assert_eq!(error.code, code::GATEWAY_STOPPED);
    f.start().await.unwrap();
    let error = f
        .edit(json!({"op": "setPiDefault", "model": "m-other"}))
        .err()
        .unwrap();
    assert_eq!(error.code, code::MODELS);
    let view = f
        .edit(json!({"op": "setPiDefault", "model": "m-one"}))
        .unwrap();
    assert_eq!(view.pi.unwrap().default_model.as_deref(), Some("m-one"));
    assert_eq!(
        f.file(SETTINGS_FILE).unwrap(),
        "{\n  \"theme\": \"dark\",\n  \"defaultProvider\": \"vela\",\n  \"defaultModel\": \"m-one\",\n  \"enabledModels\": [\n    \"anthropic/*\",\n    \"vela/*\"\n  ]\n}\n"
    );
    // Another model keeps what was there before the first.
    f.edit(json!({"op": "setPiDefault", "model": "m-two"}))
        .unwrap();
    assert_eq!(f.settings()["defaultModel"], "m-two");
    assert_eq!(
        f.settings()["enabledModels"],
        json!(["anthropic/*", "vela/*"])
    );
    f.edit(json!({"op": "setPiDefault", "model": null}))
        .unwrap();
    assert_eq!(f.file(SETTINGS_FILE).unwrap(), SETTINGS);
    assert_eq!(f.info().default_model, None);
    // Kept while the gateway is off, and written again as it starts.
    f.edit(json!({"op": "setPiDefault", "model": "m-one"}))
        .unwrap();
    f.pi.stop().await.unwrap();
    assert_eq!(f.file(SETTINGS_FILE).unwrap(), SETTINGS);
    assert_eq!(f.info().default_model.as_deref(), Some("m-one"));
    f.start().await.unwrap();
    assert_eq!(f.settings()["defaultModel"], "m-one");
    // Changed outside: told, and left as the user has it.
    let mut changed = f.settings();
    changed["defaultModel"] = "m-two".into();
    let changed = serde_json::to_string_pretty(&changed).unwrap();
    f.write(SETTINGS_FILE, &changed);
    assert!(f.info().default_modified);
    f.pi.stop().await.unwrap();
    assert_eq!(f.file(SETTINGS_FILE).unwrap(), changed);
    let info = f.info();
    assert_eq!(info.default_model, None);
    assert!(!info.default_modified);
}

#[tokio::test]
async fn a_scope_is_added_to_only_where_it_leaves_the_model_out() {
    let f = fixture().await;
    f.add("resp", "responses", &["m-one"]);
    f.start().await.unwrap();
    for (settings, after) in [
        // No list of the user's: none is made.
        ("{}", "{ \"defaultProvider\": \"vela\", \"defaultModel\": \"m-one\"}"),
        // An empty one scopes nothing.
        (
            "{\"enabledModels\": []}",
            "{\"enabledModels\": [], \"defaultProvider\": \"vela\", \"defaultModel\": \"m-one\"}",
        ),
        (
            "{\"enabledModels\": [\"VELA/*\"]}",
            "{\"enabledModels\": [\"VELA/*\"], \"defaultProvider\": \"vela\", \"defaultModel\": \"m-one\"}",
        ),
    ] {
        f.write(SETTINGS_FILE, settings);
        f.edit(json!({"op": "setPiDefault", "model": "m-one"})).unwrap();
        assert_eq!(f.file(SETTINGS_FILE).unwrap(), after);
        f.edit(json!({"op": "setPiDefault", "model": null})).unwrap();
        assert_eq!(f.file(SETTINGS_FILE).unwrap(), settings);
    }
    // A scope the user took `vela/*` out of is left as it is.
    f.write(SETTINGS_FILE, "{\"enabledModels\": [\"a/*\"]}");
    f.edit(json!({"op": "setPiDefault", "model": "m-one"}))
        .unwrap();
    let mut settings = f.settings();
    assert_eq!(settings["enabledModels"], json!(["a/*", "vela/*"]));
    settings["enabledModels"] = json!(["a/*", "b/*"]);
    f.write(SETTINGS_FILE, &settings.to_string());
    f.edit(json!({"op": "setPiDefault", "model": null}))
        .unwrap();
    assert_eq!(f.settings()["enabledModels"], json!(["a/*", "b/*"]));
    assert_eq!(f.settings().get("defaultProvider"), None);
    // A file pi could not read is never written.
    f.write(SETTINGS_FILE, "{\"a\": 1,}");
    let error = f
        .edit(json!({"op": "setPiDefault", "model": "m-one"}))
        .err()
        .unwrap();
    assert_eq!(error.code, code::CONFIG);
    assert_eq!(f.file(SETTINGS_FILE).unwrap(), "{\"a\": 1,}");
}

/// The store of a gateway of pi's opened again on the same data, as Vela
/// does when it starts.
fn reopen(f: &Fixture) -> Gateway {
    let root = Gateway::new(f.temp.path().join("data")).unwrap();
    root.pi_companion(f.temp.path().join("data/pi")).unwrap()
}

#[tokio::test]
async fn a_change_cut_off_after_any_file_is_finished_when_vela_opens_again() {
    for cut in 0..=2 {
        let f = fixture().await;
        f.add("resp", "responses", &["m-one"]);
        f.write(MODELS_FILE, COMMENTED);
        f.write(SETTINGS_FILE, SETTINGS);
        f.start().await.unwrap();
        f.edit(json!({"op": "setPiDefault", "model": "m-one"}))
            .unwrap();
        let (models, settings) = (f.file(MODELS_FILE).unwrap(), f.file(SETTINGS_FILE).unwrap());
        let written = f.pi.0.inner.lock().store.pi.clone();
        f.pi.stop().await.unwrap();
        // Starting again writes both files; Vela goes before the file
        // `cut`, the last time after both and before the store says so.
        CUT.set(Some(cut));
        let started = f.start().await;
        CUT.set(None);
        assert_eq!(started.err().unwrap().message, "fixture: cut off");
        let pending = f.pi.0.inner.lock().store.pi.pending.clone().unwrap();
        assert_eq!(
            pending.files.keys().collect::<Vec<_>>(),
            [MODELS_FILE, SETTINGS_FILE]
        );
        assert_eq!(f.file(MODELS_FILE).unwrap() == models, cut >= 1);
        assert_eq!(f.file(SETTINGS_FILE).unwrap() == settings, cut >= 2);
        let again = reopen(&f);
        let kept = again.0.inner.lock().store.pi.clone();
        assert_eq!(kept.pending, None, "cut {cut}");
        assert_eq!(f.file(MODELS_FILE).unwrap(), models, "cut {cut}");
        assert_eq!(f.file(SETTINGS_FILE).unwrap(), settings, "cut {cut}");
        assert_eq!(kept.default, written.default, "cut {cut}");
        assert_eq!(kept.nodes[NODE].models, written.nodes[NODE].models);
    }
}

#[tokio::test]
async fn a_start_cut_off_comes_back_with_the_gateway_its_files_name() {
    const RESPONSES: &str = r#"{"id":"resp_fixture","object":"response","model":"m-one","status":"completed","output":[],"usage":{"input_tokens":1,"output_tokens":1}}"#;
    let upstream = crate::gateway::test_support::loopback::serve(|_| async {
        hyper::Response::builder()
            .header("content-type", "application/json")
            .body(replay::full(RESPONSES))
            .unwrap()
    })
    .await;
    for cut in 0..=2 {
        let f = fixture().await;
        let view = f
            .edit(json!({
                "op": "savePiProvider",
                "name": "resp",
                "baseUrl": format!("http://127.0.0.1:{upstream}/v1"),
                "token": "fixture-upstream",
                "protocol": "responses",
            }))
            .unwrap();
        let id = view.providers.last().unwrap().id.clone();
        f.edit(json!({"op": "modelsProvider", "id": id, "allowedModels": ["m-one"]}))
            .unwrap();
        f.write(SETTINGS_FILE, SETTINGS);
        f.start().await.unwrap();
        f.edit(json!({"op": "setPiDefault", "model": "m-one"}))
            .unwrap();
        // Turned off, then on again: Vela goes before the file `cut`, the
        // last time after both and before the store says so.
        f.pi.stop().await.unwrap();
        CUT.set(Some(cut));
        let started = f.start().await;
        CUT.set(None);
        assert_eq!(started.err().unwrap().message, "fixture: cut off");
        // Opened again, Vela finishes pi's files and serves what they name.
        let again = reopen(&f);
        again.resume(&f.home).await.unwrap();
        assert!(again.view().running, "cut {cut}");
        assert_eq!(f.settings()["defaultProvider"], "vela");
        assert_eq!(f.settings()["defaultModel"], "m-one");
        let node = f.node().unwrap();
        let key = node["apiKey"].as_str().unwrap();
        assert_eq!(key, again.0.inner.lock().store.local_token, "cut {cut}");
        let client = reqwest::Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(10))
            .build()
            .unwrap();
        for (key, status) in [(key, 200), ("fixture-wrong", 401)] {
            let response = client
                .post(format!("{}/responses", node["baseUrl"].as_str().unwrap()))
                .bearer_auth(key)
                .json(&json!({"model": "m-one", "input": "fixture"}))
                .send()
                .await
                .unwrap();
            assert_eq!(response.status(), status, "cut {cut}");
        }
        // And turned off, takes back all it wrote.
        again.stop().await.unwrap();
        assert_eq!(f.file(MODELS_FILE), None, "cut {cut}");
        assert_eq!(f.file(SETTINGS_FILE).unwrap(), SETTINGS, "cut {cut}");
    }
}

#[tokio::test]
async fn a_file_changed_outside_meanwhile_is_left_when_a_cut_off_change_is_finished() {
    let f = fixture().await;
    f.add("resp", "responses", &["m-one"]);
    f.write(SETTINGS_FILE, SETTINGS);
    f.start().await.unwrap();
    f.edit(json!({"op": "setPiDefault", "model": "m-one"}))
        .unwrap();
    // Turning off takes the node and the default back out; Vela goes after the node.
    CUT.set(Some(1));
    f.pi.stop().await.unwrap();
    CUT.set(None);
    assert_eq!(f.pi.view().error.as_deref(), Some("fixture: cut off"));
    assert_eq!(f.file(MODELS_FILE), None);
    assert_eq!(f.settings()["defaultProvider"], "vela");
    let changed = SETTINGS
        .replace("dark", "light")
        .replace("anthropic\"", "vela\"");
    f.write(SETTINGS_FILE, &changed);
    let again = reopen(&f);
    assert_eq!(f.file(SETTINGS_FILE).unwrap(), changed);
    let kept = again.0.inner.lock().store.pi.clone();
    assert_eq!(
        (kept.pending, kept.nodes.is_empty(), kept.default),
        (None, true, None)
    );
    // The wish stays, to be written at the next start.
    assert_eq!(
        kept.default_model.map(|chosen| chosen.model).as_deref(),
        Some("m-one")
    );
}

#[tokio::test]
async fn a_model_deepseeks_own_chat_completions_answers_is_spoken_to_as_dsh_is() {
    let f = fixture().await;
    // A provider at DeepSeek's own API: only named here, never asked.
    let own = |protocol: &str, models: &[&str]| {
        let view = f
            .edit(json!({
                "op": "savePiProvider",
                "name": format!("DeepSeek {protocol}"),
                "baseUrl": "https://api.deepseek.com/v1",
                "token": "sk-test",
                "protocol": protocol,
            }))
            .unwrap();
        let id = view.providers.last().unwrap().id.clone();
        f.edit(json!({"op": "modelsProvider", "id": id, "allowedModels": models}))
            .unwrap();
    };
    own("chat_completions", &["deepseek-flash", "deepseek-v4-pro"]);
    own("messages", &["deepseek-messages"]);
    f.add("chat", "chat_completions", &["m-chat"]);
    let models: Vec<Value> =
        f.pi.pi_models(1)
            .unwrap()
            .iter()
            .map(|m| serde_json::to_value(m).unwrap())
            .collect();
    let told: Vec<_> = models
        .iter()
        .map(|m| (m["id"].as_str().unwrap(), m["api"].as_str().unwrap()))
        .collect();
    assert_eq!(
        told,
        [
            ("deepseek-flash", "openai-completions"),
            ("deepseek-v4-pro", "openai-completions"),
            ("deepseek-messages", "anthropic-messages"),
            ("m-chat", "openai-completions"),
        ]
    );
    // Its thinking, and what else it asks of a conversation, with what the
    // node asks of every model.
    let deepseek = json!({
        "sendSessionAffinityHeaders": true,
        "maxTokensField": "max_tokens",
        "requiresReasoningContentOnAssistantMessages": true,
        "thinkingFormat": "deepseek",
        "supportsStore": false,
        "supportsDeveloperRole": false,
    });
    assert_eq!(models[0]["compat"], deepseek);
    assert_eq!(models[1]["compat"], deepseek);
    // Neither another protocol of DeepSeek's nor Chat Completions anywhere
    // else is.
    assert_eq!(models[2].get("compat"), None);
    assert_eq!(models[3].get("compat"), None);
    // The node is read back as it was written.
    let node = nodes::Node::new(1, "fixture", f.pi.pi_models(1).unwrap());
    let read: nodes::Node = serde_json::from_value(node.value()).unwrap();
    assert_eq!(read, node);
}
