use crate::{
    events::{Action, Change, ClearSources, Filter, Reason, Record, Service},
    gateway::ClientId,
};
use std::{
    fs,
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

const PROVIDER: &str = "00000000-0000-0000-0000-000000000001";
const RETENTION: u64 = 7 * 86400;

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn record(model: &str, reason: Reason) -> Record {
    Record::new(
        Some(ClientId::Codex),
        Some(PROVIDER),
        Some(model),
        reason,
        Action::TryingNext,
        Some(503),
        Some(1),
    )
}

#[tokio::test]
async fn complete_errors_survive_restart_and_size_growth_and_do_not_merge_different_bodies() {
    let temp = tempfile::tempdir().unwrap();
    let service = Service::new(temp.path());
    let mut rx = service.subscribe();
    let text = format!(
        "{} 'quoted fixture' https://example.invalid/model?detail=429\nend",
        "fixture ".repeat(700_000)
    );
    let mut event = record("fixture-raw", Reason::ProtocolError);
    let id = event.id.clone();
    event.status = Some(200);
    event.details.message = Some(text.clone());
    event.details.raw = Some(std::sync::Arc::new(crate::event_raw::Raw::bytes(
        text.as_bytes(),
        vec![crate::event_raw::Header {
            name: "x-fixture".into(),
            value: "keep all".into(),
            base64: false,
        }],
        None,
    )));
    emit(&service, &mut rx, event.clone()).await;
    assert_eq!(service.raw(&id).unwrap().unwrap().body, text);
    let mut second = event.clone();
    second.id = uuid::Uuid::new_v4().to_string();
    let different = format!("{text} different");
    second.details.raw = Some(std::sync::Arc::new(crate::event_raw::Raw::bytes(
        different.as_bytes(),
        event.details.raw.as_ref().unwrap().headers.clone(),
        None,
    )));
    emit(&service, &mut rx, second).await;
    assert_eq!(service.query(Filter::default()).total, 2);
    drop(service);
    let restored = Service::new(temp.path());
    assert_eq!(restored.raw(&id).unwrap().unwrap().body, text);
    assert_eq!(
        restored.raw(&id).unwrap().unwrap().headers[0].value,
        "keep all"
    );
    restored.clear(ClearSources::default()).await.unwrap();
    assert!(restored.raw(&id).unwrap().is_none());
    assert_eq!(
        crate::event_raw::stored(&temp.path().join("diagnostic-errors.sqlite")),
        0
    );
}

async fn next(rx: &mut tokio::sync::broadcast::Receiver<Change>) -> Change {
    tokio::time::timeout(Duration::from_secs(3), rx.recv())
        .await
        .unwrap()
        .unwrap()
}

async fn emit(service: &Service, rx: &mut tokio::sync::broadcast::Receiver<Change>, value: Record) {
    service.emit(value);
    let _ = next(rx).await;
}

#[tokio::test]
async fn clearing_external_logs_survives_restart_append_and_unscanned_files() {
    use std::io::Write;
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().join("home");
    let logs = home.join(".gemini/antigravity/logs");
    let claude = home.join("claude");
    fs::create_dir_all(&logs).unwrap();
    fs::create_dir_all(claude.join("projects/fixture")).unwrap();
    let old_log = logs.join("language_server.log");
    let partial = logs.join("unscanned.log");
    fs::write(&old_log, "[ERROR] 503 old fixture\n").unwrap();
    let session = claude.join("projects/fixture/session.jsonl");
    let row = |id: &str, at: chrono::DateTime<chrono::Utc>| {
        format!(
            "{}\n",
            serde_json::json!({"type":"assistant","isApiErrorMessage":true,"uuid":id,"sessionId":"fixture-session","timestamp":at.to_rfc3339(),"message":{"content":[{"type":"text","text":"API Error: fixture"}]}})
        )
    };
    fs::write(&session, row("old", chrono::Utc::now())).unwrap();
    let data = temp.path().join("data");
    let service = Service::new(&data);
    service.sync_antigravity_logs(&home);
    service.sync_claude_logs(&claude);
    assert_eq!(service.query(Filter::default()).total, 2);
    // This file was never scanned and ends in a partial line at clear time.
    fs::write(&partial, "[ERROR] 401 old partial").unwrap();
    service
        .clear(ClearSources {
            home: Some(home.clone()),
            claude_home: Some(claude.clone()),
            pi_home: None,
        })
        .await
        .unwrap();
    drop(service);
    let marker = fs::read_to_string(data.join("diagnostics.jsonl")).unwrap();
    assert!(!marker.contains("language_server"));
    assert!(!marker.contains("old partial"));
    // Each append closes its handle before the rescan: on Windows a directory
    // listing reports a file's new size and modified time only after that.
    let append = |path: &std::path::Path, text: &str| {
        fs::OpenOptions::new()
            .append(true)
            .open(path)
            .unwrap()
            .write_all(text.as_bytes())
            .unwrap();
    };
    append(&old_log, "[ERROR] 429 new fixture\n");
    append(&partial, " completed\n");
    append(&partial, "[ERROR] 503 another new fixture\n");
    append(&session, &row("new", chrono::Utc::now()));
    append(
        &session,
        &row(
            "backfilled",
            chrono::Utc::now() - chrono::Duration::hours(1),
        ),
    );
    // The persisted mark, rather than in-memory cursors, determines the boundary.
    let restored = Service::new(&data);
    restored.sync_antigravity_logs(&home);
    restored.sync_claude_logs(&claude);
    let page = restored.query(Filter::default());
    assert_eq!(page.total, 3);
    assert!(page
        .items
        .iter()
        .all(|r| !r.details.message.as_deref().unwrap_or("").contains("old")));
    let mut rx = restored.subscribe();
    restored.emit(record("after-clear", Reason::ProtocolError));
    while next(&mut rx)
        .await
        .record
        .is_none_or(|r| r.model.as_deref() != Some("after-clear"))
    {}
    let again = Service::new(&data);
    again.sync_antigravity_logs(&home);
    again.sync_claude_logs(&claude);
    assert_eq!(again.query(Filter::default()).total, 4);
    assert!(fs::read_to_string(data.join("diagnostics.jsonl"))
        .unwrap()
        .starts_with("{\"cleared\":"));
}

#[tokio::test]
async fn records_merge_within_300_seconds_and_expose_subscribe_detail_and_clear() {
    let temp = tempfile::tempdir().unwrap();
    let service = Service::new(temp.path());
    let mut rx = service.subscribe();
    let first = record("fixture-model", Reason::UpstreamService);
    let id = first.id.clone();
    emit(&service, &mut rx, first.clone()).await;
    let mut merged = record("fixture-model", Reason::UpstreamService);
    merged.last_at = first.last_at + 299;
    emit(&service, &mut rx, merged).await;
    let page = service.query(Filter::default());
    assert_eq!(page.total, 1);
    assert_eq!(page.items[0].count, 2);
    assert_eq!(service.detail(&id).unwrap().count, 2);

    let mut separate = record("fixture-model", Reason::UpstreamService);
    separate.last_at = first.last_at + 600;
    emit(&service, &mut rx, separate).await;
    assert_eq!(service.query(Filter::default()).total, 2);

    service.clear(ClearSources::default()).await.unwrap();
    assert_eq!(service.query(Filter::default()).total, 0);
    assert!(service.detail(&id).is_none());
    let saved: serde_json::Value =
        serde_json::from_slice(&fs::read(temp.path().join("diagnostics.jsonl")).unwrap()).unwrap();
    assert!(saved.get("cleared").is_some());
}

#[tokio::test]
async fn sensitive_models_are_omitted_and_pages_are_filtered_and_bounded() {
    assert!(crate::events::safe_model("fixture/model-v1").is_some());
    for value in [
        "sk-secret-fixture",
        "Bearer secret-fixture",
        "eyJ.fixture.token",
        "https://example.invalid/secret",
        "/fixture/private",
        "users/fixture/private",
    ] {
        assert!(crate::events::safe_model(value).is_none(), "{value}");
    }
    let secret = Record::new(
        Some(ClientId::Codex),
        Some(PROVIDER),
        Some("sk-secret-fixture"),
        Reason::Authentication,
        Action::Stopped,
        Some(401),
        None,
    );
    assert!(secret.model.is_none());
    assert!(!secret.notification().contains("sk-secret"));

    let temp = tempfile::tempdir().unwrap();
    let service = Service::new(temp.path());
    let mut rx = service.subscribe();
    for i in 0..55 {
        emit(
            &service,
            &mut rx,
            record(
                &format!("fixture-model-{i}"),
                if i % 2 == 0 {
                    Reason::Network
                } else {
                    Reason::UpstreamService
                },
            ),
        )
        .await;
    }
    let page_one = service.query(Filter {
        client_id: Some(ClientId::Codex.into()),
        page: Some(1),
        ..Filter::default()
    });
    assert_eq!(page_one.total, 55);
    assert_eq!(page_one.page, 1);
    assert_eq!(page_one.items.len(), 50);
    let page_two = service.query(Filter {
        reason: Some(Reason::Network),
        page: Some(99),
        ..Filter::default()
    });
    assert_eq!(page_two.total, 28);
    assert_eq!(page_two.page, 1);
    assert_eq!(page_two.items.len(), 28);

    let server_errors = service.query(Filter {
        status_group: Some(crate::events::StatusGroup::ServerError),
        ..Filter::default()
    });
    assert_eq!(server_errors.total, 55);
}

#[test]
fn seven_day_retention_and_damaged_tail_keep_valid_records() {
    let temp = tempfile::tempdir().unwrap();
    let mut old = record("old-model", Reason::Network);
    old.first_at = now().saturating_sub(RETENTION + 1);
    old.last_at = old.first_at;
    let fresh = record("fresh-model", Reason::Network);
    let mut bytes = serde_json::to_vec(&old).unwrap();
    bytes.push(b'\n');
    bytes.extend(serde_json::to_vec(&fresh).unwrap());
    bytes.extend_from_slice(b"\n{damaged-tail\n");
    fs::write(temp.path().join("diagnostics.jsonl"), bytes).unwrap();
    let service = Service::new(temp.path());
    let page = service.query(Filter::default());
    assert_eq!(page.total, 1);
    assert_eq!(page.items[0].model.as_deref(), Some("fresh-model"));
    assert!(page
        .error
        .as_deref()
        .is_some_and(|message| message.contains("损坏记录")));
}

#[test]
fn damaged_large_files_report_corruption_without_a_size_limit() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("diagnostics.jsonl");
    fs::write(path, vec![b'x'; 5 * 1024 * 1024 + 1]).unwrap();
    let service = Service::new(temp.path());
    let page = service.query(Filter::default());
    assert_eq!(page.total, 0);
    assert!(page
        .error
        .as_deref()
        .is_some_and(|message| message.contains("损坏记录")));
}

#[tokio::test]
async fn write_failures_are_visible_through_subscription_and_query() {
    let temp = tempfile::tempdir().unwrap();
    let data_file = temp.path().join("data-file");
    fs::write(&data_file, b"fixture").unwrap();
    let service = Service::new(&data_file);
    let mut rx = service.subscribe();
    service.emit(record("fixture-model", Reason::Network));
    let change = next(&mut rx).await;
    assert!(change
        .error
        .as_deref()
        .is_some_and(|message| message.contains("写入失败")));
    assert!(service
        .query(Filter::default())
        .error
        .as_deref()
        .is_some_and(|message| message.contains("写入失败")));
}

#[tokio::test]
async fn a_write_failure_is_no_longer_reported_once_the_file_is_written_again() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("diagnostics.jsonl");
    let aside = temp.path().join("diagnostics-aside.jsonl");
    let service = Service::new(temp.path());
    let mut rx = service.subscribe();
    service.emit(record("fixture-before", Reason::Network));
    assert!(next(&mut rx).await.error.is_none());

    // A folder standing where the file was refuses the next row.
    fs::rename(&path, &aside).unwrap();
    fs::create_dir(&path).unwrap();
    service.emit(record("fixture-refused", Reason::Network));
    assert!(next(&mut rx)
        .await
        .error
        .as_deref()
        .is_some_and(|message| message.contains("写入失败")));
    fs::remove_dir(&path).unwrap();
    fs::rename(&aside, &path).unwrap();

    service.emit(record("fixture-after", Reason::Network));
    assert!(next(&mut rx).await.error.is_none());
    assert!(service.query(Filter::default()).error.is_none());
    let written = fs::read_to_string(&path).unwrap();
    for model in ["fixture-before", "fixture-refused", "fixture-after"] {
        assert!(written.contains(model), "{model} is missing from the file");
    }
}

#[test]
fn serialization_uses_the_public_camel_case_contract() {
    let value = serde_json::to_value(record("fixture-model", Reason::Network)).unwrap();
    assert!(value.get("firstAt").is_some());
    assert!(value.get("lastAt").is_some());
    assert!(value.get("clientId").is_some());
    assert!(value.get("providerId").is_some());
    assert!(value.get("notifiedAt").is_some());
    assert_eq!(
        value.get("errorCode").and_then(|v| v.as_str()),
        Some("NETWORK_ERROR")
    );
    assert!(value.get("first_at").is_none());
}

#[test]
fn record_ids_are_unique_for_distinct_events() {
    static SEED: AtomicU64 = AtomicU64::new(0);
    let a = record(
        &format!("fixture-{}", SEED.fetch_add(1, Ordering::Relaxed)),
        Reason::Network,
    );
    let b = record(
        &format!("fixture-{}", SEED.fetch_add(1, Ordering::Relaxed)),
        Reason::Network,
    );
    assert_ne!(a.id, b.id);
}

#[test]
fn sync_antigravity_logs_ingests_and_deduplicates_app_errors() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().join("home");
    let transcript_dir = home.join(".gemini/antigravity/brain/conv-1/.system_generated/logs");
    fs::create_dir_all(&transcript_dir).unwrap();
    fs::write(
        transcript_dir.join("transcript.jsonl"),
        concat!(
            r#"{"step_index":1,"source":"MODEL","type":"GENERIC","status":"ERROR","content":"Error: edit_file target not found"}"#, "\n",
            r#"{"type":"ERROR_MESSAGE","status":"DONE","model":"claude-opus-4-6","error":"stream was interrupted after 5m0s"}"#, "\n",
            r#"{"type":"ERROR_MESSAGE","status":"DONE","model":"claude-opus-4-6","error":"HTTP 401 unauthenticated token"}"#, "\n",
        ),
    )
    .unwrap();
    let log_dir = home.join("Library/Logs/Antigravity");
    fs::create_dir_all(&log_dir).unwrap();
    let mut large_log =
        "I0414 10:00:00.000000 123 main.go:1] normal info line padding\n".repeat(5200);
    let now_prefix = chrono::Local::now().format("%Y-%m-%d %H:%M:%S");
    large_log.push_str(&format!(
        "[{now_prefix}.401] [error] upstream connection reset by peer\n"
    ));
    large_log.push_str("[error] RESOURCE_EXHAUSTED: quota exceeded for project\n");
    assert!(large_log.len() > 256 * 1024);
    fs::write(log_dir.join("language_server.log"), large_log).unwrap();

    let service = Service::new(&temp.path().join("data"));
    service.sync_antigravity_logs(&home);
    service.sync_antigravity_logs(&home);

    let upstream_page = service.query(Filter {
        origin: Some(crate::events::Origin::Upstream),
        ..Filter::default()
    });
    assert_eq!(upstream_page.total, 0);

    let antigravity_filter = Filter {
        client_id: Some(crate::events::JournalClient::External(
            crate::events::ExternalClient::Antigravity,
        )),
        origin: Some(crate::events::Origin::Antigravity),
        ..Filter::default()
    };
    let page = service.query(antigravity_filter);
    assert_eq!(page.total, 4);
    assert!(page
        .items
        .iter()
        .any(|r| r.reason == Reason::RequestInterrupted));
    assert_eq!(
        page.items
            .iter()
            .filter(|r| r.reason == Reason::Authentication)
            .count(),
        1,
        "timestamp .401 must not be misclassified as 401 Authentication"
    );
    assert!(page
        .items
        .iter()
        .any(|r| r.reason == Reason::UpstreamService));
    assert!(page.items.iter().any(|r| r.reason == Reason::RateLimit));
}

#[test]
fn sync_claude_logs_reads_api_errors_from_nested_session_files_once() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().join("claude-home");
    let project = home.join("projects/fixture-project");
    let nested = project.join("fixture-session/subagents");
    fs::create_dir_all(&nested).unwrap();
    let at = chrono::Utc::now().to_rfc3339();
    let error = |uuid: &str, extra: &str| {
        format!(
            r#"{{"type":"assistant","isApiErrorMessage":true,"uuid":"{uuid}","sessionId":"fixture-session","timestamp":"{at}","message":{{"model":"<synthetic>","content":[{{"type":"text","text":"API Error: fixture"}}]}}{extra}}}"#
        )
    };
    fs::write(
        project.join("fixture-session.jsonl"),
        [
            r#"{"type":"user","message":{"content":"mentions \"isApiErrorMessage\":true in text"}}"#.to_owned(),
            r#"{"type":"assistant","message":{"id":"msg_fixture","usage":{"output_tokens":1}}}"#.to_owned(),
            error("uuid-1", r#","error":"rate_limit","apiErrorStatus":429"#),
            "{ not json \"isApiErrorMessage\":true".to_owned(),
            String::new(),
        ]
        .join("\n"),
    )
    .unwrap();
    fs::write(
        nested.join("agent-fixture.jsonl"),
        error(
            "uuid-2",
            r#","error":"server_error","apiError":"connection_failed""#,
        ) + "\n",
    )
    .unwrap();
    fs::write(project.join("notes.txt"), error("uuid-3", "") + "\n").unwrap();

    let service = Service::new(&temp.path().join("data"));
    service.sync_claude_logs(&home);
    service.sync_claude_logs(&home);

    let page = service.query(Filter {
        origin: Some(crate::events::Origin::ClaudeCode),
        ..Filter::default()
    });
    assert_eq!(page.total, 2);
    assert!(page.items.iter().any(|r| r.reason == Reason::RateLimit));
    assert!(page.items.iter().any(|r| r.reason == Reason::Network));
    // They stay out of the gateway's own views and of the Claude gateway client.
    for origin in [
        crate::events::Origin::Upstream,
        crate::events::Origin::Gateway,
        crate::events::Origin::Antigravity,
    ] {
        let other = service.query(Filter {
            origin: Some(origin),
            ..Filter::default()
        });
        assert_eq!(other.total, 0);
    }
    let gateway_client = service.query(Filter {
        client_id: Some(ClientId::Claude.into()),
        ..Filter::default()
    });
    assert_eq!(gateway_client.total, 0);

    // A line appended later is picked up without re-reading the old ones.
    let mut file = fs::OpenOptions::new()
        .append(true)
        .open(nested.join("agent-fixture.jsonl"))
        .unwrap();
    use std::io::Write;
    writeln!(
        file,
        "{}",
        error("uuid-4", r#","error":"rate_limit","apiErrorStatus":429"#)
    )
    .unwrap();
    drop(file);
    service.sync_claude_logs(&home);
    let page = service.query(Filter {
        origin: Some(crate::events::Origin::ClaudeCode),
        ..Filter::default()
    });
    assert_eq!(page.total, 3);
}

#[test]
fn claude_log_scan_covers_all_recent_sessions_and_keeps_incremental_cursors() {
    use std::{
        io::Write,
        time::{Duration, SystemTime},
    };
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("claude");
    let project = home.join("projects/fixture");
    fs::create_dir_all(&project).unwrap();
    let recent = chrono::Utc::now().to_rfc3339();
    let old = (chrono::Utc::now() - chrono::Duration::days(8)).to_rfc3339();
    let line = |id: usize, at: &str| {
        serde_json::json!({
        "type":"assistant", "isApiErrorMessage":true,"uuid":format!("fixture-{id}"),
        "sessionId":"fixture", "timestamp":at, "apiErrorStatus":429,
        "error":"rate_limit", "message":{"content":[{"type":"text","text":"API Error: fixture"}]}
    }).to_string() + "\n"
    };
    for i in 0..64 {
        fs::write(project.join(format!("{i}.jsonl")), line(i, &recent)).unwrap();
    }
    fs::write(project.join("old-event.jsonl"), line(64, &old)).unwrap();
    let stale = project.join("old-file.jsonl");
    fs::write(&stale, line(65, &recent)).unwrap();
    fs::File::options()
        .write(true)
        .open(&stale)
        .unwrap()
        .set_modified(SystemTime::now() - Duration::from_secs(8 * 86400))
        .unwrap();
    let service = Service::new(&dir.path().join("data"));
    let filter = || Filter {
        origin: Some(crate::events::Origin::ClaudeCode),
        ..Filter::default()
    };
    service.sync_claude_logs(&home);
    assert_eq!(service.query(filter()).total, 64);
    service.sync_claude_logs(&home);
    assert_eq!(service.query(filter()).total, 64);
    let path = project.join("0.jsonl");
    fs::OpenOptions::new()
        .append(true)
        .open(&path)
        .unwrap()
        .write_all(line(66, &recent).as_bytes())
        .unwrap();
    service.sync_claude_logs(&home);
    assert_eq!(service.query(filter()).total, 65);
    service.sync_claude_logs(&home);
    assert_eq!(service.query(filter()).total, 65);
}

#[test]
fn antigravity_reads_all_recent_files_above_former_caps_without_duplicates() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let logs = home.join(".gemini/antigravity/logs");
    fs::create_dir_all(&logs).unwrap();
    let at = chrono::Utc::now().to_rfc3339();
    for i in 0..55 {
        let dir = home.join(format!(
            ".gemini/antigravity/brain/fixture-{i}/.system_generated/logs"
        ));
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("transcript.jsonl"), format!("{}\n",serde_json::json!({"type":"ERROR_MESSAGE","errorMessage":"fixture 503","step_index":0,"created_at":at}))).unwrap();
    }
    for i in 0..30 {
        fs::write(
            logs.join(format!("fixture-{i}.log")),
            "[ERROR] 503 fixture\n",
        )
        .unwrap();
    }
    let service = Service::new(&tmp.path().join("data"));
    service.sync_antigravity_logs(&home);
    assert_eq!(service.query(Filter::default()).total, 85);
    service.sync_antigravity_logs(&home);
    assert_eq!(service.query(Filter::default()).total, 85);
}

/// A pi home whose sessions are in one file, `relay` asked directly and
/// `vela-claude` through Vela, and that file.
fn pi_home(root: &std::path::Path) -> (std::path::PathBuf, std::path::PathBuf) {
    let home = root.join("pi");
    let dir = home.join("sessions/--fixture-cwd--");
    fs::create_dir_all(&dir).unwrap();
    let vela = format!(
        "http://127.0.0.1:{}/v1",
        crate::gateway::DEFAULT_SHARED_PORT
    );
    fs::write(
        home.join("models.json"),
        serde_json::json!({"providers": {
            "relay": {"baseUrl": "https://relay.example.invalid/v1"},
            "vela-claude": {"baseUrl": vela},
        }})
        .to_string(),
    )
    .unwrap();
    let session = dir.join("2026-12-12T00-00-00-000Z_fixture.jsonl");
    fs::write(
        &session,
        format!(
            "{}\n",
            serde_json::json!({"type": "session", "version": 3, "id": "fixture-session",
                               "timestamp": chrono::Utc::now().to_rfc3339(), "cwd": "/fixture/cwd"})
        ),
    )
    .unwrap();
    (home, session)
}
/// pi's answer of entry `id` under `parent` from `provider`, ending as
/// `stop` says, with `error` as its message where it failed.
fn pi_answer(id: &str, parent: &str, provider: &str, stop: &str, error: Option<&str>) -> String {
    let at = chrono::Utc::now();
    let mut message = serde_json::json!({
        "role": "assistant", "content": [], "api": "openai-completions",
        "provider": provider, "model": "fixture-model",
        "usage": {"input": 0, "output": 0, "cacheRead": 0, "cacheWrite": 0, "totalTokens": 0},
        "stopReason": stop, "timestamp": at.timestamp_millis(),
    });
    if let Some(error) = error {
        message["errorMessage"] = error.into();
    }
    format!(
        "{}\n",
        serde_json::json!({"type": "message", "id": id, "parentId": parent,
                           "timestamp": at.to_rfc3339(), "message": message})
    )
}
fn pi_omit(id: &str, target: &str) -> String {
    format!(
        "{}\n",
        serde_json::json!({"type": "context_edit", "id": id, "parentId": target,
                           "timestamp": chrono::Utc::now().to_rfc3339(),
                           "targetId": target, "replacement": null})
    )
}
fn append(path: &std::path::Path, text: &str) {
    use std::io::Write;
    fs::OpenOptions::new()
        .append(true)
        .open(path)
        .unwrap()
        .write_all(text.as_bytes())
        .unwrap();
}
fn pi_rows(service: &Service) -> Vec<crate::events::ClassifiedRecord> {
    service
        .query(Filter {
            origin: Some(crate::events::Origin::Pi),
            ..Filter::default()
        })
        .items
}

#[test]
fn pi_session_errors_are_classified_with_their_provider_and_route() {
    use crate::events::{ErrorBasis, ExternalClient, JournalClient, Level};
    let temp = tempfile::tempdir().unwrap();
    let (home, session) = pi_home(temp.path());
    append(
        &session,
        &[
            pi_answer(
                "e1",
                "u0",
                "relay",
                "error",
                Some(r#"503: {"error":{"code":503,"message":"fixture","status":"UNAVAILABLE"}}"#),
            ),
            pi_answer(
                "e2",
                "e1",
                "google-ai-ultra",
                "error",
                Some("429 You've reached your monthly Google AI Ultra allowance in third-party apps. Resets in 12d 4h."),
            ),
            pi_answer(
                "e3",
                "e2",
                "vela-claude",
                "error",
                Some("fetch failed: other side closed (UND_ERR_SOCKET)"),
            ),
            pi_answer(
                "e4",
                "e3",
                "relay-limited",
                "error",
                Some("429 Too Many Requests"),
            ),
            // Neither a request the user stopped nor an answer is an error.
            pi_answer("x4", "e3", "relay", "aborted", Some("Operation aborted")),
            pi_answer("a5", "x4", "relay", "stop", None),
        ]
        .concat(),
    );
    let service = Service::new(&temp.path().join("data"));
    service.sync_pi_logs(&home);
    let rows = pi_rows(&service);
    assert_eq!(rows.len(), 4);
    let by = |provider: &str| {
        rows.iter()
            .find(|r| r.details.pi.as_ref().unwrap().provider == provider)
            .unwrap()
    };
    let relay = by("relay");
    assert_eq!(
        relay.client_id,
        Some(JournalClient::External(ExternalClient::Pi))
    );
    assert_eq!(relay.status, Some(503));
    assert_eq!(relay.reason, Reason::UpstreamService);
    assert_eq!(relay.action, Action::Returned);
    assert_eq!(relay.model.as_deref(), Some("fixture-model"));
    assert!(!relay.details.pi.as_ref().unwrap().through_vela);
    let ultra = by("google-ai-ultra");
    assert_eq!(ultra.status, Some(429));
    // As the gateway tells a used-up allowance.
    assert_eq!(ultra.details.error_basis, Some(ErrorBasis::QuotaExhausted));
    assert_eq!(ultra.reason, Reason::UpstreamService);
    assert_eq!(ultra.level, Level::Error);
    // A limit that passes is one.
    let limited = by("relay-limited");
    assert_eq!(limited.reason, Reason::RateLimit);
    assert_eq!(limited.level, Level::Warning);
    let linked = by("vela-claude");
    assert_eq!(linked.status, None);
    assert_eq!(linked.reason, Reason::Network);
    let route = linked.details.pi.as_ref().unwrap();
    assert!(route.through_vela);
    assert_eq!(route.linked, Some(ClientId::Claude));
    // The tab of another source does not list them.
    let claude = service.query(Filter {
        origin: Some(crate::events::Origin::ClaudeCode),
        ..Filter::default()
    });
    assert_eq!(claude.total, 0);
    // Reading again adds nothing.
    let again = Service::new(&temp.path().join("data"));
    again.sync_pi_logs(&home);
    assert_eq!(pi_rows(&again).len(), 4);
}

#[test]
fn a_pi_error_is_told_tried_again_only_once_the_try_is_seen() {
    let temp = tempfile::tempdir().unwrap();
    let (home, session) = pi_home(temp.path());
    let service = Service::new(&temp.path().join("data"));
    // The failure, the entry that leaves it out and the try's answer, each
    // read by a sync of its own.
    append(
        &session,
        &pi_answer(
            "e1",
            "u0",
            "relay",
            "error",
            Some("503 fixture unavailable"),
        ),
    );
    service.sync_pi_logs(&home);
    assert_eq!(pi_rows(&service)[0].action, Action::Returned);
    append(&session, &pi_omit("c1", "e1"));
    service.sync_pi_logs(&home);
    // pi may still be waiting, or have been stopped while it waited.
    assert_eq!(pi_rows(&service)[0].action, Action::Returned);
    append(&session, &pi_answer("a2", "c1", "relay", "stop", None));
    service.sync_pi_logs(&home);
    let rows = pi_rows(&service);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].action, Action::RetryingSame);
    // Kept so when read again.
    let again = Service::new(&temp.path().join("data"));
    again.sync_pi_logs(&home);
    assert_eq!(pi_rows(&again)[0].action, Action::RetryingSame);

    // A failure left out but answered by a request after another is no try.
    append(
        &session,
        &[
            pi_answer("e3", "a2", "relay", "error", Some("429 Too Many Requests")),
            pi_omit("c3", "e3"),
            pi_answer("a4", "e3", "relay", "stop", None),
            // Read with its try in one sync.
            pi_answer("e5", "a4", "relay", "error", Some("500 fixture")),
            pi_omit("c5", "e5"),
            pi_answer("a6", "c5", "relay", "stop", None),
        ]
        .concat(),
    );
    again.sync_pi_logs(&home);
    let rows = pi_rows(&again);
    let action = |status| {
        rows.iter()
            .find(|r| r.status == Some(status))
            .unwrap()
            .action
    };
    assert_eq!(action(429), Action::Returned);
    assert_eq!(action(500), Action::RetryingSame);
}

/// Waits until what `service` was given to write is written: a row given
/// to it after is written after.
async fn written(service: &Service) {
    let mut changes = service.subscribe();
    service.emit(record("fixture-barrier", Reason::Network));
    changes.recv().await.unwrap();
}

#[tokio::test]
async fn a_try_read_once_vela_starts_again_tells_the_failure_kept_before() {
    let temp = tempfile::tempdir().unwrap();
    let (home, session) = pi_home(temp.path());
    let data = temp.path().join("data");
    append(
        &session,
        &pi_answer(
            "e1",
            "u0",
            "relay",
            "error",
            Some("503 fixture unavailable"),
        ),
    );
    let service = Service::new(&data);
    service.sync_pi_logs(&home);
    assert_eq!(pi_rows(&service)[0].action, Action::Returned);
    written(&service).await;
    drop(service);
    // pi tries it again while Vela is not running.
    append(
        &session,
        &[
            pi_omit("c1", "e1"),
            pi_answer("a2", "c1", "relay", "stop", None),
        ]
        .concat(),
    );
    let restored = Service::new(&data);
    assert_eq!(pi_rows(&restored)[0].action, Action::Returned);
    // The first scan reads the failure again with its try.
    restored.sync_pi_logs(&home);
    let rows = pi_rows(&restored);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].action, Action::RetryingSame);
    written(&restored).await;
    drop(restored);
    let again = Service::new(&data);
    assert_eq!(pi_rows(&again)[0].action, Action::RetryingSame);
}

#[tokio::test]
async fn cleared_pi_errors_are_not_read_again() {
    let temp = tempfile::tempdir().unwrap();
    let (home, session) = pi_home(temp.path());
    append(
        &session,
        &pi_answer("e1", "u0", "relay", "error", Some("503 fixture old")),
    );
    let data = temp.path().join("data");
    let service = Service::new(&data);
    service.sync_pi_logs(&home);
    assert_eq!(pi_rows(&service).len(), 1);
    service
        .clear(ClearSources {
            pi_home: Some(home.clone()),
            ..ClearSources::default()
        })
        .await
        .unwrap();
    service.sync_pi_logs(&home);
    assert!(pi_rows(&service).is_empty());
    drop(service);
    let restored = Service::new(&data);
    restored.sync_pi_logs(&home);
    assert!(pi_rows(&restored).is_empty());
    append(
        &session,
        &pi_answer("e2", "e1", "relay", "error", Some("503 fixture new")),
    );
    restored.sync_pi_logs(&home);
    let rows = pi_rows(&restored);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].details.message.as_deref(), Some("503 fixture new"));
}
