//! The four operations a provider form is saved with, as the pages and other
//! instances send them: what may be left out, what null and an empty value
//! mean, and what is kept of each.
use super::model::{Edit, Store};
use serde_json::{json, Value};

const OPERATIONS: [&str; 4] = [
    "saveProvider",
    "saveGrokProvider",
    "saveDshProvider",
    "savePiProvider",
];
/// The protocol each form is sent with; `saveProvider` has none to send.
fn protocol(op: &str) -> Option<&'static str> {
    match op {
        "saveProvider" => None,
        "saveGrokProvider" => Some("responses"),
        "saveDshProvider" => Some("chat_completions"),
        _ => Some("messages"),
    }
}
/// `op` with `fields`, and nothing else but the protocol it needs.
fn sent(op: &str, fields: Value) -> Value {
    let mut all = json!({ "op": op });
    let all_fields = all.as_object_mut().unwrap();
    if let Some(protocol) = protocol(op) {
        all_fields.insert("protocol".into(), protocol.into());
    }
    all_fields.extend(fields.as_object().unwrap().clone());
    all
}
fn save(store: &mut Store, payload: &Value) -> Result<(), String> {
    let edit: Edit = serde_json::from_value(payload.clone()).map_err(|_| "unreadable")?;
    store.edit(edit, false).map_err(|error| error.message)
}
/// Everything kept of the last provider but what is made up for it.
fn kept(store: &Store) -> Value {
    let provider = store.providers.last().unwrap();
    let id = &provider.id;
    let mut fields = serde_json::to_value(provider).unwrap();
    for made_up in ["id", "version"] {
        fields.as_object_mut().unwrap().remove(made_up);
    }
    json!({
        "provider": fields,
        "connection": store.grok_connections.get(id),
        "delegate": store.delegates.get(id),
        "quotaAccessToken": store.quota_access_tokens.get(id),
        "dshModels": store.dsh_models.get(id),
    })
}
/// What is kept of a new provider that names nothing but its address and key.
fn plain(op: &str) -> Value {
    json!({
        "provider": {
            "name": "one.example.invalid",
            "baseUrl": "https://one.example.invalid/v1",
            "token": "fixture",
            "queued": true,
            "maxConcurrency": 0,
            "maxRpm": 0,
            "allowedModels": null,
            "handoffAfterCompaction": false,
            "takeNewThreads": false,
            "endOnMessageStop": false,
            "filterCountTokens": false,
            "bufferCompleteResponse": false,
            "endlessMode": false,
            "upstreamRetrySeconds": 33,
            "normalRetrySeconds": 3,
        },
        "connection": protocol(op).map(|protocol| json!({
            "protocol": protocol, "headers": {}, "query": {}
        })),
        "delegate": null,
        "quotaAccessToken": null,
        "dshModels": null,
    })
}
fn address() -> Value {
    json!({"baseUrl": "https://one.example.invalid", "token": "fixture"})
}
fn with(mut base: Value, fields: Value) -> Value {
    let extra = fields.as_object().unwrap().clone();
    base.as_object_mut().unwrap().extend(extra);
    base
}

/// Every field of each form but what a provider is told by, all of them set.
fn full(op: &str) -> Value {
    let common = json!({
        "quotaAccessToken": "fixture-access",
        "name": " Named ",
        "bufferCompleteResponse": true,
        "quotaOff": true,
    });
    let endless = json!({
        "endlessMode": true,
        "upstreamRetrySeconds": 7,
        "normalRetrySeconds": 5,
        "riskCodes": [529, 520, 520],
        "retryIntensity": 0,
        "limitRetrySeconds": 9,
        "limitRestSeconds": 0,
    });
    let abilities = json!({"abilities": {"files": "off", "images": "auto", "embeddings": "on"}});
    match op {
        "saveProvider" => with(
            with(with(common, endless), abilities),
            json!({
                "endOnMessageStop": true,
                "filterCountTokens": true,
                "takeCompaction": true,
                "compactionModel": " small-fixture ",
                "compactionEffort": "low",
                "takeAuxiliary": true,
                "auxiliaryModel": "aux-fixture",
                "auxiliaryEffort": "none",
                "auxiliarySkipsReview": true,
                "takeWebSearch": true,
                "webSearchModel": "search-fixture",
                "webSearchEffort": "high",
                "takeWebFetch": true,
                "specialOnly": true,
            }),
        ),
        "saveGrokProvider" => with(
            with(common, abilities),
            json!({
                "takeWebSearch": true,
                "webSearchModel": "search-fixture",
                "webSearchEffort": "high",
                "specialOnly": true,
            }),
        ),
        "saveDshProvider" => with(
            with(with(common, endless), abilities),
            json!({"takeWebSearch": true, "takeWebFetch": true, "specialOnly": true}),
        ),
        _ => with(
            with(with(common, endless), abilities),
            json!({"messagesAuth": "bearer", "takeNewThreads": true}),
        ),
    }
}
/// What is kept of `full(op)`.
fn full_kept(op: &str) -> Value {
    let mut kept = plain(op);
    let provider = kept["provider"].as_object_mut().unwrap();
    for (field, value) in [
        ("name", json!("Named")),
        ("bufferCompleteResponse", json!(true)),
        ("quotaOff", json!(true)),
        ("abilities", json!({"files": "off", "embeddings": "on"})),
    ] {
        provider.insert(field.into(), value);
    }
    if op != "saveGrokProvider" {
        for (field, value) in [
            ("endlessMode", json!(true)),
            ("upstreamRetrySeconds", json!(7)),
            ("normalRetrySeconds", json!(5)),
            ("riskCodes", json!([520, 529])),
            ("retryIntensity", json!(0)),
            ("limitRetrySeconds", json!(9)),
            ("limitRestSeconds", json!(0)),
        ] {
            provider.insert(field.into(), value);
        }
    }
    match op {
        "saveProvider" => {
            provider.insert("endOnMessageStop".into(), true.into());
            provider.insert("filterCountTokens".into(), true.into());
        }
        "savePiProvider" => {
            provider.insert("takeNewThreads".into(), true.into());
        }
        _ => {}
    }
    if op != "savePiProvider" {
        provider.insert("specialOnly".into(), true.into());
    }
    kept["quotaAccessToken"] = "fixture-access".into();
    kept["delegate"] = match op {
        "saveProvider" => json!({
            "compaction": true,
            "compactionModel": "small-fixture",
            "compactionEffort": "low",
            "auxiliary": true,
            "auxiliaryModel": "aux-fixture",
            "auxiliaryEffort": "none",
            "auxiliarySkipsReview": true,
            "webSearch": true,
            "webSearchModel": "search-fixture",
            "webSearchEffort": "high",
            "webFetch": true,
        }),
        "saveGrokProvider" => json!({
            "webSearch": true,
            "webSearchModel": "search-fixture",
            "webSearchEffort": "high",
        }),
        "saveDshProvider" => json!({"webSearch": true, "webFetch": true}),
        _ => Value::Null,
    };
    if op == "savePiProvider" {
        kept["connection"]["messagesAuth"] = "bearer".into();
    }
    kept
}
/// A store holding one provider, made of `full(op)`, and its id.
fn saved(op: &str) -> (Store, String) {
    let mut store = Store::default();
    save(&mut store, &sent(op, with(address(), full(op)))).unwrap();
    assert_eq!(kept(&store), full_kept(op), "{op}");
    let id = store.providers[0].id.clone();
    (store, id)
}

#[test]
fn a_form_of_an_older_page_leaves_out_all_but_the_address_and_key() {
    for op in OPERATIONS {
        for payload in [
            // Before a page could edit one, there was no id to send.
            sent(op, address()),
            sent(op, with(address(), json!({"id": null}))),
            // What this Vela knows nothing of is passed over.
            sent(op, with(address(), json!({"id": null, "searchOnly": true}))),
        ] {
            let mut store = Store::default();
            save(&mut store, &payload).unwrap();
            assert_eq!(kept(&store), plain(op), "{payload}");
            assert_eq!(store.selected, Some(store.providers[0].id.clone()));
        }
    }
    // Grok's form has no endless mode: one sent it all the same has none.
    let mut store = Store::default();
    let endless = json!({"endlessMode": true, "riskCodes": [429], "takeNewThreads": true});
    save(
        &mut store,
        &sent("saveGrokProvider", with(address(), endless)),
    )
    .unwrap();
    assert_eq!(kept(&store), plain("saveGrokProvider"));
}

#[test]
fn what_a_form_may_not_leave_out_is_refused_and_nothing_is_kept() {
    let missing = |op: &str, field: &str| {
        let mut payload = sent(op, address());
        payload.as_object_mut().unwrap().remove(field);
        let mut store = Store::default();
        let refused = save(&mut store, &payload).unwrap_err();
        assert!(store.providers.is_empty() && store.selected.is_none());
        refused
    };
    const URL: &str = "请输入完整的 HTTP 或 HTTPS base_url";
    const TOKEN: &str = "请输入供应商 Token";
    // An account provider of either has no address and key to send.
    for op in ["saveProvider", "saveDshProvider"] {
        assert_eq!(missing(op, "baseUrl"), URL, "{op}");
        assert_eq!(missing(op, "token"), TOKEN, "{op}");
    }
    for op in ["saveGrokProvider", "savePiProvider"] {
        assert_eq!(missing(op, "baseUrl"), "unreadable", "{op}");
        assert_eq!(missing(op, "token"), "unreadable", "{op}");
    }
    for op in &OPERATIONS[1..] {
        assert_eq!(missing(op, "protocol"), "unreadable", "{op}");
    }
    for op in OPERATIONS {
        for (field, value, refused) in [
            ("baseUrl", json!(""), URL),
            ("token", json!(""), TOKEN),
            ("token", json!("one\ntwo"), "Token 不得包含换行"),
            ("baseUrl", Value::Null, "unreadable"),
            ("token", Value::Null, "unreadable"),
            ("quotaAccessToken", json!(" x"), "账号访问令牌格式无效"),
            ("name", json!("\u{7}"), "名称应为 1–120 个可见字符"),
        ] {
            let mut store = Store::default();
            let payload = sent(op, with(address(), json!({ field: value })));
            assert_eq!(
                save(&mut store, &payload).unwrap_err(),
                refused,
                "{payload}"
            );
            assert!(store.providers.is_empty());
        }
    }
}

#[test]
fn a_field_left_out_or_null_keeps_what_was_saved() {
    for op in OPERATIONS {
        let (mut store, id) = saved(op);
        let version = store.providers[0].version.clone();
        let same = json!({"id": id, "baseUrl": "https://one.example.invalid", "token": ""});
        save(&mut store, &sent(op, same.clone())).unwrap();
        assert_eq!(kept(&store), full_kept(op), "{op}");
        // Null is as good as left out, but for how a key is sent, where it
        // goes back to the protocol's own way.
        let nulls: serde_json::Map<_, _> = full(op)
            .as_object()
            .unwrap()
            .keys()
            .filter(|field| *field != "messagesAuth")
            .map(|field| (field.clone(), Value::Null))
            .collect();
        save(&mut store, &sent(op, with(same.clone(), nulls.into()))).unwrap();
        assert_eq!(kept(&store), full_kept(op), "{op}");
        assert_eq!(store.providers[0].version, version, "{op}");
        if op == "savePiProvider" {
            let cleared = sent(op, with(same, json!({"messagesAuth": null})));
            save(&mut store, &cleared).unwrap();
            assert_eq!(kept(&store)["connection"]["messagesAuth"], Value::Null);
            assert_ne!(store.providers[0].version, version);
        }
    }
}

#[test]
fn an_empty_value_clears_what_was_saved_where_there_is_something_to_clear() {
    for op in OPERATIONS {
        let (mut store, id) = saved(op);
        let emptied = json!({
            "id": id,
            "baseUrl": "https://one.example.invalid",
            // An empty key keeps the one saved; an empty access token does not.
            "token": "",
            "quotaAccessToken": "",
            // The host again, as for a new provider that names nothing.
            "name": " ",
            // A deliberate "none", not the client's defaults.
            "riskCodes": [],
            "abilities": {},
            "webSearchModel": "",
            "webSearchEffort": "",
        });
        save(&mut store, &sent(op, emptied)).unwrap();
        let mut expected = full_kept(op);
        expected["quotaAccessToken"] = Value::Null;
        let provider = expected["provider"].as_object_mut().unwrap();
        provider.insert("name".into(), "one.example.invalid".into());
        provider.remove("abilities");
        if op != "saveGrokProvider" {
            provider.insert("riskCodes".into(), json!([]));
        }
        if matches!(op, "saveProvider" | "saveGrokProvider") {
            let delegate = expected["delegate"].as_object_mut().unwrap();
            delegate.remove("webSearchModel");
            delegate.remove("webSearchEffort");
        }
        assert_eq!(kept(&store), expected, "{op}");
    }
}

#[test]
fn an_account_provider_sends_no_address_and_keeps_none() {
    for (op, kind, account, name) in [
        (
            "saveProvider",
            "chatgpt_account",
            json!("login-1"),
            "ChatGPT 账号",
        ),
        (
            "saveDshProvider",
            "deepseek_account",
            Value::Null,
            "DeepSeek 账号",
        ),
    ] {
        let mut store = Store::default();
        let payload = sent(op, json!({"kind": kind, "account": account}));
        save(&mut store, &payload).unwrap();
        let provider = kept(&store)["provider"].clone();
        assert_eq!(provider["kind"], kind);
        assert_eq!(
            (&provider["baseUrl"], &provider["token"]),
            (&"".into(), &"".into())
        );
        assert_eq!(provider["name"], name);
        // The login of DSH's own is the one it is signed in to: none is named.
        assert_eq!(provider.get("account"), account.as_str().map(|_| &account));
        assert_eq!(kept(&store)["dshModels"], Value::Null);
        // It goes by a version from the start, as any other.
        assert!(!store.providers[0].version.is_empty() && !store.providers[0].id.is_empty());
    }
}

#[test]
fn a_form_read_and_written_again_is_the_form_it_was() {
    for op in OPERATIONS {
        let payload = sent(op, with(with(address(), json!({"id": "x"})), full(op)));
        let edit: Edit = serde_json::from_value(payload.clone()).unwrap();
        let written = serde_json::to_value(&edit).unwrap();
        for (field, value) in payload.as_object().unwrap() {
            if field == "abilities" {
                continue;
            }
            assert_eq!(&written[field], value, "{op}.{field}");
        }
        let again: Edit = serde_json::from_value(written.clone()).unwrap();
        assert_eq!(serde_json::to_value(&again).unwrap(), written, "{op}");
    }
}
