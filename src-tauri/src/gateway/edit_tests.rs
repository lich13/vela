use super::{test_support::form, *};

const CLIENTS: [ClientId; 6] = [
    ClientId::Codex,
    ClientId::Claude,
    ClientId::Agy,
    ClientId::Grok,
    ClientId::Dsh,
    ClientId::Pi,
];

fn edit(fields: serde_json::Value) -> Edit {
    serde_json::from_value(fields).unwrap()
}
/// A provider form of `op`, with `fields` over what one must have.
fn save(op: &str, fields: serde_json::Value) -> Edit {
    let mut all = serde_json::json!({
        "op": op,
        "id": null,
        "baseUrl": "https://one.example.invalid",
        "token": "fixture",
        "protocol": "chat_completions",
    });
    let given = fields.as_object().unwrap().clone();
    all.as_object_mut().unwrap().extend(given);
    edit(all)
}

/// Every edit that is only some clients', with what each of the others is
/// told: the same words whichever way the edit comes in.
#[tokio::test]
async fn an_edit_of_other_clients_is_refused_before_anything_is_changed() {
    use ClientId::{Agy, Claude, Codex, Dsh, Grok, Pi};
    const THREADS: &str = "接管策略仅适用于 Codex 和 Claude Code";
    const SIDE: &str = "压缩与辅助请求接管仅适用于 Codex 和 Claude Code";
    const FORM: &str = "请在 DSH 供应商表单添加 Chat Completions 连接";
    type Case = (
        fn() -> Edit,
        &'static [ClientId],
        fn(ClientId) -> &'static str,
    );
    let cases: [Case; 19] = [
        (
            || edit(serde_json::json!({"op": "modelCatalog", "enabled": true})),
            &[Codex, Grok],
            |_| "接管模型列表仅适用于 Codex 和 Grok Build",
        ),
        (
            || edit(serde_json::json!({"op": "modelCatalogSource", "official": true})),
            &[Codex],
            |_| "官方模型列表仅适用于 Codex",
        ),
        (
            || edit(serde_json::json!({"op": "officialLogin", "enabled": true})),
            &[Claude],
            |_| "官方登录仅适用于 Claude Code",
        ),
        (
            || save("saveGrokProvider", serde_json::json!({})),
            &[Grok],
            |_| "此操作仅适用于 Grok Build",
        ),
        (
            || save("saveDshProvider", serde_json::json!({})),
            &[Dsh],
            |_| "此操作仅适用于 DSH",
        ),
        (
            || edit(serde_json::json!({"op": "dshModelsProvider", "id": "x", "mapping": {}})),
            &[Dsh],
            |_| "此操作仅适用于 DSH",
        ),
        (
            || save("savePiProvider", serde_json::json!({})),
            &[Pi],
            |_| "此操作仅适用于 pi",
        ),
        (
            || edit(serde_json::json!({"op": "setPiDefault", "model": null})),
            &[Pi],
            |_| "此操作仅适用于 pi",
        ),
        (
            || edit(serde_json::json!({"op": "rewritePiNode"})),
            &[Pi],
            |_| "此操作仅适用于 pi",
        ),
        (
            || edit(serde_json::json!({"op": "setPiWeb", "enabled": false})),
            &[Pi],
            |_| "此操作仅适用于 pi",
        ),
        (
            || edit(serde_json::json!({"op": "modelMapProvider", "id": "x", "mapping": {}})),
            &[Claude],
            |_| "此操作仅适用于 Claude Code",
        ),
        // Asked for at all, whatever it says.
        (
            || {
                edit(
                    serde_json::json!({"op": "takeoverProvider", "id": "x", "takeNewThreads": false}),
                )
            },
            &[Codex, Claude, Pi],
            |_| THREADS,
        ),
        (
            || {
                edit(serde_json::json!({
                    "op": "policyProvider", "id": "x", "allowedModels": null, "takeNewThreads": true
                }))
            },
            &[Codex, Claude, Pi],
            |_| THREADS,
        ),
        (
            || {
                edit(serde_json::json!({
                    "op": "policyProvider", "id": "x", "allowedModels": null,
                    "handoffAfterCompaction": true
                }))
            },
            &[Codex, Claude],
            |client| {
                if client == Pi {
                    "pi 不适用压缩后接管"
                } else {
                    THREADS
                }
            },
        ),
        (
            || {
                edit(serde_json::json!({
                    "op": "policyProvider", "id": "x", "allowedModels": null,
                    "handoffAfterCompaction": false, "takeNewThreads": false
                }))
            },
            &CLIENTS,
            |_| "",
        ),
        (
            || form(serde_json::json!({"takeCompaction": true, "takeWebFetch": true})),
            &[],
            |client| {
                if matches!(client, Codex | Claude) {
                    "网页抓取请求接管仅适用于 DSH"
                } else {
                    SIDE
                }
            },
        ),
        (
            || form(serde_json::json!({"takeAuxiliary": true})),
            &[Codex, Claude],
            |_| SIDE,
        ),
        (
            || form(serde_json::json!({"takeWebSearch": true})),
            &[Codex, Claude, Agy, Grok],
            |client| {
                if client == Pi {
                    "网络搜索请求接管仅适用于 Codex、Claude Code、Antigravity、Grok Build 和 DSH"
                } else {
                    FORM
                }
            },
        ),
        (
            || Edit::Import,
            &[Codex, Claude, Grok],
            |client| match client {
                Dsh => FORM,
                Agy => "请添加 Antigravity API 供应商",
                _ => "请添加 pi 供应商",
            },
        ),
    ];
    for client in CLIENTS {
        for (index, (made, of, told)) in cases.iter().enumerate() {
            let temp = tempfile::tempdir().unwrap();
            let gateway = Gateway::new_client(temp.path().join("data"), client, None).unwrap();
            let before = gateway.revision();
            let home = temp.path().join("home");
            let refused = gateway
                .edit(made(), &before, &home)
                .err()
                .map(|error| error.message)
                .unwrap_or_default();
            if of.contains(&client) {
                assert_ne!(refused, told(client), "case {index}, {client:?}");
            } else {
                assert_eq!(refused, told(client), "case {index}, {client:?}");
                assert_eq!(gateway.revision(), before, "case {index}, {client:?}");
                assert!(gateway.view().providers.is_empty());
            }
        }
    }
}

const OLD: &str = "https://old.example.invalid/v1";
const NEW: &str = "https://new.example.invalid/v1";

/// A gateway that is off, over a `client` home whose files name its one
/// provider, chosen by hand.
fn chosen(client: ClientId) -> (tempfile::TempDir, Gateway, std::path::PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let codex = Gateway::new(dir.path().join("data")).unwrap();
    let home = dir.path().join("home");
    std::fs::create_dir(&home).unwrap();
    leave(client, &home, OLD, "old-key");
    let gateway = if client == ClientId::Claude {
        codex.companion(dir.path().join("data/claude")).unwrap()
    } else {
        codex
    };
    gateway.import_initial(&home).unwrap();
    assert_eq!(gateway.view().mode, "manual");
    assert!(gateway.view().selected.is_some());
    (dir, gateway, home)
}
/// Has the client's own file name `base` and `key`.
fn leave(client: ClientId, home: &Path, base: &str, key: &str) {
    let (file, text) = if client == ClientId::Claude {
        let env = serde_json::json!({"ANTHROPIC_BASE_URL": base, "ANTHROPIC_AUTH_TOKEN": key});
        (
            "settings.json",
            serde_json::json!({ "env": env }).to_string(),
        )
    } else {
        (
            "config.toml",
            format!("model_provider = 'custom'\n[model_providers.custom]\nbase_url = '{base}'\nexperimental_bearer_token = '{key}'\n"),
        )
    };
    std::fs::write(home.join(file), text).unwrap();
}
/// Saves the form of the provider that is chosen, with `fields` over it.
fn save_chosen(gateway: &Gateway, home: &Path, fields: serde_json::Value) -> Result<View> {
    let view = gateway.view();
    let mut all = serde_json::json!({"id": view.selected, "baseUrl": NEW, "token": "new-key"});
    all.as_object_mut()
        .unwrap()
        .extend(fields.as_object().unwrap().clone());
    gateway.edit(form(all), &view.revision, home)
}
fn named(gateway: &Gateway, home: &Path) -> takeover::Pair {
    let connection = gateway.0.inner.lock().store.connection.clone();
    takeover::read_connection(gateway.0.client, home, &connection)
        .unwrap()
        .1
}

#[test]
fn a_file_that_names_the_provider_chosen_by_hand_follows_what_is_saved_of_it() {
    for (client, written) in [
        (ClientId::Codex, NEW),
        // Claude Code adds the `/v1` itself.
        (ClientId::Claude, "https://new.example.invalid"),
    ] {
        let (dir, gateway, home) = chosen(client);
        save_chosen(&gateway, &home, serde_json::json!({})).unwrap();
        assert!(
            named(&gateway, &home) == takeover::Pair::new(written, "new-key"),
            "{client:?}"
        );
        // Another key alone, the form left without one, and a form that
        // changes neither.
        save_chosen(&gateway, &home, serde_json::json!({"token": "newer-key"})).unwrap();
        assert_eq!(named(&gateway, &home).token.as_deref(), Some("newer-key"));
        let before = std::fs::metadata(client.config(&home))
            .unwrap()
            .modified()
            .unwrap();
        save_chosen(
            &gateway,
            &home,
            serde_json::json!({"token": "", "name": "Another name"}),
        )
        .unwrap();
        let after = std::fs::metadata(client.config(&home))
            .unwrap()
            .modified()
            .unwrap();
        assert_eq!(before, after, "{client:?}");
        assert!(!dir.path().join("data/gateway-recovery.json").exists());
        assert!(!dir
            .path()
            .join("data/claude/gateway-recovery.json")
            .exists());
    }
}

#[test]
fn an_address_kept_with_a_version_the_file_leaves_out_is_the_file_s_own() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    std::fs::create_dir(&home).unwrap();
    let relay = "https://old.example.invalid/relay";
    leave(ClientId::Codex, &home, relay, "old-key");
    let gateway = Gateway::new(dir.path().join("data")).unwrap();
    gateway.import_initial(&home).unwrap();
    let kept = gateway.view().providers[0].base_url.clone();
    assert_eq!(kept, format!("{relay}/v1"));
    save_chosen(&gateway, &home, serde_json::json!({"baseUrl": kept})).unwrap();
    assert!(named(&gateway, &home) == takeover::Pair::new(&kept, "new-key"));
}

#[test]
fn the_files_of_a_codex_signed_in_with_a_key_follow_as_well() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    std::fs::create_dir(&home).unwrap();
    std::fs::write(
        home.join("config.toml"),
        format!("model_provider = 'named'\n[model_providers.named]\nbase_url = '{OLD}'\nrequires_openai_auth = true\n"),
    )
    .unwrap();
    std::fs::write(
        home.join("auth.json"),
        r#"{"auth_mode":"apikey","OPENAI_API_KEY":"old-key","future":1}"#,
    )
    .unwrap();
    let gateway = Gateway::new(dir.path().join("data")).unwrap();
    gateway.import_initial(&home).unwrap();
    assert_eq!(gateway.view().connection_mode, "apiKey");
    save_chosen(&gateway, &home, serde_json::json!({})).unwrap();
    assert!(named(&gateway, &home) == takeover::Pair::new(NEW, "new-key"));
    let auth: serde_json::Value =
        serde_json::from_slice(&std::fs::read(home.join("auth.json")).unwrap()).unwrap();
    assert_eq!(auth["future"], 1);
}

#[tokio::test]
async fn a_file_that_is_not_the_chosen_provider_s_to_follow_is_left_alone() {
    let kept = |client, prepare: &dyn Fn(&Gateway, &Path), fields: serde_json::Value| {
        let (_dir, gateway, home) = chosen(client);
        prepare(&gateway, &home);
        let before = std::fs::read(client.config(&home)).unwrap();
        save_chosen(&gateway, &home, fields).unwrap();
        assert_eq!(std::fs::read(client.config(&home)).unwrap(), before);
    };
    let make = |edit: fn() -> Edit| {
        move |gateway: &Gateway, home: &Path| {
            gateway
                .edit(edit(), &gateway.view().revision, home)
                .unwrap();
        }
    };
    let auto = || Edit::Mode {
        mode: "auto".into(),
    };
    for client in [ClientId::Codex, ClientId::Claude] {
        let all = serde_json::json!({});
        // The key there is another's: the address alone says nothing.
        let other_key = |_: &Gateway, home: &Path| leave(client, home, OLD, "other-key");
        kept(client, &other_key, all.clone());
        // An address with a query is one Vela never wrote.
        let query = |_: &Gateway, home: &Path| {
            leave(client, home, &format!("{OLD}?tenant=fixture"), "old-key")
        };
        kept(client, &query, all.clone());
        kept(client, &make(auto), all.clone());
        // Kept from now on for what it takes over, it is chosen no more.
        let special = serde_json::json!({"specialOnly": true, "takeCompaction": true});
        kept(client, &|_, _| {}, special);
    }
    // Left signed in to Anthropic, Claude Code is given no provider.
    let signed_in = |gateway: &Gateway, home: &Path| {
        make(|| Edit::OfficialLogin { enabled: true })(gateway, home);
        leave(ClientId::Claude, home, OLD, "old-key");
    };
    kept(ClientId::Claude, &signed_in, serde_json::json!({}));

    // Run for pi alone, the gateway holds no file and follows none.
    let (_dir, gateway, home) = chosen(ClientId::Codex);
    gateway
        .set_listener_port(
            crate::gateway::test_support::free_port(),
            &gateway.listener_view().revision,
        )
        .unwrap();
    gateway
        .set_pi_only(true, &gateway.view().revision, &home)
        .await
        .unwrap();
    let before = std::fs::read(home.join("config.toml")).unwrap();
    save_chosen(&gateway, &home, serde_json::json!({})).unwrap();
    assert_eq!(std::fs::read(home.join("config.toml")).unwrap(), before);
    // Nor where it is still to come back so.
    gateway.stop_for_exit().await.unwrap();
    assert!(gateway.wants_pi_only());
    leave(ClientId::Codex, &home, NEW, "new-key");
    let before = std::fs::read(home.join("config.toml")).unwrap();
    save_chosen(&gateway, &home, serde_json::json!({"token": "newer-key"})).unwrap();
    assert_eq!(std::fs::read(home.join("config.toml")).unwrap(), before);
}
