//! Synthetic Sub2API OAuth template regressions. Never reads a user template.
use crate::exchange_template::{payload, payload_mut, Service};
use serde_json::{json, Value};
use std::{fs, path::Path};

/// An OAuth account of `platform` a template may be kept of, told from the
/// others by its `priority`, which a template keeps.
fn oauth(name: &str, platform: &str, priority: u32) -> Value {
    json!({
        "name": name,
        "platform": platform,
        "type": "oauth",
        "credentials": {
            "id_token": "fixture-id",
            "access_token": "fixture-access",
            "refresh_token": "fixture-refresh",
            "model_mapping": {"fixture-model": "fixture-upstream"}
        },
        "priority": priority
    })
}

fn envelope(accounts: Vec<Value>) -> Value {
    json!({
        "data": {
            "type": "sub2api-data",
            "version": 1,
            "exported_at": "2026-10-13T00:00:00Z",
            "accounts": accounts,
            "proxies": [{"proxy_key": "fixture-proxy", "name": "Fixture proxy", "protocol": "http", "host": "proxy.example.invalid", "port": 1080, "unknown_proxy": {"keep": true}}],
            "future_payload": [null, {"keep": "fixture"}]
        },
        "skip_default_group": true,
        "future_wrapper": {"keep": false, "empty": ""}
    })
}

/// The priority of the account the template saved at `path` was kept of.
fn kept(path: &Path) -> Value {
    payload(&Service::load(path).unwrap())["accounts"][0]["priority"].clone()
}

#[test]
fn template_requires_explicit_matching_prototype_and_consumes_selection() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("saved.json");
    let service = Service::default();
    let document = envelope(vec![
        oauth("Wrong platform", "anthropic", 0),
        oauth("First", "openai", 1),
        oauth("Second", "openai", 2),
    ]);
    let prepared = service.prepare(document, &path).unwrap();
    assert!(!prepared.ready);
    assert!(!path.exists());
    assert_eq!(
        prepared
            .rows
            .iter()
            .map(|r| (r.id, r.name.as_str()))
            .collect::<Vec<_>>(),
        vec![(1, "First"), (2, "Second")]
    );
    let token = prepared.token.unwrap();
    assert!(service.select(&token, 0, &path).is_err());
    assert!(!path.exists());
    service.select(&token, 2, &path).unwrap();
    assert_eq!(kept(&path), 2);
    assert!(service.select(&token, 1, &path).is_err());
}

#[test]
fn template_cancel_and_replacement_preserve_last_saved_document() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("saved.json");
    let service = Service::default();
    service
        .prepare(envelope(vec![oauth("Saved", "openai", 9)]), &path)
        .unwrap();
    let before = fs::read(&path).unwrap();
    let document = envelope(vec![
        oauth("First", "openai", 0),
        oauth("Second", "openai", 1),
    ]);
    let first = service
        .prepare(document.clone(), &path)
        .unwrap()
        .token
        .unwrap();
    let second = service
        .prepare(document.clone(), &path)
        .unwrap()
        .token
        .unwrap();
    assert!(service.select(&first, 0, &path).is_err());
    service.cancel(&first);
    service.select(&second, 1, &path).unwrap();
    assert_eq!(kept(&path), 1);
    fs::write(&path, &before).unwrap();
    let third = service.prepare(document, &path).unwrap().token.unwrap();
    service.cancel(&third);
    assert!(service.select(&third, 0, &path).is_err());
    assert_eq!(fs::read(&path).unwrap(), before);
}

#[test]
fn template_legacy_and_wrong_kind_require_reselection_without_overwrite() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("saved.json");
    let legacy = br#"{"version":1,"platform":"openai","concurrency":4,"extra":{"keep":true}}"#;
    fs::write(&path, legacy).unwrap();
    let error = Service::load(&path).unwrap_err();
    assert!(error.message.contains("旧模板"));
    assert_eq!(fs::read(&path).unwrap(), legacy);
    // Kept of another kind of account, as an earlier version could.
    for (platform, kind) in [("openai", "apikey"), ("anthropic", "oauth")] {
        let other = json!({
            "version": 2,
            "platform": platform,
            "kind": kind,
            "document": envelope(vec![oauth("Other", platform, 0)])["data"],
        })
        .to_string();
        fs::write(&path, &other).unwrap();
        let error = Service::load(&path).unwrap_err();
        assert!(error.message.contains("重新选择"), "{}", error.message);
        assert_eq!(fs::read_to_string(&path).unwrap(), other);
    }
}

#[test]
fn template_oauth_keeps_behavior_but_drops_prototype_identity_and_cache() {
    let document = envelope(vec![json!({
        "name": "Prototype account",
        "platform": "openai",
        "type": "oauth",
        "credentials": {
            "id_token": "fixture-id", "access_token": "fixture-access", "refresh_token": "fixture-refresh",
            "chatgpt_account_id": "fixture-workspace", "email": "template@example.invalid",
            "model_mapping": {"fixture-model": "fixture-upstream"}, "intercept_warmup_requests": false,
            "unknown_owner": "prototype-only"
        },
        "concurrency": 8, "priority": 5, "rate_multiplier": 1.2, "auto_pause_on_expired": false,
        "proxy_key": "fixture-proxy",
        "extra": {"privacy_mode": "private", "codex_fingerprint_mode": "shared", "openai_compact_mode": "on", "credit_balance": 999, "cached_email": "template@example.invalid", "unknown_owner": true},
        "unknown_owner": {"subject": "prototype-only"}
    })]);
    let mut expected = json!({
        "type": "sub2api-data", "version": 1, "exported_at": "2026-10-13T00:00:00Z",
        "proxies": payload(&document)["proxies"]
    });
    payload_mut(&mut expected)["accounts"] = json!([{
        "name": "", "platform": "openai", "type": "oauth",
        "credentials": {"model_mapping": {"fixture-model": "fixture-upstream"}, "intercept_warmup_requests": false},
        "concurrency": 8, "priority": 5, "rate_multiplier": 1.2, "auto_pause_on_expired": false,
        "proxy_key": "fixture-proxy",
        "extra": {"privacy_mode": "private", "codex_fingerprint_mode": "shared", "openai_compact_mode": "on"}
    }]);
    // The accounts may come wrapped in `data` or not.
    for document in [document["data"].clone(), document] {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("saved.json");
        let prepared = Service::default().prepare(document, &path).unwrap();
        assert!(prepared.ready);
        assert!(prepared.token.is_none());
        assert!(prepared.rows.is_empty());
        assert_eq!(Service::load(&path).unwrap(), expected);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(&path).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }
    }
}
