// 覆盖默认启动恢复与旧配置兼容。
use crate::gateway::{Edit, Gateway, Settings};
use std::path::PathBuf;

const CODEX_CONFIG: &str = "model = 'fixture'\nmodel_provider = 'custom'\n[model_providers.custom]\nbase_url = 'https://resume.example.invalid/v1'\nexperimental_bearer_token = 'fixture-resume-token'\nwire_api = 'responses'\n";
const CLAUDE_BASE: &str = "https://claude-resume.example.invalid/v1";
const CLAUDE_TOKEN: &str = "fixture-claude-resume-token";

struct Resumable {
    _temp: tempfile::TempDir,
    data: PathBuf,
    home: PathBuf,
    gateway: Gateway,
}

async fn test_port() -> u16 {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    drop(listener);
    port
}

async fn resumable_codex() -> Resumable {
    let temp = tempfile::tempdir().unwrap();
    let data = temp.path().join("data");
    let home = temp.path().join("codex-home");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::write(home.join("config.toml"), CODEX_CONFIG).unwrap();

    let gateway = Gateway::new(data.clone()).unwrap();
    gateway
        .edit(
            Edit::SaveProvider {
                delegate: Default::default(),
                end_on_message_stop: None,
                filter_count_tokens: None,
                buffer_complete_response: None,
                endless_mode: None,
                upstream_retry_seconds: None,
                normal_retry_seconds: None,
                risk_codes: None,
                retry_intensity: None,
                limit_retry_seconds: None,
                limit_rest_seconds: None,
                quota_access_token: None,
                id: None,
                base_url: "https://resume.example.invalid/v1".into(),
                token: "fixture-resume-token".into(),
                name: Some("resume fixture".into()),
                kind: None,
                account: None,
                quota_off: None,
            },
            &gateway.view().revision,
            &home,
        )
        .unwrap();
    gateway
        .edit(
            Edit::Settings {
                settings: Settings {
                    port: test_port().await,
                    ..Default::default()
                },
            },
            &gateway.view().revision,
            &home,
        )
        .unwrap();
    gateway
        .start(&gateway.view().revision, &home)
        .await
        .unwrap();
    gateway.stop_for_exit().await.unwrap();
    drop(gateway);

    Resumable {
        _temp: temp,
        data: data.clone(),
        home,
        gateway: Gateway::new(data).unwrap(),
    }
}

#[tokio::test]
async fn restart_diagnostics_wait_for_real_failures_instead_of_unrestored_views() {
    use crate::events::{Action, Filter, Reason, Record};
    let fixture = resumable_codex().await;
    let diagnostics = crate::events::Service::new(&fixture.data);
    fixture.gateway.set_diagnostics(diagnostics.clone());
    let mut changes = diagnostics.subscribe();
    assert!(fixture.gateway.view().config_error.is_some());
    fixture.gateway.report_diagnostics();
    fixture.gateway.resume(&fixture.home).await.unwrap();
    assert!(fixture.gateway.view().config_error.is_none());
    fixture.gateway.report_diagnostics();
    fixture.gateway.report_diagnostics();
    // A queue marker makes the assertion wait for diagnostics already emitted.
    let marker = Record::new(
        None,
        None,
        None,
        Reason::StartupRecovery,
        Action::Stopped,
        None,
        None,
    );
    let marker_id = marker.id.clone();
    diagnostics.emit(marker);
    tokio::time::timeout(std::time::Duration::from_secs(3), async {
        while changes
            .recv()
            .await
            .unwrap()
            .record
            .is_none_or(|r| r.id != marker_id)
        {}
    })
    .await
    .unwrap();
    assert_eq!(
        diagnostics
            .query(Filter {
                reason: Some(Reason::ConfigConflict),
                ..Default::default()
            })
            .total,
        0
    );
    fixture.gateway.stop().await.unwrap();
}

#[tokio::test]
async fn manual_stop_clears_desired_resume() {
    let fixture = resumable_codex().await;
    fixture.gateway.resume(&fixture.home).await.unwrap();
    assert!(fixture.gateway.view().running);
    fixture.gateway.stop().await.unwrap();
    drop(fixture.gateway);

    let gateway = Gateway::new(fixture.data.clone()).unwrap();
    gateway.resume(&fixture.home).await.unwrap();
    assert!(!gateway.view().running);
}

#[tokio::test]
async fn resume_rejects_a_changed_home_or_managed_pair() {
    let wrong_home = resumable_codex().await;
    let changed_home = wrong_home._temp.path().join("different-home");
    let error = wrong_home.gateway.resume(&changed_home).await.unwrap_err();
    assert_eq!(error.code, "RESUME_CONFLICT");
    assert!(!wrong_home.gateway.view().running);

    let changed_pair = resumable_codex().await;
    let config_path = changed_pair.home.join("config.toml");
    let before = std::fs::read_to_string(&config_path).unwrap();
    let external = before.replace("fixture-resume-token", "fixture-external-token");
    assert_ne!(before, external);
    std::fs::write(&config_path, &external).unwrap();
    let error = changed_pair
        .gateway
        .resume(&changed_pair.home)
        .await
        .unwrap_err();
    assert_eq!(error.code, "RESUME_CONFLICT");
    assert!(!changed_pair.gateway.view().running);
    assert_eq!(std::fs::read_to_string(config_path).unwrap(), external);
}

#[tokio::test]
async fn what_stops_a_resume_is_the_clients_own_notice_until_it_is_started_or_stopped() {
    for stop in [false, true] {
        let fixture = resumable_codex().await;
        let config_path = fixture.home.join("config.toml");
        let before = std::fs::read_to_string(&config_path).unwrap();
        let external = before.replace("fixture-resume-token", "fixture-external-token");
        std::fs::write(&config_path, &external).unwrap();
        let error = fixture.gateway.resume(&fixture.home).await.unwrap_err();
        // Told as the client's own notice, and as no error that lasts: the
        // panel shows the one for a moment, the other until it is dealt with.
        let view = fixture.gateway.view();
        assert_eq!(view.resume_error.as_deref(), Some(error.message.as_str()));
        assert!(view.error.is_none() && !view.running);
        let told = serde_json::to_value(&view).unwrap();
        assert_eq!(told["resumeError"], error.message.as_str());
        assert!(told["error"].is_null());
        // It stays through a resume that fails again, and goes once the user
        // has the gateway stopped or started.
        fixture.gateway.resume(&fixture.home).await.unwrap_err();
        assert!(fixture.gateway.view().resume_error.is_some());
        let view = if stop {
            fixture.gateway.stop().await.unwrap()
        } else {
            fixture
                .gateway
                .start(&view.revision, &fixture.home)
                .await
                .unwrap()
        };
        assert_eq!(view.running, !stop);
        assert!(view.resume_error.is_none() && view.error.is_none());
        // Nor does it come up again with a later stop.
        let view = fixture.gateway.stop().await.unwrap();
        assert!(!view.running && view.resume_error.is_none());
    }

    // A client that comes back has nothing to say.
    let fixture = resumable_codex().await;
    fixture.gateway.resume(&fixture.home).await.unwrap();
    let view = fixture.gateway.view();
    assert!(view.running && view.resume_error.is_none());
    assert!(serde_json::to_value(&view).unwrap()["resumeError"].is_null());
    fixture.gateway.stop().await.unwrap();
}

/// A Codex gateway that was on when Vela last ran, whose token in Codex's
/// file was changed since: it does not come back.
async fn changed_since() -> Resumable {
    let fixture = resumable_codex().await;
    let config_path = fixture.home.join("config.toml");
    let before = std::fs::read_to_string(&config_path).unwrap();
    let external = before.replace("fixture-resume-token", "fixture-external-token");
    assert_ne!(before, external);
    std::fs::write(&config_path, external).unwrap();
    fixture
}

#[tokio::test]
async fn a_resume_notice_and_another_error_of_the_gateway_are_kept_apart() {
    // The model lists are filled in while the clients come back: whichever
    // of the two fails first, neither takes the other's place.
    let models = "模型列表读取失败";
    for models_first in [true, false] {
        let fixture = changed_since().await;
        let report = || {
            fixture
                .gateway
                .report_model_error(crate::storage::AppError::new("NETWORK", models));
        };
        if models_first {
            report();
        }
        let error = fixture.gateway.resume(&fixture.home).await.unwrap_err();
        if !models_first {
            report();
        }
        let view = fixture.gateway.view();
        assert_eq!(view.resume_error.as_deref(), Some(error.message.as_str()));
        assert_eq!(view.error.as_deref(), Some(models));
        // The other error goes on being told when another takes its place,
        // and the notice stays until the gateway is started or stopped.
        fixture
            .gateway
            .report_model_error(crate::storage::AppError::new("NETWORK", "模型列表仍未读到"));
        let view = fixture.gateway.view();
        assert_eq!(view.resume_error.as_deref(), Some(error.message.as_str()));
        assert_eq!(view.error.as_deref(), Some("模型列表仍未读到"));
        let view = fixture
            .gateway
            .start(&view.revision, &fixture.home)
            .await
            .unwrap();
        assert!(view.running && view.resume_error.is_none() && view.error.is_none());
        fixture.gateway.stop().await.unwrap();
    }
}

#[tokio::test]
async fn a_gateway_started_for_pi_alone_has_no_resume_notice_left() {
    let fixture = changed_since().await;
    fixture.gateway.resume(&fixture.home).await.unwrap_err();
    let view = fixture.gateway.view();
    assert!(view.resume_error.is_some() && !view.pi_only);
    // Running for pi alone is a way of its own to start the gateway.
    let view = fixture
        .gateway
        .set_pi_only(true, &view.revision, &fixture.home)
        .await
        .unwrap();
    assert!(view.pi_only && !view.running);
    assert!(view.resume_error.is_none() && view.error.is_none());
    // Nor does the notice come up again once that run is stopped.
    let view = fixture
        .gateway
        .set_pi_only(false, &view.revision, &fixture.home)
        .await
        .unwrap();
    assert!(!view.pi_only && !view.running && view.resume_error.is_none());
}

async fn resumable_claude() -> (tempfile::TempDir, PathBuf, PathBuf, Gateway, Gateway) {
    let temp = tempfile::tempdir().unwrap();
    let data = temp.path().join("data");
    let home = temp.path().join("claude-home");
    std::fs::create_dir_all(&home).unwrap();
    let settings = serde_json::json!({
        "env": {
            "ANTHROPIC_BASE_URL": CLAUDE_BASE,
            "ANTHROPIC_AUTH_TOKEN": CLAUDE_TOKEN
        },
        "model": "fixture-model"
    });
    std::fs::write(
        home.join("settings.json"),
        serde_json::to_vec_pretty(&settings).unwrap(),
    )
    .unwrap();

    let codex = Gateway::new(data.clone()).unwrap();
    let claude = codex.companion(data.join("claude")).unwrap();
    claude
        .edit(
            Edit::SaveProvider {
                delegate: Default::default(),
                end_on_message_stop: None,
                filter_count_tokens: None,
                buffer_complete_response: None,
                endless_mode: None,
                upstream_retry_seconds: None,
                normal_retry_seconds: None,
                risk_codes: None,
                retry_intensity: None,
                limit_retry_seconds: None,
                limit_rest_seconds: None,
                quota_access_token: None,
                id: None,
                base_url: CLAUDE_BASE.into(),
                token: CLAUDE_TOKEN.into(),
                name: Some("Claude resume fixture".into()),
                kind: None,
                account: None,
                quota_off: None,
            },
            &claude.view().revision,
            &home,
        )
        .unwrap();
    claude
        .edit(
            Edit::Settings {
                settings: Settings {
                    port: test_port().await,
                    ..Default::default()
                },
            },
            &claude.view().revision,
            &home,
        )
        .unwrap();
    claude.start(&claude.view().revision, &home).await.unwrap();
    claude.stop_for_exit().await.unwrap();
    drop(claude);
    drop(codex);

    let codex = Gateway::new(data.clone()).unwrap();
    let claude = codex.companion(data.join("claude")).unwrap();
    (temp, data, home, codex, claude)
}

#[tokio::test]
async fn a_profile_file_left_by_an_older_version_is_neither_read_nor_touched() {
    let (_temp, data, home, _codex, claude) = resumable_claude().await;
    let profile = serde_json::json!({
        "version": 1,
        "home": home.to_string_lossy(),
        "mode": "official",
        "api_settings": null,
        "api_legacy": null,
        "official_settings": "{\"env\":{}}",
        "primary_key": null,
        "api_approvals": null
    });
    let profile_path = data.join("claude/official-profile.json");
    let bytes = serde_json::to_vec_pretty(&profile).unwrap();
    std::fs::write(&profile_path, &bytes).unwrap();

    claude.resume(&home).await.unwrap();
    assert!(claude.view().running);
    assert_eq!(std::fs::read(&profile_path).unwrap(), bytes);
    claude.stop().await.unwrap();
}
