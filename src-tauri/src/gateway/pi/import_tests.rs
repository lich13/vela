use super::*;
use serde_json::json;

struct Fixture {
    temp: tempfile::TempDir,
    /// pi's directory, where its `models.json` is written when a test has one.
    home: PathBuf,
    codex: Gateway,
    claude: Gateway,
    agy: Gateway,
    grok: Gateway,
    dsh: Gateway,
    pi: Gateway,
}

fn fixture() -> Fixture {
    let temp = tempfile::tempdir().unwrap();
    let data = temp.path().join("data");
    let codex = Gateway::new(data.clone()).unwrap();
    let claude = codex.companion(data.join("claude")).unwrap();
    let agy = codex.agy_companion(data.join("agy")).unwrap();
    let grok = codex.grok_companion(data.join("grok")).unwrap();
    let dsh = codex.dsh_companion(data.join("dsh")).unwrap();
    let pi = codex.pi_companion(data.join("pi")).unwrap();
    let home = temp.path().join("pi-home");
    Fixture {
        temp,
        home,
        codex,
        claude,
        agy,
        grok,
        dsh,
        pi,
    }
}

/// The value pi's configuration may stand for; no other variable has one.
fn env(name: &str) -> Option<String> {
    (name == "PI_FIXTURE_KEY").then(|| "fixture-env-key".into())
}

impl Fixture {
    /// Edits `gateway` from what a form would send; answers the last
    /// provider's id.
    fn edit(&self, gateway: &Gateway, edit: Value) -> String {
        let edit: Edit = serde_json::from_value(edit).unwrap();
        let view = gateway
            .edit(
                edit,
                &gateway.view().revision,
                &self.temp.path().join("home"),
            )
            .unwrap();
        view.providers
            .last()
            .map(|p| p.id.clone())
            .unwrap_or_default()
    }
    fn preview(&self) -> PiImportPreview {
        self.pi
            .preview_pi_import_with(
                &self.home,
                &[&self.codex, &self.claude, &self.agy, &self.grok, &self.dsh],
                &env,
            )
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

#[test]
fn each_platform_s_provider_comes_in_as_pi_s_own() {
    let f = fixture();
    let codex = f.edit(
        &f.codex,
        json!({
            "op": "saveProvider",
            "name": "Relay",
            "baseUrl": "https://codex.example.invalid/v1",
            "token": "fixture-codex-key",
            "quotaAccessToken": "fixture-codex-quota",
            "bufferCompleteResponse": true,
            "endlessMode": true,
            "upstreamRetrySeconds": 40,
            "normalRetrySeconds": 5,
            "limitRetrySeconds": 50,
            "limitRestSeconds": 9,
            "retryIntensity": 7,
            "riskCodes": [503],
            "takeCompaction": true,
            "takeWebSearch": true,
        }),
    );
    for edit in [
        json!({"op": "concurrencyProvider", "id": codex, "maxConcurrency": 3}),
        json!({"op": "rpmProvider", "id": codex, "maxRpm": 60}),
        json!({"op": "queueProvider", "id": codex, "queued": false}),
        json!({"op": "modelsProvider", "id": codex, "allowedModels": ["gpt-fixture"]}),
        json!({"op": "takeoverProvider", "id": codex, "takeNewThreads": true, "handoffAfterCompaction": true}),
        json!({"op": "endpointsProvider", "id": codex, "baseUrls": ["https://codex-backup.example.invalid/v1"]}),
    ] {
        f.edit(&f.codex, edit);
    }
    let claude = f.edit(
        &f.claude,
        json!({
            "op": "saveProvider",
            "name": "Relay",
            "baseUrl": "https://claude.example.invalid",
            "token": "fixture-claude-key",
            "endOnMessageStop": true,
            "filterCountTokens": true,
            "endlessMode": true,
        }),
    );
    f.edit(
        &f.claude,
        json!({"op": "modelsProvider", "id": claude, "allowedModels": ["claude-sonnet-fixture", "claude-opus-fixture", "glm-fixture"]}),
    );
    f.edit(
        &f.claude,
        json!({"op": "modelMapProvider", "id": claude, "mapping": {"claude-sonnet-fixture": "glm-fixture"}}),
    );
    let vertex = f.edit(
        &f.claude,
        json!({
            "op": "saveProvider",
            "name": "Vertex",
            "baseUrl": "https://aiplatform.googleapis.com/v1/publishers/anthropic",
            "token": "fixture-vertex-key",
        }),
    );
    let agy = f.edit(
        &f.agy,
        json!({
            "op": "saveProvider",
            "name": "Gemini",
            "baseUrl": "https://gemini.example.invalid",
            "token": "fixture-agy-key",
        }),
    );
    f.edit(
        &f.agy,
        json!({"op": "modelsProvider", "id": agy, "allowedModels": ["gemini-fixture"]}),
    );
    let grok = f.edit(
        &f.grok,
        json!({
            "op": "saveGrokProvider",
            "name": "Grok Relay",
            "baseUrl": "https://grok.example.invalid/v1",
            "token": "fixture-grok-key",
            "protocol": "messages",
            "takeWebSearch": false,
        }),
    );
    {
        let mut s = f.grok.0.inner.lock();
        let connection = s
            .editable_mut()
            .store
            .grok_connections
            .get_mut(&grok)
            .unwrap();
        connection
            .headers
            .insert("x-tenant".into(), "fixture-tenant".into());
        connection
            .query
            .insert("api-version".into(), "fixture".into());
    }
    let dsh = f.edit(
        &f.dsh,
        json!({
            "op": "saveDshProvider",
            "name": "DeepSeek",
            "baseUrl": "https://deepseek.example.invalid/v1",
            "token": "fixture-dsh-key",
            "protocol": "chat_completions",
            "endlessMode": true,
            "takeWebSearch": true,
        }),
    );
    f.edit(
        &f.dsh,
        json!({"op": "dshModelsProvider", "id": dsh, "mapping": {"deepseek-flash": "ds-flash-up", "deepseek-v4-pro": "ds-pro-up"}}),
    );
    // pi has a provider of one of these names already.
    f.edit(
        &f.pi,
        json!({
            "op": "savePiProvider",
            "name": "Gemini",
            "baseUrl": "https://other.example.invalid/v1",
            "token": "fixture-other",
            "protocol": "responses",
        }),
    );

    let preview = f.preview();
    // What the window is shown names no key.
    let shown = serde_json::to_string(&preview).unwrap();
    for secret in [
        "fixture-codex-key",
        "fixture-codex-quota",
        "fixture-claude-key",
        "fixture-vertex-key",
        "fixture-agy-key",
        "fixture-grok-key",
        "fixture-dsh-key",
        "fixture-tenant",
    ] {
        assert!(!shown.contains(secret), "{secret} shown");
    }
    assert_eq!(preview.error, None);
    let codex_id = format!("codex:{codex}");
    let claude_id = format!("claude:{claude}");
    let vertex_id = format!("claude:{vertex}");
    let agy_id = format!("antigravity:{agy}");
    let grok_id = format!("grok:{grok}");
    let dsh_id = format!("dsh:{dsh}");
    let expected = [
        (
            &codex_id,
            PiImportSource::Codex,
            Protocol::Responses,
            vec!["gpt-fixture"],
        ),
        (
            &claude_id,
            PiImportSource::Claude,
            Protocol::Messages,
            vec!["glm-fixture", "claude-opus-fixture"],
        ),
        (
            &vertex_id,
            PiImportSource::Claude,
            Protocol::Messages,
            vec![],
        ),
        (
            &agy_id,
            PiImportSource::Agy,
            Protocol::GeminiNative,
            vec!["gemini-fixture"],
        ),
        (&grok_id, PiImportSource::Grok, Protocol::Messages, vec![]),
        (
            &dsh_id,
            PiImportSource::Dsh,
            Protocol::ChatCompletions,
            vec!["ds-flash-up", "ds-pro-up"],
        ),
    ];
    assert_eq!(preview.items.len(), expected.len());
    for (id, source, protocol, models) in &expected {
        let item = item(&preview, id);
        assert_eq!((item.source, item.protocol), (*source, *protocol), "{id}");
        assert_eq!(item.models, *models, "{id}");
        assert_eq!(item.status, PiImportStatus::Ready, "{id}");
    }
    assert_eq!(
        item(&preview, &claude_id).base_url,
        "https://claude.example.invalid/v1"
    );

    let ids: Vec<&str> = expected.iter().map(|(id, ..)| id.as_str()).collect();
    let result = f.commit(&preview, &ids, &[]).unwrap();
    assert!(result
        .results
        .iter()
        .all(|r| r.status == PiImportOutcome::Success && r.error.is_none()));
    assert_eq!(result.state.providers.len(), 7);

    // Codex: everything its form sets that pi's has too; nothing else.
    let (p, c, store) = f.imported("Relay");
    assert_eq!(
        (p.base_url.as_str(), p.token.as_str()),
        ("https://codex.example.invalid/v1", "fixture-codex-key")
    );
    assert_eq!(store.quota_access_tokens[&p.id], "fixture-codex-quota");
    assert_eq!(
        store.provider_endpoints[&p.id],
        ["https://codex-backup.example.invalid/v1"]
    );
    assert_eq!((p.max_concurrency, p.max_rpm, p.queued), (3, 60, false));
    assert!(p.buffer_complete_response && p.endless_mode);
    assert_eq!((p.upstream_retry_seconds, p.normal_retry_seconds), (40, 5));
    assert_eq!(
        (
            p.limit_retry_seconds,
            p.limit_rest_seconds,
            p.retry_intensity
        ),
        (Some(50), Some(9), Some(7))
    );
    assert_eq!(p.risk_codes, Some(vec![503]));
    assert_eq!(p.allowed_models, Some(vec!["gpt-fixture".to_owned()]));
    assert!(!p.take_new_threads && !p.handoff_after_compaction);
    assert!(!store.delegates.contains_key(&p.id));
    assert_eq!((c.protocol, c.messages_auth), (Protocol::Responses, None));
    let source = f.codex.0.inner.lock().store.providers[0].clone();
    assert_ne!((&p.id, &p.version), (&source.id, &source.version));

    // Claude Code: its key sent as it was, as a bearer token; the models its
    // mapping sent upstream; none of what only its form has.
    let (p, c, store) = f.imported("Relay (Claude Code)");
    assert_eq!(
        (c.protocol, c.messages_auth),
        (Protocol::Messages, Some(MessagesAuth::Bearer))
    );
    assert_eq!(
        p.allowed_models,
        Some(vec![
            "glm-fixture".to_owned(),
            "claude-opus-fixture".to_owned()
        ])
    );
    assert!(!p.end_on_message_stop && !p.filter_count_tokens);
    // Claude Code's own risk code, which would otherwise be lost.
    assert_eq!(p.risk_codes, Some(vec![520]));
    assert!(!store.model_maps.contains_key(&p.id));
    let (p, c, _) = f.imported("Vertex");
    assert_eq!(
        p.base_url,
        "https://aiplatform.googleapis.com/v1/publishers/anthropic"
    );
    assert_eq!(
        (c.protocol, c.messages_auth),
        (Protocol::Messages, Some(MessagesAuth::Bearer))
    );

    let (p, c, _) = f.imported("Gemini (Antigravity)");
    assert_eq!(c.protocol, Protocol::GeminiNative);
    assert_eq!(p.allowed_models, Some(vec!["gemini-fixture".to_owned()]));

    let (_, c, store) = f.imported("Grok Relay");
    assert_eq!(c.protocol, Protocol::Messages);
    assert_eq!(c.headers["x-tenant"], "fixture-tenant");
    assert_eq!(c.query["api-version"], "fixture");
    assert!(store.delegates.is_empty());

    let (p, c, store) = f.imported("DeepSeek");
    assert_eq!(c.protocol, Protocol::ChatCompletions);
    assert_eq!(
        p.allowed_models,
        Some(vec!["ds-flash-up".to_owned(), "ds-pro-up".to_owned()])
    );
    assert_eq!(p.risk_codes, Some(vec![524]));
    assert!(store.dsh_models.is_empty());
    assert!(p.endless_mode);

    // The view shows each on its protocol.
    let view = result.state;
    let shown = view
        .providers
        .iter()
        .find(|p| p.name == "Relay (Claude Code)")
        .unwrap();
    assert_eq!(shown.protocol, Some(Protocol::Messages));
    assert_eq!(shown.messages_auth, Some(MessagesAuth::Bearer));
}

#[test]
fn what_pi_has_is_not_imported_again() {
    let f = fixture();
    let codex = f.edit(
        &f.codex,
        json!({"op": "saveProvider", "baseUrl": "https://same.example.invalid/v1", "token": "fixture-same"}),
    );
    // The same address and key on another protocol is another provider.
    let claude = f.edit(
        &f.claude,
        json!({"op": "saveProvider", "baseUrl": "https://same.example.invalid", "token": "fixture-same"}),
    );
    // Two of the same in one import: the second is skipped.
    let grok = f.edit(
        &f.grok,
        json!({"op": "saveGrokProvider", "baseUrl": "https://chat.example.invalid/v1", "token": "fixture-chat", "protocol": "chat_completions"}),
    );
    let dsh = f.edit(
        &f.dsh,
        json!({"op": "saveDshProvider", "baseUrl": "https://chat.example.invalid/v1/chat/completions", "token": "fixture-chat", "protocol": "chat_completions"}),
    );
    let ids = [
        format!("codex:{codex}"),
        format!("claude:{claude}"),
        format!("grok:{grok}"),
        format!("dsh:{dsh}"),
    ];
    let ids: Vec<&str> = ids.iter().map(String::as_str).collect();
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
    let codex = f.edit(
        &f.codex,
        json!({"op": "saveProvider", "baseUrl": "https://one.example.invalid/v1", "token": "fixture-one"}),
    );
    let id = format!("codex:{codex}");
    let preview = f.preview();
    f.pi.cancel_pi_import("another-token");
    f.pi.cancel_pi_import(preview.token.as_deref().unwrap());
    assert_eq!(
        f.commit(&preview, &[&id], &[]).err().unwrap().code,
        code::CONFLICT
    );

    let preview = f.preview();
    let result = f.commit(&preview, &[&id, "codex:missing"], &[]).unwrap();
    assert_eq!(outcome(&result, &id).0, PiImportOutcome::Success);
    assert_eq!(outcome(&result, "codex:missing").0, PiImportOutcome::Failed);
    assert_eq!(
        f.commit(&preview, &[&id], &[]).err().unwrap().code,
        code::CONFLICT
    );
    // A changed gateway is not written over.
    let preview = {
        f.edit(
            &f.codex,
            json!({"op": "saveProvider", "baseUrl": "https://two.example.invalid/v1", "token": "fixture-two"}),
        );
        f.preview()
    };
    f.edit(&f.pi, json!({"op": "mode", "mode": "auto"}));
    let two = preview
        .items
        .iter()
        .find(|i| i.status == PiImportStatus::Ready)
        .unwrap();
    assert_eq!(
        f.commit(&preview, &[&two.id], &[]).err().unwrap().code,
        code::CONFLICT
    );
    // Nor is the gateway of another client asked.
    assert_eq!(
        f.codex
            .preview_pi_import_with(&f.home, &[], &env)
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
  // The gateway's own node is never listed.
  "providers": {
    "vela": { "baseUrl": "http://127.0.0.1:43721/v1", "api": "openai-responses", "apiKey": "fixture-vela", "models": [{ "id": "m" }] },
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
    assert!(preview.items.iter().all(|i| i.source == PiImportSource::Pi));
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
    let codex = f.edit(
        &f.codex,
        json!({"op": "saveProvider", "baseUrl": "https://codex.example.invalid/v1", "token": "fixture-codex"}),
    );
    // An address the gateway would not take now, whatever kept it.
    f.codex
        .0
        .inner
        .lock()
        .editable_mut()
        .store
        .providers
        .iter_mut()
        .find(|p| p.id == codex)
        .unwrap()
        .base_url =
        "https://fixture-user:fixture-pass@codex.example.invalid/v1?key=fixture-query".into();
    f.models_json(
        r#"{ "providers": {
    "userinfo": { "baseUrl": "https://fixture-user:fixture-pass@userinfo.example.invalid/v1", "api": "openai-responses", "apiKey": "fixture-a", "models": [{ "id": "r" }] },
    "query": { "baseUrl": "https://query.example.invalid/v1?key=fixture-query", "api": "openai-responses", "apiKey": "fixture-b", "models": [{ "id": "r" }] },
    "unknown": { "baseUrl": "https://fixture-user:fixture-pass@unknown.example.invalid/v1?key=fixture-query", "api": "openai-codex-responses", "apiKey": "fixture-c", "models": [{ "id": "r" }] },
    "plain": { "baseUrl": "https://plain.example.invalid", "api": "openai-responses", "apiKey": "fixture-d", "models": [{ "id": "r" }] }
  } }"#,
    );
    let preview = f.preview();
    let shown = serde_json::to_string(&preview).unwrap();
    for secret in ["fixture-user", "fixture-pass", "fixture-query"] {
        assert!(!shown.contains(secret), "{secret} shown");
    }
    for id in [
        format!("codex:{codex}"),
        "pi:userinfo".into(),
        "pi:query".into(),
        "pi:unknown".into(),
    ] {
        let item = item(&preview, &id);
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
    f.edit(
        &f.codex,
        json!({"op": "saveProvider", "baseUrl": "https://one.example.invalid/v1", "token": "fixture-one"}),
    );
    f.models_json("{ \"providers\": { \"x\": ");
    let preview = f.preview();
    assert_eq!(
        preview.error.as_deref(),
        Some("pi 的 models.json 无法解析，未列出其中的供应商")
    );
    // The other platforms' providers are still listed.
    assert_eq!(preview.items.len(), 1);
    assert!(preview.token.is_some());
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
