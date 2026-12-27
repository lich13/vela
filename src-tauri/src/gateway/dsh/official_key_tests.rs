//! DSH attached with its own key of DeepSeek's: the provider that sends it
//! follows the key where DSH keeps it, and nothing else of Vela's or DSH's is
//! ever written it. The key and DSH's home are fixtures.
use super::shared_profile_tests::{fixture, options};
use super::*;
use crate::gateway::model::{Edit, KeySource};
use std::fs;

const HELD: &str = "sk-test-attached-a1b2";
/// DSH's home holds the key, and its desktop profile starts its sessions at
/// `provider`, beside a relay and a route of DeepSeek's that sends the key.
fn hold(home: &Path, provider: &str) {
    fs::write(
        home.join(".credentials.yaml"),
        format!("version: 1\nrefs: {{FIXTURE_KEY: fixture-provider-secret, DEEPSEEK_API_KEY: {HELD}}}\nrecords: {{}}\n"),
    )
    .unwrap();
    fs::write(
        home.join("profiles/desktop").join(PATCH),
        format!("- id: llm-pi-ai\n  config:\n    providers:\n      relay: {{displayName: Fixture Relay, baseURL: 'https://relay.example.invalid/v1', api: openai-completions, apiKeyEnv: FIXTURE_KEY, models: [{{id: fixture-model}}]}}\n      deepseek: {{apiKeyEnv: DEEPSEEK_API_KEY, models: [{{id: deepseek-v4-flash}}]}}\n- id: agent-default-model\n  config: {{provider: {provider}, model: fixture-model}}\n"),
    )
    .unwrap();
}
async fn attach(gateway: &Gateway, home: &Path, keep: bool, key: bool) -> Result<Batch> {
    let revision = gateway.try_view().unwrap().revision;
    gateway
        .attach_dsh_profiles(home, options(), true, &revision, None, keep, key)
        .await
}
/// Each provider: whether it follows DSH's key and takes ordinary requests.
fn providers(gateway: &Gateway) -> Vec<(String, bool, bool)> {
    let state = gateway.0.inner.lock();
    let row = |p: &crate::gateway::model::Provider| {
        let follows = p.key_from == Some(KeySource::Dsh);
        assert_eq!(p.token == HELD, follows);
        (p.name.clone(), follows, !p.special_only)
    };
    state.store.providers.iter().map(row).collect()
}
fn deepseek() -> (String, bool, bool) {
    ("DeepSeek".into(), true, true)
}
fn relay() -> (String, bool, bool) {
    ("Fixture Relay".into(), false, true)
}
/// No file under `home` but DSH's credentials has the key.
fn kept_by_dsh_alone(home: &Path) {
    let mut left = vec![home.to_owned()];
    let mut read = 0;
    while let Some(dir) = left.pop() {
        for entry in fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                left.push(path);
            } else if path != home.join(".credentials.yaml") {
                let found = String::from_utf8_lossy(&fs::read(&path).unwrap()).contains(HELD);
                assert!(!found, "{}", path.display());
                read += 1;
            }
        }
    }
    assert!(read > 5);
}

#[tokio::test]
async fn dshs_own_key_is_added_with_the_first_profile_where_its_requests_went() {
    // The provider DSH starts its sessions with is the first here too.
    for (provider, order) in [
        ("deepseek-official", [deepseek(), relay()]),
        ("relay", [relay(), deepseek()]),
    ] {
        let (home, _parent, gateway) = fixture();
        let home = home.path();
        hold(home, provider);
        gateway.observe_home(home);
        let batch = attach(&gateway, home, false, true).await.unwrap();
        assert!(batch.results.iter().all(|r| r.status == "success"));
        assert_eq!(batch.results.len(), 3);
        assert_eq!(providers(&gateway), order);
        let view = gateway.try_view().unwrap();
        assert_eq!(view.selected.as_ref(), Some(&view.providers[0].id));
        // Once is enough.
        attach(&gateway, home, false, true).await.unwrap();
        assert_eq!(providers(&gateway), order);
        kept_by_dsh_alone(home);
        // Brought up to date, DSH is given no provider it was not asked for.
        let id = |p: &&crate::gateway::ProviderView| p.key_from.is_some();
        let id = view.providers.iter().find(id).unwrap().id.clone();
        let revision = gateway.try_view().unwrap().revision;
        fs::write(
            home.join("profiles/desktop").join(PATCH),
            fs::read_to_string(home.join("profiles/desktop").join(PATCH))
                .unwrap()
                .replace("DEEPSEEK_API_KEY", "FIXTURE_NONE"),
        )
        .unwrap();
        gateway
            .edit(Edit::DeleteProvider { id }, &revision, home)
            .unwrap();
        attach(&gateway, home, true, true).await.unwrap();
        assert_eq!(providers(&gateway), [relay()]);
        gateway.stop_dsh(false).await.unwrap();
        kept_by_dsh_alone(home);
    }
}

#[tokio::test]
async fn an_attach_that_finds_no_key_changes_nothing() {
    let (home, _parent, gateway) = fixture();
    let home = home.path();
    let desktop = home.join("profiles/desktop").join(PATCH);
    let before = (fs::read(&desktop).unwrap(), gateway.try_view().unwrap());
    let refused = attach(&gateway, home, false, true).await.err().unwrap();
    assert_eq!(refused.message, official::NO_KEY);
    assert_eq!(fs::read(&desktop).unwrap(), before.0);
    let after = gateway.try_view().unwrap();
    assert_eq!(after.revision, before.1.revision);
    assert!(after.providers.is_empty() && gateway.0.inner.lock().store.dsh.is_none());
}

#[tokio::test]
async fn a_route_that_sends_the_key_one_provider_follows_is_imported_as_one_that_follows_it() {
    let (home, _parent, gateway) = fixture();
    let home = home.path();
    hold(home, "deepseek");
    gateway.observe_home(home);
    let key = crate::gateway::deepseek::Key::Dsh;
    assert!(gateway.add_deepseek(&key, "Mine", false, home).unwrap());
    attach(&gateway, home, false, false).await.unwrap();
    let mine = ("Mine".into(), true, false);
    assert_eq!(providers(&gateway), [mine, relay(), deepseek()]);
    let models = gateway.0.inner.lock().store.providers[2]
        .allowed_models
        .clone();
    assert!(models.unwrap().contains(&models::FLASH.to_owned()));
    attach(&gateway, home, true, false).await.unwrap();
    assert_eq!(providers(&gateway).len(), 3);
    kept_by_dsh_alone(home);
}
