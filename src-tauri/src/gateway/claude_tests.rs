use super::*;
use crate::gateway::test_support::form;

pub(super) async fn claude_fixture(
    base: &str,
    token: &str,
) -> (tempfile::TempDir, Gateway, Gateway, PathBuf) {
    let t = tempfile::tempdir().unwrap();
    let codex = Gateway::new(t.path().join("data")).unwrap();
    let claude = codex.companion(t.path().join("data/claude")).unwrap();
    let home = t.path().join("claude-home");
    let text = serde_json::to_vec_pretty(&serde_json::json!({"env":{"ANTHROPIC_BASE_URL":base,"ANTHROPIC_AUTH_TOKEN":token},"permissions":{"deny":["Bash"]}})).unwrap();
    storage::atomic_write(&home.join("settings.json"), &text, None).unwrap();
    claude.import_initial(&home).unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    claude
        .set_listener_port(
            listener.local_addr().unwrap().port(),
            &claude.listener_view().revision,
        )
        .unwrap();
    drop(listener);
    (t, codex, claude, home)
}

#[tokio::test]
async fn native_models_paginate_and_config_conflicts_recover_independently() {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let copy = seen.clone();
    let port = server(move |req| {
        let copy = copy.clone();
        async move {
            assert_eq!(req.headers()["anthropic-version"], "2023-06-01");
            copy.lock().push(req.uri().to_string());
            let page = if req.uri().query().is_some() {
                r#"{"data":[{"id":"Claude-B"}],"has_more":false}"#
            } else {
                r#"{"data":[{"id":"Claude-A"}],"has_more":true,"last_id":"Claude-A"}"#
            };
            Response::new(full(page))
        }
    })
    .await;
    let (_temp, codex, claude, home) =
        claude_fixture(&format!("http://127.0.0.1:{port}/deployment"), "test-key").await;
    let models = claude
        .list_models(&claude.view().providers[0].id, true)
        .await
        .unwrap();
    assert_eq!(models.models, ["Claude-A", "Claude-B"]);
    assert_eq!(
        *seen.lock(),
        [
            "/deployment/v1/models",
            "/deployment/v1/models?after_id=Claude-A"
        ]
    );

    claude.start(&claude.view().revision, &home).await.unwrap();
    let current = std::fs::read_to_string(home.join("settings.json")).unwrap();
    let foreign = current.replace("\"permissions\"", "\"externalPermissions\"");
    std::fs::write(home.join("settings.json"), &foreign).unwrap();
    claude.stop_for_exit().await.unwrap();
    assert!(std::fs::read_to_string(home.join("settings.json"))
        .unwrap()
        .contains("externalPermissions"));
    claude.resume(&home).await.unwrap();
    let managed = std::fs::read_to_string(home.join("settings.json")).unwrap();
    let changed = super::super::claude_config::patch(
        &managed,
        &takeover::Pair::new("https://external.invalid", "external-key"),
    )
    .unwrap();
    std::fs::write(home.join("settings.json"), &changed).unwrap();
    assert!(claude.stop().await.is_err());
    assert_eq!(
        std::fs::read_to_string(home.join("settings.json")).unwrap(),
        changed
    );
    assert!(!codex.view().running);
    std::fs::write(home.join("settings.json"), managed).unwrap();
    claude.stop().await.unwrap();
}

#[tokio::test]
async fn claude_missing_settings_are_created_without_other_fields() {
    let temp = tempfile::tempdir().unwrap();
    let codex = Gateway::new(temp.path().join("data")).unwrap();
    let claude = codex.companion(temp.path().join("data/claude")).unwrap();
    let home = temp.path().join("missing-home");
    claude
        .edit(
            form(serde_json::json!({
                "baseUrl": "https://fixture.invalid/root",
                "token": "fixture-only",
            })),
            &claude.view().revision,
            &home,
        )
        .unwrap();
    let id = claude.view().providers[0].id.clone();
    claude
        .edit(Edit::Select { id }, &claude.view().revision, &home)
        .unwrap();
    let value: serde_json::Value =
        serde_json::from_slice(&std::fs::read(home.join("settings.json")).unwrap()).unwrap();
    assert_eq!(value.as_object().unwrap().len(), 1);
    assert_eq!(value["env"].as_object().unwrap().len(), 2);
    assert!(!home.join("auth.json").exists());
}

#[tokio::test]
async fn providers_are_listed_and_deleted_while_claude_has_no_settings_and_the_gateway_is_off() {
    let temp = tempfile::tempdir().unwrap();
    let data = temp.path().join("data");
    let codex = Gateway::new(data.clone()).unwrap();
    // A store that kept its providers after another tool rewrote its settings.
    let mut store = serde_json::to_value(Store::default()).unwrap();
    store["initialized"] = true.into();
    store["providers"] = serde_json::json!([
        {"id":"first","name":"First","baseUrl":"https://one.example.invalid/v1","token":"fixture-one","queued":true,"version":"one"},
        {"id":"second","name":"Second","baseUrl":"https://two.example.invalid/v1","token":"fixture-two","queued":true,"version":"two"}
    ]);
    store["settings"] = serde_json::json!({"port": 43721});
    storage::atomic_write(
        &data.join("claude/gateway.json"),
        &serde_json::to_vec(&store).unwrap(),
        None,
    )
    .unwrap();
    let claude = codex.companion(data.join("claude")).unwrap();
    // Claude Code was never set up: its directory is not there.
    let home = temp.path().join("claude-home");
    claude.import_initial(&home).unwrap();

    let view = claude.view();
    assert!(!view.running);
    assert_eq!(view.config_error, None);
    assert_eq!(view.current.state, current::Kind::Official);
    let listed: Vec<_> = view.providers.iter().map(|p| p.id.as_str()).collect();
    assert_eq!(listed, ["first", "second"]);
    for id in ["first", "second"] {
        let view = claude
            .edit(
                Edit::DeleteProvider { id: id.into() },
                &claude.view().revision,
                &home,
            )
            .unwrap();
        assert_eq!(view.config_error, None);
    }
    assert!(claude.view().providers.is_empty());
    assert!(!home.exists());
}

#[tokio::test]
async fn unreadable_claude_settings_and_an_address_lost_under_a_running_gateway_stay_errors() {
    let (_temp, _codex, claude, home) =
        claude_fixture("https://fixture.example.invalid/root", "fixture-key").await;
    let path = home.join("settings.json");
    let original = std::fs::read(&path).unwrap();
    std::fs::write(&path, b"{\"env\":").unwrap();
    assert!(claude.view().config_error.is_some());
    std::fs::write(&path, &original).unwrap();
    assert_eq!(claude.view().config_error, None);

    claude.start(&claude.view().revision, &home).await.unwrap();
    let managed = std::fs::read(&path).unwrap();
    std::fs::write(&path, b"{}").unwrap();
    assert_eq!(
        claude.view().config_error.as_deref(),
        Some("未找到可识别的连接地址")
    );
    std::fs::write(&path, managed).unwrap();
    claude.stop().await.unwrap();
}

#[tokio::test]
async fn visual_config_save_keeps_gateway_fields_and_conflicts_do_not_lose_drafts() {
    let (_temp, codex, claude, home) =
        claude_fixture("https://fixture.invalid/sub", "fixture-token").await;
    let original = claude.read_config(&home).unwrap();
    claude.start(&claude.view().revision, &home).await.unwrap();
    let managed = claude.read_config(&home).unwrap();
    assert!(managed.guarded);
    let text = managed
        .text
        .replacen('{', "{\n  \"language\": \"中文\",", 1);
    let saved = claude.save_config(&home, &text, &managed.revision).unwrap();
    assert_eq!(saved.text, text);
    assert!(
        takeover::pair_for(ClientId::Claude, &managed.text).unwrap()
            == takeover::pair_for(ClientId::Claude, &saved.text).unwrap()
    );
    let bad = text.replace("127.0.0.1", "other.invalid");
    assert_eq!(
        claude
            .save_config(&home, &bad, &saved.revision)
            .err()
            .unwrap()
            .code,
        "GATEWAY_ACTIVE"
    );
    let outside = text.replacen("中文", "English", 1);
    std::fs::write(home.join("settings.json"), &outside).unwrap();
    assert_eq!(
        claude
            .save_config(&home, &text, &saved.revision)
            .err()
            .unwrap()
            .code,
        "CONFLICT"
    );
    assert_eq!(
        std::fs::read_to_string(home.join("settings.json")).unwrap(),
        outside
    );
    claude.stop().await.unwrap();
    let stopped = claude.read_config(&home).unwrap();
    assert!(!stopped.guarded);
    assert!(stopped.text.contains("English"));
    // The provider is kept with `/v1` after its address, and written back
    // without: Claude Code adds it on its own.
    assert_eq!(
        claude.view().providers[0].base_url,
        "https://fixture.invalid/sub/v1"
    );
    let original_pair = takeover::pair_for(ClientId::Claude, &original.text).unwrap();
    let stopped_pair = takeover::pair_for(ClientId::Claude, &stopped.text).unwrap();
    assert_eq!(
        stopped_pair.base_url.as_deref(),
        Some("https://fixture.invalid/sub")
    );
    assert_eq!(stopped_pair.token, original_pair.token);
    assert!(!codex.view().running);
    assert!(!home.join("auth.json").exists());
}

#[tokio::test]
async fn editor_and_gateway_start_are_serial_and_use_revision_checks() {
    let (_temp, _codex, claude, home) =
        claude_fixture("https://fixture.invalid/sub", "fixture-token").await;
    let before = claude.read_config(&home).unwrap();
    let gateway = claude.clone();
    let target = home.clone();
    let revision = claude.view().revision;
    let start = tokio::spawn(async move { gateway.start(&revision, &target).await });
    let text = before
        .text
        .replacen('{', "{\n  \"showTurnDuration\": false,", 1);
    let result = claude.save_config(&home, &text, &before.revision);
    start.await.unwrap().unwrap();
    if let Err(e) = result {
        assert!(matches!(e.code.as_str(), "GATEWAY_ACTIVE" | "CONFLICT"));
    }
    let current = claude.read_config(&home).unwrap();
    assert!(current.guarded);
    assert!(takeover::pair_for(ClientId::Claude, &current.text)
        .unwrap()
        .base_url
        .unwrap()
        .contains("127.0.0.1"));
    claude.stop().await.unwrap();
}

#[tokio::test]
#[ignore = "Explicit real Claude CLI and provider acceptance; reads a supplied private settings file and uses an isolated home"]
async fn real_claude_http_and_cli_stream_isolated() {
    let settings =
        std::env::var_os("VELA_CLAUDE_SETTINGS").expect("private settings path required");
    let cli = std::env::var_os("VELA_CLAUDE_CLI").expect("official CLI path required");
    let original = std::fs::read(&settings).unwrap();
    let value: serde_json::Value = serde_json::from_slice(&original).unwrap();
    let base = value["env"]["ANTHROPIC_BASE_URL"].as_str().unwrap();
    let token = value["env"]["ANTHROPIC_AUTH_TOKEN"].as_str().unwrap();
    let (_temp, _codex, claude, home) = claude_fixture(base, token).await;
    let configured = value["env"]["ANTHROPIC_MODEL"]
        .as_str()
        .or_else(|| value["model"].as_str())
        .map(str::to_owned);
    let model = if let Some(model) = configured {
        model
    } else {
        let models = claude
            .list_models(&claude.view().providers[0].id, true)
            .await
            .unwrap();
        models
            .models
            .iter()
            .find(|m| m.contains("claude") && m.contains("haiku"))
            .or_else(|| {
                models
                    .models
                    .iter()
                    .find(|m| m.contains("claude") && m.contains("sonnet"))
            })
            .or_else(|| models.models.iter().find(|m| m.contains("claude")))
            .expect("provider must expose a Claude model")
            .clone()
    };
    let doc = claude.read_config(&home).unwrap();
    let mut edited: serde_json::Value = serde_json::from_str(&doc.text).unwrap();
    edited["model"] = model.clone().into();
    edited["language"] = "English".into();
    claude
        .save_config(
            &home,
            &serde_json::to_string_pretty(&edited).unwrap(),
            &doc.revision,
        )
        .unwrap();
    let before = std::fs::read(home.join("settings.json")).unwrap();
    claude.start(&claude.view().revision, &home).await.unwrap();
    let body=serde_json::to_vec(&serde_json::json!({"model":model,"max_tokens":64,"messages":[{"role":"user","content":"Reply exactly gateway-claude-ok"}]})).unwrap();
    let response = request(
        &claude,
        "/v1/messages",
        body,
        vec![
            ("anthropic-version", "2023-06-01"),
            ("content-type", "application/json"),
        ],
    )
    .await;
    let status = response.status();
    let response = response.into_body().collect().await.unwrap().to_bytes();
    let http_ok = serde_json::from_slice::<serde_json::Value>(&response)
        .ok()
        .is_some_and(|v| v["type"] == "message" && v["stop_reason"].is_string());
    claude.0.inner.lock().last_successful = None;
    let mut command = tokio::process::Command::new(cli);
    command.args([
        "-p",
        "Reply exactly gateway-claude-ok. Do not use tools.",
        "--output-format",
        "stream-json",
        "--include-partial-messages",
        "--verbose",
        "--no-session-persistence",
        "--tools",
        "",
        "--strict-mcp-config",
        "--mcp-config",
        r#"{"mcpServers":{}}"#,
        "--setting-sources",
        "user",
    ]);
    for key in [
        "ANTHROPIC_API_KEY",
        "ANTHROPIC_MODEL",
        "ANTHROPIC_AUTH_TOKEN",
        "ANTHROPIC_BASE_URL",
        "CLAUDE_CODE_OAUTH_TOKEN",
        "CLAUDE_CODE_USE_BEDROCK",
        "CLAUDE_CODE_USE_VERTEX",
        "CLAUDE_CODE_USE_FOUNDRY",
    ] {
        command.env_remove(key);
    }
    let result = tokio::time::timeout(
        Duration::from_secs(120),
        command
            .env("CLAUDE_CONFIG_DIR", &home)
            .env("CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC", "1")
            .env("DISABLE_AUTOUPDATER", "1")
            .current_dir(&home)
            .kill_on_drop(true)
            .output(),
    )
    .await;
    let completed = claude.view().last_successful.is_some();
    claude.stop().await.unwrap();
    assert_eq!(
        storage::digest(&std::fs::read(&settings).unwrap()),
        storage::digest(&original)
    );
    assert_eq!(
        storage::digest(&std::fs::read(home.join("settings.json")).unwrap()),
        storage::digest(&before)
    );
    assert!(
        status.is_success() && http_ok,
        "Claude HTTP returned status {status}; body withheld"
    );
    let output = result.expect("isolated Claude CLI timed out").unwrap();
    let stream = String::from_utf8_lossy(&output.stdout);
    let result_ok = stream
        .lines()
        .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
        .any(|v| {
            v["type"] == "result"
                && v["is_error"] == false
                && v["result"]
                    .as_str()
                    .is_some_and(|s| s.contains("gateway-claude-ok"))
        });
    if !(output.status.success() && result_ok) {
        let local = claude.0.inner.lock().store.local_token.clone();
        let safe = String::from_utf8_lossy(&output.stderr)
            .replace(token, "[redacted]")
            .replace(&local, "[redacted]");
        let summaries: Vec<_> = stream.lines().filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok()).map(|v| serde_json::json!({"type":v["type"],"subtype":v["subtype"],"is_error":v["is_error"]})).collect();
        eprintln!(
            "CLI exit {}; events {}; stderr: {}",
            output.status,
            serde_json::to_string(&summaries).unwrap(),
            safe.chars().take(2000).collect::<String>()
        );
    }
    assert!(
        output.status.success() && result_ok,
        "Claude CLI failed; private output withheld"
    );
    assert!(
        stream.contains("stream_event") && completed,
        "Claude streaming completion missing"
    );
    println!("Claude HTTP and official CLI SSE passed; isolated settings restored, real settings unchanged");
}

#[tokio::test]
async fn hint_headers_takeover_restores_original_and_preserves_external_edits() {
    for (hint_orig, watchdog_orig) in [
        (None, None),
        (Some("0"), Some("1")),
        (Some("custom"), Some("custom-watchdog")),
    ] {
        let (_temp, _codex, claude, home) =
            claude_fixture("https://example.invalid/v1", "fixture-token").await;
        let path = home.join("settings.json");
        let mut value: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        if let Some(value_before) = hint_orig {
            value["env"][super::super::claude_config::HINT_HEADERS] = value_before.into();
        }
        if let Some(watchdog_before) = watchdog_orig {
            value["env"][super::super::claude_config::STREAM_WATCHDOG] = watchdog_before.into();
        }
        std::fs::write(&path, value.to_string()).unwrap();
        claude.start(&claude.view().revision, &home).await.unwrap();
        let mut live: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(live["env"][super::super::claude_config::HINT_HEADERS], "1");
        assert_eq!(
            live["env"][super::super::claude_config::STREAM_WATCHDOG],
            "0"
        );
        live["customFixture"] = true.into();
        std::fs::write(&path, live.to_string()).unwrap();
        claude.stop().await.unwrap();
        let restored: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(
            restored["env"]
                .get(super::super::claude_config::HINT_HEADERS)
                .and_then(|v| v.as_str()),
            hint_orig
        );
        assert_eq!(
            restored["env"]
                .get(super::super::claude_config::STREAM_WATCHDOG)
                .and_then(|v| v.as_str()),
            watchdog_orig
        );
        assert_eq!(restored["customFixture"], true);
    }
}

#[tokio::test]
async fn external_managed_env_edits_are_preserved_and_legacy_journal_is_compatible() {
    let (_temp, _codex, claude, home) =
        claude_fixture("https://example.invalid/v1", "fixture-token").await;
    let path = home.join("settings.json");
    claude.start(&claude.view().revision, &home).await.unwrap();
    let live = std::fs::read_to_string(&path).unwrap();
    let mut foreign: serde_json::Value = serde_json::from_str(&live).unwrap();
    foreign["env"][super::super::claude_config::HINT_HEADERS] = "0".into();
    foreign["env"][super::super::claude_config::STREAM_WATCHDOG] = "1".into();
    let revision = storage::revision(Some(live.as_bytes()));
    claude
        .save_config(&home, &foreign.to_string(), &revision)
        .unwrap();
    claude.stop().await.unwrap();
    let after_external: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    assert_eq!(
        after_external["env"][super::super::claude_config::HINT_HEADERS],
        "0"
    );
    assert_eq!(
        after_external["env"][super::super::claude_config::STREAM_WATCHDOG],
        "1"
    );

    // Simulate a v0.29.0 recovery journal without watchdog fields.
    claude.start(&claude.view().revision, &home).await.unwrap();
    let journal_path = claude.0.data.join("gateway-recovery.json");
    let mut journal: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&journal_path).unwrap()).unwrap();
    journal["claude_hint"] = serde_json::json!({"before": "0", "existed": true});
    std::fs::write(&journal_path, journal.to_string()).unwrap();
    claude.stop().await.unwrap();
    let restored: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    assert_eq!(
        restored["env"][super::super::claude_config::HINT_HEADERS],
        "0"
    );
    assert_eq!(
        restored["env"][super::super::claude_config::STREAM_WATCHDOG],
        "0"
    );
    assert!(!journal_path.exists());
}

#[tokio::test]
async fn a_provider_is_written_back_as_claude_code_reads_an_address() {
    let (_temp, _codex, claude, home) =
        claude_fixture("https://fixture.example.invalid/anthropic", "fixture-key").await;
    let written = || takeover::read_for(ClientId::Claude, &home).unwrap().1;
    let edit = |e| claude.edit(e, &claude.view().revision, &home).unwrap();
    edit(form(serde_json::json!({
        "baseUrl": "https://root.example.invalid",
        "token": "fixture-root",
    })));
    edit(form(serde_json::json!({
        "baseUrl": "https://aiplatform.googleapis.com/v1/publishers/anthropic",
        "token": "fixture-vertex",
    })));
    let view = claude.view();
    let told: Vec<_> = view
        .providers
        .iter()
        .map(|p| (p.base_url.as_str(), p.direct_base_url.as_deref()))
        .collect();
    assert_eq!(
        told,
        [
            (
                "https://fixture.example.invalid/anthropic/v1",
                Some("https://fixture.example.invalid/anthropic")
            ),
            (
                "https://root.example.invalid/v1",
                Some("https://root.example.invalid")
            ),
            // Vertex AI's address is one Claude Code cannot be given.
            (
                "https://aiplatform.googleapis.com/v1/publishers/anthropic",
                None
            ),
        ]
    );
    let [first, root, _] = [0, 1, 2].map(|i| view.providers[i].id.clone());
    // What the file names without the `/v1` is the provider kept with it.
    assert_eq!(view.config_provider.as_deref(), Some(first.as_str()));

    // Chosen while the gateway is off.
    edit(Edit::Select { id: root.clone() });
    assert!(written() == takeover::Pair::new("https://root.example.invalid", "fixture-root"));
    assert_eq!(
        claude.view().config_provider.as_deref(),
        Some(root.as_str())
    );

    // Chosen while it runs, and written as it stops.
    claude.start(&claude.view().revision, &home).await.unwrap();
    edit(Edit::Select { id: first.clone() });
    claude.stop().await.unwrap();
    assert!(
        written()
            == takeover::Pair::new("https://fixture.example.invalid/anthropic", "fixture-key")
    );
    assert_eq!(
        claude.view().config_provider.as_deref(),
        Some(first.as_str())
    );
}

#[tokio::test]
async fn what_a_version_that_wrote_the_address_as_kept_left_behind_comes_back() {
    // That version left the address with its `/v1` in the file, or after an
    // unclean exit the gateway's own, and either way the fingerprint of the
    // address with its `/v1` in the store.
    for unclean in [false, true] {
        let (temp, codex, claude, home) =
            claude_fixture("https://fixture.example.invalid/anthropic", "fixture-key").await;
        let path = home.join("settings.json");
        claude.start(&claude.view().revision, &home).await.unwrap();
        let live = std::fs::read_to_string(&path).unwrap();
        claude.stop_for_exit().await.unwrap();
        let provider = claude.0.inner.lock().store.providers[0].clone();
        let kept = takeover::Pair::new(&provider.base_url, &provider.token);
        let store_path = temp.path().join("data/claude/gateway.json");
        let mut store: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&store_path).unwrap()).unwrap();
        assert_eq!(
            store["resume"]["pairHash"],
            takeover::Pair::direct(ClientId::Claude, &provider).fingerprint()
        );
        store["resume"]["pairHash"] = kept.fingerprint().into();
        std::fs::write(&store_path, serde_json::to_vec(&store).unwrap()).unwrap();
        let left = if unclean {
            live
        } else {
            claude_config::patch(&std::fs::read_to_string(&path).unwrap(), &kept).unwrap()
        };
        std::fs::write(&path, left).unwrap();
        drop((codex, claude));

        let codex = Gateway::new(temp.path().join("data")).unwrap();
        let claude = codex.companion(temp.path().join("data/claude")).unwrap();
        claude.resume(&home).await.unwrap();
        assert!(claude.view().running, "unclean: {unclean}");
        claude.stop().await.unwrap();
        assert!(
            takeover::read_for(ClientId::Claude, &home).unwrap().1
                == takeover::Pair::new("https://fixture.example.invalid/anthropic", "fixture-key")
        );
    }
}
