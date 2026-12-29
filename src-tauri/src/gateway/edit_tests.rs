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
    let cases: [Case; 20] = [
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
            || form(serde_json::json!({"kind": "deepseek_account"})),
            &[],
            |client| {
                if client == Dsh {
                    FORM
                } else {
                    "所选账号类型不适用于此客户端"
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
