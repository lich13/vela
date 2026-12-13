use super::*;
use serde_json::json;

struct Fixture {
    temp: tempfile::TempDir,
    /// pi's directory, where its `models.json` is written when a test has one.
    home: PathBuf,
    /// CC Switch's directory, where its database is made when a test has one.
    cc_switch: PathBuf,
    root: Gateway,
    pi: Gateway,
}

fn fixture() -> Fixture {
    let temp = tempfile::tempdir().unwrap();
    let data = temp.path().join("data");
    let root = Gateway::new(data.clone()).unwrap();
    let pi = root.pi_companion(data.join("pi")).unwrap();
    let home = temp.path().join("pi-home");
    let cc_switch = temp.path().join("user").join(".cc-switch");
    Fixture {
        temp,
        home,
        cc_switch,
        root,
        pi,
    }
}

/// The value pi's configuration may stand for; no other variable has one.
fn env(name: &str) -> Option<String> {
    (name == "PI_FIXTURE_KEY").then(|| "fixture-env-key".into())
}

/// One card of CC Switch's, as its database keeps it.
struct Row {
    app: &'static str,
    id: &'static str,
    name: &'static str,
    settings: Value,
    meta: Value,
    category: Option<&'static str>,
    sort: Option<i64>,
}

fn row(app: &'static str, id: &'static str, settings: Value) -> Row {
    Row {
        app,
        id,
        name: id,
        settings,
        meta: json!({}),
        category: None,
        sort: None,
    }
}

/// CC Switch's `providers` table, as it makes it.
const PROVIDERS: &str = "CREATE TABLE providers (
    id TEXT NOT NULL,
    app_type TEXT NOT NULL,
    name TEXT NOT NULL,
    settings_config TEXT NOT NULL,
    website_url TEXT,
    category TEXT,
    created_at INTEGER,
    sort_index INTEGER,
    notes TEXT,
    icon TEXT,
    icon_color TEXT,
    meta TEXT NOT NULL DEFAULT '{}',
    is_current BOOLEAN NOT NULL DEFAULT 0,
    in_failover_queue BOOLEAN NOT NULL DEFAULT 0,
    PRIMARY KEY (id, app_type)
)";

impl Fixture {
    /// Edits pi's gateway from what a form would send.
    fn edit(&self, edit: Value) {
        let edit: Edit = serde_json::from_value(edit).unwrap();
        self.pi
            .edit(
                edit,
                &self.pi.view().revision,
                &self.temp.path().join("home"),
            )
            .unwrap();
    }
    fn preview(&self) -> PiImportPreview {
        self.pi
            .preview_pi_import_with(&self.home, &self.cc_switch, &env)
            .unwrap()
    }
    fn commit(
        &self,
        preview: &PiImportPreview,
        selected: &[&str],
        keys: &[(&str, &str)],
    ) -> Result<PiImportResult> {
        self.pi.commit_pi_import(
            &self.home,
            preview.token.as_deref().unwrap(),
            &selected.iter().map(|id| id.to_string()).collect::<Vec<_>>(),
            &keys
                .iter()
                .map(|(id, key)| (id.to_string(), key.to_string()))
                .collect(),
            &preview.revision,
        )
    }
    fn models_json(&self, text: &str) {
        std::fs::create_dir_all(&self.home).unwrap();
        std::fs::write(self.home.join("models.json"), text).unwrap();
    }
    fn database_path(&self) -> PathBuf {
        self.cc_switch.join("cc-switch.db")
    }
    /// CC Switch's database with `rows`, open as CC Switch keeps it.
    fn database(&self, rows: &[Row]) -> rusqlite::Connection {
        database_in(&self.cc_switch, rows)
    }
    /// pi's provider named `name`, with its connection.
    fn imported(&self, name: &str) -> (Provider, Connection, Store) {
        let store = self.pi.0.inner.lock().store.clone();
        let provider = store
            .providers
            .iter()
            .find(|p| p.name == name)
            .unwrap_or_else(|| panic!("no provider named {name}"))
            .clone();
        let connection = store.grok_connections[&provider.id].clone();
        (provider, connection, store)
    }
}

/// A database of CC Switch's in `dir`, with `rows`.
fn database_in(dir: &Path, rows: &[Row]) -> rusqlite::Connection {
    std::fs::create_dir_all(dir).unwrap();
    let db = rusqlite::Connection::open(dir.join("cc-switch.db")).unwrap();
    db.execute_batch(PROVIDERS).unwrap();
    for row in rows {
        db.execute(
            "INSERT INTO providers (id, app_type, name, settings_config, category, sort_index, meta)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            rusqlite::params![
                row.id,
                row.app,
                row.name,
                row.settings.to_string(),
                row.category,
                row.sort,
                row.meta.to_string(),
            ],
        )
        .unwrap();
    }
    db
}

fn item<'a>(preview: &'a PiImportPreview, id: &str) -> &'a PiImportItem {
    preview
        .items
        .iter()
        .find(|item| item.id == id)
        .unwrap_or_else(|| panic!("no item {id}"))
}

fn outcome(result: &PiImportResult, id: &str) -> (PiImportOutcome, Option<String>) {
    let r = result.results.iter().find(|r| r.id == id).unwrap();
    (r.status, r.error.clone())
}

/// The note on CC Switch's group.
fn note(preview: &PiImportPreview) -> Option<&str> {
    preview
        .notes
        .get(&PiImportSource::CcSwitch)
        .map(String::as_str)
}

/// Each file in `dir`, with what is in it.
fn files(dir: &Path) -> BTreeMap<String, Vec<u8>> {
    std::fs::read_dir(dir)
        .unwrap()
        .map(|entry| {
            let entry = entry.unwrap();
            (
                entry.file_name().to_string_lossy().into_owned(),
                std::fs::read(entry.path()).unwrap(),
            )
        })
        .collect()
}

fn unchanged(before: &BTreeMap<String, Vec<u8>>, dir: &Path) {
    let after = files(dir);
    assert_eq!(
        after.keys().collect::<Vec<_>>(),
        before.keys().collect::<Vec<_>>()
    );
    for (name, bytes) in before {
        assert!(after[name] == *bytes, "{name} changed");
    }
}

#[test]
fn what_pi_has_is_not_imported_again() {
    let f = fixture();
    f.models_json(
        r#"{ "providers": {
    "same": { "baseUrl": "https://same.example.invalid/v1", "api": "openai-responses", "apiKey": "fixture-same", "models": [{ "id": "r" }] },
    "other": { "baseUrl": "https://same.example.invalid", "api": "anthropic-messages", "apiKey": "fixture-same", "models": [{ "id": "m" }] },
    "twice": { "baseUrl": "https://chat.example.invalid/v1", "api": "openai-completions", "apiKey": "fixture-chat", "models": [{ "id": "c" }] },
    "again": { "baseUrl": "https://chat.example.invalid/v1/chat/completions", "api": "openai-completions", "apiKey": "fixture-chat", "models": [{ "id": "c" }] }
  } }"#,
    );
    // The same address and key on another protocol is another provider;
    // two of the same in one import: the second is skipped.
    let ids = ["pi:same", "pi:other", "pi:twice", "pi:again"];
    let preview = f.preview();
    assert!(preview
        .items
        .iter()
        .all(|i| i.status == PiImportStatus::Ready));
    let result = f.commit(&preview, &ids, &[]).unwrap();
    assert_eq!(outcome(&result, ids[0]).0, PiImportOutcome::Success);
    assert_eq!(outcome(&result, ids[1]).0, PiImportOutcome::Success);
    assert_eq!(outcome(&result, ids[2]).0, PiImportOutcome::Success);
    assert_eq!(
        outcome(&result, ids[3]),
        (PiImportOutcome::Skipped, Some("该供应商已存在".into()))
    );
    assert_eq!(result.state.providers.len(), 3);

    // Once in, each is shown as imported and is not taken again.
    let preview = f.preview();
    for id in &ids {
        assert_eq!(item(&preview, id).status, PiImportStatus::Imported, "{id}");
    }
    assert_eq!(preview.token, None);
    // The preview held nothing to commit.
    let gone =
        f.pi.commit_pi_import(
            &f.home,
            "missing",
            &[ids[0].to_owned()],
            &BTreeMap::new(),
            &preview.revision,
        )
        .err()
        .unwrap();
    assert_eq!(gone.code, code::CONFLICT);
}

#[test]
fn a_preview_is_committed_once_and_can_be_cancelled() {
    let f = fixture();
    f.models_json(
        r#"{ "providers": { "one": { "baseUrl": "https://one.example.invalid/v1", "api": "openai-responses", "apiKey": "fixture-one", "models": [{ "id": "r" }] } } }"#,
    );
    let id = "pi:one";
    let preview = f.preview();
    f.pi.cancel_pi_import("another-token");
    f.pi.cancel_pi_import(preview.token.as_deref().unwrap());
    assert_eq!(
        f.commit(&preview, &[id], &[]).err().unwrap().code,
        code::CONFLICT
    );

    let preview = f.preview();
    let result = f.commit(&preview, &[id, "pi:missing"], &[]).unwrap();
    assert_eq!(outcome(&result, id).0, PiImportOutcome::Success);
    assert_eq!(outcome(&result, "pi:missing").0, PiImportOutcome::Failed);
    assert_eq!(
        f.commit(&preview, &[id], &[]).err().unwrap().code,
        code::CONFLICT
    );
    // A changed gateway is not written over.
    f.models_json(
        r#"{ "providers": { "two": { "baseUrl": "https://two.example.invalid/v1", "api": "openai-responses", "apiKey": "fixture-two", "models": [{ "id": "r" }] } } }"#,
    );
    let preview = f.preview();
    f.edit(json!({"op": "mode", "mode": "auto"}));
    assert_eq!(
        f.commit(&preview, &["pi:two"], &[]).err().unwrap().code,
        code::CONFLICT
    );
    // Nor is the gateway of another client asked.
    assert_eq!(
        f.root
            .preview_pi_import_with(&f.home, &f.cc_switch, &env)
            .unwrap_err()
            .code,
        code::CLIENT
    );
}

#[test]
fn pi_s_own_providers_come_in_by_the_way_they_are_reached() {
    let f = fixture();
    let marker = f.temp.path().join("ran");
    f.models_json(
        &r#"{
  // Vela's own nodes are never listed.
  "providers": {
    "vela": { "baseUrl": "http://127.0.0.1:43721/v1", "api": "openai-responses", "apiKey": "fixture-vela", "models": [{ "id": "m" }] },
    "vela-codex": { "baseUrl": "http://127.0.0.1:43721/v1", "api": "openai-responses", "apiKey": "fixture-vela", "models": [{ "id": "m" }] },
    "vela-claude": { "baseUrl": "http://127.0.0.1:43721", "api": "anthropic-messages", "apiKey": "fixture-vela", "models": [{ "id": "m" }] },
    "vela-agy": { "baseUrl": "http://127.0.0.1:43721/v1beta", "api": "google-generative-ai", "apiKey": "fixture-vela", "models": [{ "id": "m" }] },
    "vela-grok": { "baseUrl": "http://127.0.0.1:43721/v1", "api": "openai-completions", "apiKey": "fixture-vela", "models": [{ "id": "m" }] },
    "vela-dsh": { "baseUrl": "http://127.0.0.1:43721/v1", "api": "openai-completions", "apiKey": "fixture-vela", "models": [{ "id": "m" }] },
    "literal": {
      "name": "Literal Relay",
      "baseUrl": "https://literal.example.invalid/v1", /* a comment, with a "quote" */
      "api": "openai-completions",
      "apiKey": "sk-$$fixture$!x",
      "models": [{ "id": "lit-a" }, { "id": "lit-b", }, ],
    },
    "whole": { "baseUrl": "https://whole.example.invalid", "api": "anthropic-messages", "apiKey": "${PI_FIXTURE_KEY}", "authHeader": true, "models": [{ "id": "claude-fixture" }] },
    "bare": { "baseUrl": "https://bare.example.invalid/v1", "api": "openai-responses", "apiKey": "$PI_FIXTURE_UNSET", "models": [{ "id": "r" }] },
    "joined": { "baseUrl": "https://joined.example.invalid/v1", "api": "openai-responses", "apiKey": "sk-$PI_FIXTURE_KEY", "models": [{ "id": "r" }] },
    "command": { "baseUrl": "https://command.example.invalid/v1", "api": "openai-responses", "apiKey": "!touch MARKER", "models": [{ "id": "r" }] },
    "keyless": { "baseUrl": "https://keyless.example.invalid/v1", "api": "openai-responses", "models": [{ "id": "r" }] },
    "split": {
      "baseUrl": "https://split.example.invalid/v1",
      "api": "openai-responses",
      "apiKey": "fixture-split",
      "headers": { "X-Team": "fixture-team" },
      "modelOverrides": { "s-f": { "headers": { "X-Team": "override" } } },
      "models": [
        { "id": "s-a" },
        { "id": "s-b", "api": "anthropic-messages", "baseUrl": "https://split.example.invalid" },
        { "id": "s-c", "headers": { "X-Team": "other" } },
        { "id": "s-d", "api": "openai-codex-responses" },
        { "id": "s-e", "headers": { "X-Secret": "!touch MARKER" } },
        { "id": "s-f" },
        { "id": "s-g", "headers": { "X-Team": "fixture-team" } }
      ]
    },
    "gem": { "baseUrl": "https://gem.example.invalid/v1beta", "api": "google-generative-ai", "apiKey": "fixture-gem", "authHeader": true, "models": [{ "id": "gemini-fixture" }] },
    "loop": { "baseUrl": "http://127.0.0.1:43721/v1", "api": "openai-responses", "apiKey": "fixture-loop", "models": [{ "id": "r" }] },
    "builtin": { "headers": { "X-Note": "fixture" } }
  },
}
"#
        // Inside a JSON string: a Windows path's backslashes are escaped.
        .replace("MARKER", &marker.to_string_lossy().replace('\\', "\\\\")),
    );
    let preview = f.preview();
    assert_eq!(preview.error, None);
    let shown = serde_json::to_string(&preview).unwrap();
    for secret in [
        "$$fixture",
        "fixture-env-key",
        "fixture-split",
        "fixture-gem",
        "fixture-team",
        "fixture-vela",
    ] {
        assert!(!shown.contains(secret), "{secret} shown");
    }
    let mut ids: Vec<&str> = preview.items.iter().map(|i| i.id.as_str()).collect();
    ids.sort();
    assert_eq!(
        ids,
        [
            "pi:bare",
            "pi:command",
            "pi:gem",
            "pi:joined",
            "pi:keyless",
            "pi:literal",
            "pi:loop",
            "pi:split#1",
            "pi:split#2",
            "pi:split#3",
            "pi:split#4",
            "pi:split#5",
            "pi:split#6",
            "pi:whole",
        ]
    );
    assert!(preview
        .items
        .iter()
        .all(|i| i.source == PiImportSource::Pi && i.app.is_none()));
    let literal = item(&preview, "pi:literal");
    assert_eq!(
        (literal.name.as_str(), literal.status),
        ("Literal Relay", PiImportStatus::Ready)
    );
    assert_eq!(literal.protocol, Protocol::ChatCompletions);
    assert_eq!(literal.models, ["lit-a", "lit-b"]);
    let whole = item(&preview, "pi:whole");
    assert_eq!(
        (whole.status, whole.base_url.as_str()),
        (PiImportStatus::Ready, "https://whole.example.invalid/v1")
    );
    for (id, reason) in [
        ("pi:bare", "环境变量 PI_FIXTURE_UNSET 未设置"),
        ("pi:joined", "apiKey 内插了变量，不会解析"),
        ("pi:command", "apiKey 需要执行命令，不会执行"),
        ("pi:keyless", "未配置 apiKey"),
    ] {
        let item = item(&preview, id);
        assert_eq!(
            (item.status, item.reason.as_deref()),
            (PiImportStatus::NeedsKey, Some(reason)),
            "{id}"
        );
    }
    // One item for each way the models are reached; those the gateway cannot
    // reach that way are said to be so.
    let split = |n: usize| item(&preview, &format!("pi:split#{n}")).clone();
    assert_eq!(
        (split(1).name.as_str(), split(1).protocol),
        ("split · 1", Protocol::Responses)
    );
    assert_eq!(split(1).models, ["s-a", "s-g"]);
    assert_eq!(
        (split(2).protocol, split(2).models.as_slice()),
        (Protocol::Messages, ["s-b".to_owned()].as_slice())
    );
    assert_eq!(split(3).models, ["s-c"]);
    assert_eq!(
        (split(4).status, split(4).reason.as_deref()),
        (
            PiImportStatus::Unsupported,
            Some("网关不支持 openai-codex-responses")
        )
    );
    assert_eq!(
        (split(5).status, split(5).reason.as_deref()),
        (
            PiImportStatus::Unsupported,
            Some("请求头 X-Secret 需要执行命令，不会执行")
        )
    );
    assert_eq!(split(6).models, ["s-f"]);
    let looping = item(&preview, "pi:loop");
    assert_eq!(
        (looping.status, looping.reason.as_deref()),
        (PiImportStatus::Unsupported, Some("上游不能指向本网关"))
    );

    let result = f
        .commit(
            &preview,
            &[
                "pi:literal",
                "pi:whole",
                "pi:bare",
                "pi:joined",
                "pi:command",
                "pi:split#1",
                "pi:split#3",
                "pi:split#4",
                "pi:gem",
            ],
            &[("pi:bare", " fixture-typed "), ("pi:command", "")],
        )
        .unwrap();
    for id in [
        "pi:literal",
        "pi:whole",
        "pi:bare",
        "pi:split#1",
        "pi:split#3",
    ] {
        assert_eq!(
            outcome(&result, id),
            (PiImportOutcome::Success, None),
            "{id}"
        );
    }
    assert_eq!(
        outcome(&result, "pi:joined"),
        (PiImportOutcome::Skipped, Some("需填写 Key".into()))
    );
    assert_eq!(
        outcome(&result, "pi:command"),
        (PiImportOutcome::Skipped, Some("需填写 Key".into()))
    );
    assert_eq!(outcome(&result, "pi:split#4").0, PiImportOutcome::Skipped);
    // Nothing of pi's configuration was run.
    assert!(!marker.exists());

    // The escapes of a literal are undone.
    let (p, c, _) = f.imported("Literal Relay");
    assert_eq!(p.token, "sk-$fixture!x");
    assert_eq!(c.protocol, Protocol::ChatCompletions);
    assert_eq!(
        p.allowed_models,
        Some(vec!["lit-a".to_owned(), "lit-b".to_owned()])
    );
    // A whole variable is read; `authHeader` sends the key as a bearer token.
    let (p, c, _) = f.imported("whole");
    assert_eq!(p.token, "fixture-env-key");
    assert_eq!(p.base_url, "https://whole.example.invalid/v1");
    assert_eq!(
        (c.protocol, c.messages_auth),
        (Protocol::Messages, Some(MessagesAuth::Bearer))
    );
    let (p, _, _) = f.imported("bare");
    assert_eq!(p.token, "fixture-typed");
    let (_, c, _) = f.imported("split · 1");
    assert_eq!(
        c.headers,
        BTreeMap::from([("x-team".to_owned(), "fixture-team".to_owned())])
    );
    let (_, c, _) = f.imported("split · 3");
    assert_eq!(c.headers["x-team"], "other");
    // A Gemini node that sends its key as a bearer token too is not taken:
    // the gateway would keep the key a second time, in a header.
    assert_eq!(outcome(&result, "pi:gem").0, PiImportOutcome::Skipped);
    // pi's own file is left as it was.
    assert!(std::fs::read_to_string(f.home.join("models.json"))
        .unwrap()
        .contains("\"literal\""));
}

#[test]
fn an_address_is_shown_only_as_the_gateway_takes_it() {
    let f = fixture();
    f.models_json(
        r#"{ "providers": {
    "userinfo": { "baseUrl": "https://fixture-user:fixture-pass@userinfo.example.invalid/v1", "api": "openai-responses", "apiKey": "fixture-a", "models": [{ "id": "r" }] },
    "query": { "baseUrl": "https://query.example.invalid/v1?key=fixture-query", "api": "openai-responses", "apiKey": "fixture-b", "models": [{ "id": "r" }] },
    "unknown": { "baseUrl": "https://fixture-user:fixture-pass@unknown.example.invalid/v1?key=fixture-query", "api": "openai-codex-responses", "apiKey": "fixture-c", "models": [{ "id": "r" }] },
    "plain": { "baseUrl": "https://plain.example.invalid", "api": "openai-responses", "apiKey": "fixture-d", "models": [{ "id": "r" }] }
  } }"#,
    );
    let _db = f.database(&[row(
        "codex",
        "userinfo",
        json!({
            "auth": {"OPENAI_API_KEY": "fixture-e"},
            "config": "model_provider = \"custom\"\n[model_providers.custom]\nbase_url = \"https://fixture-user:fixture-pass@codex.example.invalid/v1?key=fixture-query\"\n",
        }),
    )]);
    let preview = f.preview();
    let shown = serde_json::to_string(&preview).unwrap();
    for secret in ["fixture-user", "fixture-pass", "fixture-query"] {
        assert!(!shown.contains(secret), "{secret} shown");
    }
    for id in [
        "pi:userinfo",
        "pi:query",
        "pi:unknown",
        "ccswitch:codex/userinfo",
    ] {
        let item = item(&preview, id);
        assert_eq!(
            (item.status, item.base_url.as_str()),
            (PiImportStatus::Unsupported, ""),
            "{id}"
        );
    }
    let plain = item(&preview, "pi:plain");
    assert_eq!(
        (plain.status, plain.base_url.as_str()),
        (PiImportStatus::Ready, "https://plain.example.invalid/v1")
    );
}

#[test]
fn a_models_json_that_cannot_be_read_is_said_to_be() {
    let f = fixture();
    let _db = f.database(&[row(
        "claude",
        "relay",
        json!({"env": {"ANTHROPIC_BASE_URL": "https://one.example.invalid", "ANTHROPIC_AUTH_TOKEN": "fixture-one"}}),
    )]);
    f.models_json("{ \"providers\": { \"x\": ");
    let preview = f.preview();
    assert_eq!(
        preview.error.as_deref(),
        Some("pi 的 models.json 无法解析，未列出其中的供应商")
    );
    // CC Switch's providers are still listed.
    assert_eq!(preview.items.len(), 1);
    assert_eq!(note(&preview), None);
    assert!(preview.token.is_some());
}

#[test]
fn each_app_s_card_comes_in_on_the_protocol_its_app_speaks() {
    let f = fixture();
    let codex = |provider: &str, rest: &str| {
        format!(
            "model_provider = \"{provider}\"\nmodel = \"gpt-fixture\"\n\n[model_providers.{provider}]\nname = \"fixture\"\n{rest}\n"
        )
    };
    let mut rows = vec![
        // Claude Code: its key as a bearer token, and its models.
        Row {
            sort: Some(1),
            ..row(
                "claude",
                "relay",
                json!({"env": {
                    "ANTHROPIC_BASE_URL": "https://claude.example.invalid",
                    "ANTHROPIC_AUTH_TOKEN": "fixture-claude",
                    "ANTHROPIC_MODEL": "claude-fixture",
                    "ANTHROPIC_DEFAULT_HAIKU_MODEL": "haiku-fixture",
                    "ANTHROPIC_DEFAULT_SONNET_MODEL": "claude-fixture",
                }}),
            )
        },
        // What CC Switch's router turns Claude Code's requests into.
        Row {
            name: "Chat Relay",
            sort: Some(0),
            meta: json!({"apiFormat": "openai_chat"}),
            ..row(
                "claude",
                "chat",
                json!({"env": {"ANTHROPIC_BASE_URL": "https://chat.example.invalid/api", "ANTHROPIC_API_KEY": "fixture-claude-chat"}}),
            )
        },
        // The same provider for Claude Desktop is listed once.
        row(
            "claude-desktop",
            "relay",
            json!({"env": {"ANTHROPIC_BASE_URL": "https://claude.example.invalid", "ANTHROPIC_AUTH_TOKEN": "fixture-claude"}}),
        ),
        row(
            "codex",
            "chat",
            json!({
                "auth": {"OPENAI_API_KEY": "fixture-codex"},
                "config": codex("custom", "base_url = \"https://codex.example.invalid/v1\"\nwire_api = \"chat\""),
            }),
        ),
        row(
            "codex",
            "bearer",
            json!({
                "auth": {},
                "config": codex("relay", "base_url = \"https://bearer.example.invalid/v1\"\nwire_api = \"responses\"\nexperimental_bearer_token = \"fixture-codex-bearer\""),
            }),
        ),
        Row {
            meta: json!({"apiFormat": "anthropic"}),
            ..row(
                "codex",
                "anthropic",
                json!({
                    "auth": {"OPENAI_API_KEY": "fixture-codex-anthropic"},
                    "config": codex("custom", "base_url = \"https://anthropic.example.invalid\"\nwire_api = \"responses\""),
                }),
            )
        },
        row(
            "codex",
            "keyless",
            json!({"config": codex("custom", "base_url = \"https://keyless.example.invalid/v1\"\nenv_key = \"FIXTURE_UNSET\"")}),
        ),
        row(
            "gemini",
            "gem",
            json!({"env": {"GOOGLE_GEMINI_BASE_URL": "https://gemini.example.invalid", "GEMINI_API_KEY": "fixture-gemini", "GEMINI_MODEL": "gemini-fixture"}}),
        ),
        row(
            "grokbuild",
            "grok",
            json!({"config": "[models]\ndefault = \"fixture\"\n\n[model.fixture]\nmodel = \"grok-fixture\"\nbase_url = \"https://grok.example.invalid/v1\"\nname = \"fixture\"\napi_key = \"fixture-grok\"\napi_backend = \"chat_completions\"\ncontext_window = 500000\n"}),
        ),
        row(
            "agy",
            "agy",
            json!({
                "env": {"GOOGLE_GEMINI_BASE_URL": "https://agy.example.invalid/v1", "GEMINI_API_KEY": "fixture-agy"},
                "gateway": {"wireProtocol": "openai", "models": ["agy-fixture"], "defaultModel": "agy-fixture"},
            }),
        ),
        // pi's own: its key may stand for a variable, `authHeader` sends it
        // as a bearer token, its headers come along.
        Row {
            name: "Team",
            ..row(
                "pi",
                "team",
                json!({
                    "baseUrl": "https://team.example.invalid",
                    "api": "anthropic-messages",
                    "apiKey": "$PI_FIXTURE_KEY",
                    "authHeader": true,
                    "headers": {"X-Team": "fixture-team"},
                    "models": [{"id": "team-fixture", "name": "Team"}],
                }),
            )
        },
        row(
            "omp",
            "omp",
            json!({"baseUrl": "https://omp.example.invalid/v1", "apiKey": "fixture-omp", "api": "openai-responses", "models": [{"id": "omp-fixture"}]}),
        ),
        row(
            "opencode",
            "oc",
            json!({"npm": "@ai-sdk/openai-compatible", "options": {"baseURL": "https://opencode.example.invalid/v1", "apiKey": "fixture-opencode"}, "models": {"oc-fixture": {"name": "OC"}}}),
        ),
        row(
            "openclaw",
            "claw",
            json!({"baseUrl": "https://claw.example.invalid/v1beta", "apiKey": "fixture-claw", "api": "google-generative-ai", "models": [{"id": "claw-fixture"}]}),
        ),
        row(
            "hermes",
            "hermes",
            json!({"base_url": "https://hermes.example.invalid/v1", "api_key": "fixture-hermes", "api_mode": "codex_responses", "models": [{"id": "hermes-fixture"}]}),
        ),
        row(
            "mcode",
            "mc",
            json!({"kind": "custom", "api": "anthropic-messages", "options": {"baseURL": "https://mcode.example.invalid", "apiKey": "fixture-mcode"}, "models": {"mc-fixture": {"name": "mc"}}}),
        ),
        row(
            "dsh",
            "ds",
            json!({"kind": "custom", "api": "openai-completions", "options": {"baseURL": "https://dsh.example.invalid/v1", "apiKey": "fixture-dsh"}, "models": {"ds-fixture": {}}}),
        ),
        row(
            "kimi",
            "kimi",
            json!({"provider": {"type": "openai_responses", "base_url": "https://kimi.example.invalid/v1", "api_key": "fixture-kimi"}, "models": {"kimi/k2": {"model": "k2-fixture", "max_context_size": 131072}}}),
        ),
        row(
            "qoder",
            "qoder",
            json!({"displayName": "Q", "protocol": "anthropic", "baseUrl": "https://qoder.example.invalid", "apiKey": "fixture-qoder", "model": "q-fixture", "models": [{"model": "q-fixture"}]}),
        ),
        row(
            "copilot",
            "cop",
            json!({"provider": {"type": "openai", "wireApi": "responses", "baseUrl": "https://copilot.example.invalid/v1", "bearerToken": "fixture-copilot"}, "models": [{"id": "cop-fixture"}]}),
        ),
        row(
            "workbuddy",
            "wb",
            json!({"vendor": "WB", "url": "https://wb.example.invalid/v1/chat/completions", "apiKey": "fixture-wb", "models": [{"id": "wb-fixture", "supportsToolCall": true}]}),
        ),
        row(
            "zcode",
            "zc",
            json!({"name": "ZC", "kind": "openai", "options": {"baseURL": "https://zcode.example.invalid/v1", "apiKey": "fixture-zcode"}, "models": {"zc-fixture": {}}}),
        ),
    ];
    // Nothing to bring: an app's own sign-in, an account CC Switch signs in
    // to, Vela's own nodes, an app or a protocol that cannot be told, a card
    // without an address.
    rows.extend([
        Row {
            category: Some("official"),
            ..row("claude", "official", json!({"env": {}}))
        },
        Row {
            meta: json!({"providerType": "codex_oauth"}),
            ..row(
                "codex",
                "oauth",
                json!({"config": codex("custom", "base_url = \"https://oauth.example.invalid/v1\"")}),
            )
        },
        row(
            "pi",
            "vela-claude",
            json!({"baseUrl": "http://127.0.0.1:43721", "api": "anthropic-messages", "apiKey": "fixture-vela", "models": [{"id": "m"}]}),
        ),
        row(
            "codebuddy",
            "cb",
            json!({"baseUrl": "https://cb.example.invalid/v1", "apiKey": "fixture-cb"}),
        ),
        row(
            "pi",
            "codex-oauth",
            json!({"baseUrl": "https://pi.example.invalid/v1", "api": "openai-codex-responses", "apiKey": "fixture-pi"}),
        ),
        row(
            "hermes",
            "bedrock",
            json!({"base_url": "https://bedrock.example.invalid", "api_key": "fixture-bedrock", "api_mode": "bedrock"}),
        ),
        row(
            "claude",
            "anthropic",
            json!({"env": {"ANTHROPIC_AUTH_TOKEN": "fixture-anthropic"}}),
        ),
    ]);
    let db = f.database(&rows);
    let preview = f.preview();
    assert_eq!(note(&preview), None);
    let shown = serde_json::to_string(&preview).unwrap();
    for secret in [
        "fixture-claude",
        "fixture-codex",
        "fixture-gemini",
        "fixture-grok",
        "fixture-agy",
        "fixture-env-key",
        "fixture-team",
        "fixture-omp",
        "fixture-opencode",
        "fixture-claw",
        "fixture-hermes",
        "fixture-mcode",
        "fixture-dsh",
        "fixture-kimi",
        "fixture-qoder",
        "fixture-copilot",
        "fixture-wb",
        "fixture-zcode",
        "fixture-vela",
    ] {
        assert!(!shown.contains(secret), "{secret} shown");
    }
    use Protocol::{ChatCompletions as Chat, GeminiNative as Gemini, Messages, Responses};
    let expected: [(&str, &str, Protocol, &str, &[&str]); 21] = [
        (
            "claude/chat",
            "Claude Code",
            Chat,
            "https://chat.example.invalid/api/v1",
            &[],
        ),
        (
            "claude/relay",
            "Claude Code",
            Messages,
            "https://claude.example.invalid/v1",
            &["claude-fixture", "haiku-fixture"],
        ),
        (
            "codex/anthropic",
            "Codex",
            Messages,
            "https://anthropic.example.invalid/v1",
            &["gpt-fixture"],
        ),
        (
            "codex/bearer",
            "Codex",
            Responses,
            "https://bearer.example.invalid/v1",
            &["gpt-fixture"],
        ),
        (
            "codex/chat",
            "Codex",
            Chat,
            "https://codex.example.invalid/v1",
            &["gpt-fixture"],
        ),
        (
            "codex/keyless",
            "Codex",
            Responses,
            "https://keyless.example.invalid/v1",
            &["gpt-fixture"],
        ),
        (
            "gemini/gem",
            "Gemini CLI",
            Gemini,
            "https://gemini.example.invalid/v1",
            &["gemini-fixture"],
        ),
        (
            "grokbuild/grok",
            "Grok Build",
            Chat,
            "https://grok.example.invalid/v1",
            &["grok-fixture"],
        ),
        (
            "agy/agy",
            "Antigravity",
            Chat,
            "https://agy.example.invalid/v1",
            &["agy-fixture"],
        ),
        (
            "pi/team",
            "pi",
            Messages,
            "https://team.example.invalid/v1",
            &["team-fixture"],
        ),
        (
            "omp/omp",
            "Oh My Pi",
            Responses,
            "https://omp.example.invalid/v1",
            &["omp-fixture"],
        ),
        (
            "opencode/oc",
            "OpenCode",
            Chat,
            "https://opencode.example.invalid/v1",
            &["oc-fixture"],
        ),
        (
            "openclaw/claw",
            "OpenClaw",
            Gemini,
            "https://claw.example.invalid/v1beta",
            &["claw-fixture"],
        ),
        (
            "hermes/hermes",
            "Hermes",
            Responses,
            "https://hermes.example.invalid/v1",
            &["hermes-fixture"],
        ),
        (
            "mcode/mc",
            "MiniMax Code",
            Messages,
            "https://mcode.example.invalid/v1",
            &["mc-fixture"],
        ),
        (
            "dsh/ds",
            "DSH",
            Chat,
            "https://dsh.example.invalid/v1",
            &["ds-fixture"],
        ),
        (
            "kimi/kimi",
            "Kimi Code",
            Responses,
            "https://kimi.example.invalid/v1",
            &["k2-fixture"],
        ),
        (
            "qoder/qoder",
            "Qoder CLI",
            Messages,
            "https://qoder.example.invalid/v1",
            &["q-fixture"],
        ),
        (
            "copilot/cop",
            "Copilot CLI",
            Responses,
            "https://copilot.example.invalid/v1",
            &["cop-fixture"],
        ),
        (
            "workbuddy/wb",
            "WorkBuddy",
            Chat,
            "https://wb.example.invalid/v1",
            &["wb-fixture"],
        ),
        (
            "zcode/zc",
            "ZCode",
            Responses,
            "https://zcode.example.invalid/v1",
            &["zc-fixture"],
        ),
    ];
    // Listed by app as CC Switch lists them, then by their place there.
    let ids: Vec<&str> = preview.items.iter().map(|i| i.id.as_str()).collect();
    assert_eq!(
        ids,
        expected
            .iter()
            .map(|(id, ..)| format!("ccswitch:{id}"))
            .collect::<Vec<_>>()
    );
    for (id, app, protocol, base_url, models) in &expected {
        let item = item(&preview, &format!("ccswitch:{id}"));
        assert_eq!(item.source, PiImportSource::CcSwitch, "{id}");
        assert_eq!(item.app.as_deref(), Some(*app), "{id}");
        assert_eq!(
            (item.protocol, item.base_url.as_str()),
            (*protocol, *base_url),
            "{id}"
        );
        assert_eq!(item.models, *models, "{id}");
        let status = if *id == "codex/keyless" {
            PiImportStatus::NeedsKey
        } else {
            PiImportStatus::Ready
        };
        assert_eq!(item.status, status, "{id}");
    }
    assert_eq!(
        item(&preview, "ccswitch:codex/keyless").reason.as_deref(),
        Some("未配置 Key")
    );
    assert_eq!(item(&preview, "ccswitch:claude/chat").name, "Chat Relay");

    let selected: Vec<String> = expected
        .iter()
        .map(|(id, ..)| format!("ccswitch:{id}"))
        .collect();
    let selected: Vec<&str> = selected.iter().map(String::as_str).collect();
    let result = f
        .commit(
            &preview,
            &selected,
            &[("ccswitch:codex/keyless", "fixture-typed")],
        )
        .unwrap();
    assert!(
        result
            .results
            .iter()
            .all(|r| r.status == PiImportOutcome::Success),
        "{:?}",
        result.results
    );
    let (p, c, _) = f.imported("relay");
    assert_eq!(
        (p.token.as_str(), c.protocol, c.messages_auth),
        ("fixture-claude", Messages, Some(MessagesAuth::Bearer))
    );
    assert_eq!(
        p.allowed_models,
        Some(vec![
            "claude-fixture".to_owned(),
            "haiku-fixture".to_owned()
        ])
    );
    let (p, c, _) = f.imported("Chat Relay");
    assert_eq!(
        (p.token.as_str(), c.protocol, c.messages_auth),
        ("fixture-claude-chat", Chat, None)
    );
    // `ANTHROPIC_API_KEY` goes as Anthropic's own header.
    let (_, c, _) = f.imported("qoder");
    assert_eq!((c.protocol, c.messages_auth), (Messages, None));
    let (p, _, _) = f.imported("bearer");
    assert_eq!(p.token, "fixture-codex-bearer");
    let (p, _, _) = f.imported("keyless");
    assert_eq!(p.token, "fixture-typed");
    let (p, c, _) = f.imported("Team");
    assert_eq!(
        (p.token.as_str(), c.messages_auth),
        ("fixture-env-key", Some(MessagesAuth::Bearer))
    );
    assert_eq!(c.headers["x-team"], "fixture-team");
    let (p, c, _) = f.imported("wb");
    assert_eq!(
        (p.base_url.as_str(), c.protocol),
        ("https://wb.example.invalid/v1", Chat)
    );
    // CC Switch's database is left as it was.
    assert_eq!(
        db.query_row("SELECT count(*) FROM providers", [], |r| r.get::<_, i64>(0))
            .unwrap(),
        rows.len() as i64
    );
}

#[test]
fn cc_switch_s_database_is_only_read() {
    let f = fixture();
    let card = row(
        "claude",
        "relay",
        json!({"env": {"ANTHROPIC_BASE_URL": "https://claude.example.invalid", "ANTHROPIC_AUTH_TOKEN": "fixture-claude"}}),
    );
    // While CC Switch runs, its database is in WAL mode with its log beside
    // it, and what is in the log is read too. CC Switch is another process:
    // its files are copied, as one process shares a file's locks and log
    // index among its own connections.
    let live = f.temp.path().join("live");
    let db = database_in(&live, &[]);
    let mode: String = db
        .query_row("PRAGMA journal_mode=WAL", [], |r| r.get(0))
        .unwrap();
    assert_eq!(mode, "wal");
    db.execute(
        "INSERT INTO providers (id, app_type, name, settings_config) VALUES (?1, ?2, ?3, ?4)",
        rusqlite::params![card.id, card.app, card.name, card.settings.to_string()],
    )
    .unwrap();
    std::fs::create_dir_all(&f.cc_switch).unwrap();
    for name in ["cc-switch.db", "cc-switch.db-wal", "cc-switch.db-shm"] {
        std::fs::copy(live.join(name), f.cc_switch.join(name)).unwrap();
    }
    let before = files(&f.cc_switch);
    let preview = f.preview();
    assert_eq!(
        item(&preview, "ccswitch:claude/relay").status,
        PiImportStatus::Ready
    );
    unchanged(&before, &f.cc_switch);

    // Once it has quit, the file alone, and nothing is made beside it.
    drop(db);
    assert!(!live.join("cc-switch.db-wal").exists());
    for name in ["cc-switch.db-wal", "cc-switch.db-shm"] {
        std::fs::remove_file(f.cc_switch.join(name)).unwrap();
    }
    std::fs::copy(live.join("cc-switch.db"), f.database_path()).unwrap();
    let before = files(&f.cc_switch);
    let preview = f.preview();
    assert_eq!(preview.items.len(), 1);
    unchanged(&before, &f.cc_switch);
    assert_eq!(before.keys().collect::<Vec<_>>(), ["cc-switch.db"]);
}

#[test]
fn cc_switch_s_older_keeping_is_read_too() {
    let f = fixture();
    // Before its database: one `config.json`, a section for each app.
    std::fs::create_dir_all(&f.cc_switch).unwrap();
    let config = json!({
        "version": 2,
        "claude": {
            "current": "relay",
            "providers": {
                "relay": {
                    "id": "relay",
                    "name": "Relay",
                    "settingsConfig": {"env": {"ANTHROPIC_BASE_URL": "https://claude.example.invalid", "ANTHROPIC_AUTH_TOKEN": "fixture-claude"}},
                    "sortIndex": 1,
                },
                "official": {"id": "official", "name": "Claude Official", "settingsConfig": {"env": {}}, "category": "official"},
            },
        },
        "codex": {
            "current": "chat",
            "providers": {
                "chat": {
                    "id": "chat",
                    "name": "Chat",
                    "settingsConfig": {
                        "auth": {"OPENAI_API_KEY": "fixture-codex"},
                        "config": "model_provider = \"custom\"\n[model_providers.custom]\nbase_url = \"https://codex.example.invalid/v1\"\nwire_api = \"chat\"\n",
                    },
                    "meta": {},
                },
            },
        },
        "mcp": {"claude": {"servers": {}}},
    });
    std::fs::write(f.cc_switch.join("config.json"), format!("\u{feff}{config}")).unwrap();
    let preview = f.preview();
    assert_eq!(note(&preview), None);
    let ids: Vec<&str> = preview.items.iter().map(|i| i.id.as_str()).collect();
    assert_eq!(ids, ["ccswitch:claude/relay", "ccswitch:codex/chat"]);
    assert_eq!(
        item(&preview, "ccswitch:codex/chat").protocol,
        Protocol::ChatCompletions
    );
    let result = f.commit(&preview, &["ccswitch:claude/relay"], &[]).unwrap();
    assert_eq!(
        outcome(&result, "ccswitch:claude/relay").0,
        PiImportOutcome::Success
    );
    assert_eq!(f.imported("Relay").0.token, "fixture-claude");

    // A database, once there, is read instead; one made by an older CC
    // Switch lacks some columns.
    std::fs::remove_file(f.cc_switch.join("config.json")).unwrap();
    let db = rusqlite::Connection::open(f.database_path()).unwrap();
    db.execute_batch(
        "CREATE TABLE providers (id TEXT NOT NULL, app_type TEXT NOT NULL, name TEXT NOT NULL, settings_config TEXT NOT NULL, PRIMARY KEY (id, app_type))",
    )
    .unwrap();
    db.execute(
        "INSERT INTO providers VALUES ('gem', 'gemini', 'Gem', ?1)",
        [json!({"env": {"GOOGLE_GEMINI_BASE_URL": "https://gemini.example.invalid", "GEMINI_API_KEY": "fixture-gemini"}}).to_string()],
    )
    .unwrap();
    drop(db);
    let preview = f.preview();
    let ids: Vec<&str> = preview.items.iter().map(|i| i.id.as_str()).collect();
    assert_eq!(ids, ["ccswitch:gemini/gem"]);
}

#[test]
fn a_card_whose_id_cannot_be_read_is_not_listed() {
    let f = fixture();
    let card = |host: &str| json!({"env": {"ANTHROPIC_BASE_URL": format!("https://{host}.example.invalid"), "ANTHROPIC_AUTH_TOKEN": "fixture-claude"}});
    let db = f.database(&[row("claude", "relay", card("relay"))]);
    // Ids that are not text: read as none, both would be the same item.
    for (id, name) in [(vec![1u8], "one"), (vec![2u8], "two")] {
        db.execute(
            "INSERT INTO providers (id, app_type, name, settings_config) VALUES (?1, 'claude', ?2, ?3)",
            rusqlite::params![id, name, card(name).to_string()],
        )
        .unwrap();
    }
    drop(db);
    let preview = f.preview();
    let ids: Vec<&str> = preview.items.iter().map(|i| i.id.as_str()).collect();
    assert_eq!(ids, ["ccswitch:claude/relay"]);
}

#[test]
fn cc_switch_s_group_says_why_it_lists_nothing() {
    let f = fixture();
    f.models_json(
        r#"{ "providers": { "one": { "baseUrl": "https://one.example.invalid/v1", "api": "openai-responses", "apiKey": "fixture-one", "models": [{ "id": "r" }] } } }"#,
    );
    let preview = f.preview();
    assert_eq!(note(&preview), Some("未找到 CC Switch"));
    assert_eq!(preview.items.len(), 1);
    let shown = serde_json::to_value(&preview).unwrap();
    assert_eq!(shown["notes"], json!({"ccswitch": "未找到 CC Switch"}));

    std::fs::create_dir_all(&f.cc_switch).unwrap();
    std::fs::write(f.cc_switch.join("config.json"), "{ not json").unwrap();
    assert_eq!(
        note(&f.preview()),
        Some("CC Switch 的 config.json 无法解析，未列出其中的供应商")
    );
    std::fs::write(f.database_path(), "not a database").unwrap();
    let preview = f.preview();
    assert_eq!(
        note(&preview),
        Some("CC Switch 的数据库无法读取，未列出其中的供应商")
    );
    // pi's own are listed all the same.
    assert_eq!(preview.items.len(), 1);
    assert!(preview.token.is_some());

    std::fs::remove_file(f.database_path()).unwrap();
    let _db = f.database(&[Row {
        category: Some("official"),
        ..row("codex", "official", json!({"auth": {}, "config": ""}))
    }]);
    assert_eq!(note(&f.preview()), Some("CC Switch 中没有可导入的供应商"));
}

#[test]
fn a_card_listed_already_or_had_already_is_said_to_be() {
    let f = fixture();
    // CC Switch keeps the providers of pi's own `models.json` too.
    f.models_json(
        r#"{ "providers": { "team": { "baseUrl": "https://team.example.invalid/v1", "api": "openai-completions", "apiKey": "fixture-team", "models": [{ "id": "t" }] } } }"#,
    );
    f.edit(json!({
        "op": "savePiProvider",
        "name": "Relay",
        "baseUrl": "https://claude.example.invalid/v1",
        "token": "fixture-claude",
        "protocol": "messages",
        "messagesAuth": "bearer",
    }));
    let _db = f.database(&[
        row(
            "pi",
            "team",
            json!({"baseUrl": "https://team.example.invalid/v1/", "api": "openai-completions", "apiKey": "fixture-team", "models": [{"id": "t"}]}),
        ),
        row(
            "claude",
            "relay",
            json!({"env": {"ANTHROPIC_BASE_URL": "https://claude.example.invalid", "ANTHROPIC_AUTH_TOKEN": "fixture-claude"}}),
        ),
        Row {
            name: "Relay",
            ..row(
                "codex",
                "relay",
                json!({"auth": {"OPENAI_API_KEY": "fixture-codex"}, "config": "model_provider = \"custom\"\n[model_providers.custom]\nbase_url = \"https://claude.example.invalid/v1\"\n"}),
            )
        },
    ]);
    let preview = f.preview();
    let ids: Vec<&str> = preview.items.iter().map(|i| i.id.as_str()).collect();
    assert_eq!(
        ids,
        ["pi:team", "ccswitch:claude/relay", "ccswitch:codex/relay"]
    );
    assert_eq!(
        item(&preview, "ccswitch:claude/relay").status,
        PiImportStatus::Imported
    );
    // A name pi's gateway has already is told apart by the app.
    let result = f
        .commit(
            &preview,
            &["ccswitch:claude/relay", "ccswitch:codex/relay"],
            &[],
        )
        .unwrap();
    assert_eq!(
        outcome(&result, "ccswitch:claude/relay"),
        (PiImportOutcome::Skipped, Some("已导入".into()))
    );
    assert_eq!(
        outcome(&result, "ccswitch:codex/relay").0,
        PiImportOutcome::Success
    );
    assert_eq!(f.imported("Relay (Codex)").1.protocol, Protocol::Responses);
}

#[test]
fn a_key_sent_another_way_is_another_provider() {
    let f = fixture();
    // pi sends this key as a bearer token; CC Switch keeps the same address
    // and key for Claude Code twice: as a token and as an API key.
    f.models_json(
        r#"{ "providers": { "relay": { "baseUrl": "https://relay.example.invalid", "api": "anthropic-messages", "apiKey": "fixture-relay", "authHeader": true, "models": [{ "id": "m" }] } } }"#,
    );
    let _db = f.database(&[
        row(
            "claude",
            "token",
            json!({"env": {"ANTHROPIC_BASE_URL": "https://relay.example.invalid", "ANTHROPIC_AUTH_TOKEN": "fixture-relay"}}),
        ),
        row(
            "claude",
            "key",
            json!({"env": {"ANTHROPIC_BASE_URL": "https://relay.example.invalid", "ANTHROPIC_API_KEY": "fixture-relay"}}),
        ),
    ]);
    // The token is what pi's own item is; the API key is listed apart.
    let preview = f.preview();
    let ids: Vec<&str> = preview.items.iter().map(|i| i.id.as_str()).collect();
    assert_eq!(ids, ["pi:relay", "ccswitch:claude/key"]);
    assert!(preview
        .items
        .iter()
        .all(|i| i.status == PiImportStatus::Ready));
    // A provider sending the key as `x-api-key` is not the bearer one.
    let result = f.commit(&preview, &["ccswitch:claude/key"], &[]).unwrap();
    assert_eq!(
        outcome(&result, "ccswitch:claude/key").0,
        PiImportOutcome::Success
    );
    assert_eq!(f.imported("key").1.messages_auth, None);
    let preview = f.preview();
    assert_eq!(item(&preview, "pi:relay").status, PiImportStatus::Ready);
    assert_eq!(
        item(&preview, "ccswitch:claude/key").status,
        PiImportStatus::Imported
    );
    let result = f.commit(&preview, &["pi:relay"], &[]).unwrap();
    assert_eq!(outcome(&result, "pi:relay").0, PiImportOutcome::Success);
    assert_eq!(
        f.imported("relay").1.messages_auth,
        Some(MessagesAuth::Bearer)
    );
    // Each is had now, by the way it sends its key.
    let preview = f.preview();
    assert_eq!(item(&preview, "pi:relay").status, PiImportStatus::Imported);
    assert_eq!(
        item(&preview, "ccswitch:claude/key").status,
        PiImportStatus::Imported
    );
    assert_eq!(preview.items.len(), 2);
    assert_eq!(preview.token, None);
}

#[test]
fn one_import_takes_a_key_sent_two_ways_as_two_providers() {
    let f = fixture();
    f.models_json(
        r#"{ "providers": {
    "bearer": { "baseUrl": "https://relay.example.invalid", "api": "anthropic-messages", "apiKey": "fixture-relay", "authHeader": true, "models": [{ "id": "m" }] },
    "plain": { "baseUrl": "https://relay.example.invalid", "api": "anthropic-messages", "apiKey": "fixture-relay", "models": [{ "id": "m" }] }
  } }"#,
    );
    let preview = f.preview();
    let result = f.commit(&preview, &["pi:bearer", "pi:plain"], &[]).unwrap();
    assert_eq!(outcome(&result, "pi:bearer").0, PiImportOutcome::Success);
    assert_eq!(outcome(&result, "pi:plain").0, PiImportOutcome::Success);
    assert_eq!(result.state.providers.len(), 2);
    // A link names no way of sending the key: one that is had either way is
    // had, as before.
    let store = f.pi.0.inner.lock().store.clone();
    assert!(store.holds(
        "https://relay.example.invalid",
        "fixture-relay",
        Protocol::Messages,
        None
    ));
}

#[test]
fn the_import_s_edit_is_never_read_from_a_request() {
    assert!(serde_json::from_value::<Edit>(json!({"op": "importCopies", "copies": []})).is_err());
}

#[test]
fn jsonc_is_blanked_in_place() {
    let text = "{\r\n  // note, \"x\"\r\n  \"a\": \"//not /* a comment */\", /* block\n , */\n  \"b\": [1, 2, /* c */ ],\n  \"c\": \"\\\"//\", // 注释\n}";
    let blank = blank_jsonc(text);
    assert_eq!(blank.len(), text.len());
    assert_eq!(blank.matches('\n').count(), text.matches('\n').count());
    let value: Value = serde_json::from_str(&blank).unwrap();
    assert_eq!(
        value,
        json!({"a": "//not /* a comment */", "b": [1, 2], "c": "\"//"})
    );
    // Where something parses, it is where it was.
    let at = text.find("\"b\"").unwrap();
    assert_eq!(&blank[at..at + 3], "\"b\"");
    // An unclosed comment runs to the end.
    assert_eq!(blank_jsonc("{} /* open"), format!("{{}}{}", " ".repeat(8)));
}

#[test]
fn values_are_read_as_pi_reads_them_without_running_anything() {
    let value = |text: &str| resolve(text, &env);
    let literal = |text: &str| Resolved::Value(text.to_owned());
    assert_eq!(value("sk-plain"), literal("sk-plain"));
    assert_eq!(value("a$$b"), literal("a$b"));
    assert_eq!(value("$!not-a-command"), literal("!not-a-command"));
    assert_eq!(value("ends-with$"), literal("ends-with$"));
    assert_eq!(value("$1-not-a-name"), literal("$1-not-a-name"));
    assert_eq!(value("${not-a-name}"), literal("${not-a-name}"));
    assert_eq!(value("${}"), literal("${}"));
    assert_eq!(value("${UNCLOSED"), literal("${UNCLOSED"));
    assert_eq!(value("$PI_FIXTURE_KEY"), literal("fixture-env-key"));
    assert_eq!(value("${PI_FIXTURE_KEY}"), literal("fixture-env-key"));
    assert_eq!(
        value("$PI_FIXTURE_UNSET"),
        Resolved::Unset("PI_FIXTURE_UNSET".into())
    );
    assert_eq!(value("Bearer $PI_FIXTURE_KEY"), Resolved::Interpolated);
    assert_eq!(
        value("$PI_FIXTURE_KEY$PI_FIXTURE_KEY"),
        Resolved::Interpolated
    );
    assert_eq!(value("${PI_FIXTURE_KEY}-x"), Resolved::Interpolated);
    assert_eq!(value("!echo fixture"), Resolved::Command);
    assert_eq!(value(""), literal(""));
}
