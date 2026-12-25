//! The switch that leaves Claude Code signed in to Anthropic wherever the
//! gateway does not hold its settings. Every address and key is a fixture.
use super::super::claude_config::{HINT_HEADERS, STREAM_WATCHDOG};
use super::claude_tests::claude_fixture;
use super::*;
use crate::gateway::test_support::form;

const BASE: &str = "https://fixture.example.invalid/anthropic";
const KEY: &str = "fixture-key";
const NONE: takeover::Pair = takeover::Pair {
    base_url: None,
    token: None,
};

fn written(home: &Path) -> takeover::Pair {
    takeover::read_for(ClientId::Claude, home).unwrap().1
}
fn switch(claude: &Gateway, home: &Path, enabled: bool) -> Result<View> {
    claude.edit(
        Edit::OfficialLogin { enabled },
        &claude.view().revision,
        home,
    )
}
fn leave(home: &Path, pair: &takeover::Pair) {
    let path = home.join("settings.json");
    let text = std::fs::read_to_string(&path).unwrap();
    std::fs::write(&path, claude_config::patch(&text, pair).unwrap()).unwrap();
}
fn settings(home: &Path) -> serde_json::Value {
    serde_json::from_slice(&std::fs::read(home.join("settings.json")).unwrap()).unwrap()
}
fn reopened(temp: &tempfile::TempDir) -> (Gateway, Gateway) {
    let codex = Gateway::new(temp.path().join("data")).unwrap();
    let claude = codex.companion(temp.path().join("data/claude")).unwrap();
    (codex, claude)
}

#[tokio::test]
async fn turned_on_with_the_gateway_off_it_takes_out_only_an_address_and_key_vela_knows() {
    let (temp, codex, claude, home) = claude_fixture(BASE, KEY).await;
    let path = home.join("settings.json");
    let journal = temp.path().join("data/claude/gateway-recovery.json");
    assert_eq!(claude.view().official_login, Some(false));
    // The switch is Claude Code's alone.
    assert_eq!(codex.view().official_login, None);
    let refused = codex
        .edit(
            Edit::OfficialLogin { enabled: true },
            &codex.view().revision,
            temp.path(),
        )
        .err()
        .unwrap();
    assert_eq!(refused.code, "CLIENT");

    // Settings that changed since they were shown are not decided by.
    let original = std::fs::read(&path).unwrap();
    let stale = claude
        .edit_checked(
            Edit::OfficialLogin { enabled: true },
            &claude.view().revision,
            &home,
            Some("fixture-stale-revision"),
        )
        .err()
        .unwrap();
    assert_eq!(stale.code, "CONFLICT");
    assert_eq!(std::fs::read(&path).unwrap(), original);
    assert_eq!(claude.view().official_login, Some(false));

    // A provider's, as it is written now, as an earlier version wrote it and
    // with a slash after it, and the gateway's own, left by an unclean exit.
    let local = claude.0.inner.lock().store.local_token.clone();
    for known in [
        takeover::Pair::new(BASE, KEY),
        takeover::Pair::new(&format!("{BASE}/v1"), KEY),
        takeover::Pair::new(&format!("{BASE}/"), KEY),
        takeover::Pair::new(&claude.view().address, &local),
    ] {
        leave(&home, &known);
        let shown = claude.view();
        let view = claude
            .edit_checked(
                Edit::OfficialLogin { enabled: true },
                &shown.revision,
                &home,
                shown.config_revision.as_deref(),
            )
            .unwrap();
        assert_eq!(view.official_login, Some(true));
        assert_ne!(view.revision, shown.revision);
        assert_eq!(view.current.state, current::Kind::Official);
        assert!(written(&home) == NONE);
        assert_eq!(
            settings(&home),
            serde_json::json!({"env": {}, "permissions": {"deny": ["Bash"]}})
        );
        assert!(!journal.exists());

        // Turned off again, the provider chosen is written as Claude Code
        // reads an address.
        let view = switch(&claude, &home, false).unwrap();
        assert_eq!(view.official_login, Some(false));
        assert!(written(&home) == takeover::Pair::new(BASE, KEY));
        assert_eq!(view.config_provider, Some(view.providers[0].id.clone()));
        assert!(!journal.exists());
    }

    // Any other is the user's own, and stays.
    for foreign in [
        takeover::Pair::new("https://external.example.invalid", "fixture-external"),
        takeover::Pair::new(BASE, "fixture-another-key"),
        takeover::Pair {
            base_url: Some(BASE.into()),
            token: None,
        },
    ] {
        leave(&home, &foreign);
        let left = std::fs::read(&path).unwrap();
        let shown = claude.view().revision;
        let refused = switch(&claude, &home, true).err().unwrap();
        assert_eq!(refused.code, "CONFLICT");
        assert_eq!(std::fs::read(&path).unwrap(), left);
        let view = claude.view();
        assert_eq!((view.official_login, view.revision), (Some(false), shown));
        assert!(!journal.exists());
    }
}

#[tokio::test]
async fn settings_that_name_no_address_stay_as_they_are_and_none_are_made() {
    let temp = tempfile::tempdir().unwrap();
    let codex = Gateway::new(temp.path().join("data")).unwrap();
    let claude = codex.companion(temp.path().join("data/claude")).unwrap();
    // Claude Code was never set up: its directory is not there.
    let home = temp.path().join("claude-home");
    let edit = |e| claude.edit(e, &claude.view().revision, &home).unwrap();
    // With no provider either, there is nothing to write whichever way.
    edit(Edit::OfficialLogin { enabled: true });
    edit(Edit::OfficialLogin { enabled: false });
    assert!(!home.exists());

    for (base, token) in [
        ("https://one.example.invalid", "fixture-one"),
        ("https://two.example.invalid/api", "fixture-two"),
    ] {
        edit(form(serde_json::json!({"baseUrl": base, "token": token})));
    }
    let view = edit(Edit::OfficialLogin { enabled: true });
    assert_eq!(view.official_login, Some(true));
    assert_eq!(view.current.state, current::Kind::Official);
    // A provider chosen from then on is kept for the gateway, and not written.
    let two = view.providers[1].id.clone();
    let view = edit(Edit::Select { id: two.clone() });
    assert_eq!(view.selected.as_deref(), Some(two.as_str()));
    assert_eq!(view.current.state, current::Kind::Official);
    assert!(!home.exists());
    assert!(!temp
        .path()
        .join("data/claude/gateway-recovery.json")
        .exists());

    // Turned off, it is.
    edit(Edit::OfficialLogin { enabled: false });
    assert!(
        written(&home) == takeover::Pair::new("https://two.example.invalid/api", "fixture-two")
    );
    assert_eq!(claude.view().config_provider, Some(two));

    // A key the user keeps there with no address is no provider's.
    let mine = "{\n  \"env\": {\"ANTHROPIC_AUTH_TOKEN\": \"fixture-mine\"},\n  \"model\": \"fixture\"\n}\n";
    std::fs::write(home.join("settings.json"), mine).unwrap();
    edit(Edit::OfficialLogin { enabled: true });
    assert_eq!(
        std::fs::read_to_string(home.join("settings.json")).unwrap(),
        mine
    );
}

#[tokio::test]
async fn taken_over_it_changes_only_what_stopping_writes() {
    for (hint, watchdog) in [(None, None), (Some("custom"), Some("custom-watchdog"))] {
        let (temp, _codex, claude, home) = claude_fixture(BASE, KEY).await;
        let path = home.join("settings.json");
        let mut value = settings(&home);
        if let Some(hint) = hint {
            value["env"][HINT_HEADERS] = hint.into();
        }
        if let Some(watchdog) = watchdog {
            value["env"][STREAM_WATCHDOG] = watchdog.into();
        }
        std::fs::write(&path, value.to_string()).unwrap();
        let edit = |e| claude.edit(e, &claude.view().revision, &home).unwrap();
        let view = edit(form(serde_json::json!({
            "baseUrl": "https://second.example.invalid",
            "token": "fixture-second",
        })));
        let second = view.providers[1].id.clone();

        claude.start(&claude.view().revision, &home).await.unwrap();
        let live = std::fs::read(&path).unwrap();
        let shown = claude.view().revision;
        let view = switch(&claude, &home, true).unwrap();
        assert_eq!((view.running, view.official_login), (true, Some(true)));
        assert_ne!(view.revision, shown);
        assert_eq!(std::fs::read(&path).unwrap(), live);
        // Whichever provider is chosen from then on, none is written back.
        edit(Edit::Select { id: second });
        assert_eq!(std::fs::read(&path).unwrap(), live);

        claude.stop().await.unwrap();
        assert!(written(&home) == NONE);
        let stopped = settings(&home);
        let env = |key: &str| stopped["env"].get(key).and_then(|v| v.as_str());
        assert_eq!((env(HINT_HEADERS), env(STREAM_WATCHDOG)), (hint, watchdog));
        assert_eq!(stopped["permissions"]["deny"][0], "Bash");
        assert!(!temp
            .path()
            .join("data/claude/gateway-recovery.json")
            .exists());
        let view = claude.view();
        assert_eq!(view.current.state, current::Kind::Official);
        assert_eq!(view.config_error, None);

        // Started from settings that name no address, it stops to the same.
        claude.start(&claude.view().revision, &home).await.unwrap();
        claude.stop().await.unwrap();
        assert!(written(&home) == NONE);

        // Turned off while taken over, stopping writes the provider chosen.
        claude.start(&claude.view().revision, &home).await.unwrap();
        let live = std::fs::read(&path).unwrap();
        switch(&claude, &home, false).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), live);
        claude.stop().await.unwrap();
        assert!(
            written(&home)
                == takeover::Pair::new("https://second.example.invalid", "fixture-second")
        );
    }
}

#[tokio::test]
async fn quitting_and_running_for_pi_alone_leave_claude_code_signed_in_as_stopping_does() {
    let (temp, codex, claude, home) = claude_fixture(BASE, KEY).await;
    claude.start(&claude.view().revision, &home).await.unwrap();
    switch(&claude, &home, true).unwrap();
    claude.stop_for_exit().await.unwrap();
    assert!(written(&home) == NONE);
    assert!(settings(&home)["env"].get(HINT_HEADERS).is_none());
    drop((codex, claude));

    // What quitting left is what coming back finds.
    let (_codex, claude) = reopened(&temp);
    claude.resume(&home).await.unwrap();
    let view = claude.view();
    assert_eq!((view.running, view.official_login), (true, Some(true)));
    assert_eq!(view.resume_error, None);

    let view = claude
        .set_pi_only(true, &view.revision, &home)
        .await
        .unwrap();
    assert_eq!((view.running, view.pi_only), (false, true));
    assert!(written(&home) == NONE);
    assert!(settings(&home)["env"].get(HINT_HEADERS).is_none());

    // Run for pi alone the gateway holds nothing of Claude Code's: its
    // settings follow the switch as they do with the gateway off.
    switch(&claude, &home, false).unwrap();
    assert!(written(&home) == takeover::Pair::new(BASE, KEY));
    switch(&claude, &home, true).unwrap();
    assert!(written(&home) == NONE);
    assert!(claude.view().pi_only);
    claude.stop().await.unwrap();
    assert!(written(&home) == NONE);
}

#[tokio::test]
async fn an_answer_in_auto_mode_is_not_what_stopping_writes_until_it_is_turned_off() {
    for off_again in [false, true] {
        let (_temp, _codex, claude, home) = claude_fixture(BASE, KEY).await;
        let edit = |e| claude.edit(e, &claude.view().revision, &home).unwrap();
        edit(form(serde_json::json!({
            "baseUrl": "https://second.example.invalid",
            "token": "fixture-second",
        })));
        edit(Edit::Mode {
            mode: "auto".into(),
        });
        claude.start(&claude.view().revision, &home).await.unwrap();
        switch(&claude, &home, true).unwrap();
        let live = std::fs::read(home.join("settings.json")).unwrap();
        let kept = || {
            let s = claude.0.inner.lock();
            (
                s.revision.clone(),
                s.store.resume.as_ref().unwrap().pair_hash.clone(),
            )
        };
        let recorded = kept();
        assert_eq!(recorded.1, NONE.fingerprint());
        let providers = claude.0.inner.lock().store.providers.clone();
        for provider in &providers {
            claude.successful_response(provider);
            assert_eq!(kept(), recorded);
        }
        assert_eq!(
            claude.view().last_successful.as_deref(),
            Some(providers[1].id.as_str())
        );
        assert_eq!(std::fs::read(home.join("settings.json")).unwrap(), live);

        if off_again {
            switch(&claude, &home, false).unwrap();
        }
        claude.stop().await.unwrap();
        let expected = if off_again {
            takeover::Pair::new("https://second.example.invalid", "fixture-second")
        } else {
            NONE
        };
        assert!(written(&home) == expected, "off again: {off_again}");
    }
}

#[tokio::test]
async fn a_key_kept_with_no_address_is_put_back_as_the_gateway_stops() {
    let temp = tempfile::tempdir().unwrap();
    let codex = Gateway::new(temp.path().join("data")).unwrap();
    let claude = codex.companion(temp.path().join("data/claude")).unwrap();
    let home = temp.path().join("claude-home");
    std::fs::create_dir(&home).unwrap();
    let mine = "{\n  \"env\": {\"ANTHROPIC_AUTH_TOKEN\": \"fixture-mine\"}\n}\n";
    std::fs::write(home.join("settings.json"), mine).unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    claude
        .set_listener_port(
            listener.local_addr().unwrap().port(),
            &claude.listener_view().revision,
        )
        .unwrap();
    drop(listener);
    let edit = |e| claude.edit(e, &claude.view().revision, &home).unwrap();
    edit(form(serde_json::json!({"baseUrl": BASE, "token": KEY})));
    edit(Edit::OfficialLogin { enabled: true });

    claude.start(&claude.view().revision, &home).await.unwrap();
    assert_eq!(claude.view().current.state, current::Kind::Gateway);
    claude.stop().await.unwrap();
    assert!(
        written(&home)
            == takeover::Pair {
                base_url: None,
                token: Some("fixture-mine".into()),
            }
    );
    assert_eq!(
        settings(&home),
        serde_json::from_str::<serde_json::Value>(mine).unwrap()
    );
}
