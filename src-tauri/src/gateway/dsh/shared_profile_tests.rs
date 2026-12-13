use super::tests::current;
use super::*;
use crate::gateway::{current::Kind, model::Store};
use std::fs;

const DESKTOP: &str = "# desktop comment\n- id: llm-pi-ai\n  config:\n    providers:\n      relay:\n        displayName: Fixture Relay\n        baseURL: https://relay.example.invalid/v1\n        api: openai-completions\n        apiKeyEnv: FIXTURE_KEY\n        models: [{id: fixture-model}]\n      another: {baseURL: 'https://other.example.invalid/v1'}\n- id: agent-default-model\n  config: {provider: relay, model: fixture-model}\n- id: unrelated\n  config: {keep: true}\n";
const EMPTY: &str = "# empty profile\n[]\n";

pub(super) fn fixture() -> (tempfile::TempDir, Gateway, Gateway) {
    let home = tempfile::tempdir().unwrap();
    for profile in ["desktop", "headless", "web"] {
        let path = home.path().join("profiles").join(profile);
        fs::create_dir_all(&path).unwrap();
        fs::write(
            path.join("package.json"),
            r#"{"dsh":{"profile":{"bundles":["fixture-missing-bundle"]}}}"#,
        )
        .unwrap();
        fs::write(
            path.join(PATCH),
            if profile == "desktop" { DESKTOP } else { EMPTY },
        )
        .unwrap();
    }
    fs::write(
        home.path().join(".credentials.yaml"),
        "version: 1\nrefs: {FIXTURE_KEY: fixture-provider-secret}\nrecords: {}\n",
    )
    .unwrap();
    let parent = Gateway::new(home.path().join("data")).unwrap();
    let gateway = parent.dsh_companion(home.path().join("data/dsh")).unwrap();
    let socket = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = socket.local_addr().unwrap().port();
    drop(socket);
    gateway
        .set_listener_port(port, &gateway.try_listener_view().unwrap().revision)
        .unwrap();
    (home, parent, gateway)
}
pub(super) fn options() -> Options {
    Options {
        profile: "desktop".into(),
        protocol: Protocol::ChatCompletions,
        model: Some("fixture-model".into()),
        make_default: true,
    }
}

#[tokio::test]
async fn desktop_without_bundle_is_recognized_imported_and_shared_with_empty_profiles() {
    let (home, _parent, gateway) = fixture();
    let preview = gateway.preview_dsh(home.path(), None).unwrap();
    assert_eq!(preview.profile.as_deref(), Some("desktop"));
    assert_eq!(preview.protocol, Protocol::ChatCompletions);
    assert_eq!(preview.model.as_deref(), Some(models::FLASH));
    assert!(matches!(
        preview.current.as_ref().unwrap().state,
        Kind::Unmatched { .. }
    ));
    let serialized = serde_json::to_string(&preview).unwrap();
    assert!(!serialized.contains("fixture-provider-secret"));
    assert_eq!(preview.states.len(), 3);
    let file = gateway
        .read_dsh_file(home.path(), None, editor::FileKey::ProfilePatch)
        .unwrap();
    assert_eq!(file.profile.as_deref(), Some("desktop"));
    assert_eq!(file.text, DESKTOP);
    let result = gateway
        .attach_dsh_profiles(
            home.path(),
            options(),
            true,
            &gateway.try_view().unwrap().revision,
            Some(&preview.revision),
        )
        .await
        .unwrap();
    assert!(result.results.iter().all(|r| r.status == "success"));
    assert_eq!(result.state.providers.len(), 1);
    assert_eq!(result.state.providers[0].name, "Fixture Relay");
    assert_eq!(result.state.current.state, Kind::Gateway);
    gateway.stop_dsh(false).await.unwrap();
    let restored = fs::read_to_string(home.path().join("profiles/desktop").join(PATCH)).unwrap();
    assert!(
        restored.contains("desktop comment")
            && restored.contains("another:")
            && restored.contains("keep: true")
    );
    assert!(!restored.contains(ROUTE));
    let credentials = fs::read_to_string(home.path().join(".credentials.yaml")).unwrap();
    assert!(credentials.contains("fixture-provider-secret") && !credentials.contains(KEY));
}

#[tokio::test]
async fn shared_overrides_restore_only_owned_fields_and_refuse_external_changes() {
    let (home, _parent, gateway) = fixture();
    fs::write(home.path().join(PATCH), DESKTOP).unwrap();
    fs::write(
        home.path().join("settings.yaml"),
        "# legacy\nagent-default-model: {provider: relay, model: fixture-model}\nunrelated: keep\n",
    )
    .unwrap();
    gateway
        .attach_dsh_profiles(
            home.path(),
            options(),
            true,
            &gateway.try_view().unwrap().revision,
            None,
        )
        .await
        .unwrap();
    let current = gateway.try_view().unwrap();
    assert_eq!(current.current.state, Kind::Gateway);
    let path = home.path().join(PATCH);
    let managed = fs::read_to_string(&path).unwrap();
    fs::write(&path, managed.replace("keep: true", "keep: false")).unwrap();
    let credential_path = home.path().join(".credentials.yaml");
    let credential = fs::read_to_string(&credential_path).unwrap();
    let changed = credential.replace(
        &gateway.0.inner.lock().store.local_token,
        "external-fixture-key",
    );
    fs::write(&credential_path, &changed).unwrap();
    assert_eq!(
        gateway.stop_dsh(false).await.err().unwrap().code,
        "CONFLICT"
    );
    assert_eq!(fs::read_to_string(&credential_path).unwrap(), changed);
    fs::write(&credential_path, credential).unwrap();
    gateway.stop_dsh(false).await.unwrap();
    let restored = fs::read_to_string(&path).unwrap();
    assert!(
        restored.contains("keep: false")
            && restored.contains("another:")
            && !restored.contains(ROUTE)
    );
    let restored = fs::read_to_string(home.path().join("settings.yaml")).unwrap();
    assert!(restored.contains("provider: relay") && restored.contains("unrelated: keep"));
}

#[test]
fn same_unimported_address_with_different_credentials_is_inconsistent() {
    let (home, _parent, gateway) = fixture();
    for profile in ["headless", "web"] {
        fs::write(
            home.path().join("profiles").join(profile).join(PATCH),
            DESKTOP.replace("apiKeyEnv: FIXTURE_KEY", "apiKey: different-fixture-key"),
        )
        .unwrap();
    }
    let current = current(home.path(), &Store::default(), &[43721], &|_| None);
    assert_eq!(current.state, Kind::Mixed);
    assert!(gateway
        .preview_dsh(home.path(), Some("desktop"))
        .unwrap()
        .current
        .is_some());
}

async fn attach_all(home: &Path, gateway: &Gateway) {
    let result = gateway
        .attach_dsh_profiles(
            home,
            options(),
            true,
            &gateway.try_view().unwrap().revision,
            None,
        )
        .await
        .unwrap();
    assert!(result.results.iter().all(|r| r.status == "success"));
}
/// Ends the process without its exit handler and opens the same data again.
async fn reopen(home: &Path, parent: Gateway, gateway: Gateway) -> (Gateway, Gateway) {
    gateway
        .0
        .registry
        .listener
        .deactivate(ClientId::Dsh)
        .await
        .unwrap();
    drop(gateway);
    drop(parent);
    let parent = Gateway::new(home.join("data")).unwrap();
    let gateway = parent.dsh_companion(home.join("data/dsh")).unwrap();
    (parent, gateway)
}
fn patch_path(home: &Path, profile: &str) -> PathBuf {
    home.join("profiles").join(profile).join(PATCH)
}
fn routed(home: &Path, profile: &str) -> bool {
    let raw = fs::read_to_string(patch_path(home, profile)).unwrap();
    owned_route(&sequence(&raw).unwrap()).unwrap().is_some()
}
fn default_provider(home: &Path, profile: &str) -> Option<String> {
    let raw = fs::read_to_string(patch_path(home, profile)).unwrap();
    let row = find_row(&sequence(&raw).unwrap(), DEFAULT).unwrap()?.1;
    string(row.get_mapping("config")?.get("provider"))
}
fn active(gateway: &Gateway) -> Vec<String> {
    let state = gateway.0.inner.lock();
    let snapshots = state.store.dsh.as_ref().map(Snapshot::active_profiles);
    snapshots
        .unwrap_or_default()
        .into_iter()
        .map(|s| s.options.profile)
        .collect()
}
fn desired(gateway: &Gateway) -> bool {
    gateway
        .0
        .inner
        .lock()
        .store
        .resume
        .as_ref()
        .unwrap()
        .desired
}

#[tokio::test]
async fn a_profile_restored_before_the_store_was_saved_is_attached_again_on_resume() {
    let (home, parent, gateway) = fixture();
    attach_all(home.path(), &gateway).await;
    // The exit restored desktop's patch and was ended before it saved the store.
    fs::write(patch_path(home.path(), "desktop"), DESKTOP).unwrap();
    let (_parent, gateway) = reopen(home.path(), parent, gateway).await;
    assert_eq!(active(&gateway), ["desktop", "headless", "web"]);
    gateway.resume(home.path()).await.unwrap();
    assert!(gateway.view().running);
    assert_eq!(active(&gateway), ["desktop", "headless", "web"]);
    for profile in ["desktop", "headless", "web"] {
        assert!(routed(home.path(), profile), "{profile} lost its route");
    }
    gateway.stop_dsh(false).await.unwrap();
    assert!(!routed(home.path(), "desktop"));
    assert_eq!(
        default_provider(home.path(), "desktop").as_deref(),
        Some("relay")
    );
}

#[tokio::test]
async fn stop_skips_profiles_whose_route_is_already_gone() {
    let (home, parent, gateway) = fixture();
    attach_all(home.path(), &gateway).await;
    fs::write(patch_path(home.path(), "desktop"), DESKTOP).unwrap();
    let (_parent, gateway) = reopen(home.path(), parent, gateway).await;
    assert!(desired(&gateway));
    gateway.stop_dsh(false).await.unwrap();
    assert!(active(&gateway).is_empty() && !desired(&gateway));
    assert_eq!(
        fs::read_to_string(patch_path(home.path(), "desktop")).unwrap(),
        DESKTOP
    );
    for profile in ["headless", "web"] {
        assert!(!routed(home.path(), profile), "{profile} kept its route");
    }
    for file in [".env", ".credentials.yaml"] {
        assert!(!fs::read_to_string(home.path().join(file))
            .unwrap()
            .contains(KEY));
    }

    // Every route is gone: nothing is left to restore, the intent still is.
    let (home, _parent, gateway) = fixture();
    attach_all(home.path(), &gateway).await;
    for (profile, raw) in [("desktop", DESKTOP), ("headless", EMPTY), ("web", EMPTY)] {
        fs::write(patch_path(home.path(), profile), raw).unwrap();
    }
    assert!(desired(&gateway));
    assert!(!gateway.stop_dsh(false).await.unwrap().running);
    assert!(active(&gateway).is_empty() && !desired(&gateway));
    let saved = fs::read_to_string(home.path().join("data/dsh/gateway.json")).unwrap();
    let saved: serde_json::Value = serde_json::from_str(&saved).unwrap();
    assert_eq!(saved["resume"]["desired"], false);
    assert_eq!(saved["dsh"]["active"], false);
}

#[tokio::test]
async fn references_left_by_an_interrupted_stop_are_taken_over_only_when_unchanged() {
    let (home, parent, gateway) = fixture();
    attach_all(home.path(), &gateway).await;
    let shared = [".env", ".credentials.yaml"].map(|file| home.path().join(file));
    let read = |index: usize| fs::read_to_string(&shared[index]).unwrap();
    let written = [read(0), read(1)];
    assert!(written.iter().all(|raw| raw.contains(KEY)));
    gateway.stop_dsh(false).await.unwrap();
    let clean = [read(0), read(1)];
    assert!(clean.iter().all(|raw| !raw.contains(KEY)));
    // The stop restored every patch and was ended before it cleared the references.
    for index in 0..2 {
        fs::write(&shared[index], &written[index]).unwrap();
    }
    let (_parent, gateway) = reopen(home.path(), parent, gateway).await;
    assert!(active(&gateway).is_empty());
    gateway
        .start(&gateway.view().revision, home.path())
        .await
        .unwrap();
    assert_eq!(active(&gateway), ["desktop", "headless", "web"]);
    gateway.stop_dsh(false).await.unwrap();
    assert!(!read(0).contains(KEY) && !read(1).contains(KEY));

    // A reference that no longer holds what was written is not taken over.
    let token = gateway.0.inner.lock().store.local_token.clone();
    for index in 0..2 {
        let external = written[index].replace(&token, "fixture-external-key");
        assert_ne!(external, written[index]);
        fs::write(&shared[index], &external).unwrap();
        let error = gateway
            .start(&gateway.view().revision, home.path())
            .await
            .err()
            .unwrap();
        assert!(error.message.contains("同名凭据"), "{}", error.message);
        assert_eq!(read(index), external);
        assert!(active(&gateway).is_empty());
        fs::write(&shared[index], &clean[index]).unwrap();
    }
}

#[tokio::test]
async fn a_route_left_by_an_interrupted_attach_is_taken_over_only_when_unchanged() {
    let (home, parent, gateway) = fixture();
    attach_all(home.path(), &gateway).await;
    let path = patch_path(home.path(), "desktop");
    let written = fs::read_to_string(&path).unwrap();
    gateway.stop_dsh(false).await.unwrap();
    assert!(!routed(home.path(), "desktop"));
    // The attach wrote desktop's patch and was ended before it saved the store.
    fs::write(&path, &written).unwrap();
    let (_parent, gateway) = reopen(home.path(), parent, gateway).await;
    assert!(active(&gateway).is_empty());
    gateway
        .start(&gateway.view().revision, home.path())
        .await
        .unwrap();
    assert_eq!(active(&gateway), ["desktop", "headless", "web"]);
    gateway.stop_dsh(false).await.unwrap();
    assert!(!routed(home.path(), "desktop"));
    assert_eq!(
        default_provider(home.path(), "desktop").as_deref(),
        Some("relay")
    );

    // A route that is not the one written is not taken over.
    let (file, rows) = patch_file(&written).unwrap();
    owned_route(&rows)
        .unwrap()
        .unwrap()
        .as_mapping()
        .unwrap()
        .set("baseURL", "https://other.example.invalid/v1");
    let external = file.to_string();
    fs::write(&path, &external).unwrap();
    let error = gateway
        .start(&gateway.view().revision, home.path())
        .await
        .err()
        .unwrap();
    assert!(
        error.message.contains("同名 vela 路由"),
        "{}",
        error.message
    );
    assert_eq!(fs::read_to_string(&path).unwrap(), external);
    assert!(active(&gateway).is_empty());
}

#[tokio::test]
async fn a_removed_route_is_named_where_the_profile_stays_attached() {
    let (home, _parent, gateway) = fixture();
    attach_all(home.path(), &gateway).await;
    let key = editor::FileKey::ProfilePatch;
    let file = gateway
        .read_dsh_file(home.path(), Some("desktop"), key)
        .unwrap();
    let error = gateway
        .save_dsh_file(
            home.path(),
            Some("desktop"),
            key,
            Some(DESKTOP),
            &file.revision,
        )
        .await
        .err()
        .unwrap();
    assert_eq!(error.code, code::CONFLICT);
    assert_eq!(error.message, "DSH 受管路由已被移除，已保留当前文件");
    assert_eq!(
        fs::read_to_string(patch_path(home.path(), "desktop")).unwrap(),
        file.text
    );

    // Saving a mapping synchronizes attached profiles without settling them.
    fs::write(patch_path(home.path(), "desktop"), DESKTOP).unwrap();
    let id = gateway.view().providers[0].id.clone();
    let mapping = ModelMapping(BTreeMap::from([(
        models::FLASH.into(),
        Some("fixture-model".into()),
    )]));
    let error = gateway
        .edit(
            crate::gateway::Edit::DshModelsProvider { id, mapping },
            &gateway.view().revision,
            home.path(),
        )
        .err()
        .unwrap();
    assert_eq!(error.message, "DSH 受管路由已被移除，已保留当前文件");
    assert_eq!(active(&gateway), ["desktop", "headless", "web"]);
    gateway.stop_dsh(false).await.unwrap();
    assert!(active(&gateway).is_empty());
}

#[tokio::test]
async fn the_run_for_pi_alone_waits_until_every_profile_is_given_back() {
    let (home, _parent, gateway) = fixture();
    attach_all(home.path(), &gateway).await;
    // headless's route was changed by hand: it is not given back.
    let path = patch_path(home.path(), "headless");
    let written = fs::read_to_string(&path).unwrap();
    let (file, rows) = patch_file(&written).unwrap();
    owned_route(&rows)
        .unwrap()
        .unwrap()
        .as_mapping()
        .unwrap()
        .set("baseURL", "https://other.example.invalid/v1");
    let external = file.to_string();
    fs::write(&path, &external).unwrap();
    let saved = || -> serde_json::Value {
        let raw = fs::read_to_string(home.path().join("data/dsh/gateway.json")).unwrap();
        serde_json::from_str(&raw).unwrap()
    };
    let error = gateway
        .set_pi_only(true, &gateway.view().revision, home.path())
        .await
        .err()
        .unwrap();
    assert_eq!(error.code, code::CONFLICT);
    // desktop went back before headless was refused; headless and web stay
    // attached, and the gateway goes on serving them as DSH's own.
    assert!(!routed(home.path(), "desktop"));
    assert_eq!(active(&gateway), ["headless", "web"]);
    assert_eq!(fs::read_to_string(&path).unwrap(), external);
    assert!(routed(home.path(), "web"));
    let view = gateway.view();
    assert!(view.running && !view.pi_only);
    assert!(desired(&gateway));
    assert_ne!(saved()["piOnly"], serde_json::json!(true));
    assert_eq!(saved()["resume"]["desired"], true);
    for file in [".env", ".credentials.yaml"] {
        assert!(fs::read_to_string(home.path().join(file))
            .unwrap()
            .contains(KEY));
    }

    // With the route put back, the rest are given back and the gateway runs
    // on for pi alone.
    fs::write(&path, &written).unwrap();
    let view = gateway
        .set_pi_only(true, &gateway.view().revision, home.path())
        .await
        .unwrap();
    // A run for pi alone is not shown as running for DSH.
    assert!(!view.running && view.pi_only);
    assert!(active(&gateway).is_empty() && !desired(&gateway));
    for profile in ["desktop", "headless", "web"] {
        assert!(!routed(home.path(), profile), "{profile} kept its route");
    }
    assert_eq!(saved()["piOnly"], true);
    assert_eq!(saved()["resume"]["desired"], false);
    gateway
        .set_pi_only(false, &view.revision, home.path())
        .await
        .unwrap();
}

#[tokio::test]
async fn a_patch_whose_only_route_was_restored_is_attached_again_on_resume() {
    // What a restore leaves where the owned route was the only provider.
    const RESTORED: &str = "# desktop comment\n- id: agent-default-model\n  name: \"@deepseek-ai/dsh-agent-default-model\"\n  config:\n    provider: \"relay\"\n    model: \"fixture-model\"\n    reasoningEffort: high\n- id: llm-pi-ai\n  name: \"@deepseek-ai/dsh-llm-pi-ai\"\n  config:\n    providers: {}\n";
    let (home, parent, gateway) = fixture();
    let desktop = patch_path(home.path(), "desktop");
    // Up to v0.59.0 that left the map spread over lines with `}` at the
    // first column, which DSH cannot read; the next attach lays it out again.
    fs::write(
        &desktop,
        RESTORED.replace("providers: {}\n", "providers:\n      {\n}\n"),
    )
    .unwrap();
    attach_all(home.path(), &gateway).await;
    assert!(routed(home.path(), "desktop"));
    // The exit restored desktop's patch and was ended before it saved the store.
    fs::write(&desktop, RESTORED).unwrap();
    let (_parent, gateway) = reopen(home.path(), parent, gateway).await;
    gateway.resume(home.path()).await.unwrap();
    assert_eq!(active(&gateway), ["desktop", "headless", "web"]);
    assert!(routed(home.path(), "desktop"));
    gateway.stop_dsh(false).await.unwrap();
    assert_eq!(fs::read_to_string(&desktop).unwrap(), RESTORED);
}
