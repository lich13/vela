use super::*;
use crate::official;
use std::collections::BTreeSet;

/// The names in the array `export const <array> = ...[...]` of the frontend's
/// contract.
fn contract(array: &str) -> BTreeSet<String> {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../src/bridge-contracts.ts");
    let source = std::fs::read_to_string(path).expect("read the frontend contract");
    let declaration = format!("export const {array} = ");
    let from = source.find(&declaration).expect("the array is declared");
    let open = from + source[from..].find('[').expect("the array opens") + 1;
    let close = open + source[open..].find(']').expect("the array closes");
    let names: Vec<_> = source[open..close]
        .split(',')
        .map(|name| name.trim().trim_matches('"').to_owned())
        .filter(|name| !name.is_empty())
        .collect();
    let unique: BTreeSet<_> = names.iter().cloned().collect();
    assert_eq!(unique.len(), names.len(), "{array} repeats a name");
    unique
}

fn assert_same(what: &str, ours: &BTreeSet<String>, theirs: &BTreeSet<String>) {
    let missing: Vec<_> = theirs.difference(ours).collect();
    let extra: Vec<_> = ours.difference(theirs).collect();
    assert!(
        missing.is_empty() && extra.is_empty(),
        "{what}: the contract has {missing:?} that Rust lacks, and Rust has {extra:?} that the contract lacks"
    );
}

#[test]
fn the_table_holds_exactly_the_shared_and_internal_commands_of_the_contract() {
    let mut table: BTreeSet<_> = names().iter().map(|name| name.to_string()).collect();
    assert_eq!(table.len(), names().len(), "the table repeats a name");
    // What no window may ask is not among the commands a window calls. The
    // contract names it apart, for asking whether an instance answers it.
    let mut internal = BTreeSet::new();
    for name in INTERNAL {
        assert!(table.remove(*name), "{name} is answered");
        internal.insert(name.to_string());
    }
    assert_same("shared commands", &table, &contract("sharedCommands"));
    assert_same(
        "internal commands",
        &internal,
        &contract("internalCommands"),
    );
}

#[test]
fn what_may_be_sent_again_is_answered_and_open_to_a_window() {
    let listed: BTreeSet<_> = REPLAYABLE.iter().collect();
    assert_eq!(listed.len(), REPLAYABLE.len(), "the list repeats a name");
    for name in REPLAYABLE {
        assert!(names().contains(name), "{name} is answered");
        assert!(!internal(name), "{name} is not internal");
        assert!(replayable(name));
    }
    // Nothing that changes what the server keeps, or that it works on for
    // long, is among them.
    for name in [
        "get_state",
        "get_gateway",
        "save_config",
        "start_gateway",
        "update_agent",
        "provider_test_update_bank",
        "export_gateway_key",
        "preview_reprice",
        "reprice_usage",
        "update_pricing",
    ] {
        assert!(names().contains(&name), "{name} is answered");
        assert!(!replayable(name), "{name}");
    }
}

#[cfg(feature = "desktop")]
#[test]
fn the_desktop_registers_exactly_the_desktop_commands_of_the_contract() {
    let source = include_str!("../lib.rs");
    let open = "generate_handler![";
    let from = source.find(open).expect("the handler list") + open.len();
    let to = from + source[from..].find(']').expect("the handler list closes");
    let listed: Vec<_> = source[from..to]
        .split(',')
        .map(|path| {
            path.trim()
                .rsplit("::")
                .next()
                .unwrap_or_default()
                .to_owned()
        })
        .filter(|name| !name.is_empty())
        .collect();
    let registered: BTreeSet<_> = listed.iter().cloned().collect();
    assert_eq!(registered.len(), listed.len(), "a command is listed twice");
    let mut expected = contract("desktopCommands");
    // The two ways a shared command is reached: here and on a server.
    expected.extend(["call".into(), "remote_call".into()]);
    assert_same("desktop commands", &registered, &expected);
}

#[test]
fn parameter_names_become_camel_case_keys() {
    assert_eq!(camel("id"), "id");
    assert_eq!(camel("client_id"), "clientId");
    assert_eq!(camel("expected_config_revision"), "expectedConfigRevision");
}

#[test]
fn an_absent_argument_is_none_when_optional_and_reported_otherwise() {
    let mut args = Args::new(serde_json::json!({"clientId": "claude", "seconds": "soon"})).unwrap();
    assert_eq!(args.take::<Option<String>>("provider_id").unwrap(), None);
    assert_eq!(args.take::<String>("client_id").unwrap(), "claude");
    let missing = args.take::<String>("expected_revision").unwrap_err();
    assert_eq!(
        (missing.code.as_str(), missing.message.as_str()),
        (code::JSON, "缺少参数 expectedRevision")
    );
    let mistyped = args.take::<u64>("seconds").unwrap_err();
    assert_eq!(mistyped.message, "参数 seconds 无效");
    assert!(Args::new(serde_json::json!([1])).is_err());
    assert!(Args::new(Value::Null).is_ok());
}

#[tokio::test]
async fn get_tray_quota_returns_desensitized_payload_without_credentials() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    std::fs::create_dir_all(root.join(".vela")).unwrap();
    let raw_vault = serde_json::json!({
        "schema": 1,
        "entries": [{
            "id": "ag-1",
            "name": "alice@example.invalid",
            "kind": "oauth",
            "sourceType": "oauth",
            "email": "alice@example.invalid",
            "payload": "{\"access_token\":\"secret-tok-123\",\"refresh_token\":\"secret-ref-456\"}",
            "updatedAt": 1
        }]
    });
    std::fs::write(
        root.join(".vela/antigravity-accounts.json"),
        raw_vault.to_string(),
    )
    .unwrap();
    struct NullSink;
    impl crate::runtime::Sink for NullSink {
        fn emit(&self, _: crate::runtime::Event<'_>) {}
        fn attentive(&self) -> bool {
            false
        }
    }
    let rt =
        crate::runtime::Runtime::at(Arc::new(NullSink), root.to_path_buf(), root.join(".codex"))
            .unwrap();
    let answer = call(
        &rt,
        "get_tray_quota",
        serde_json::json!({"client": "antigravity", "ask": false}),
    )
    .await
    .unwrap();
    let serialized = serde_json::to_string(&answer).unwrap();
    assert!(!serialized.contains("secret-tok-123"));
    assert!(!serialized.contains("secret-ref-456"));
    assert!(!serialized.contains("alice@example.invalid"));
    assert_eq!(answer["accounts"][0]["name"], "a***@example.invalid");
}

#[tokio::test]
async fn pi_s_commands_answer_with_nothing_kept_and_refuse_every_change() {
    use serde_json::json;
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let client = |name: &str| root.join(name).to_string_lossy().into_owned();
    std::fs::create_dir_all(root.join(".vela")).unwrap();
    std::fs::write(
        root.join(".vela/accounts.json"),
        json!({
            "schema": 1,
            "profiles": [],
            "preferences": {
                "codexHome": client(".codex"),
                "claudeHome": client(".claude"),
                "grokHome": client(".grok"),
                "dshHome": client(".dsh"),
                "piHome": client(".pi/agent"),
                "cliPath": "",
                "theme": "system",
            },
        })
        .to_string(),
    )
    .unwrap();
    struct NullSink;
    impl crate::runtime::Sink for NullSink {
        fn emit(&self, _: crate::runtime::Event<'_>) {}
        fn attentive(&self) -> bool {
            false
        }
    }
    let rt =
        crate::runtime::Runtime::at(Arc::new(NullSink), root.to_path_buf(), root.join(".codex"))
            .unwrap();
    let accounts = call(&rt, "get_pi_auth_state", Value::Null).await.unwrap();
    assert_eq!(accounts["groups"], json!([]));
    assert_eq!(accounts["unreadable"], false);
    assert!(accounts["revision"].is_string());
    let missing = call(
        &rt,
        "switch_pi_account",
        json!({"id": "a", "expectedRevision": accounts["revision"]}),
    )
    .await
    .unwrap_err();
    assert_eq!(missing.code, code::ACCOUNT);
    for key in ["settings", "models", "auth"] {
        let view = call(&rt, "read_pi_file", json!({ "key": key }))
            .await
            .unwrap();
        assert_eq!(view["key"], key);
        assert_eq!(view["revision"], "missing");
        assert_eq!(view["readOnly"], key == "auth");
        assert_eq!(view["warning"], Value::Null);
        let error = call(&rt, "read_previous_pi_file", json!({ "key": key }))
            .await
            .unwrap_err();
        assert_ne!(error.code, code::UNSUPPORTED, "{key}");
    }
    for (name, args, expected) in [
        (
            "save_pi_file",
            json!({"key": "models", "text": "{}", "expectedRevision": "missing"}),
            code::CONFIG_TYPE,
        ),
        (
            "save_pi_file",
            json!({"key": "auth", "text": "{}", "expectedRevision": "missing"}),
            code::CONFIG,
        ),
        // Nothing was saved yet, so there is no file to put back.
        (
            "read_previous_pi_file",
            json!({"key": "settings"}),
            code::RESTORE,
        ),
    ] {
        assert_eq!(
            call(&rt, name, args).await.unwrap_err().code,
            expected,
            "{name}"
        );
    }
    let preview = call(&rt, "preview_pi_import", Value::Null).await.unwrap();
    assert_eq!(preview["token"], Value::Null);
    assert_eq!(preview["items"], json!([]));
    assert!(preview["revision"].is_string());
    // CC Switch is looked for in the home of the user the server runs as.
    assert_eq!(preview["notes"], json!({"ccswitch": "未找到 CC Switch"}));
    // With nothing to import there is no preview to commit.
    let commit = call(
        &rt,
        "commit_pi_import",
        json!({"token": "fixture", "selected": [], "expectedRevision": preview["revision"]}),
    )
    .await
    .unwrap_err();
    assert_eq!(commit.code, code::CONFLICT);
    call(&rt, "cancel_pi_import", json!({"token": "fixture"}))
        .await
        .unwrap();
    let stats = call(&rt, "get_pi_usage_stats", json!({"filter": {}}))
        .await
        .unwrap();
    assert_eq!(stats["requests"], 0);
    assert_eq!(stats["providers"], json!([]));
    assert_eq!(
        call(&rt, "get_pi_usage_quota", json!({"refresh": true}))
            .await
            .unwrap(),
        json!({"accounts": []})
    );
    assert_eq!(
        call(&rt, "get_tray_quota", json!({"client": "pi", "ask": true}))
            .await
            .unwrap(),
        json!({"accounts": [], "partial": false})
    );
    let gateway = call(&rt, "get_gateway", json!({"clientId": "pi"}))
        .await
        .unwrap();
    assert_eq!(gateway["clientId"], "pi");
    assert_eq!(gateway["pi"]["node"], "absent");
    let directory = call(&rt, "get_gateway_directory", Value::Null)
        .await
        .unwrap();
    assert!(directory.get("pi").is_some());
    let revision = || json!("missing");
    for (name, args) in [
        ("read_config", json!({"clientId": "pi"})),
        ("read_previous_config", json!({"clientId": "pi"})),
        ("validate_config", json!({"clientId": "pi", "text": "{}"})),
        (
            "save_config",
            json!({"clientId": "pi", "text": "{}", "expectedRevision": revision()}),
        ),
    ] {
        let error = call(&rt, name, args).await.unwrap_err();
        assert_eq!(error.code, code::UNSUPPORTED, "{name}");
    }
    assert!(!root.join(".pi").exists());
}

#[tokio::test]
async fn nothing_takes_a_client_over_once_the_app_leaves() {
    use serde_json::json;
    use std::sync::atomic::Ordering;
    let dir = tempfile::tempdir().unwrap();
    let rt = Arc::new(
        crate::runtime::Runtime::at(
            Arc::new(crate::runtime::Silent),
            dir.path().to_path_buf(),
            dir.path().join(".codex"),
        )
        .unwrap(),
    );
    let takeovers = [
        (
            "start_gateway",
            json!({"clientId": "codex", "expectedRevision": "fixture"}),
        ),
        (
            "set_gateway_pi_only",
            json!({"clientId": "claude", "enabled": true, "expectedRevision": "fixture"}),
        ),
        (
            "set_pi_link",
            json!({"clientId": "claude", "enabled": true, "expectedRevision": "fixture"}),
        ),
        (
            "use_official_account",
            json!({"accountId": "a", "expectedAuthRevision": "x", "expectedConfigRevision": "y"}),
        ),
    ];
    // Queued behind the stop that leaving makes, and let in only after it.
    let stop = rt.official_tx.lock().await;
    let queued: Vec<_> = takeovers
        .iter()
        .map(|(name, args)| {
            let (rt, name, args) = (rt.clone(), *name, args.clone());
            tokio::spawn(async move { call(&rt, name, args).await })
        })
        .collect();
    tokio::task::yield_now().await;
    rt.quit_pending.store(true, Ordering::Relaxed);
    drop(stop);
    for ((name, _), answer) in takeovers.iter().zip(queued) {
        let error = answer.await.unwrap().unwrap_err();
        assert_eq!(
            (error.code.as_str(), error.message.as_str()),
            (code::BUSY, "Vela 正在退出"),
            "{name}"
        );
    }
    // Taking the pi link back is not a takeover and is not refused for it.
    let back = call(
        &rt,
        "set_pi_link",
        json!({"clientId": "claude", "enabled": false, "expectedRevision": "fixture"}),
    )
    .await;
    assert!(back.err().is_none_or(|e| e.code != code::BUSY));
}

/// The app over `root` as the user's home, with every client's own under it.
fn runtime_in(root: &std::path::Path) -> Arc<crate::runtime::Runtime> {
    let client = |name: &str| root.join(name).to_string_lossy().into_owned();
    std::fs::create_dir_all(root.join(".vela")).unwrap();
    let saved = serde_json::json!({
        "schema": 1,
        "profiles": [],
        "preferences": {
            "codexHome": client(".codex"),
            "claudeHome": client(".claude"),
            "grokHome": client(".grok"),
            "dshHome": client(".dsh"),
            "piHome": client(".pi/agent"),
            "cliPath": "",
            "theme": "system",
        },
    });
    std::fs::write(root.join(".vela/accounts.json"), saved.to_string()).unwrap();
    let silent = Arc::new(crate::runtime::Silent);
    let runtime = crate::runtime::Runtime::at(silent, root.to_path_buf(), root.join(".codex"));
    runtime.unwrap()
}

/// The panel of an earlier version is told a server's freeze as it was.
#[tokio::test]
async fn a_quick_snapshot_tells_the_freeze_with_every_field_it_had() {
    let dir = tempfile::tempdir().unwrap();
    let rt = runtime_in(dir.path());
    let asked = serde_json::json!({"clientId": "codex", "cancelling": []});
    let told = call(&rt, "quick_snapshot", asked).await.unwrap();
    assert_eq!(
        told["freeze"],
        serde_json::json!({
            "tone": "green", "label": "未冻结", "buttonLabel": "全局冻结",
            "frozen": false, "disabled": false, "stages": [], "error": null,
        })
    );
}

#[tokio::test]
async fn deepseek_s_key_is_added_to_each_client_once_whatever_becomes_of_the_others() {
    use crate::gateway::ClientId;
    use serde_json::json;
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let rt = runtime_in(root);
    let add = |clients: Value, key: &str, name: Value| {
        let rt = rt.clone();
        let args = json!({"clients": clients, "key": key, "name": name});
        async move { call(&rt, "add_deepseek_key", args).await }
    };
    let providers = |client: ClientId| {
        serde_json::to_value(&rt.gateway(client).try_view().unwrap().providers).unwrap()
    };
    let all = json!(["codex", "claude", "grok", "dsh", "pi"]);

    // A key or a name that cannot be kept is refused before any client is
    // asked, and so is a client there is none of.
    for (clients, key, name, refused) in [
        (all.clone(), "  ", Value::Null, code::TOKEN),
        (all.clone(), "sk-\ntest", Value::Null, code::TOKEN),
        (all.clone(), "sk-test", json!("x".repeat(121)), code::NAME),
        (
            json!(["codex", "cursor"]),
            "sk-test",
            Value::Null,
            code::JSON,
        ),
    ] {
        let error = add(clients, key, name).await.unwrap_err();
        assert_eq!(error.code, refused, "{key:?}");
        assert!(!error.message.contains("sk-"), "{}", error.message);
    }
    for client in [
        ClientId::Codex,
        ClientId::Claude,
        ClientId::Grok,
        ClientId::Dsh,
    ] {
        assert_eq!(providers(client), json!([]), "{client:?}");
    }

    // Claude Code's gateway has a change of its own left undone: it takes
    // nothing in, and the others are none the worse for it.
    let undone = root.join(".vela/claude/gateway-recovery.json");
    std::fs::create_dir_all(undone.parent().unwrap()).unwrap();
    std::fs::write(&undone, "{}").unwrap();
    let answer = add(all.clone(), " sk-test ", Value::Null).await.unwrap();
    assert_eq!(
        answer,
        json!([
            {"clientId": "codex", "status": "added"},
            {"clientId": "claude", "status": "failed", "message": "客户端配置尚未恢复，请先点“恢复配置”"},
            {"clientId": "grok", "status": "added"},
            {"clientId": "dsh", "status": "added"},
            {"clientId": "pi", "status": "failed", "message": "该客户端不支持添加 DeepSeek 官方 Key"},
        ])
    );
    assert!(!answer.to_string().contains("sk-test"));
    assert_eq!(providers(ClientId::Claude), json!([]));
    assert_eq!(providers(ClientId::Pi), json!([]));
    for (client, address) in [
        (ClientId::Codex, "https://api.deepseek.com/v1"),
        (ClientId::Grok, "https://api.deepseek.com/v1"),
        (ClientId::Dsh, "https://api.deepseek.com/v1"),
    ] {
        let listed = providers(client);
        assert_eq!(listed.as_array().unwrap().len(), 1, "{client:?}");
        assert_eq!(
            (&listed[0]["name"], &listed[0]["baseUrl"]),
            (&json!("DeepSeek"), &json!(address)),
            "{client:?}"
        );
        assert_eq!(listed[0]["specialOnly"], true, "{client:?}");
        assert_eq!(listed[0]["takeWebSearch"], true, "{client:?}");
        assert!(!listed.to_string().contains("sk-test"), "{client:?}");
    }

    // Asked again once that is settled, only the client that lacks it takes
    // it; the others have it, under the name they were given first.
    std::fs::remove_file(&undone).unwrap();
    let four = json!(["codex", "claude", "grok", "dsh"]);
    let answer = add(four.clone(), "sk-test", json!("Mine")).await.unwrap();
    assert_eq!(
        answer,
        json!([
            {"clientId": "codex", "status": "exists"},
            {"clientId": "claude", "status": "added"},
            {"clientId": "grok", "status": "exists"},
            {"clientId": "dsh", "status": "exists"},
        ])
    );
    let claude = providers(ClientId::Claude);
    assert_eq!(
        (&claude[0]["name"], &claude[0]["baseUrl"]),
        (
            &json!("Mine"),
            &json!("https://api.deepseek.com/anthropic/v1")
        )
    );
    assert_eq!(providers(ClientId::Codex)[0]["name"], "DeepSeek");
    for client in [
        ClientId::Codex,
        ClientId::Claude,
        ClientId::Grok,
        ClientId::Dsh,
    ] {
        assert_eq!(providers(client).as_array().unwrap().len(), 1, "{client:?}");
    }
    // Another key is another provider.
    let answer = add(json!(["codex"]), "sk-other", Value::Null)
        .await
        .unwrap();
    assert_eq!(answer, json!([{"clientId": "codex", "status": "added"}]));
    assert_eq!(providers(ClientId::Codex).as_array().unwrap().len(), 2);
}

/// A runtime with one saved ChatGPT account whose Codex signs in with an
/// ordinary API key, with the gateway taking it over: both of Codex's files
/// hold what the gateway wrote. `config` follows the provider's table.
async fn codex_run_by_key(
    root: &std::path::Path,
    config: &str,
) -> (Arc<crate::runtime::Runtime>, String, String) {
    use crate::gateway::{free_port, Edit, Settings};
    use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
    use serde_json::json;
    let home = root.join(".codex");
    std::fs::create_dir_all(root.join(".vela")).unwrap();
    std::fs::create_dir_all(&home).unwrap();
    let client = |name: &str| root.join(name).to_string_lossy().into_owned();
    std::fs::write(
        root.join(".vela/accounts.json"),
        json!({
            "schema": 1,
            "profiles": [],
            "preferences": {
                "codexHome": client(".codex"),
                "claudeHome": client(".claude"),
                "grokHome": client(".grok"),
                "dshHome": client(".dsh"),
                "piHome": client(".pi/agent"),
                "cliPath": "",
                "theme": "system",
            },
        })
        .to_string(),
    )
    .unwrap();
    std::fs::write(
        home.join("config.toml"),
        format!("model_provider = 'custom'\n\n[model_providers.custom]\nbase_url = 'https://api.example.invalid/v1'\nrequires_openai_auth = true\n{config}"),
    )
    .unwrap();
    std::fs::write(
        home.join("auth.json"),
        json!({"auth_mode": "apikey", "OPENAI_API_KEY": "sk-test", "kept": true}).to_string(),
    )
    .unwrap();
    let rt = crate::runtime::Runtime::at(
        Arc::new(crate::runtime::Silent),
        root.to_path_buf(),
        home.clone(),
    )
    .unwrap();
    let token = format!(
        "e30.{}.fixture",
        URL_SAFE_NO_PAD.encode(json!({"sub": "fixture", "email": "a@example.invalid"}).to_string())
    );
    let login = json!({
        "auth_mode": "chatgpt",
        "tokens": {
            "account_id": "fixture-workspace",
            "access_token": token,
            "id_token": token,
            "refresh_token": "fixture-refresh",
        },
    })
    .to_string();
    let account = rt.core.lock().import_raw(&login, None).unwrap();
    let codex = &rt.gateway;
    let settings = Settings {
        port: free_port(),
        network_probe: false,
        ..Default::default()
    };
    codex
        .edit(Edit::Settings { settings }, &codex.view().revision, &home)
        .unwrap();
    codex.start(&codex.view().revision, &home).await.unwrap();
    assert!(crate::gateway::manages_auth(&rt.data, &home));
    (rt, account, login)
}

/// What a window sends to use the ChatGPT account `account`.
fn official_request(rt: &crate::runtime::Runtime, account: &str) -> Value {
    let state = rt.state().unwrap();
    serde_json::json!({
        "accountId": account,
        "expectedAuthRevision": state.auth_revision,
        "expectedConfigRevision": state.config_revision,
    })
}

#[tokio::test]
async fn the_official_account_takes_over_from_a_gateway_that_kept_its_key_in_auth_json() {
    let dir = tempfile::tempdir().unwrap();
    let (rt, account, login) = codex_run_by_key(dir.path(), "").await;
    let home = dir.path().join(".codex");
    let answer = call(&rt, "use_official_account", official_request(&rt, &account))
        .await
        .unwrap();
    assert_eq!(answer["officialMode"]["state"], "enabled");
    assert!(!rt.gateway.view().running);
    assert_eq!(
        std::fs::read_to_string(home.join("auth.json")).unwrap(),
        login
    );
    assert!(std::fs::read_to_string(home.join("config.toml"))
        .unwrap()
        .contains("# vela:official base_url = \"https://api.example.invalid/v1\""));
}

#[tokio::test]
async fn what_keeps_the_official_account_from_use_is_told_before_the_gateway_stops() {
    let dir = tempfile::tempdir().unwrap();
    // A line only the official mode writes, which it cannot tell from its own.
    let (rt, account, _) =
        codex_run_by_key(dir.path(), "# vela:official supports_websockets = true\n").await;
    let home = dir.path().join(".codex");
    let files = || {
        ["config.toml", "auth.json"].map(|name| std::fs::read_to_string(home.join(name)).unwrap())
    };
    let taken = files();
    let asked = official_request(&rt, &account);
    let with = |key: &str, value: &str| {
        let mut asked = asked.clone();
        asked[key] = value.into();
        asked
    };
    for (request, refused) in [
        (asked.clone(), code::OFFICIAL_MODE),
        (with("expectedAuthRevision", "stale"), code::CONFLICT),
        (with("expectedConfigRevision", "stale"), code::CONFLICT),
        (with("accountId", "nobody"), code::ACCOUNT),
    ] {
        let error = call(&rt, "use_official_account", request)
            .await
            .unwrap_err();
        assert_eq!(error.code, refused, "{}", error.message);
        assert!(rt.gateway.view().running, "{}", error.message);
        assert_eq!(files(), taken, "{}", error.message);
    }
}

#[tokio::test]
async fn a_failed_switch_to_the_official_account_is_followed_by_the_gateway_where_it_left_nothing()
{
    let dir = tempfile::tempdir().unwrap();
    let (rt, account, login) = codex_run_by_key(dir.path(), "").await;
    let home = dir.path().join(".codex");
    let files = || {
        ["config.toml", "auth.json"].map(|name| std::fs::read_to_string(home.join(name)).unwrap())
    };
    let taken = files();
    for (half_done, message) in [
        (false, "写入失败；网关已恢复运行"),
        (
            true,
            "写入失败；登录或配置未能完全还原，网关保持停用，请检查后再启用",
        ),
    ] {
        let state = rt.state().unwrap();
        let error = handlers::use_official_account_by(
            &rt,
            &account,
            &state.auth_revision,
            &state.config_revision,
            |_| {
                if half_done {
                    std::fs::write(home.join("auth.json"), &login).unwrap();
                }
                Err(AppError::new(code::IO, "写入失败"))
            },
        )
        .await
        .unwrap_err();
        assert_eq!(
            (error.code.as_str(), error.message.as_str()),
            (code::IO, message)
        );
        assert_eq!(rt.gateway.view().running, !half_done);
        assert!(!official::blocks_gateway(&rt.data));
        assert_eq!(files() == taken, !half_done);
    }
    assert_eq!(files()[1], login);
}

#[tokio::test]
async fn the_official_connection_goes_with_a_switch_to_another_chatgpt_account_alone() {
    use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
    use serde_json::json;
    let dir = tempfile::tempdir().unwrap();
    let (rt, account, _) = codex_run_by_key(dir.path(), "").await;
    let home = dir.path().join(".codex");
    let other = json!({"sub": "other", "email": "b@example.invalid"}).to_string();
    let token = format!("e30.{}.fixture", URL_SAFE_NO_PAD.encode(other));
    let login = json!({
        "auth_mode": "chatgpt",
        "tokens": {
            "account_id": "other-workspace",
            "access_token": token,
            "id_token": token,
            "refresh_token": "other-refresh",
        },
    })
    .to_string();
    let other = rt.core.lock().import_raw(&login, None).unwrap();
    let key = json!({"auth_mode": "apikey", "OPENAI_API_KEY": "sk-other"}).to_string();
    let key = rt.core.lock().import_raw(&key, None).unwrap();
    call(&rt, "use_official_account", official_request(&rt, &account))
        .await
        .unwrap();
    let files = || {
        ["config.toml", "auth.json"].map(|name| std::fs::read_to_string(home.join(name)).unwrap())
    };
    let before = files();
    let switch = |id: &str| {
        let revision = rt.state().unwrap().auth_revision;
        call(
            &rt,
            "switch_account",
            json!({"id": id, "expectedRevision": revision}),
        )
    };
    let refused = switch(&key).await.unwrap_err();
    assert_eq!(refused.code, code::OFFICIAL_MODE);
    assert_eq!(files(), before);

    let answer = switch(&other).await.unwrap();
    assert_eq!(answer["officialMode"]["state"], "enabled");
    assert_eq!(answer["officialMode"]["accountId"], other.as_str());
    assert_eq!(files(), [before[0].clone(), login]);
    // It is closed as it would have been for the account it was opened for.
    let answer = call(&rt, "disable_official_account", Value::Null)
        .await
        .unwrap();
    assert_eq!(answer["officialMode"]["state"], "disabled");
    assert!(!files()[0].contains("vela:official"));
}

#[tokio::test]
async fn a_connection_whose_lines_were_changed_is_not_handed_over() {
    use serde_json::json;
    let dir = tempfile::tempdir().unwrap();
    let (rt, account, _) = codex_run_by_key(dir.path(), "").await;
    let home = dir.path().join(".codex");
    call(&rt, "use_official_account", official_request(&rt, &account))
        .await
        .unwrap();
    let config = std::fs::read_to_string(home.join("config.toml")).unwrap();
    let changed = config.replace("api.example.invalid", "other.example.invalid");
    assert_ne!(config, changed);
    std::fs::write(home.join("config.toml"), changed).unwrap();
    let auth = std::fs::read_to_string(home.join("auth.json")).unwrap();
    let revision = rt.state().unwrap().auth_revision;
    let error = call(
        &rt,
        "switch_account",
        json!({"id": "another", "expectedRevision": revision}),
    )
    .await
    .unwrap_err();
    assert_eq!(error.code, code::OFFICIAL_MODE);
    assert_eq!(
        std::fs::read_to_string(home.join("auth.json")).unwrap(),
        auth
    );
}

/// The files under `root` that have any of `keys`, by their path from there.
fn files_with(root: &std::path::Path, keys: &[&str]) -> Vec<String> {
    let mut left = vec![root.to_owned()];
    let mut found = vec![];
    while let Some(dir) = left.pop() {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                left.push(path);
            } else if path.is_file() {
                let text = std::fs::read(&path).unwrap();
                let text = String::from_utf8_lossy(&text);
                if keys.iter().any(|key| text.contains(key)) {
                    let name = path.strip_prefix(root).unwrap();
                    found.push(name.to_string_lossy().replace('\\', "/"));
                }
            }
        }
    }
    found.sort();
    found
}

#[tokio::test]
async fn the_key_dsh_holds_is_in_no_file_but_its_own_whatever_is_done_with_its_provider() {
    use crate::gateway::ClientId;
    use serde_json::json;
    const KEYS: [&str; 2] = ["sk-test-the-first-a1b2", "sk-test-the-next-one-c3d4"];
    let dir = tempfile::tempdir().unwrap();
    // DSH's files are reached through no link, as macOS's own directory for
    // temporary ones is.
    let root = &match cfg!(target_os = "macos") {
        true => dir.path().canonicalize().unwrap(),
        false => dir.path().to_owned(),
    };
    let write = |name: &str, text: &str| {
        let path = root.join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    };
    let first = format!(
        "version: 1\nrefs: {{DEEPSEEK_API_KEY: {}}}\nrecords: {{}}\n",
        KEYS[0]
    );
    write(".dsh/.credentials.yaml", &first);
    // Has DSH hold the other key, with whatever else it has kept by then.
    let change = || {
        let path = root.join(".dsh/.credentials.yaml");
        let held = std::fs::read_to_string(&path).unwrap();
        let now = usize::from(!held.contains(KEYS[1]));
        std::fs::write(&path, held.replace(KEYS[1 - now], KEYS[now])).unwrap();
        ["a1b2", "c3d4"][now]
    };
    for profile in ["desktop", "web"] {
        let at = format!(".dsh/profiles/{profile}");
        write(
            &format!("{at}/package.json"),
            r#"{"dsh":{"profile":{"bundles":[]}}}"#,
        );
        // A route of its own that sends the key, as the one DSH ships does.
        write(
            &format!("{at}/cordis.patch.yml"),
            "- id: llm-pi-ai\n  config:\n    providers:\n      deepseek: {apiKeyEnv: DEEPSEEK_API_KEY, models: [{id: deepseek-v4-flash}]}\n- id: agent-default-model\n  config: {provider: deepseek, model: deepseek-v4-flash}\n",
        );
    }
    write(
        ".codex/config.toml",
        "model_provider='custom'\n[model_providers.custom]\nbase_url='https://one.example.invalid/v1'\nexperimental_bearer_token='fixture-token'\nwire_api='responses'\n",
    );
    write(".codex/auth.json", "{}");
    write(".claude/settings.json", "{}");
    let rt = runtime_in(root);
    let port = crate::gateway::free_port();
    let revision = rt.gateway.listener_view().revision;
    rt.gateway.set_listener_port(port, &revision).unwrap();
    // Whatever is answered tells no more of the key than its end.
    let ask = |name: &'static str, args: Value| {
        let rt = rt.clone();
        async move {
            let answer = call(&rt, name, args).await;
            let answer = answer.unwrap_or_else(|error| panic!("{name}: {error:?}"));
            assert!(
                KEYS.iter().all(|key| !answer.to_string().contains(key)),
                "{name}"
            );
            answer
        }
    };
    let gateway = |client: ClientId| ask("get_gateway", json!({"clientId": client}));
    let edit = |client: ClientId, edit: Value| {
        let revision = gateway(client);
        async move {
            let revision = revision.await["revision"].clone();
            let args = json!({"clientId": client, "edit": edit, "expectedRevision": revision});
            ask("update_gateway", args).await
        }
    };
    let clean = |when: &str| {
        let found = files_with(root, &KEYS);
        assert_eq!(found, [".dsh/.credentials.yaml"], "{when}");
    };

    let view = ask("get_dsh_deepseek_key", json!({})).await;
    assert_eq!(
        (&view["available"], &view["masked"]),
        (&json!(true), &json!("a1b2"))
    );
    // Added to each client it can be, for its ordinary requests.
    let clients = [
        ClientId::Codex,
        ClientId::Claude,
        ClientId::Grok,
        ClientId::Dsh,
    ];
    let add = json!({"clients": clients, "followDsh": true, "ordinary": true});
    let answer = ask("add_deepseek_key", add).await;
    for (row, client) in answer.as_array().unwrap().iter().zip(clients) {
        assert_eq!(row, &json!({"clientId": client, "status": "added"}));
        let view = gateway(client).await;
        let provider = &view["providers"]
            .as_array()
            .unwrap()
            .last()
            .unwrap()
            .clone();
        assert_eq!(provider["keyFrom"], "dsh");
        assert_eq!(provider["account"]["label"], "a1b2");
    }
    clean("added");

    // The gateway on and off, with the provider chosen each way, and the key
    // changed under it.
    for client in [ClientId::Codex, ClientId::Claude] {
        let view = gateway(client).await;
        let rows = view["providers"].as_array().unwrap();
        let id = rows.last().unwrap()["id"].clone();
        let select = json!({"op": "select", "id": id});
        edit(client, select.clone()).await;
        clean("chosen while off");
        let revision = gateway(client).await["revision"].clone();
        let start = json!({"clientId": client, "expectedRevision": revision});
        ask("start_gateway", start).await;
        clean("on");
        let label = change();
        let last = gateway(client).await["providers"][rows.len() - 1].clone();
        assert_eq!(last["account"]["label"], label);
        edit(client, json!({"op": "mode", "mode": "manual"})).await;
        edit(client, select).await;
        edit(
            client,
            json!({"op": "renameProvider", "id": id, "name": "Mine"}),
        )
        .await;
        clean("changed while on");
        // A copy, here and as another instance is handed it.
        edit(client, json!({"op": "duplicateProvider", "id": id})).await;
        let args = json!({"clientId": client, "providerId": id});
        let copy = ask("export_provider_copy", args).await;
        assert_eq!(copy["provider"]["keyFrom"], "dsh");
        ask(
            "import_provider_copy",
            json!({"clientId": client, "copy": copy}),
        )
        .await;
        ask("stop_gateway", json!({"clientId": client})).await;
        clean("off");
        // The client is left to what it was reached by before, not to Vela.
        let file = match client {
            ClientId::Codex => ".codex/config.toml",
            _ => ".claude/settings.json",
        };
        let left = std::fs::read_to_string(root.join(file)).unwrap();
        assert!(!left.contains(&port.to_string()), "{left}");
    }

    // DSH taken over, brought up to date and given back.
    for keep in [false, true] {
        let preview = ask("preview_dsh_profile", json!({"profile": null})).await;
        let attach = json!({
            "options": {
                "profile": "desktop", "protocol": "chat_completions",
                "model": "deepseek-v4-flash", "makeDefault": true
            },
            "all": true,
            "expectedRevision": gateway(ClientId::Dsh).await["revision"],
            "previewRevision": preview["revision"],
            "keepChosen": keep,
            "addOfficialKey": true,
        });
        let batch = ask("attach_dsh_profiles", attach).await;
        for row in batch["results"].as_array().unwrap() {
            assert_eq!(row["status"], "success", "{keep} {row}");
        }
        assert_eq!(batch["state"]["providers"].as_array().unwrap().len(), 1);
        clean("attached");
        change();
    }
    ask("stop_gateway", json!({"clientId": "dsh"})).await;
    clean("given back");
}
