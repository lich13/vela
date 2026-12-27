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
        .set_listener_port(port, &gateway.listener_view().revision)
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
            false,
            false,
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
            false,
            false,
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
            false,
            false,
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

const ALL: [&str; 3] = ["desktop", "headless", "web"];
/// Pages fetched over plain HTTP by the profile's own word, as a desktop
/// install says before anything of the gateway's is written.
const OWN_FETCH: &str = "- id: web\n  config:\n    fetchProvider: http\n";

fn setting(home: &Path, profile: &str, id: &str, key: &str) -> Option<String> {
    let raw = fs::read_to_string(patch_path(home, profile)).unwrap();
    let (_, row) = find_row(&sequence(&raw).unwrap(), id).unwrap()?;
    string(row.get_mapping("config")?.get(key))
}
/// Whether the profile on disk sends its searches and its pages to the gateway.
fn sent(home: &Path, profile: &str) -> bool {
    let picked = |key: &str| setting(home, profile, web::WEB, key);
    let whole = [
        picked("searchProvider").as_deref() == Some("deepseek-search-api"),
        picked("fetchProvider").as_deref() == Some("deepseek-fetch-api"),
        setting(home, profile, web::WEB_API, "searchBaseURL").is_some(),
        setting(home, profile, web::WEB_API, "fetchBaseURL").is_some(),
    ];
    assert!(whole.iter().all(|held| *held == whole[0]), "{whole:?}");
    whole[0]
}
/// Whether the gateway keeps the profile's default: sets it, and puts it back.
fn kept(gateway: &Gateway, profile: &str) -> bool {
    let state = gateway.0.inner.lock();
    let snapshot = state.store.dsh.as_ref().unwrap();
    snapshot.entries()[profile].options.make_default
}
/// Has the provider imported from desktop take both web tools.
fn take_tools(home: &Path, gateway: &Gateway) {
    let view = gateway.view();
    let provider = &view.providers[0];
    let form = serde_json::json!({
        "op": "saveDshProvider", "id": provider.id, "baseUrl": provider.base_url,
        "token": "", "protocol": "chat_completions",
        "takeWebSearch": true, "takeWebFetch": true,
    });
    gateway
        .edit(serde_json::from_value(form).unwrap(), &view.revision, home)
        .unwrap();
}
/// Whether a node takes lines of its own under what holds it.
fn nested(node: &YamlNode) -> bool {
    node.as_mapping().is_some_and(|map| !map.is_empty())
        || node.as_sequence().is_some_and(|seq| !seq.is_empty())
}
/// The items of a sequence, each laid out under its dash.
fn items(nodes: impl Iterator<Item = YamlNode>) -> Vec<String> {
    let item = |node: YamlNode| {
        let lines = laid_out(&node).into_iter().enumerate();
        let dashed = lines.map(|(index, line)| format!("{}{line}", ["- ", "  "][index.min(1)]));
        dashed.collect::<Vec<_>>()
    };
    nodes.flat_map(item).collect()
}
/// A node as DSH lays it out where it writes a file: every collection in
/// block style, every string quoted, and no comment kept.
fn laid_out(node: &YamlNode) -> Vec<String> {
    if let Some(map) = node.as_mapping() {
        if map.is_empty() {
            return vec!["{}".into()];
        }
        let entry = |(key, value): (YamlNode, YamlNode)| -> Vec<String> {
            let key = string(Some(key)).unwrap();
            let lines = laid_out(&value);
            if !nested(&value) {
                return vec![format!("{key}: {}", lines[0])];
            }
            let under = lines.into_iter().map(|line| format!("  {line}"));
            std::iter::once(format!("{key}:")).chain(under).collect()
        };
        return map.iter().flat_map(entry).collect();
    }
    if let Some(seq) = node.as_sequence() {
        return if seq.is_empty() {
            vec!["[]".into()]
        } else {
            items(seq.values())
        };
    }
    let scalar = node.as_scalar().unwrap();
    let plain = scalar.is_null()
        || scalar.as_bool().is_some()
        || scalar.as_i64().is_some()
        || scalar.as_f64().is_some();
    let text = scalar.as_string();
    vec![if plain {
        text
    } else {
        serde_json::to_string(&text).unwrap()
    }]
}
/// What DSH writes where the user picks another provider for new sessions.
/// For the one it ships with, `None`, it takes the row out. For any other it
/// gives the row a config that holds the provider and a model of it and
/// nothing else, or adds a row that names its plugin where there was none.
/// Either way it lays the whole file out again.
fn pick(home: &Path, profile: &str, provider: Option<&str>) {
    let path = patch_path(home, profile);
    let file = sequence(&fs::read_to_string(&path).unwrap()).unwrap();
    let mut rows: Vec<_> = file.values().collect();
    let held = rows
        .iter()
        .position(|row| string(row.as_mapping().unwrap().get("id")).as_deref() == Some(DEFAULT));
    if let Some(provider) = provider {
        let model = if provider == ROUTE {
            models::FLASH
        } else {
            "fixture-model"
        };
        let made = format!(
            "- id: {DEFAULT}\n  name: '@deepseek-ai/dsh-agent-default-model'\n  config: {{provider: {provider}, model: {model}}}\n"
        );
        let made = sequence(&made).unwrap().get(0).unwrap();
        match held {
            Some(index) => {
                let config = made.as_mapping().unwrap().get_mapping("config").unwrap();
                rows[index].as_mapping().unwrap().set("config", config);
            }
            None => rows.push(made),
        }
    } else if let Some(index) = held {
        rows.remove(index);
    }
    let lines = items(rows.into_iter());
    let text = if lines.is_empty() {
        "[]\n".into()
    } else {
        lines.join("\n") + "\n"
    };
    fs::write(&path, text).unwrap();
}
/// The three profiles attached and sending both tools to the gateway, and
/// then `provider` picked for desktop in DSH.
async fn left(provider: Option<&str>) -> (tempfile::TempDir, Gateway, Gateway) {
    let (home, parent, gateway) = fixture();
    fs::write(
        patch_path(home.path(), "desktop"),
        format!("{DESKTOP}{OWN_FETCH}"),
    )
    .unwrap();
    attach_all(home.path(), &gateway).await;
    take_tools(home.path(), &gateway);
    for profile in ALL {
        assert!(sent(home.path(), profile), "{profile} sends no tool");
        assert_eq!(
            default_provider(home.path(), profile).as_deref(),
            Some(ROUTE)
        );
    }
    pick(home.path(), "desktop", provider);
    (home, parent, gateway)
}
/// Desktop as the user left it: the default theirs, and the two tools where
/// they were sent before the gateway took them.
fn assert_left(home: &Path, provider: Option<&str>) {
    assert_eq!(default_provider(home, "desktop").as_deref(), provider);
    assert!(!sent(home, "desktop"));
    let picked = |key: &str| setting(home, "desktop", web::WEB, key);
    assert_eq!(picked("fetchProvider").as_deref(), Some("http"));
    assert_eq!(picked("searchProvider"), None);
    let raw = fs::read_to_string(patch_path(home, "desktop")).unwrap();
    assert!(!raw.contains("/v1/tools") && !raw.contains("api.deepseek.com"));
}
/// The profiles the user left alone, still the gateway's in full.
fn assert_attached(home: &Path, gateway: &Gateway, profiles: &[&str]) {
    for profile in profiles {
        assert!(routed(home, profile), "{profile} lost its route");
        assert!(sent(home, profile), "{profile} sends no tool");
        assert!(kept(gateway, profile), "{profile} gave up its default");
        assert_eq!(default_provider(home, profile).as_deref(), Some(ROUTE));
    }
}
const PICKED: [Option<&str>; 2] = [Some("relay"), None];

#[tokio::test]
async fn a_default_picked_in_dsh_is_the_users_through_a_saved_mapping_a_resume_and_a_stop() {
    for provider in PICKED {
        let (home, parent, gateway) = left(provider).await;
        // Saving a mapping brings every profile up to date: desktop as it
        // stands, without its default.
        let id = gateway.view().providers[0].id.clone();
        let mapping = ModelMapping(BTreeMap::from([(
            models::FLASH.into(),
            Some("fixture-model".into()),
        )]));
        gateway
            .edit(
                crate::gateway::Edit::DshModelsProvider { id, mapping },
                &gateway.view().revision,
                home.path(),
            )
            .unwrap();
        assert_left(home.path(), provider);
        assert!(routed(home.path(), "desktop") && !kept(&gateway, "desktop"));
        assert_attached(home.path(), &gateway, &["headless", "web"]);

        // Started again, the profile is attached and the default not seized.
        let (_parent, gateway) = reopen(home.path(), parent, gateway).await;
        gateway.resume(home.path()).await.unwrap();
        let view = gateway.try_view().unwrap();
        assert!(view.running && view.error.is_none() && view.config_error.is_none());
        assert_eq!(view.current.state, Kind::Mixed);
        assert_eq!(active(&gateway), ALL);
        assert_left(home.path(), provider);
        assert!(routed(home.path(), "desktop") && !kept(&gateway, "desktop"));
        assert_attached(home.path(), &gateway, &["headless", "web"]);

        // Stopped, the route goes and the default stays the user's.
        gateway.stop_dsh(false).await.unwrap();
        assert!(active(&gateway).is_empty());
        assert_left(home.path(), provider);
        for profile in ALL {
            assert!(!routed(home.path(), profile), "{profile} kept its route");
        }
        for profile in ["headless", "web"] {
            assert_eq!(default_provider(home.path(), profile), None);
        }
    }
}

#[tokio::test]
async fn a_default_picked_in_dsh_is_not_seized_after_an_exit_nor_by_a_run_for_pi_alone() {
    for provider in PICKED {
        let (home, parent, gateway) = left(provider).await;
        gateway.stop_for_exit().await.unwrap();
        assert!(active(&gateway).is_empty() && desired(&gateway));
        assert_left(home.path(), provider);
        assert!(!routed(home.path(), "desktop"));
        let (_parent, gateway) = reopen(home.path(), parent, gateway).await;
        gateway.resume(home.path()).await.unwrap();
        assert_eq!(active(&gateway), ALL);
        assert_left(home.path(), provider);
        assert!(routed(home.path(), "desktop") && !kept(&gateway, "desktop"));
        assert_attached(home.path(), &gateway, &["headless", "web"]);

        let view = gateway
            .set_pi_only(true, &gateway.view().revision, home.path())
            .await
            .unwrap();
        assert!(!view.running && view.pi_only);
        assert!(active(&gateway).is_empty());
        assert_left(home.path(), provider);
        assert!(!routed(home.path(), "desktop"));
        gateway
            .set_pi_only(false, &view.revision, home.path())
            .await
            .unwrap();
    }
}

#[tokio::test]
async fn a_route_changed_by_hand_is_a_conflict_whatever_became_of_the_default() {
    let (home, _parent, gateway) = left(Some("relay")).await;
    let path = patch_path(home.path(), "desktop");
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
    let error = gateway.stop_dsh(false).await.err().unwrap();
    assert_eq!(error.code, code::CONFLICT);
    assert!(error.message.contains("网关地址"), "{}", error.message);
    // Nothing of the profile was touched, and it is not taken to have left.
    assert_eq!(fs::read_to_string(&path).unwrap(), external);
    assert!(kept(&gateway, "desktop"));
    assert_eq!(active(&gateway), ALL);
    // Nor does a mapping go through, or the next start.
    let id = gateway.view().providers[0].id.clone();
    let mapping = ModelMapping(BTreeMap::from([(
        models::FLASH.into(),
        Some("fixture-model".into()),
    )]));
    let edit = crate::gateway::Edit::DshModelsProvider { id, mapping };
    let error = gateway.edit(edit, &gateway.view().revision, home.path());
    assert_eq!(error.err().unwrap().code, code::CONFLICT);
    assert_eq!(fs::read_to_string(&path).unwrap(), external);

    // With the route as it was written, the profile is the user's to leave.
    fs::write(&path, &written).unwrap();
    gateway.stop_dsh(false).await.unwrap();
    assert_left(home.path(), Some("relay"));
    assert!(!routed(home.path(), "desktop"));
}

#[tokio::test]
async fn the_default_named_above_the_profiles_says_whether_they_left() {
    // The default `settings.yaml` names, which every profile starts with.
    let above = |home: &Path| {
        let doc = yaml(&fs::read_to_string(home.join("settings.yaml")).unwrap()).unwrap();
        let default = doc.as_mapping().unwrap().get_mapping(DEFAULT).unwrap();
        string(default.get("provider")).unwrap()
    };
    let attached = |provider: Option<&'static str>| async move {
        let (home, parent, gateway) = fixture();
        let settings = home.path().join("settings.yaml");
        fs::write(
            &settings,
            "# legacy\nagent-default-model: {provider: relay, model: fixture-model}\nunrelated: keep\n",
        )
        .unwrap();
        fs::write(
            patch_path(home.path(), "desktop"),
            format!("{DESKTOP}{OWN_FETCH}"),
        )
        .unwrap();
        attach_all(home.path(), &gateway).await;
        take_tools(home.path(), &gateway);
        assert_eq!(above(home.path()), ROUTE);
        if let Some(provider) = provider {
            let file = YamlFile::from_str(&fs::read_to_string(&settings).unwrap()).unwrap();
            let root = file.document().unwrap().as_mapping().unwrap();
            root.get_mapping(DEFAULT).unwrap().set("provider", provider);
            fs::write(&settings, file.to_string()).unwrap();
        }
        (home, parent, gateway)
    };

    // DeepSeek's own key picked above every profile: all of them have left,
    // whatever their own rows still say.
    let (home, _parent, gateway) = attached(Some("deepseek-official")).await;
    gateway.follow_dsh(&mut Watch::default());
    for profile in ALL {
        assert!(!sent(home.path(), profile), "{profile} still sends a tool");
        assert!(
            !kept(&gateway, profile),
            "{profile} still keeps its default"
        );
        assert!(routed(home.path(), profile), "{profile} lost its route");
    }
    assert_eq!(gateway.try_view().unwrap().current.state, Kind::Official);
    gateway.stop_dsh(false).await.unwrap();
    assert_eq!(above(home.path()), "deepseek-official");
    // What the gateway wrote under it went with the route.
    assert_eq!(
        default_provider(home.path(), "desktop").as_deref(),
        Some("relay")
    );
    for profile in ["headless", "web"] {
        assert_eq!(default_provider(home.path(), profile), None);
    }

    // A row taken out under a default that still names the route changes
    // nothing of where sessions start: the profile is in use as before.
    let (home, _parent, gateway) = attached(None).await;
    pick(home.path(), "desktop", None);
    gateway.follow_dsh(&mut Watch::default());
    assert!(sent(home.path(), "desktop") && kept(&gateway, "desktop"));
    assert_attached(home.path(), &gateway, &["headless", "web"]);
    assert_eq!(gateway.try_view().unwrap().current.state, Kind::Gateway);
    gateway.stop_dsh(false).await.unwrap();
    assert_eq!(above(home.path()), "relay");
    assert!(!routed(home.path(), "desktop") && !sent(home.path(), "desktop"));
}

#[tokio::test]
async fn a_start_finds_one_profile_restored_one_left_and_the_rest_attached() {
    const SIX: [&str; 6] = ["acp", "desktop", "headless", "sdk", "sdk-minimal", "web"];
    let (home, parent, gateway) = fixture();
    for profile in ["acp", "sdk", "sdk-minimal"] {
        let path = home.path().join("profiles").join(profile);
        fs::create_dir_all(&path).unwrap();
        fs::copy(
            home.path().join("profiles/web/package.json"),
            path.join("package.json"),
        )
        .unwrap();
        fs::write(path.join(PATCH), EMPTY).unwrap();
    }
    let desktop = patch_path(home.path(), "desktop");
    fs::write(&desktop, format!("{DESKTOP}{OWN_FETCH}")).unwrap();
    attach_all(home.path(), &gateway).await;
    take_tools(home.path(), &gateway);
    assert_eq!(active(&gateway), SIX);
    // The last exit gave acp back and was refused at desktop, which the user
    // had picked DeepSeek's own key for in DSH: its row is gone, its route
    // and its tools still as the gateway wrote them.
    let written = fs::read_to_string(&desktop).unwrap();
    let (file, rows) = patch_file(&written).unwrap();
    owned_route(&rows)
        .unwrap()
        .unwrap()
        .as_mapping()
        .unwrap()
        .set("baseURL", "https://other.example.invalid/v1");
    fs::write(&desktop, file.to_string()).unwrap();
    assert!(gateway.stop_for_exit().await.is_err());
    fs::write(&desktop, &written).unwrap();
    pick(home.path(), "desktop", None);
    assert_eq!(active(&gateway), SIX[1..]);
    assert!(!routed(home.path(), "acp") && sent(home.path(), "desktop"));

    let (_parent, gateway) = reopen(home.path(), parent, gateway).await;
    gateway.resume(home.path()).await.unwrap();
    let view = gateway.try_view().unwrap();
    assert!(view.running && view.error.is_none() && view.config_error.is_none());
    assert_eq!(view.current.state, Kind::Mixed);
    assert_eq!(active(&gateway), SIX);
    // Desktop is attached as the user left it; the rest as they were, acp
    // anew like any profile given back at an exit.
    assert_left(home.path(), None);
    assert!(routed(home.path(), "desktop") && !kept(&gateway, "desktop"));
    assert_attached(
        home.path(),
        &gateway,
        &["acp", "headless", "sdk", "sdk-minimal", "web"],
    );
    let tools = view.dsh_web_tools.unwrap();
    let idle: Vec<_> = tools
        .profiles
        .iter()
        .filter(|p| (p.search, p.fetch) == (web::State::Idle, web::State::Idle))
        .map(|p| p.profile.as_str())
        .collect();
    assert_eq!(idle, ["desktop"]);
    gateway.stop_dsh(false).await.unwrap();
    assert_left(home.path(), None);
}

#[tokio::test]
async fn a_key_is_handed_out_and_taken_back_whatever_became_of_the_profiles() {
    // Desktop left with its tools still to take back, and its route changed
    // by hand: nothing can be written to it.
    let (home, _parent, gateway) = left(Some("relay")).await;
    let path = patch_path(home.path(), "desktop");
    let (file, rows) = patch_file(&fs::read_to_string(&path).unwrap()).unwrap();
    owned_route(&rows)
        .unwrap()
        .unwrap()
        .as_mapping()
        .unwrap()
        .set("baseURL", "https://other.example.invalid/v1");
    let external = file.to_string();
    fs::write(&path, &external).unwrap();
    let rename = crate::gateway::Edit::RenameProvider {
        id: gateway.view().providers[0].id.clone(),
        name: "Renamed".into(),
    };
    let error = gateway.edit(rename, &gateway.view().revision, home.path());
    assert_eq!(error.err().unwrap().code, code::CONFLICT);

    let save = crate::gateway::Edit::SaveEntryKey {
        id: None,
        name: "fixture-partner".into(),
    };
    let view = gateway
        .edit(save, &gateway.view().revision, home.path())
        .unwrap();
    assert_eq!(view.entry_keys.len(), 1);
    let id = view.entry_keys[0].id.clone();
    let view = gateway
        .edit(
            crate::gateway::Edit::DeleteEntryKey { id },
            &view.revision,
            home.path(),
        )
        .unwrap();
    assert!(view.entry_keys.is_empty());
    assert_eq!(fs::read_to_string(&path).unwrap(), external);
}

#[tokio::test]
async fn a_start_refused_by_a_route_changed_by_hand_is_dsh_s_own_notice() {
    let (home, parent, gateway) = fixture();
    attach_all(home.path(), &gateway).await;
    let path = patch_path(home.path(), "desktop");
    let written = fs::read_to_string(&path).unwrap();
    let (file, rows) = patch_file(&written).unwrap();
    owned_route(&rows)
        .unwrap()
        .unwrap()
        .as_mapping()
        .unwrap()
        .set("baseURL", "https://other.example.invalid/v1");
    fs::write(&path, file.to_string()).unwrap();
    let (_parent, gateway) = reopen(home.path(), parent, gateway).await;
    let error = gateway.resume(home.path()).await.err().unwrap();
    assert_eq!(error.code, code::CONFLICT);
    let view = gateway.try_view().unwrap();
    assert_eq!(view.resume_error.as_deref(), Some(error.message.as_str()));
    assert!(view.error.is_none() && !view.running);
    // With the route as it was written the user has the gateway started, and
    // the notice is gone with what it told of.
    fs::write(&path, &written).unwrap();
    let view = gateway.start(&view.revision, home.path()).await.unwrap();
    assert!(view.running && view.resume_error.is_none() && view.error.is_none());
    gateway.stop_dsh(false).await.unwrap();
}

#[tokio::test]
async fn a_sync_asked_for_takes_back_a_default_picked_in_dsh() {
    for provider in PICKED {
        // Asked for before the gateway has looked, and after it has let go.
        for seen in [false, true] {
            let (home, _parent, gateway) = left(provider).await;
            if seen {
                gateway.follow_dsh(&mut Watch::default());
                assert!(!kept(&gateway, "desktop"));
                assert_left(home.path(), provider);
            }
            attach_all(home.path(), &gateway).await;
            assert_attached(home.path(), &gateway, &ALL);
            gateway.stop_dsh(false).await.unwrap();
            assert!(ALL.iter().all(|profile| !routed(home.path(), profile)));
        }
    }
}

/// Puts a provider of the user's own beside the route in the profile's patch.
fn add_provider(home: &Path, profile: &str, name: &str) {
    let path = patch_path(home, profile);
    let (file, rows) = patch_file(&fs::read_to_string(&path).unwrap()).unwrap();
    let (_, row) = find_row(&rows, PI).unwrap().unwrap();
    let providers = mapping(&mapping(&row, "config").unwrap(), "providers").unwrap();
    let own = yaml("{baseURL: 'https://mine.example.invalid/v1'}").unwrap();
    providers.set(name, own.as_mapping().unwrap());
    fs::write(&path, file.to_string()).unwrap();
}
fn providers(home: &Path, profile: &str) -> Option<Vec<String>> {
    let raw = fs::read_to_string(patch_path(home, profile)).unwrap();
    let (_, row) = find_row(&sequence(&raw).unwrap(), PI).unwrap()?;
    let providers = row.get_mapping("config")?.get_mapping("providers")?;
    let names = providers.iter().filter_map(|(key, _)| string(Some(key)));
    Some(names.collect())
}

#[tokio::test]
async fn a_provider_added_beside_the_route_while_away_outlives_a_stop() {
    let (home, _parent, gateway) = fixture();
    attach_all(home.path(), &gateway).await;
    // Headless had no row for the route before: the gateway made it, and
    // takes it out again with the route where it holds nothing else.
    assert_eq!(providers(home.path(), "headless").unwrap(), [ROUTE]);
    pick(home.path(), "headless", Some("relay"));
    gateway.follow_dsh(&mut Watch::default());
    assert!(!kept(&gateway, "headless"));
    // Away, the user adds a provider of their own to the row, and then picks
    // the route again.
    add_provider(home.path(), "headless", "mine");
    pick(home.path(), "headless", Some(ROUTE));
    gateway.follow_dsh(&mut Watch::default());
    assert!(kept(&gateway, "headless"));
    gateway.stop_dsh(false).await.unwrap();
    assert_eq!(providers(home.path(), "headless").unwrap(), ["mine"]);
    // The default the gateway made goes as it came, and desktop's own
    // providers are there as before.
    assert_eq!(default_provider(home.path(), "headless"), None);
    assert_eq!(
        providers(home.path(), "desktop").unwrap(),
        ["relay", "another"]
    );
    assert_eq!(providers(home.path(), "web"), None);
}

#[tokio::test]
async fn a_default_left_naming_no_provider_is_not_pointed_back_on_a_stop() {
    let (home, _parent, gateway) = fixture();
    attach_all(home.path(), &gateway).await;
    // The row is left with nothing but its id. No layer names a default now,
    // so sessions start with the provider DSH ships with.
    let path = patch_path(home.path(), "desktop");
    let (file, rows) = patch_file(&fs::read_to_string(&path).unwrap()).unwrap();
    let (_, row) = find_row(&rows, DEFAULT).unwrap().unwrap();
    row.remove("config");
    fs::write(&path, file.to_string()).unwrap();
    assert_eq!(default_provider(home.path(), "desktop"), None);
    gateway.follow_dsh(&mut Watch::default());
    assert!(!kept(&gateway, "desktop") && routed(home.path(), "desktop"));
    // Stopped, the route goes and the row stays as the user left it: the
    // provider from before the gateway is not written into it.
    gateway.stop_dsh(false).await.unwrap();
    assert!(!routed(home.path(), "desktop"));
    let raw = fs::read_to_string(&path).unwrap();
    let (_, row) = find_row(&sequence(&raw).unwrap(), DEFAULT)
        .unwrap()
        .unwrap();
    assert!(!row.contains_key("config"), "{raw}");
}

fn route(home: &Path, profile: &str) -> Mapping {
    let raw = fs::read_to_string(patch_path(home, profile)).unwrap();
    let route = owned_route(&sequence(&raw).unwrap()).unwrap().unwrap();
    route.as_mapping().unwrap().clone()
}
/// Changes the gateway's route in a profile's patch by hand.
fn edit_route(home: &Path, profile: &str, edit: impl Fn(&Mapping)) {
    let path = patch_path(home, profile);
    let (file, rows) = patch_file(&fs::read_to_string(&path).unwrap()).unwrap();
    edit(owned_route(&rows).unwrap().unwrap().as_mapping().unwrap());
    fs::write(&path, file.to_string()).unwrap();
}
/// A `settings.yaml` above the profiles that names their default, and what
/// it names now.
fn name_above(home: &Path, provider: &str) {
    let path = home.join("settings.yaml");
    let file = YamlFile::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
    let root = file.document().unwrap().as_mapping().unwrap().clone();
    root.get_mapping(DEFAULT).unwrap().set("provider", provider);
    fs::write(&path, file.to_string()).unwrap();
}
fn named_above(home: &Path) -> Option<String> {
    let doc = yaml(&fs::read_to_string(home.join("settings.yaml")).unwrap()).unwrap();
    string(doc.as_mapping()?.get_mapping(DEFAULT)?.get("provider"))
}
const ABOVE: &str = "agent-default-model: {provider: relay, model: fixture-model}\n";

#[tokio::test]
async fn a_route_tuned_by_hand_is_not_written_over_when_its_default_comes_back() {
    let (home, _parent, gateway) = left(Some("relay")).await;
    let mut watch = Watch::default();
    gateway.follow_dsh(&mut watch);
    assert!(!sent(home.path(), "desktop") && !kept(&gateway, "desktop"));
    // Away, the user tunes what the gateway holds no one to, and then picks
    // the route again.
    let tuned = |route: &Mapping| {
        let retry = route.get_mapping("retryPolicy").unwrap();
        let compat = route.get_mapping("compat").unwrap();
        [
            string(route.get("streamIdleTimeoutMs")),
            string(retry.get("maxRetries")),
            string(compat.get("thinkingFormat")),
        ]
    };
    let written = tuned(&route(home.path(), "desktop"));
    edit_route(home.path(), "desktop", |route| {
        route.set("streamIdleTimeoutMs", "45123");
        route
            .get_mapping("retryPolicy")
            .unwrap()
            .set("maxRetries", "2");
        route
            .get_mapping("compat")
            .unwrap()
            .set("thinkingFormat", "own");
    });
    let by_hand = tuned(&route(home.path(), "desktop"));
    assert_ne!(by_hand, written);
    pick(home.path(), "desktop", Some(ROUTE));
    gateway.follow_dsh(&mut watch);
    // The tools go to the gateway again, and the route stands as tuned.
    assert!(sent(home.path(), "desktop") && kept(&gateway, "desktop"));
    assert_eq!(tuned(&route(home.path(), "desktop")), by_hand);
    gateway.follow_dsh(&mut watch);
    assert_eq!(tuned(&route(home.path(), "desktop")), by_hand);
    gateway.stop_dsh(false).await.unwrap();
    assert!(ALL.iter().all(|profile| !routed(home.path(), profile)));
}

#[tokio::test]
async fn a_default_picked_again_above_a_profile_leaves_the_one_it_names_itself() {
    let (home, _parent, gateway) = fixture();
    fs::write(home.path().join("settings.yaml"), ABOVE).unwrap();
    attach_all(home.path(), &gateway).await;
    take_tools(home.path(), &gateway);
    assert_eq!(named_above(home.path()).as_deref(), Some(ROUTE));
    // Both layers are pointed elsewhere: desktop by its own row, and every
    // profile by the settings above them.
    pick(home.path(), "desktop", Some("another"));
    name_above(home.path(), "deepseek-official");
    let mut watch = Watch::default();
    gateway.follow_dsh(&mut watch);
    for profile in ALL {
        assert!(!sent(home.path(), profile), "{profile} still sends a tool");
        assert!(
            !kept(&gateway, profile),
            "{profile} still keeps its default"
        );
    }
    // Desktop's own row pointed at the route changes nothing of where its
    // sessions start while the layer above says otherwise.
    pick(home.path(), "desktop", Some(ROUTE));
    gateway.follow_dsh(&mut watch);
    assert!(!sent(home.path(), "desktop") && !kept(&gateway, "desktop"));
    pick(home.path(), "desktop", Some("another"));
    // Only the layer above is pointed at the route again. Sessions start
    // there, so the tools go there; what desktop names itself, for when the
    // layer above says nothing, is still the user's.
    name_above(home.path(), ROUTE);
    gateway.follow_dsh(&mut watch);
    for profile in ALL {
        assert!(sent(home.path(), profile), "{profile} sends no tool");
        assert!(kept(&gateway, profile), "{profile} gave up its default");
    }
    assert_eq!(
        default_provider(home.path(), "desktop").as_deref(),
        Some("another")
    );
    for profile in ["headless", "web"] {
        assert_eq!(
            default_provider(home.path(), profile).as_deref(),
            Some(ROUTE)
        );
    }
    // A stop puts back what the gateway set above, and leaves desktop's own.
    gateway.stop_dsh(false).await.unwrap();
    assert_eq!(named_above(home.path()).as_deref(), Some("relay"));
    assert_eq!(
        default_provider(home.path(), "desktop").as_deref(),
        Some("another")
    );
    for profile in ALL {
        assert!(!routed(home.path(), profile) && !sent(home.path(), profile));
    }
    for profile in ["headless", "web"] {
        assert_eq!(default_provider(home.path(), profile), None);
    }
}

#[tokio::test]
async fn a_route_changed_by_hand_in_one_profile_holds_up_no_other_that_comes_back() {
    let (home, _parent, gateway) = fixture();
    attach_all(home.path(), &gateway).await;
    take_tools(home.path(), &gateway);
    let mut watch = Watch::default();
    pick(home.path(), "headless", Some("relay"));
    gateway.follow_dsh(&mut watch);
    assert!(!sent(home.path(), "headless") && !kept(&gateway, "headless"));
    // Desktop's route is pointed elsewhere by hand and its default with it:
    // nothing of that profile can be written. Headless picks the route again.
    edit_route(home.path(), "desktop", |route| {
        route.set("baseURL", "https://other.example.invalid/v1");
    });
    pick(home.path(), "desktop", Some("relay"));
    let external = fs::read_to_string(patch_path(home.path(), "desktop")).unwrap();
    pick(home.path(), "headless", Some(ROUTE));
    gateway.follow_dsh(&mut watch);
    assert!(sent(home.path(), "headless") && kept(&gateway, "headless"));
    assert_attached(home.path(), &gateway, &["headless", "web"]);
    // Desktop is kept as it was found, and is not taken to have left.
    assert_eq!(
        fs::read_to_string(patch_path(home.path(), "desktop")).unwrap(),
        external
    );
    assert!(kept(&gateway, "desktop"));
}

#[tokio::test]
async fn a_default_taken_away_with_the_file_above_that_named_it_is_the_users_choice() {
    let (home, _parent, gateway) = fixture();
    let settings = home.path().join("settings.yaml");
    fs::write(&settings, ABOVE).unwrap();
    attach_all(home.path(), &gateway).await;
    take_tools(home.path(), &gateway);
    // Desktop is pointed elsewhere by its own row, and the file above, which
    // named the default and held nothing of the route, is taken away.
    pick(home.path(), "desktop", Some("relay"));
    fs::remove_file(&settings).unwrap();
    gateway.follow_dsh(&mut Watch::default());
    assert!(!sent(home.path(), "desktop") && !kept(&gateway, "desktop"));
    assert_attached(home.path(), &gateway, &["headless", "web"]);
    gateway.stop_dsh(false).await.unwrap();
    assert!(!settings.exists());
    assert_eq!(
        default_provider(home.path(), "desktop").as_deref(),
        Some("relay")
    );
    for profile in ALL {
        assert!(!routed(home.path(), profile) && !sent(home.path(), profile));
    }

    // A file above that held the route is missed: the route went with it.
    let (home, _parent, gateway) = fixture();
    fs::write(home.path().join(PATCH), DESKTOP).unwrap();
    attach_all(home.path(), &gateway).await;
    let above = fs::read_to_string(home.path().join(PATCH)).unwrap();
    assert!(owned_route(&sequence(&above).unwrap()).unwrap().is_some());
    fs::remove_file(home.path().join(PATCH)).unwrap();
    let error = gateway.stop_dsh(false).await.err().unwrap();
    assert_eq!(error.code, code::CONFLICT);
    assert_eq!(active(&gateway), ALL);
    fs::write(home.path().join(PATCH), above).unwrap();
    gateway.stop_dsh(false).await.unwrap();
}

#[cfg(unix)]
#[tokio::test]
async fn what_a_round_could_not_write_is_tried_again_by_the_next() {
    use std::os::unix::fs::PermissionsExt;
    let (home, _parent, gateway) = fixture();
    attach_all(home.path(), &gateway).await;
    take_tools(home.path(), &gateway);
    let mut watch = Watch::default();
    gateway.follow_dsh(&mut watch);
    // Two profiles leave before the same round, and one of them cannot be
    // written just then.
    let headless = home.path().join("profiles/headless");
    pick(home.path(), "desktop", Some("relay"));
    pick(home.path(), "headless", Some("relay"));
    fs::set_permissions(&headless, fs::Permissions::from_mode(0o555)).unwrap();
    // Whoever may write anywhere writes there all the same.
    let unwritable = fs::File::create(headless.join("fixture-probe")).is_err();
    gateway.follow_dsh(&mut watch);
    fs::set_permissions(&headless, fs::Permissions::from_mode(0o755)).unwrap();
    if !unwritable {
        return;
    }
    assert!(!sent(home.path(), "desktop") && sent(home.path(), "headless"));
    // The round changed a file after it looked, so the next looks again, and
    // takes back what was left behind.
    gateway.follow_dsh(&mut watch);
    assert!(!sent(home.path(), "headless") && !kept(&gateway, "headless"));
    assert_attached(home.path(), &gateway, &["web"]);
    // The round after that has nothing left to write, and saves nothing.
    let revision = gateway.view().revision;
    let files = ALL.map(|profile| fs::read_to_string(patch_path(home.path(), profile)).unwrap());
    for _ in 0..2 {
        gateway.follow_dsh(&mut watch);
        assert_eq!(gateway.view().revision, revision);
        assert_eq!(
            ALL.map(|profile| fs::read_to_string(patch_path(home.path(), profile)).unwrap()),
            files
        );
    }
}

#[tokio::test]
async fn a_start_asked_for_of_a_state_since_changed_writes_nothing() {
    let (home, _parent, gateway) = left(Some("relay")).await;
    // Something else is saved between the state the start was asked for of
    // and the start itself.
    let stale = gateway.view().revision;
    let save = crate::gateway::Edit::SaveEntryKey {
        id: None,
        name: "fixture-partner".into(),
    };
    gateway.edit(save, &stale, home.path()).unwrap();
    let path = patch_path(home.path(), "desktop");
    let before = fs::read_to_string(&path).unwrap();
    let error = gateway.start(&stale, home.path()).await.err().unwrap();
    assert_eq!(error.code, code::CONFLICT);
    // Desktop left, but nothing of that was settled for a start refused.
    assert_eq!(fs::read_to_string(&path).unwrap(), before);
    assert!(sent(home.path(), "desktop") && kept(&gateway, "desktop"));

    // Asked for of the state as it stands, the start finds desktop left.
    let revision = gateway.view().revision;
    let view = gateway.start(&revision, home.path()).await.unwrap();
    assert!(view.running);
    assert_left(home.path(), Some("relay"));
    assert!(routed(home.path(), "desktop") && !kept(&gateway, "desktop"));
    assert_attached(home.path(), &gateway, &["headless", "web"]);
}

#[tokio::test]
async fn a_provider_picked_in_dsh_while_no_profile_was_attached_is_not_taken_back() {
    for mode in ["start", "resume", "sync"] {
        let (home, parent, gateway) = fixture();
        fs::write(
            patch_path(home.path(), "desktop"),
            format!("{DESKTOP}{OWN_FETCH}"),
        )
        .unwrap();
        // Web has desktop's providers and names no default: its row is one
        // the gateway makes, and takes out again with the route.
        let unnamed = DESKTOP.replace(
            "- id: agent-default-model\n  config: {provider: relay, model: fixture-model}\n",
            "",
        );
        fs::write(patch_path(home.path(), "web"), unnamed).unwrap();
        attach_all(home.path(), &gateway).await;
        take_tools(home.path(), &gateway);
        let (_parent, gateway) = if mode == "resume" {
            gateway.stop_for_exit().await.unwrap();
            reopen(home.path(), parent, gateway).await
        } else {
            gateway.stop_dsh(false).await.unwrap();
            (parent, gateway)
        };
        assert!(active(&gateway).is_empty(), "{mode}");
        assert_eq!(
            default_provider(home.path(), "desktop").as_deref(),
            Some("relay")
        );
        assert_eq!(default_provider(home.path(), "web"), None);
        // With every profile given back the user picks in DSH: another
        // provider for desktop than the one put back there, and for web one
        // where no row was left.
        pick(home.path(), "desktop", Some("another"));
        pick(home.path(), "web", Some("relay"));
        match mode {
            "start" => {
                let revision = gateway.view().revision;
                gateway.start(&revision, home.path()).await.unwrap();
            }
            "resume" => {
                gateway.resume(home.path()).await.unwrap();
            }
            // A sync that keeps what was picked finds it with nothing running.
            _ => {
                let revision = gateway.try_view().unwrap().revision;
                let result = gateway
                    .attach_dsh_profiles(home.path(), options(), true, &revision, None, true, false)
                    .await
                    .unwrap();
                assert!(result.results.iter().all(|r| r.status == "success"));
            }
        }
        assert_eq!(active(&gateway), ALL, "{mode}");
        // Both come back attached, and their defaults and tools are theirs.
        let picked = [("desktop", "another"), ("web", "relay")];
        for (profile, provider) in picked {
            assert_eq!(
                default_provider(home.path(), profile).as_deref(),
                Some(provider),
                "{mode}"
            );
            assert!(routed(home.path(), profile), "{mode}: {profile}");
            assert!(!kept(&gateway, profile), "{mode}: {profile}");
            assert!(!sent(home.path(), profile), "{mode}: {profile}");
        }
        assert_attached(home.path(), &gateway, &["headless"]);
        gateway.stop_dsh(false).await.unwrap();
        for (profile, provider) in picked {
            assert_eq!(
                default_provider(home.path(), profile).as_deref(),
                Some(provider),
                "{mode}"
            );
            assert!(!routed(home.path(), profile), "{mode}: {profile}");
        }
    }
}

#[tokio::test]
async fn a_sync_that_keeps_what_was_picked_in_dsh_attaches_it_without_its_default() {
    for provider in PICKED {
        // Asked for before the gateway has looked, and after it has let go.
        for seen in [false, true] {
            let (home, _parent, gateway) = left(provider).await;
            if seen {
                gateway.follow_dsh(&mut Watch::default());
                assert!(!kept(&gateway, "desktop"));
            }
            let preview = gateway.preview_dsh(home.path(), Some("desktop")).unwrap();
            let result = gateway
                .attach_dsh_profiles(
                    home.path(),
                    options(),
                    true,
                    &gateway.try_view().unwrap().revision,
                    Some(&preview.revision),
                    true,
                    false,
                )
                .await
                .unwrap();
            assert!(result.results.iter().all(|r| r.status == "success"));
            assert_eq!(active(&gateway), ALL);
            assert_left(home.path(), provider);
            assert!(routed(home.path(), "desktop") && !kept(&gateway, "desktop"));
            assert_attached(home.path(), &gateway, &["headless", "web"]);
            gateway.stop_dsh(false).await.unwrap();
            assert_left(home.path(), provider);
            assert!(ALL.iter().all(|profile| !routed(home.path(), profile)));
        }
    }
}

#[tokio::test]
async fn a_default_picked_twice_before_the_gateway_looks_is_no_change_made_by_hand() {
    for first in PICKED {
        // Desktop's row was its own before the gateway, headless's the
        // gateway made. Both are pointed elsewhere and then at the route
        // again before the gateway has looked: DSH wrote a config of its own
        // into the row, or took it out and wrote a row that names its plugin.
        let (home, _parent, gateway) = left(first).await;
        pick(home.path(), "headless", first);
        for profile in ["desktop", "headless"] {
            pick(home.path(), profile, Some(ROUTE));
        }
        let mut watch = Watch::default();
        gateway.follow_dsh(&mut watch);
        let view = gateway.try_view().unwrap();
        assert!(view.error.is_none() && view.config_error.is_none());
        assert_eq!(view.current.state, Kind::Gateway);
        assert_attached(home.path(), &gateway, &ALL);
        // A sync goes through, and so does a stop.
        attach_all(home.path(), &gateway).await;
        assert_attached(home.path(), &gateway, &ALL);
        gateway.stop_dsh(false).await.unwrap();
        for profile in ALL {
            assert!(!routed(home.path(), profile) && !sent(home.path(), profile));
        }
        assert_eq!(
            default_provider(home.path(), "desktop").as_deref(),
            Some("relay")
        );
        assert_eq!(default_provider(home.path(), "headless"), None);
    }
}

#[tokio::test]
async fn the_view_tells_where_each_profile_starts_and_tells_it_again_once_dsh_changes_it() {
    use tokio::sync::broadcast::error::TryRecvError;
    let (home, parent, gateway) = fixture();
    // No other client's view tells of DSH's profiles.
    assert!(parent.try_view().unwrap().dsh_routes.is_none());
    gateway.observe_home(home.path());
    let routes = |gateway: &Gateway| -> Vec<(String, Kind)> {
        let view = gateway.try_view().unwrap();
        assert!(!serde_json::to_string(&view)
            .unwrap()
            .contains("fixture-provider-secret"));
        let routes = view.dsh_routes.unwrap().into_iter();
        routes.map(|r| (r.profile, r.current.state)).collect()
    };
    // Before anything is attached: desktop with its relay, and the two that
    // name nothing with what DSH ships.
    let seen = routes(&gateway);
    assert_eq!(seen.iter().map(|r| r.0.as_str()).collect::<Vec<_>>(), ALL);
    assert!(matches!(seen[0].1, Kind::Unmatched { .. }));
    assert!(seen[1..].iter().all(|r| r.1 == Kind::Official));
    attach_all(home.path(), &gateway).await;
    assert!(routes(&gateway).iter().all(|r| r.1 == Kind::Gateway));

    // Whether anything was told since the last time this was asked.
    let mut changes = gateway.subscribe();
    let mut told = || {
        let mut any = false;
        loop {
            match changes.try_recv() {
                Err(TryRecvError::Empty | TryRecvError::Closed) => break any,
                _ => any = true,
            }
        }
    };
    let mut watch = Watch::default();
    gateway.follow_dsh(&mut watch);
    told();
    // A round that finds no file changed tells nothing.
    gateway.follow_dsh(&mut watch);
    assert!(!told());
    // Desktop is pointed elsewhere in DSH: the round that finds it tells so.
    pick(home.path(), "desktop", Some("another"));
    gateway.follow_dsh(&mut watch);
    assert!(told() && !kept(&gateway, "desktop"));
    let seen = routes(&gateway);
    assert!(matches!(seen[0].1, Kind::Unmatched { .. }));
    assert!(seen[1..].iter().all(|r| r.1 == Kind::Gateway));
    // And then at a provider the gateway has. Nothing is left to settle of
    // a profile already away, and the view is told again all the same.
    pick(home.path(), "desktop", Some("relay"));
    let revision = gateway.view().revision;
    gateway.follow_dsh(&mut watch);
    assert_eq!(gateway.view().revision, revision);
    assert!(told());
    assert!(matches!(routes(&gateway)[0].1, Kind::Provider { .. }));
    gateway.follow_dsh(&mut watch);
    assert!(!told());
}

#[tokio::test]
async fn a_default_that_named_no_provider_is_given_back_as_it_was_found() {
    for reopened in [false, true] {
        let (home, parent, gateway) = fixture();
        // Desktop's default names a model and no provider, headless's row
        // holds no config, and web has no row at all.
        let own = "  config: {model: own-model, reasoningEffort: high}\n";
        let unnamed = DESKTOP.replace("  config: {provider: relay, model: fixture-model}\n", own);
        assert_ne!(unnamed, DESKTOP);
        fs::write(patch_path(home.path(), "desktop"), unnamed).unwrap();
        fs::write(
            patch_path(home.path(), "headless"),
            "- id: agent-default-model\n  name: fixture-plugin\n",
        )
        .unwrap();
        let state = |profile: &str| {
            let states = status(home.path(), &Store::default(), &[43721], &|_| None).1;
            let found = states.into_iter().find(|s| s.profile == profile);
            found.unwrap().current.state
        };
        let unknown = state("desktop");
        assert!(matches!(unknown, Kind::Unknown { .. }));
        attach_all(home.path(), &gateway).await;
        for profile in ALL {
            assert_eq!(
                default_provider(home.path(), profile).as_deref(),
                Some(ROUTE)
            );
        }
        // The snapshot read back from the store holds of a row only what the
        // gateway owns in it.
        let gateway = if reopened {
            let (_parent, gateway) = reopen(home.path(), parent, gateway).await;
            gateway.resume(home.path()).await.unwrap();
            gateway
        } else {
            gateway
        };
        gateway.stop_dsh(false).await.unwrap();
        // No config is left that names a model and no provider but the one
        // that was there, with all it held.
        let config = |profile: &str, key: &str| setting(home.path(), profile, DEFAULT, key);
        assert_eq!(config("desktop", "provider"), None);
        assert_eq!(config("desktop", "model").as_deref(), Some("own-model"));
        assert_eq!(
            config("desktop", "reasoningEffort").as_deref(),
            Some("high")
        );
        assert_eq!(state("desktop"), unknown);
        let raw = fs::read_to_string(patch_path(home.path(), "headless")).unwrap();
        let (_, row) = find_row(&sequence(&raw).unwrap(), DEFAULT)
            .unwrap()
            .unwrap();
        assert!(
            row.contains_key("name") && !row.contains_key("config"),
            "{raw}"
        );
        let raw = fs::read_to_string(patch_path(home.path(), "web")).unwrap();
        assert!(find_row(&sequence(&raw).unwrap(), DEFAULT)
            .unwrap()
            .is_none());
        for profile in ["headless", "web"] {
            assert_eq!(state(profile), Kind::Official);
        }
    }
}

#[tokio::test]
async fn a_provider_imported_on_attach_takes_the_tools_only_deepseek_s_own_api_has() {
    // A relay found in a profile is taken for neither tool.
    let (home, _parent, gateway) = fixture();
    attach_all(home.path(), &gateway).await;
    let relay = &gateway.view().providers[0];
    assert!(!relay.take_web_search && !relay.take_web_fetch);
    assert!(ALL.iter().all(|profile| !sent(home.path(), profile)));

    // DeepSeek's own API is taken for both, and the profiles attached with
    // it send both to the gateway from that same attach.
    let (home, _parent, gateway) = fixture();
    let own = format!("https://{}/v1", "api.deepseek.com");
    fs::write(
        patch_path(home.path(), "desktop"),
        DESKTOP.replace("https://relay.example.invalid/v1", &own),
    )
    .unwrap();
    attach_all(home.path(), &gateway).await;
    let view = gateway.view();
    assert_eq!(view.providers.len(), 1);
    assert_eq!(view.providers[0].base_url, own);
    assert!(view.providers[0].take_web_search && view.providers[0].take_web_fetch);
    assert!(ALL.iter().all(|profile| sent(home.path(), profile)));
    gateway.stop_dsh(false).await.unwrap();
    assert!(ALL.iter().all(|profile| !sent(home.path(), profile)));
    assert_eq!(
        fs::read_to_string(patch_path(home.path(), "desktop")).unwrap(),
        DESKTOP.replace("https://relay.example.invalid/v1", &own)
    );
}

/// A profile made since the others were attached, with nothing in its patch.
fn add_profile(home: &Path, name: &str) {
    let path = home.join("profiles").join(name);
    fs::create_dir_all(&path).unwrap();
    fs::copy(
        home.join("profiles/web/package.json"),
        path.join("package.json"),
    )
    .unwrap();
    fs::write(path.join(PATCH), EMPTY).unwrap();
}

/// The file above the profiles a default is named in for all of them:
/// `settings.yaml`, or the home patch.
fn above(home: &Path, settings: bool) -> PathBuf {
    home.join(if settings { "settings.yaml" } else { PATCH })
}
/// The config of the default that file names.
fn config_above(file: &YamlFile, settings: bool) -> Option<Mapping> {
    let doc = file.document()?;
    if settings {
        doc.as_mapping()?.get_mapping(DEFAULT)
    } else {
        let (_, row) = find_row(&doc.as_sequence()?, DEFAULT).unwrap()?;
        row.get_mapping("config")
    }
}
/// Names `relay` there before anything is attached, as a profile's own
/// default would.
fn name_relay_above(home: &Path, settings: bool) {
    let row = "- id: agent-default-model\n  config: {provider: relay, model: fixture-model}\n";
    fs::write(above(home, settings), if settings { ABOVE } else { row }).unwrap();
}
fn pointed_above(home: &Path, settings: bool) -> Option<String> {
    let raw = fs::read_to_string(above(home, settings)).unwrap();
    let file = YamlFile::from_str(&raw).unwrap();
    string(config_above(&file, settings)?.get("provider"))
}
/// Points the default there at `provider` by hand.
fn point_above(home: &Path, settings: bool, provider: &str) {
    let path = above(home, settings);
    let file = YamlFile::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
    let config = config_above(&file, settings).unwrap();
    config.set("provider", provider);
    fs::write(&path, file.to_string()).unwrap();
}

#[tokio::test]
async fn a_sync_that_keeps_what_was_picked_leaves_the_default_named_above_the_profiles() {
    const FOUR: [&str; 4] = ["acp", "desktop", "headless", "web"];
    for settings in [true, false] {
        // Asked for before the gateway has looked, and after it has let go.
        for seen in [false, true] {
            let (home, _parent, gateway) = fixture();
            let named = || pointed_above(home.path(), settings);
            name_relay_above(home.path(), settings);
            attach_all(home.path(), &gateway).await;
            take_tools(home.path(), &gateway);
            assert_eq!(named().as_deref(), Some(ROUTE));
            // Every profile is pointed at DeepSeek's own key in the file
            // above them, and then a profile is added.
            point_above(home.path(), settings, "deepseek-official");
            let mut watch = Watch::default();
            if seen {
                gateway.follow_dsh(&mut watch);
                assert!(ALL.iter().all(|profile| !kept(&gateway, profile)));
            }
            add_profile(home.path(), "acp");
            let revision = gateway.try_view().unwrap().revision;
            let result = gateway
                .attach_dsh_profiles(home.path(), options(), true, &revision, None, true, false)
                .await
                .unwrap();
            assert!(result.results.iter().all(|r| r.status == "success"));
            assert_eq!(active(&gateway), FOUR);
            // The default stays where the user pointed it, for the profile
            // added as for the others: each has the route, and none starts
            // its sessions with it or sends it a tool.
            let stands = |gateway: &Gateway| {
                assert_eq!(named().as_deref(), Some("deepseek-official"));
                assert_eq!(gateway.try_view().unwrap().current.state, Kind::Official);
                for profile in FOUR {
                    assert!(routed(home.path(), profile), "{profile} has no route");
                    assert!(!sent(home.path(), profile), "{profile} sends a tool");
                }
                // The one added names the route in its own patch, for when
                // the file above names nothing.
                assert_eq!(default_provider(home.path(), "acp").as_deref(), Some(ROUTE));
            };
            stands(&gateway);
            // The gateway finds the one added started elsewhere like the
            // rest, and writes nothing more.
            gateway.follow_dsh(&mut watch);
            assert!(FOUR.iter().all(|profile| !kept(&gateway, profile)));
            stands(&gateway);

            // A sync that keeps nothing takes every default back, the one
            // above the profiles with them.
            attach_all(home.path(), &gateway).await;
            assert_eq!(named().as_deref(), Some(ROUTE));
            assert_attached(home.path(), &gateway, &FOUR);
            gateway.stop_dsh(false).await.unwrap();
            assert_eq!(named().as_deref(), Some("relay"));
            for profile in FOUR {
                assert!(!routed(home.path(), profile), "{profile} kept its route");
            }
            assert_eq!(default_provider(home.path(), "acp"), None);
        }
    }
}

#[tokio::test]
async fn a_default_picked_above_the_profiles_while_none_was_attached_is_not_taken_back() {
    for settings in [true, false] {
        for mode in ["start", "resume", "sync"] {
            let (home, parent, gateway) = fixture();
            let named = || pointed_above(home.path(), settings);
            name_relay_above(home.path(), settings);
            attach_all(home.path(), &gateway).await;
            take_tools(home.path(), &gateway);
            assert_eq!(named().as_deref(), Some(ROUTE));
            let (_parent, gateway) = if mode == "resume" {
                gateway.stop_for_exit().await.unwrap();
                reopen(home.path(), parent, gateway).await
            } else {
                gateway.stop_dsh(false).await.unwrap();
                (parent, gateway)
            };
            // The stop put back what the file named before, and the user
            // points it at DeepSeek's own key with every profile given back.
            assert!(active(&gateway).is_empty(), "{mode}");
            assert_eq!(named().as_deref(), Some("relay"));
            point_above(home.path(), settings, "deepseek-official");
            match mode {
                "start" => {
                    let revision = gateway.view().revision;
                    gateway.start(&revision, home.path()).await.unwrap();
                }
                "resume" => {
                    gateway.resume(home.path()).await.unwrap();
                }
                // A sync that keeps what was picked finds it with nothing
                // running.
                _ => {
                    let revision = gateway.try_view().unwrap().revision;
                    let result = gateway
                        .attach_dsh_profiles(
                            home.path(),
                            options(),
                            true,
                            &revision,
                            None,
                            true,
                            false,
                        )
                        .await
                        .unwrap();
                    assert!(result.results.iter().all(|r| r.status == "success"));
                }
            }
            // Every profile comes back attached, and none with its default:
            // their sessions start where the user pointed them all.
            assert_eq!(active(&gateway), ALL, "{mode}");
            assert_eq!(named().as_deref(), Some("deepseek-official"), "{mode}");
            assert_eq!(gateway.try_view().unwrap().current.state, Kind::Official);
            for profile in ALL {
                assert!(routed(home.path(), profile), "{mode}: {profile}");
                assert!(!kept(&gateway, profile), "{mode}: {profile}");
                assert!(!sent(home.path(), profile), "{mode}: {profile}");
            }
            gateway.stop_dsh(false).await.unwrap();
            assert_eq!(named().as_deref(), Some("deepseek-official"), "{mode}");
            assert!(ALL.iter().all(|profile| !routed(home.path(), profile)));
        }
    }
}

/// Attaches `profile` alone.
async fn attach_one(home: &Path, gateway: &Gateway, profile: &str) -> Batch {
    let options = Options {
        profile: profile.into(),
        ..options()
    };
    let revision = gateway.try_view().unwrap().revision;
    gateway
        .attach_dsh_profiles(home, options, false, &revision, None, false, false)
        .await
        .unwrap()
}
/// The files the profiles share, as they stand.
fn shared_files(home: &Path) -> [Option<String>; 4] {
    [".env", ".credentials.yaml", PATCH, "settings.yaml"]
        .map(|file| fs::read_to_string(home.join(file)).ok())
}
fn remove_profile(home: &Path, profile: &str) {
    fs::remove_dir_all(home.join("profiles").join(profile)).unwrap();
}

#[tokio::test]
async fn a_profile_deleted_while_attached_holds_up_neither_the_stop_nor_the_others() {
    let (home, parent, gateway) = fixture();
    attach_all(home.path(), &gateway).await;
    remove_profile(home.path(), "desktop");
    // What is saved meanwhile is still written to the profiles there are.
    let id = gateway.view().providers[0].id.clone();
    let mapping = ModelMapping(BTreeMap::from([(
        models::FLASH.into(),
        Some("fixture-model".into()),
    )]));
    gateway
        .edit(
            crate::gateway::Edit::DshModelsProvider { id, mapping },
            &gateway.view().revision,
            home.path(),
        )
        .unwrap();
    // A profile that is there and cannot be read is not taken for gone.
    let manifest = home.path().join("profiles/web/package.json");
    let text = fs::read_to_string(&manifest).unwrap();
    fs::remove_file(&manifest).unwrap();
    assert!(gateway.stop_dsh(false).await.is_err());
    assert!(active(&gateway).contains(&"web".to_owned()));
    fs::write(&manifest, text).unwrap();

    // Vela starts again after a crash: the others come back attached.
    let (_parent, gateway) = reopen(home.path(), parent, gateway).await;
    gateway.resume(home.path()).await.unwrap();
    assert_eq!(active(&gateway), ["headless", "web"]);
    remove_profile(home.path(), "headless");
    let view = gateway
        .set_pi_only(true, &gateway.view().revision, home.path())
        .await
        .unwrap();
    assert!(view.pi_only && active(&gateway).is_empty());
    assert!(!routed(home.path(), "web"));
    for text in shared_files(home.path()).into_iter().flatten() {
        assert!(!text.contains(KEY) && !text.contains(ROUTE), "{text}");
    }
    gateway
        .set_pi_only(false, &view.revision, home.path())
        .await
        .unwrap();
    // One deleted while the gateway was off is not attached again.
    let mut batch = attach_one(home.path(), &gateway, "web").await;
    fs::create_dir_all(home.path().join("profiles/extra")).unwrap();
    fs::write(
        home.path().join("profiles/extra/package.json"),
        r#"{"dsh":{"profile":{"bundles":["fixture-missing-bundle"]}}}"#,
    )
    .unwrap();
    assert_eq!(batch.results[0].status, "success");
    batch = attach_one(home.path(), &gateway, "extra").await;
    assert_eq!(batch.results[0].status, "success");
    gateway.stop_dsh(false).await.unwrap();
    remove_profile(home.path(), "extra");
    gateway
        .start(&gateway.view().revision, home.path())
        .await
        .unwrap();
    assert_eq!(active(&gateway), ["web"]);
    gateway.stop_dsh(false).await.unwrap();
}

#[tokio::test]
async fn deleting_the_only_attached_profile_still_gives_the_shared_files_back() {
    for quit in [false, true] {
        let (home, parent, gateway) = fixture();
        fs::write(home.path().join(".env"), "FIXTURE_OTHER=kept\n").unwrap();
        fs::write(home.path().join(PATCH), DESKTOP).unwrap();
        fs::write(
            home.path().join("settings.yaml"),
            "agent-default-model: {provider: relay, model: fixture-model}\nunrelated: keep\n",
        )
        .unwrap();
        assert_eq!(
            attach_one(home.path(), &gateway, "desktop").await.results[0].status,
            "success"
        );
        for text in shared_files(home.path()) {
            let text = text.unwrap();
            assert!(text.contains(KEY) || text.contains(ROUTE), "{text}");
        }
        remove_profile(home.path(), "desktop");
        assert!(!gateway.stop_dsh(quit).await.unwrap().running);
        let given_back = |home: &Path| {
            let [env, credentials, patch, settings] = shared_files(home).map(Option::unwrap);
            assert_eq!(env, "FIXTURE_OTHER=kept\n");
            assert!(credentials.contains("fixture-provider-secret") && !credentials.contains(KEY));
            assert!(
                patch.contains("another:") && !patch.contains(ROUTE),
                "{patch}"
            );
            assert!(settings.contains("unrelated: keep") && !settings.contains(ROUTE));
        };
        given_back(home.path());
        // Nothing is left to come back to.
        assert!(!desired(&gateway));
        let (_parent, gateway) = reopen(home.path(), parent, gateway).await;
        gateway.resume(home.path()).await.unwrap();
        assert!(!gateway.view().running);
        given_back(home.path());
        // The rest can be attached as ever.
        assert_eq!(
            attach_one(home.path(), &gateway, "web").await.results[0].status,
            "success"
        );
        gateway.stop_dsh(false).await.unwrap();
        given_back(home.path());
    }

    // What the user changed of the shared files since is theirs.
    let (home, parent, gateway) = fixture();
    attach_one(home.path(), &gateway, "desktop").await;
    let token = gateway.0.inner.lock().store.local_token.clone();
    let environment = home.path().join(".env");
    let changed = fs::read_to_string(&environment)
        .unwrap()
        .replace(&token, "fixture-external-key");
    fs::write(&environment, &changed).unwrap();
    remove_profile(home.path(), "desktop");
    // Vela starts again after a crash, and says why DSH is not taken over.
    let (_parent, gateway) = reopen(home.path(), parent, gateway).await;
    let error = gateway.resume(home.path()).await.err().unwrap();
    assert!(error.message.contains("profile"), "{}", error.message);
    assert!(!gateway.view().running && !desired(&gateway));
    let [env, credentials, ..] = shared_files(home.path()).map(Option::unwrap_or_default);
    assert_eq!(env, changed);
    assert!(!credentials.contains(KEY));
    gateway.resume(home.path()).await.unwrap();
}

#[tokio::test]
async fn a_profile_that_cannot_be_read_is_told_of_beside_those_that_can() {
    let (home, _parent, gateway) = fixture();
    let manifest = home.path().join("profiles/desktop/package.json");
    let text = fs::read_to_string(&manifest).unwrap();
    fs::write(&manifest, "{").unwrap();
    fs::write(patch_path(home.path(), "headless"), DESKTOP).unwrap();
    // The one asked for is broken: it is told, and another can be picked.
    let preview = gateway.preview_dsh(home.path(), None).unwrap();
    assert_eq!(preview.profile.as_deref(), Some("desktop"));
    assert_eq!(preview.profiles, ["desktop", "headless", "web"]);
    let broken = |preview: &Preview| {
        let told = preview.providers.iter().find(|p| p.profile == "desktop");
        let told = told.unwrap();
        assert_eq!(told.name, "desktop");
        assert_eq!(told.error.as_deref(), Some("DSH profile manifest 无效"));
        assert!(preview
            .providers
            .iter()
            .any(|p| p.profile == "headless" && p.name == "Fixture Relay" && p.error.is_none()));
    };
    broken(&preview);
    let preview = gateway.preview_dsh(home.path(), Some("headless")).unwrap();
    assert_eq!(preview.profile.as_deref(), Some("headless"));
    broken(&preview);
    // Attaching them all still checks every one of them first.
    let attach = |all| {
        let options = Options {
            profile: "headless".into(),
            ..options()
        };
        let revision = gateway.try_view().unwrap().revision;
        let (home, gateway) = (home.path(), &gateway);
        async move {
            gateway
                .attach_dsh_profiles(home, options, all, &revision, None, false, false)
                .await
        }
    };
    assert!(attach(true).await.is_err());
    assert!(active(&gateway).is_empty() && !routed(home.path(), "web"));
    let batch = attach(false).await.unwrap();
    assert_eq!(batch.results[0].status, "success");
    assert_eq!(batch.state.providers[0].name, "Fixture Relay");
    fs::write(&manifest, text).unwrap();
    gateway.stop_dsh(false).await.unwrap();
}

#[tokio::test]
async fn importing_beside_a_provider_kept_to_what_it_takes_over_makes_one_that_answers() {
    let (home, _parent, gateway) = fixture();
    let edit = |form: serde_json::Value| {
        let revision = gateway.view().revision;
        gateway
            .edit(
                serde_json::from_value(form).unwrap(),
                &revision,
                home.path(),
            )
            .unwrap()
    };
    edit(serde_json::json!({
        "op": "saveDshProvider", "id": null, "baseUrl": "https://relay.example.invalid/v1",
        "token": "fixture-provider-secret", "protocol": "chat_completions",
        "takeWebSearch": true, "specialOnly": true,
    }));
    let batch = attach_one(home.path(), &gateway, "desktop").await;
    let providers = &batch.state.providers;
    assert_eq!(providers.len(), 2);
    assert!(providers[0].special_only && !providers[1].special_only);
    assert_eq!(providers[1].name, "Fixture Relay");
    gateway.stop_dsh(false).await.unwrap();
    // The ordinary one made then is what the next attach finds.
    let batch = attach_one(home.path(), &gateway, "desktop").await;
    assert_eq!(batch.state.providers.len(), 2);
    gateway.stop_dsh(false).await.unwrap();
}

#[tokio::test]
async fn dsh_s_own_route_to_deepseek_needs_no_protocol_of_its_own() {
    let (home, _parent, gateway) = fixture();
    let route = |more: &str| {
        let text = format!(
            "- id: llm-pi-ai\n  config: {{providers: {{deepseek: {{apiKeyEnv: FIXTURE_KEY{more}, models: [{{id: {}}}]}}}}}}\n",
            models::FLASH
        );
        fs::write(patch_path(home.path(), "desktop"), text).unwrap();
        gateway.preview_dsh(home.path(), None).unwrap().providers
    };
    // One that says it speaks another protocol still does.
    let found = route(", api: anthropic-messages");
    assert_eq!(
        found[0].error.as_deref(),
        Some("请将供应商协议改为 Chat Completions")
    );
    let found = route("");
    assert_eq!((found.len(), found[0].name.as_str()), (1, "deepseek"));
    assert_eq!(found[0].error, None);
    let batch = attach_one(home.path(), &gateway, "desktop").await;
    let provider = &batch.state.providers[0];
    assert_eq!(provider.base_url, "https://api.deepseek.com/v1");
    assert!(!provider.special_only);
    gateway.stop_dsh(false).await.unwrap();
}
