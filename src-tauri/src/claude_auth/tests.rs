use super::*;
use serde_json::json;

/// What the runtime told its host, by event name.
#[derive(Default)]
struct Told(parking_lot::Mutex<Vec<(&'static str, Value)>>);
impl crate::runtime::Sink for Told {
    fn emit(&self, event: Event<'_>) {
        let payload = serde_json::to_value(&event).unwrap();
        self.0.lock().push((event.name(), payload));
    }
    fn attentive(&self) -> bool {
        false
    }
}

/// A runtime whose Claude Code keeps everything under a temporary home. The
/// preferences name the directory: left to its default it is the real one of
/// whoever runs the tests.
fn runtime() -> (tempfile::TempDir, Arc<Told>, Arc<Runtime>) {
    let home = tempfile::tempdir().unwrap();
    let root = home.path();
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
                "cliPath": "",
                "theme": "system",
            },
        })
        .to_string(),
    )
    .unwrap();
    let told = Arc::new(Told::default());
    let runtime = Runtime::at(told.clone(), root.to_path_buf(), root.join(".codex")).unwrap();
    (home, told, runtime)
}

#[tokio::test]
async fn an_empty_vault_is_answered_and_told_with_no_account_and_nobody_signed_in() {
    let (home, told, runtime) = runtime();
    let root = home.path();
    assert_eq!(
        runtime.claude_auth_paths(),
        Paths {
            home: root.join(".claude"),
            global: root.join(".claude.json"),
            data_dir: root.join(".vela"),
        }
    );
    let answer = crate::rpc::call(&runtime, "get_claude_auth_state", json!({}))
        .await
        .unwrap();
    let revision = answer["revision"].as_str().unwrap();
    assert_eq!(revision.len(), 64);
    assert_eq!(
        answer,
        json!({
            "accounts": [],
            "loginPresent": false,
            "loginUnidentified": false,
            "revision": revision,
        })
    );
    // Whoever watches is told the same, and asking again changes nothing.
    assert_eq!(*told.0.lock(), [("claude-auth-state", answer.clone())]);
    let again = crate::rpc::call(&runtime, "get_claude_auth_state", Value::Null).await;
    assert_eq!(again.unwrap(), answer);
}

#[tokio::test]
async fn commands_yet_to_be_written_take_their_arguments_and_say_so() {
    let (_home, told, runtime) = runtime();
    let revision = json!("fixture-revision");
    for (name, args) in [
        (
            "switch_claude_account",
            json!({"id": "fixture", "expectedRevision": revision}),
        ),
        (
            "rename_claude_account",
            json!({"id": "fixture", "name": "Fixture", "expectedRevision": revision}),
        ),
        (
            "delete_claude_account",
            json!({"id": "fixture", "expectedRevision": revision}),
        ),
        (
            "export_claude_account_document",
            json!({"ids": ["fixture"], "expectedRevision": revision}),
        ),
        (
            "import_claude_account_document",
            json!({"document": {}, "expectedRevision": revision}),
        ),
    ] {
        let refused = crate::rpc::call(&runtime, name, args).await.unwrap_err();
        assert_eq!(refused.code, code::UNSUPPORTED, "{name}");
        let unasked = crate::rpc::call(&runtime, name, json!({}))
            .await
            .unwrap_err();
        assert_eq!(unasked.code, code::JSON, "{name}");
    }
    assert!(told.0.lock().is_empty());
}

#[test]
fn a_window_is_told_the_fields_of_the_contract_and_nothing_else() {
    let state = ClaudeAuthState {
        added: true,
        accounts: vec![ClaudeAccountItem {
            id: "fixture-id".into(),
            name: "Fixture".into(),
            email: Some("f***@example.invalid".into()),
            organization: Some("Fixture Org".into()),
            plan: Some("Max 20x".into()),
            current: true,
            expired: false,
            updated_at: 7,
        }],
        login_present: true,
        login_unidentified: false,
        profile_pending: true,
        revision: "fixture-revision".into(),
    };
    let told = json!({
        "accounts": [{
            "id": "fixture-id",
            "name": "Fixture",
            "email": "f***@example.invalid",
            "organization": "Fixture Org",
            "plan": "Max 20x",
            "current": true,
            "expired": false,
            "updatedAt": 7,
        }],
        "loginPresent": true,
        "loginUnidentified": false,
        "profilePending": true,
        "revision": "fixture-revision",
    });
    assert_eq!(serde_json::to_value(&state).unwrap(), told);
    assert_eq!(
        serde_json::to_value(Event::ClaudeAuth(&state)).unwrap(),
        told
    );
    // What another instance told reads back, with nothing only a host knows.
    let read: ClaudeAuthState = serde_json::from_value(told).unwrap();
    assert_eq!(
        read,
        ClaudeAuthState {
            added: false,
            ..state.clone()
        }
    );
    let imported = ClaudeImport {
        state,
        added: 1,
        updated: 2,
        skipped: 3,
    };
    let answer = serde_json::to_value(&imported).unwrap();
    assert_eq!(
        (&answer["added"], &answer["updated"], &answer["skipped"]),
        (&json!(1), &json!(2), &json!(3))
    );
    assert_eq!(answer["state"]["revision"], "fixture-revision");
}

#[cfg(feature = "desktop")]
#[test]
fn the_notice_of_a_new_login_survives_hidden_updates_and_is_drained_once() {
    let state = ClaudeAuthState {
        added: true,
        ..state_at(&Paths::resolve(
            std::path::Path::new("/fixture/.claude"),
            std::path::Path::new("/fixture"),
            std::path::Path::new("/fixture/.vela"),
        ))
        .unwrap()
    };
    let pending = crate::PendingMainEvents::default();
    pending.record_claude_auth(&state);
    let next = ClaudeAuthState {
        added: false,
        revision: "newer".into(),
        ..state
    };
    pending.record_claude_auth(&next);
    assert!(pending.drain_for_window("quick").is_none());
    let drained = pending
        .drain_for_window("main")
        .unwrap()
        .claude_auth
        .unwrap();
    assert!(drained.added);
    assert_eq!(drained.revision, "newer");
    assert!(pending.drain().claude_auth.is_none());
}
