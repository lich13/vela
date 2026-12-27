//! A provider that sends DeepSeek the key DeepSeek Harness holds. Every key
//! here is a fixture, DSH's home a temporary directory, and DeepSeek a
//! loopback upstream standing in at its address.
use super::*;
use crate::gateway::{
    account::{
        tests::{post, refused_for_its_account, turn, upstream, Log},
        FOLLOWED_AWAY,
    },
    circuit::Outcome,
    deepseek::{Key, STAND_INS},
    dsh::official::NO_KEY,
    model::{Ability, KeySource, ProviderCopy},
    test_support::{
        form,
        loopback::{fixture, start, update, ws_client},
        scoped::LoopbackServer,
    },
};
use serde_json::json;
use std::time::SystemTime;

const FIRST: &str = "sk-test-first-a1b2";
const SECOND: &str = "sk-test-the-second-c3d4";
const OFFICIAL: &str = "https://api.deepseek.com/v1";

/// Has DSH at `home` hold `key` and no other.
fn keep(home: &Path, key: Option<&str>) {
    let refs = key.map_or_else(|| "{}".into(), |key| format!("{{DEEPSEEK_API_KEY: {key}}}"));
    let text = format!("version: 1\nrefs: {refs}\nrecords: {{}}\n");
    std::fs::write(home.join(".credentials.yaml"), text).unwrap();
}
/// DSH's home, holding `key`, as `gateway` finds it.
fn dsh(gateway: &Gateway, key: Option<&str>) -> tempfile::TempDir {
    let home = tempfile::tempdir().unwrap();
    keep(home.path(), key);
    *gateway.0.registry.dsh_home.lock() = Some(home.path().to_owned());
    home
}
/// A provider that follows DSH's key at `base` and takes every request.
fn followed(base: &str) -> ProviderCopy {
    let mut copy =
        ProviderCopy::deepseek(ClientId::Codex, "DeepSeek".into(), &Key::Dsh, true).unwrap();
    copy.provider.base_url = base.into();
    copy.provider.allowed_models = None;
    copy
}
fn saved(dir: &tempfile::TempDir) -> String {
    std::fs::read_to_string(dir.path().join("gateway.json")).unwrap()
}
/// A Codex gateway whose queue is a provider that follows DSH's key and then
/// a relay, with what each was sent.
async fn following(
    key: Option<&str>,
) -> (
    tempfile::TempDir,
    tempfile::TempDir,
    Gateway,
    [LoopbackServer; 2],
    [Log; 2],
) {
    let (vendor, sent) = upstream().await;
    let (relay, relayed) = upstream().await;
    STAND_INS.lock().push(vendor.url("/"));
    let (dir, gateway) = fixture(vec![]).await;
    let home = dsh(&gateway, key);
    let copy = Box::new(followed(&vendor.url("/v1")));
    update(&gateway, &dir, Edit::ImportCopy { copy });
    let other = json!({"baseUrl": relay.url("/v1"), "token": "fixture-relay-token"});
    update(&gateway, &dir, form(other));
    (dir, home, gateway, [vendor, relay], [sent, relayed])
}

#[tokio::test]
async fn a_provider_sends_the_key_dsh_holds_and_is_known_by_nothing_of_the_last_one() {
    let (dir, home, gateway, _servers, [sent, relayed]) = following(Some(FIRST)).await;
    start(&gateway, &dir).await;
    let ask = || async { post(&gateway, "/v1/responses", &[]).await.status() };
    let last = |log: &Log| {
        log.lock()
            .last()
            .and_then(|sent| sent.authorization.clone())
    };
    assert_eq!(ask().await, 200);
    assert_eq!(last(&sent), Some(format!("Bearer {FIRST}")));

    // What is learned of it with this key: it fails, and does not search.
    let before = gateway.view();
    let id = before.providers[0].id.clone();
    let status = before.providers[0].account.clone().unwrap();
    assert_eq!((status.available, status.label.as_str()), (true, "…a1b2"));
    let old = gateway.route(&id).unwrap();
    let fail = |route: &Route| {
        let cfg = before.settings.clone();
        while route.provider_circuit.health().retry_in == 0 {
            let permit = route.provider_circuit.acquire().unwrap();
            permit.finish(Outcome::HardRejected(None), &cfg);
        }
        let learned = gateway.abilities().learn_unsupported(
            &route.provider,
            Ability::HostedSearch,
            SystemTime::now(),
        );
        assert!(learned.is_some());
    };
    let known = || {
        let route = gateway.route(&id).unwrap();
        let until =
            gateway
                .abilities()
                .until(&route.provider, Ability::HostedSearch, SystemTime::now());
        (
            route.provider_circuit.health().retry_in > 0,
            until.is_some(),
        )
    };
    fail(&old);
    assert_eq!(known(), (true, true));
    let quota = gateway.query_snapshot(&id, true).unwrap().0.version;
    let file = saved(&dir);

    // Another key: the provider starts over with it, and what is still on its
    // way for the last one is not put down to it. Nothing is saved, and a
    // form opened before still saves.
    keep(home.path(), Some(SECOND));
    let after = gateway.view();
    assert_eq!(known(), (false, false));
    old.provider_circuit.reset();
    fail(&old);
    assert_eq!(known(), (false, false));
    let new = gateway.route(&id).unwrap();
    assert_ne!(new.provider.version, old.provider.version);
    assert_ne!(gateway.query_snapshot(&id, true).unwrap().0.version, quota);
    let stale = gateway.verify_test_version(&id, &old.provider.version);
    assert!(stale.is_err());
    assert_eq!(after.revision, before.revision);
    assert_eq!(saved(&dir), file);
    assert_eq!(ask().await, 200);
    assert_eq!(last(&sent), Some(format!("Bearer {SECOND}")));
    assert!(relayed.lock().is_empty());

    // No key: the others are asked, as for an account signed out of.
    for gone in [false, true] {
        if gone {
            std::fs::remove_file(home.path().join(".credentials.yaml")).unwrap();
        } else {
            keep(home.path(), None);
        }
        let asked = (sent.lock().len(), relayed.lock().len());
        assert_eq!(ask().await, 200);
        assert_eq!(
            (sent.lock().len(), relayed.lock().len()),
            (asked.0, asked.1 + 1)
        );
        let status = gateway.view().providers[0].account.clone().unwrap();
        assert_eq!(
            (status.available, status.message.as_deref()),
            (false, Some(NO_KEY))
        );
        assert_eq!(
            gateway.query_quota(&id, true).await.err().unwrap().message,
            NO_KEY
        );
    }

    // With the first key again it goes by the version it had, here and once
    // Vela starts again.
    keep(home.path(), Some(FIRST));
    assert_eq!(ask().await, 200);
    assert_eq!(last(&sent), Some(format!("Bearer {FIRST}")));
    let version = gateway.route(&id).unwrap().provider.version;
    assert_eq!(version, old.provider.version);
    gateway.stop().await.unwrap();
    let again = Gateway::new(dir.path().to_path_buf()).unwrap();
    *again.0.registry.dsh_home.lock() = Some(home.path().to_owned());
    assert_eq!(again.route(&id).unwrap().provider.version, version);
    assert!(!saved(&dir).contains("sk-test"));
}

#[tokio::test]
async fn a_websocket_takes_its_next_turn_with_the_key_dsh_holds_by_then() {
    let (dir, home, gateway, _servers, [sent, relayed]) = following(Some(FIRST)).await;
    start(&gateway, &dir).await;
    let mut socket = ws_client(&gateway, "fixture-session").await;
    turn(&mut socket).await;
    turn(&mut socket).await;
    assert_eq!(sent.lock().len(), 1, "two turns on one connection");
    keep(home.path(), Some(SECOND));
    turn(&mut socket).await;
    turn(&mut socket).await;
    let keys: Vec<_> = sent
        .lock()
        .iter()
        .map(|sent| (sent.websocket, sent.authorization.clone()))
        .collect();
    assert_eq!(
        keys,
        [FIRST, SECOND].map(|key| (true, Some(format!("Bearer {key}"))))
    );
    // With none the connection ends as one of an account signed out of does.
    keep(home.path(), None);
    refused_for_its_account(&mut socket).await;
    assert_eq!((sent.lock().len(), relayed.lock().len()), (2, 0));
    gateway.stop().await.unwrap();
}

#[tokio::test]
async fn a_followed_key_goes_to_deepseek_alone_and_is_never_told() {
    let (dir, gateway) = fixture(vec![]).await;
    let _home = dsh(&gateway, Some(FIRST));
    let home = dir.path();
    let edit = |edit| gateway.edit(edit, &gateway.view().revision, home);
    let refused = |edit| {
        gateway
            .edit(edit, &gateway.view().revision, home)
            .err()
            .unwrap()
    };
    let copy = Box::new(followed(OFFICIAL));
    let id = edit(Edit::ImportCopy { copy }).unwrap().providers[0]
        .id
        .clone();
    let held = || {
        let state = gateway.0.inner.lock();
        let provider = &state.store.providers[0];
        (provider.key_from, provider.token.clone())
    };
    let follows = (Some(KeySource::Dsh), FIRST.to_owned());
    assert_eq!(held(), follows);

    // Sent anywhere else, by a form, by another address of its or by a copy.
    const ELSEWHERE: [&str; 5] = [
        "https://relay.example.invalid/v1",
        "http://api.deepseek.com/v1",
        "https://api.deepseek.com:8443/v1",
        "https://api.deepseek.com.example.invalid/v1",
        "https://user@api.deepseek.com/v1",
    ];
    for base in ELSEWHERE {
        let form = form(json!({"id": id, "baseUrl": base, "token": ""}));
        refused(form);
        let endpoints = json!({"op": "endpointsProvider", "id": id, "baseUrls": [base]});
        refused(serde_json::from_value(endpoints).unwrap());
        let copy = Box::new(followed(base));
        refused(Edit::ImportCopy { copy });
        let mut copy = Box::new(followed(OFFICIAL));
        copy.endpoints = Some(vec![base.into()]);
        refused(Edit::ImportCopy { copy });
    }
    let relay = form(json!({"id": id, "baseUrl": ELSEWHERE[0], "token": ""}));
    assert_eq!(refused(relay).message, FOLLOWED_AWAY);
    // Nor is a key typed over it, or the one it sends told.
    let typed = form(json!({"id": id, "baseUrl": OFFICIAL, "token": "sk-test-typed"}));
    assert_eq!(refused(typed).code, code::TOKEN);
    let reveal = || {
        let view = gateway.view();
        gateway.reveal_provider_token("main", &id, &view.revision)
    };
    let told = reveal().unwrap_err();
    assert!(
        told.message.contains("DeepSeek Harness"),
        "{}",
        told.message
    );
    assert_eq!(held(), follows);
    // What is otherwise saved of it leaves it following.
    let renamed = json!({"id": id, "baseUrl": OFFICIAL, "token": "", "name": "Mine"});
    let view = edit(form(renamed)).unwrap();
    assert_eq!(view.providers[0].name, "Mine");
    assert_eq!(view.providers[0].key_from, Some(KeySource::Dsh));
    assert_eq!(held(), follows);

    // A file changed by hand to have it go elsewhere has it sent no key.
    let mut store = gateway.0.inner.lock().store.clone();
    store.providers[0].base_url = ELSEWHERE[0].into();
    store.follow(Some(FIRST));
    assert_eq!(store.providers[0].token, "");
    store.providers[0].base_url = OFFICIAL.into();
    let elsewhere = vec![ELSEWHERE[0].to_owned()];
    store.provider_endpoints.insert(id.clone(), elsewhere);
    store.follow(Some(FIRST));
    assert_eq!(store.providers[0].token, "");
    store.provider_endpoints.clear();
    store.follow(Some(FIRST));
    assert_eq!(store.providers[0].token, FIRST);
    // It is no provider an address and a key found in a client's file are of.
    let responses = provider_protocol::Protocol::Responses;
    assert!(!store.holds(OFFICIAL, FIRST, responses, None));
    assert!(!store.holds(OFFICIAL, "", responses, None));
}

#[tokio::test]
async fn deepseeks_key_is_added_as_the_one_dsh_holds_once_and_for_ordinary_requests_if_asked() {
    let (dir, gateway) = fixture(vec![]).await;
    let _home = dsh(&gateway, Some(FIRST));
    let add = |key: Key, ordinary| {
        let added = gateway.add_deepseek(&key, "DeepSeek", ordinary, dir.path());
        added.unwrap()
    };
    // Kept to what it takes over, and chosen for nothing.
    assert!(add(Key::Dsh, false));
    assert!(!add(Key::Dsh, false));
    let view = gateway.view();
    assert!(view.providers[0].special_only);
    assert_eq!(view.selected, None);
    // One for ordinary requests is another, and is chosen where none was.
    assert!(add(Key::Dsh, true));
    assert!(!add(Key::Dsh, true));
    assert!(!add(Key::Dsh, false));
    let view = gateway.view();
    assert_eq!(view.providers.len(), 2);
    assert!(!view.providers[1].special_only);
    assert_eq!(view.selected.as_ref(), Some(&view.providers[1].id));
    // The key itself is there already; another is not.
    assert!(!add(Key::Typed(FIRST.into()), true));
    assert!(add(Key::Typed(SECOND.into()), true));
    assert!(!saved(&dir).contains(FIRST));
}
