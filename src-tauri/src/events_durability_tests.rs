use super::{Action, ClearSources, Filter, Journal, Reason, Record, Service};
use crate::gateway::ClientId;
use parking_lot::Mutex;
use std::sync::{mpsc, Arc};
use tokio::sync::broadcast;

const PROVIDER: &str = "00000000-0000-0000-0000-000000000001";
const MODEL: &str = "fixture-model";
const QUEUE_FULL: &str = "日志队列已满，部分事件未记录";

#[tokio::test]
async fn raw_appends_and_merges_preserve_index_and_full_attachments_after_restart() {
    let dir = tempfile::tempdir().unwrap();
    let service = Service::new(dir.path());
    let mut changes = service.subscribe();
    let body = "fixture error ".repeat(100);
    let mut records = Vec::new();
    for n in 0..3 {
        let mut record = Record::new(
            Some(ClientId::Codex),
            Some(PROVIDER),
            Some(&format!("fixture-{n}")),
            Reason::ProtocolError,
            Action::Returned,
            Some(502),
            None,
        );
        record.details.message = Some(body.clone());
        record.details.raw = Some(Arc::new(crate::event_raw::Raw::bytes(
            body.as_bytes(),
            vec![],
            None,
        )));
        service.emit(record.clone());
        assert!(changes.recv().await.unwrap().error.is_none());
        records.push(record);
    }
    let mut repeated = records[1].clone();
    repeated.id = uuid::Uuid::new_v4().to_string();
    service.emit(repeated);
    let merged = changes.recv().await.unwrap();
    assert!(merged.error.is_none());
    assert_eq!(merged.record.unwrap().count, 2);
    drop(service);
    let reopened = Service::new(dir.path());
    assert_eq!(reopened.query(Filter::default()).total, 3);
    for (n, record) in records.iter().enumerate() {
        let saved = reopened.detail(&record.id).unwrap();
        assert_eq!(saved.count, if n == 1 { 2 } else { 1 });
        assert_eq!(saved.details.message.as_ref().unwrap().chars().count(), 512);
        assert_eq!(reopened.raw(&record.id).unwrap().unwrap().body, body);
    }
}

#[tokio::test]
async fn clear_write_failure_restores_rows_aliases_and_stable_page_order() {
    let dir = tempfile::tempdir().unwrap();
    let service = Service::new(dir.path());
    let mut events = service.subscribe();
    for n in 0..55 {
        let mut record = Record::new(
            Some(ClientId::Codex),
            Some(PROVIDER),
            Some(&format!("fixture-{n}")),
            Reason::ProtocolError,
            Action::Returned,
            Some(502),
            Some(1),
        );
        record.first_at = super::now();
        record.last_at = record.first_at;
        record.details.raw = Some(Arc::new(crate::event_raw::Raw::bytes(
            b"fixture complete error",
            vec![],
            None,
        )));
        service.emit(record);
        events.recv().await.unwrap();
    }
    let before = service.query(Filter::default());
    assert_eq!(before.total, 55);
    let ids: Vec<_> = before.items.iter().map(|r| r.id.clone()).collect();
    let path = dir.path().join("diagnostics.jsonl");
    std::fs::remove_file(&path).unwrap();
    std::fs::create_dir(&path).unwrap();
    assert!(service.clear(ClearSources::default()).await.is_err());
    let restored = service.query(Filter::default());
    assert_eq!(restored.total, 55);
    assert_eq!(
        restored
            .items
            .iter()
            .map(|r| r.id.clone())
            .collect::<Vec<_>>(),
        ids
    );
    assert!(restored.error.is_some());
    for id in &ids {
        assert_eq!(
            service.raw(id).unwrap().unwrap().body,
            "fixture complete error"
        );
    }
    std::fs::remove_dir(&path).unwrap();
    service.clear(ClearSources::default()).await.unwrap();
    assert_eq!(service.query(Filter::default()).total, 0);
    assert_eq!(
        crate::event_raw::stored(&dir.path().join("diagnostic-errors.sqlite")),
        0
    );
}

#[tokio::test]
async fn raw_write_failure_is_visible_and_restart_prunes_expired_attachments() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("diagnostic-errors.sqlite");
    std::fs::write(&path, b"fixture blocker").unwrap();
    let service = Service::new(dir.path());
    let mut changes = service.subscribe();
    let mut record = Record::new(
        Some(ClientId::Codex),
        Some(PROVIDER),
        Some(MODEL),
        Reason::Capacity,
        Action::Waiting,
        Some(200),
        Some(1),
    );
    record.details.raw = Some(Arc::new(crate::event_raw::Raw::bytes(
        b"fixture error",
        vec![],
        None,
    )));
    let id = record.id.clone();
    service.emit(record.clone());
    let change = changes.recv().await.unwrap();
    assert!(change.error.unwrap().contains("原文保存失败"));
    assert!(service
        .detail(&id)
        .unwrap()
        .details
        .raw_error
        .as_ref()
        .unwrap()
        .incomplete
        .is_some());
    assert!(service.raw(&id).is_err());
    drop(service);

    std::fs::remove_file(&path).unwrap();
    let raw = record.details.raw.take().unwrap();
    raw.save(&path, &id).unwrap();
    record.details.raw_error = Some(raw.reference(&id));
    record.last_at = super::now() - super::RETENTION - 1;
    record.first_at = record.last_at;
    std::fs::write(
        dir.path().join("diagnostics.jsonl"),
        serde_json::to_vec(&record).unwrap(),
    )
    .unwrap();
    let service = Service::new(dir.path());
    let mut changes = service.subscribe();
    // A queued write observes completion of startup retention without sleeps.
    service.emit(Record::new(
        None,
        None,
        None,
        Reason::Network,
        Action::Returned,
        None,
        None,
    ));
    changes.recv().await.unwrap();
    assert_eq!(crate::event_raw::stored(&path), 0);
    assert!(service.detail(&id).is_none());
}

#[tokio::test]
async fn errors_kept_as_files_are_read_from_the_store_after_an_upgrade() {
    let dir = tempfile::tempdir().unwrap();
    let files = dir.path().join("diagnostic-errors");
    std::fs::create_dir(&files).unwrap();
    let mut lines = String::new();
    let mut ids = Vec::new();
    for (body, age) in [
        ("fixture current error", 0),
        ("fixture expired error", super::RETENTION + 1),
    ] {
        let mut record = Record::new(
            Some(ClientId::Codex),
            Some(PROVIDER),
            Some(body),
            Reason::ProtocolError,
            Action::Returned,
            Some(502),
            None,
        );
        record.last_at = super::now() - age;
        record.first_at = record.last_at;
        let raw = crate::event_raw::Raw::bytes(body.as_bytes(), vec![], None);
        record.details.raw_error = Some(raw.reference(&record.id));
        std::fs::write(
            files.join(format!("{}.error", record.id)),
            format!("{{\"headers\":[],\"event\":null,\"incomplete\":null}}\n{body}"),
        )
        .unwrap();
        lines.push_str(&serde_json::to_string(&record).unwrap());
        lines.push('\n');
        ids.push(record.id);
    }
    std::fs::write(dir.path().join("diagnostics.jsonl"), lines).unwrap();
    let service = Service::new(dir.path());
    let mut changes = service.subscribe();
    // A queued write observes completion of the startup work without sleeps.
    service.emit(Record::new(
        None,
        None,
        None,
        Reason::Network,
        Action::Returned,
        None,
        None,
    ));
    assert!(changes.recv().await.unwrap().error.is_none());
    assert_eq!(
        service.raw(&ids[0]).unwrap().unwrap().body,
        "fixture current error"
    );
    assert!(service.detail(&ids[1]).is_none());
    assert_eq!(
        crate::event_raw::stored(&dir.path().join("diagnostic-errors.sqlite")),
        1
    );
    assert!(!files.exists());
}

#[test]
fn emit_checked_returns_false_and_reports_a_full_bounded_queue() {
    let (sender, _receiver) = mpsc::sync_channel(1);
    let (events, mut changes) = broadcast::channel(8);
    let service = Service {
        sender,
        journal: Arc::new(Mutex::new(Journal::default())),
        events,
        raw_store: Arc::new(std::env::temp_dir().join("unused-event-fixture")),
        file_cursors: Default::default(),
        data: Default::default(),
        pi_retries: Default::default(),
    };

    let accepted = Record::new(
        Some(ClientId::Codex),
        Some(PROVIDER),
        Some(MODEL),
        Reason::ProtocolError,
        Action::Returned,
        Some(502),
        Some(1),
    );
    assert!(service.emit_checked(accepted));

    let rejected = Record::new(
        Some(ClientId::Codex),
        Some(PROVIDER),
        Some(MODEL),
        Reason::ProtocolError,
        Action::Returned,
        Some(502),
        Some(2),
    );
    assert!(!service.emit_checked(rejected));

    let change = changes
        .try_recv()
        .expect("queue rejection should immediately publish a diagnostic error");
    assert!(change.record.is_none());
    assert_eq!(change.error.as_deref(), Some(QUEUE_FULL));
    assert!(!change.notify);

    let page = service.query(Filter::default());
    assert_eq!(page.error.as_deref(), Some(QUEUE_FULL));
    assert_eq!(
        page.total, 0,
        "the worker was intentionally held off the queue"
    );
}

#[tokio::test]
async fn burst_preserves_each_change_merge_notification_and_clear_barrier() {
    let dir = tempfile::tempdir().unwrap();
    let service = Service::new(dir.path());
    let mut changes = service.subscribe();
    let mut records = Vec::new();
    let (tx, done) = tokio::sync::oneshot::channel();
    {
        // Hold the published snapshot until the complete burst is queued.
        let _snapshot = service.journal.lock();
        for n in 0..70 {
            let record = Record::new(
                Some(ClientId::Codex),
                Some(PROVIDER),
                Some(&format!("burst-{n}")),
                Reason::CircuitOpen,
                Action::Returned,
                Some(503),
                None,
            );
            service
                .sender
                .send(super::Job::Append(Box::new(record.clone())))
                .unwrap();
            records.push(record);
        }
        let mut duplicate = records[69].clone();
        duplicate.id = uuid::Uuid::new_v4().to_string();
        service
            .sender
            .send(super::Job::Append(Box::new(duplicate)))
            .unwrap();
        service
            .sender
            .send(super::Job::NotificationAccepted(records[69].id.clone()))
            .unwrap();
        service
            .sender
            .send(super::Job::Clear(Default::default(), tx))
            .unwrap();
        let last = Record::new(
            None,
            None,
            Some("after-clear"),
            Reason::ProtocolError,
            Action::Returned,
            Some(502),
            None,
        );
        service
            .sender
            .send(super::Job::Append(Box::new(last)))
            .unwrap();
    }
    for record in &records {
        let change = changes.recv().await.unwrap();
        assert_eq!(change.record.unwrap().id, record.id);
        assert!(change.notify);
    }
    let merged = changes.recv().await.unwrap().record.unwrap();
    assert_eq!(merged.id, records[69].id);
    assert_eq!(merged.count, 2);
    let accepted = changes.recv().await.unwrap();
    assert!(!accepted.notify);
    assert!(accepted.record.unwrap().notified_at > 0);
    assert!(changes.recv().await.unwrap().record.is_none());
    done.await.unwrap().unwrap();
    let last = changes.recv().await.unwrap().record.unwrap();
    assert_eq!(last.model.as_deref(), Some("after-clear"));
    assert_eq!(service.query(Filter::default()).total, 1);
    assert!(service.journal.lock().aliases.is_empty());
    let restored = Service::new(dir.path());
    assert_eq!(restored.query(Filter::default()).items[0].id, last.id);
    restored.clear(ClearSources::default()).await.unwrap();
}

#[tokio::test]
async fn duplicate_errors_merge_before_attachment_io_and_distinct_bodies_remain_complete() {
    let dir = tempfile::tempdir().unwrap();
    let service = Service::new(dir.path());
    let mut changes = service.subscribe();
    let make = |body: &[u8]| {
        let mut record = Record::new(
            Some(ClientId::Codex),
            Some(PROVIDER),
            Some(MODEL),
            Reason::Capacity,
            Action::Waiting,
            Some(200),
            Some(1),
        );
        record.details.raw = Some(Arc::new(crate::event_raw::Raw::bytes(body, vec![], None)));
        record
    };
    let first = make(b"fixture first complete error");
    let first_id = first.id.clone();
    service.emit(first);
    assert!(changes.recv().await.unwrap().error.is_none());
    let path = dir.path().join("diagnostic-errors.sqlite");
    let retained = dir.path().join("retained-errors");
    std::fs::rename(&path, &retained).unwrap();
    std::fs::write(&path, b"fixture write blocker").unwrap();
    service.emit(make(b"fixture first complete error"));
    let change = changes.recv().await.unwrap();
    assert!(
        change.error.is_none(),
        "a duplicate must not write a new attachment"
    );
    let merged = change.record.unwrap();
    assert_eq!(merged.id, first_id);
    assert_eq!(merged.count, 2);
    std::fs::remove_file(&path).unwrap();
    std::fs::rename(&retained, &path).unwrap();
    let second = make(b"fixture second complete error");
    let second_id = second.id.clone();
    service.emit(second);
    assert!(changes.recv().await.unwrap().error.is_none());
    assert_eq!(service.query(Filter::default()).total, 2);
    assert_eq!(crate::event_raw::stored(&path), 2);
    assert_eq!(
        service.raw(&first_id).unwrap().unwrap().body,
        "fixture first complete error"
    );
    assert_eq!(
        service.raw(&second_id).unwrap().unwrap().body,
        "fixture second complete error"
    );
}

#[tokio::test]
async fn an_error_answered_again_is_one_row_though_its_headers_tell_each_answer_apart() {
    let dir = tempfile::tempdir().unwrap();
    let service = Service::new(dir.path());
    let mut changes = service.subscribe();
    let make = |headers: &[(&str, &str)]| {
        let mut record = Record::new(
            Some(ClientId::Codex),
            Some(PROVIDER),
            Some(MODEL),
            Reason::RateLimit,
            Action::Waiting,
            Some(429),
            None,
        );
        let headers = headers
            .iter()
            .map(|(name, value)| crate::event_raw::Header {
                name: (*name).into(),
                value: (*value).into(),
                base64: false,
            })
            .collect();
        record.details.raw = Some(Arc::new(crate::event_raw::Raw::bytes(
            b"fixture error",
            headers,
            None,
        )));
        record
    };
    let answered = |at: &str, id: &str, left: &str, reached: &str| {
        make(&[
            ("content-type", "application/json"),
            ("date", at),
            ("x-request-id", id),
            ("cf-ray", id),
            ("set-cookie", id),
            ("anthropic-ratelimit-unified-5h-reset", left),
            ("x-ratelimit-remaining-requests", left),
            ("x-codex-primary-used-percent", left),
            ("x-codex-rate-limit-reached-type", reached),
        ])
    };
    let first = answered("fixture first", "fixture-1", "10", "rate_limit_reached");
    let first_id = first.id.clone();
    service.emit(first);
    assert!(changes.recv().await.unwrap().error.is_none());
    service.emit(answered(
        "fixture second",
        "fixture-2",
        "9",
        "rate_limit_reached",
    ));
    let merged = changes.recv().await.unwrap().record.unwrap();
    assert_eq!((merged.id.as_str(), merged.count), (first_id.as_str(), 2));
    // What the row shows is the first answer, with every header it came with.
    let shown = service.raw(&first_id).unwrap().unwrap().headers;
    assert_eq!(shown.len(), 9);
    assert_eq!(shown[1].value, "fixture first");

    // A header that says what was refused still tells two failures apart.
    let other = answered(
        "fixture third",
        "fixture-3",
        "9",
        "workspace_owner_credits_depleted",
    );
    let other_id = other.id.clone();
    service.emit(other);
    let apart = changes.recv().await.unwrap().record.unwrap();
    assert_eq!((apart.id, apart.count), (other_id, 1));
}

#[cfg(unix)]
use crate::event_raw::has_open_fd;

fn assert_store_closed_and_remove(raw_path: &std::path::Path, moved_path: &std::path::Path) {
    #[cfg(unix)]
    assert!(
        !has_open_fd(raw_path),
        "raw store still has an open file descriptor: {}",
        raw_path.display()
    );
    std::fs::rename(raw_path, moved_path).unwrap();
    std::fs::remove_file(moved_path).unwrap();
}

#[tokio::test]
async fn worker_closes_raw_store_after_startup_append_prune_and_clear() {
    let dir = tempfile::tempdir().unwrap();
    let raw_path = dir.path().join("diagnostic-errors.sqlite");
    let moved_path = dir.path().join("diagnostic-errors-moved.sqlite");
    let make = |model: &str, body: &[u8]| {
        let mut record = Record::new(
            Some(ClientId::Codex),
            Some(PROVIDER),
            Some(model),
            Reason::ProtocolError,
            Action::Returned,
            Some(502),
            Some(1),
        );
        record.details.raw = Some(Arc::new(crate::event_raw::Raw::bytes(body, vec![], None)));
        record
    };

    let mut kept = make("fixture-startup-kept", b"fixture kept");
    let kept_raw = kept.details.raw.take().unwrap();
    kept_raw.save(&raw_path, &kept.id).unwrap();
    crate::event_raw::Raw::bytes(b"fixture orphan", vec![], None)
        .save(&raw_path, "startup-orphan")
        .unwrap();
    #[cfg(unix)]
    {
        let probe = std::fs::File::open(&raw_path).unwrap();
        assert!(has_open_fd(&raw_path));
        drop(probe);
        assert!(!has_open_fd(&raw_path));
    }
    kept.details.raw_error = Some(kept_raw.reference(&kept.id));
    std::fs::write(
        dir.path().join("diagnostics.jsonl"),
        format!("{}\n", serde_json::to_string(&kept).unwrap()),
    )
    .unwrap();
    // Forces `adopt` to report an error right after startup retention completes.
    let legacy_blocker = dir.path().join("diagnostic-errors");
    std::fs::write(&legacy_blocker, b"not-a-directory").unwrap();

    let service = Service::new(dir.path());
    let mut changes = service.subscribe();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while service.journal.lock().error.is_none() {
        assert!(
            std::time::Instant::now() < deadline,
            "timed out waiting for startup retention"
        );
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    }
    #[cfg(unix)]
    assert!(!has_open_fd(&raw_path));
    assert_eq!(crate::event_raw::stored(&raw_path), 1);
    std::fs::remove_file(&legacy_blocker).unwrap();
    service.journal.lock().error = None;

    // 1. Startup retention closed `raw_writer`: renaming/unlinking and emitting recreates the store.
    assert_store_closed_and_remove(&raw_path, &moved_path);
    let after_startup = make("fixture-after-startup", b"fixture after startup");
    let after_startup_id = after_startup.id.clone();
    service.emit(after_startup);
    assert!(changes.recv().await.unwrap().error.is_none());
    #[cfg(unix)]
    assert!(!has_open_fd(&raw_path));
    assert!(raw_path.is_file());
    assert_eq!(
        service.raw(&after_startup_id).unwrap().unwrap().body,
        "fixture after startup"
    );

    // 2. Multi-record `Append` batch closed `raw_writer` before publishing the first `Change`.
    assert_store_closed_and_remove(&raw_path, &moved_path);
    let batch_first = make("fixture-batch-1", b"fixture batch 1");
    let batch_first_id = batch_first.id.clone();
    let batch_second = make("fixture-batch-2", b"fixture batch 2");
    let batch_second_id = batch_second.id.clone();
    {
        let _hold = service.journal.lock();
        service.emit(batch_first);
        service.emit(batch_second);
    }
    assert!(changes.recv().await.unwrap().error.is_none());
    #[cfg(unix)]
    assert!(!has_open_fd(&raw_path));
    assert!(changes.recv().await.unwrap().error.is_none());
    assert!(raw_path.is_file());
    assert_eq!(
        service.raw(&batch_first_id).unwrap().unwrap().body,
        "fixture batch 1"
    );
    assert_eq!(
        service.raw(&batch_second_id).unwrap().unwrap().body,
        "fixture batch 2"
    );

    // 3. `Append` batch with eviction rewrite (`save` + incremental `delete_ids`) closed `raw_writer` before `Change`.
    crate::event_raw::Raw::bytes(b"fixture rewrite orphan", vec![], None)
        .save(&raw_path, "rewrite-orphan")
        .unwrap();
    {
        let mut journal = service.journal.lock();
        let expired = super::now() - super::RETENTION - super::EXPIRY_BATCH - 1;
        for row in &mut journal.records {
            if row.id == batch_first_id {
                let r = Arc::make_mut(row);
                r.first_at = expired;
                r.last_at = expired;
            }
        }
    }
    let after_evict = make("fixture-after-evict", b"fixture after evict");
    let after_evict_id = after_evict.id.clone();
    service.emit(after_evict);
    assert!(changes.recv().await.unwrap().error.is_none());
    #[cfg(unix)]
    assert!(!has_open_fd(&raw_path));
    assert!(service.raw(&batch_first_id).unwrap().is_none());
    assert!(crate::event_raw::read(&raw_path, &batch_first_id).is_err());
    assert!(crate::event_raw::read(&raw_path, "rewrite-orphan").is_ok());
    assert_eq!(crate::event_raw::stored(&raw_path), 3);
    assert_eq!(
        service.raw(&after_evict_id).unwrap().unwrap().body,
        "fixture after evict"
    );

    // 4. `Job::Prune` fast path (`!needs_write && raw_dirty`) after `delete_ids` failure closed `raw_writer` before `Change`.
    assert_store_closed_and_remove(&raw_path, &moved_path);
    let doomed_prune = make("fixture-doomed-prune", b"fixture doomed prune");
    let doomed_prune_id = doomed_prune.id.clone();
    service.emit(doomed_prune);
    assert!(changes.recv().await.unwrap().error.is_none());
    {
        let conn = rusqlite::Connection::open(&raw_path).unwrap();
        conn.execute_batch(
            "CREATE TRIGGER abort_delete_ids BEFORE DELETE ON errors BEGIN SELECT RAISE(ABORT, 'simulated delete_ids failure'); END;",
        )
        .unwrap();
    }
    {
        let mut journal = service.journal.lock();
        let expired = super::now() - super::RETENTION - super::EXPIRY_BATCH - 1;
        for row in &mut journal.records {
            if row.id == doomed_prune_id {
                let r = Arc::make_mut(row);
                r.first_at = expired;
                r.last_at = expired;
            }
        }
    }
    let seed_prune = make("fixture-seed-prune", b"fixture seed prune");
    let seed_prune_id = seed_prune.id.clone();
    service.emit(seed_prune);
    assert!(changes
        .recv()
        .await
        .unwrap()
        .error
        .as_deref()
        .unwrap_or_default()
        .contains("原文清理失败"));
    #[cfg(unix)]
    assert!(!has_open_fd(&raw_path));
    {
        let conn = rusqlite::Connection::open(&raw_path).unwrap();
        conn.execute_batch("DROP TRIGGER abort_delete_ids").unwrap();
    }
    crate::event_raw::Raw::bytes(b"fixture prune orphan", vec![], None)
        .save(&raw_path, "prune-orphan")
        .unwrap();
    assert_eq!(crate::event_raw::stored(&raw_path), 3);
    service.sender.send(super::Job::Prune).unwrap();
    let pruned = changes.recv().await.unwrap();
    #[cfg(unix)]
    assert!(!has_open_fd(&raw_path));
    assert!(pruned.record.is_none());
    // The cleanup that failed has now gone through, and its notice with it.
    assert!(pruned.error.is_none());
    assert!(service.query(Filter::default()).error.is_none());
    assert_eq!(crate::event_raw::stored(&raw_path), 1);
    assert_eq!(
        service.raw(&seed_prune_id).unwrap().unwrap().body,
        "fixture seed prune"
    );
    assert_store_closed_and_remove(&raw_path, &moved_path);
    let after_prune = make("fixture-after-prune", b"fixture after prune");
    let after_prune_id = after_prune.id.clone();
    service.emit(after_prune);
    assert!(changes.recv().await.unwrap().error.is_none());
    #[cfg(unix)]
    assert!(!has_open_fd(&raw_path));
    assert!(raw_path.is_file());
    assert_eq!(
        service.raw(&after_prune_id).unwrap().unwrap().body,
        "fixture after prune"
    );

    // 5. `Job::Clear` closed `raw_writer` before publishing `Change` / resolving `clear()`.
    service.clear(ClearSources::default()).await.unwrap();
    #[cfg(unix)]
    assert!(!has_open_fd(&raw_path));
    assert!(changes.recv().await.unwrap().record.is_none());
    assert_eq!(crate::event_raw::stored(&raw_path), 0);
    assert_store_closed_and_remove(&raw_path, &moved_path);
    let after_clear = make("fixture-after-clear", b"fixture after clear");
    let after_clear_id = after_clear.id.clone();
    service.emit(after_clear);
    assert!(changes.recv().await.unwrap().error.is_none());
    #[cfg(unix)]
    assert!(!has_open_fd(&raw_path));
    assert!(raw_path.is_file());
    assert_eq!(
        service.raw(&after_clear_id).unwrap().unwrap().body,
        "fixture after clear"
    );
}

#[tokio::test]
async fn batch_raw_rollback_marks_uncommitted_rows_incomplete_and_clean_eviction_deletes_exact_ids()
{
    let dir = tempfile::tempdir().unwrap();
    let raw_path = dir.path().join("diagnostic-errors.sqlite");
    let make = |model: &str, body: &[u8]| {
        let mut record = Record::new(
            Some(ClientId::Codex),
            Some(PROVIDER),
            Some(model),
            Reason::ProtocolError,
            Action::Returned,
            Some(502),
            Some(1),
        );
        record.details.raw = Some(Arc::new(crate::event_raw::Raw::bytes(body, vec![], None)));
        record
    };

    let service = Service::new(dir.path());
    let mut changes = service.subscribe();

    // 1. Pre-SQLite `encode_packed` failure (unreadable spill body on pack) fails before `BEGIN` and must NOT roll back earlier batch items.
    // Note: On Windows `NamedTempFile::reopen()` calls Win32 `ReOpenFile(handle)` so `remove_file` does not fail `reopen()`;
    // `Raw::fail_on_pack_for_test` succeeds on initial digest calculation and fails deterministically on `encode_packed` across all platforms.
    let broken_raw = crate::event_raw::Raw::fail_on_pack_for_test(b"broken spill payload");
    let pre_ok = make("fixture-pre-ok", b"fixture pre ok");
    let pre_ok_id = pre_ok.id.clone();
    let mut pre_bad = make("fixture-pre-bad", b"placeholder");
    let pre_bad_id = pre_bad.id.clone();
    pre_bad.details.raw = Some(Arc::new(broken_raw));
    {
        let _hold = service.journal.lock();
        service.sender.send(super::Job::Prune).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(20));
        service.emit(pre_ok);
        service.emit(pre_bad);
    }
    let _ = changes.recv().await.unwrap(); // Prune barrier
    let _ = changes.recv().await.unwrap();
    let _ = changes.recv().await.unwrap();
    assert_eq!(
        service.raw(&pre_ok_id).unwrap().unwrap().body,
        "fixture pre ok"
    );
    assert!(service
        .detail(&pre_bad_id)
        .unwrap()
        .details
        .raw_error
        .as_ref()
        .unwrap()
        .incomplete
        .is_some());

    // 2. Mid-batch SQLite failure inside an active transaction rolls back all uncommitted batch items and marks both `incomplete`.
    let rollback_first = make("fixture-rb-1", b"fixture rb 1");
    let rollback_first_id = rollback_first.id.clone();
    let rollback_second = make("fixture-rb-2", b"fixture rb 2");
    let rollback_second_id = rollback_second.id.clone();
    {
        let conn = rusqlite::Connection::open(&raw_path).unwrap();
        conn.execute_batch(&format!(
            "CREATE TRIGGER abort_second_raw BEFORE INSERT ON errors WHEN NEW.id = '{rollback_second_id}' BEGIN SELECT RAISE(ABORT, 'simulated batch failure'); END;"
        ))
        .unwrap();
    }
    {
        let _hold = service.journal.lock();
        service.sender.send(super::Job::Prune).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(20));
        service.emit(rollback_first);
        service.emit(rollback_second);
    }
    let _ = changes.recv().await.unwrap(); // Prune barrier
    let c1 = changes.recv().await.unwrap();
    let c2 = changes.recv().await.unwrap();
    assert!(c1
        .error
        .as_deref()
        .unwrap_or_default()
        .contains("原文保存失败"));
    assert!(c2
        .error
        .as_deref()
        .unwrap_or_default()
        .contains("原文保存失败"));
    for id in [&rollback_first_id, &rollback_second_id] {
        assert_eq!(
            service
                .detail(id)
                .unwrap()
                .details
                .raw_error
                .as_ref()
                .unwrap()
                .incomplete
                .as_deref(),
            Some("错误原文保存失败")
        );
        assert!(service.raw(id).is_err());
    }
    {
        let conn = rusqlite::Connection::open(&raw_path).unwrap();
        conn.execute_batch("DROP TRIGGER abort_second_raw").unwrap();
    }
    // Clear raw_dirty via Prune so the next eviction takes the clean `!raw_dirty` path.
    // The store matching the rows again also ends the notice of the failed save.
    service.sender.send(super::Job::Prune).unwrap();
    assert!(changes.recv().await.unwrap().error.is_none());

    // 3. Appending new raw errors keeps `!raw_dirty`, so 7-day eviction runs `delete_ids` instead of full-table `retain`.
    let fresh_raw = make("fixture-fresh-raw", b"fixture fresh raw");
    let fresh_raw_id = fresh_raw.id.clone();
    service.emit(fresh_raw);
    assert!(changes.recv().await.unwrap().error.is_none());
    crate::event_raw::Raw::bytes(b"sentinel untouched by delete_ids", vec![], None)
        .save(&raw_path, "sentinel-delete-ids")
        .unwrap();
    assert_eq!(crate::event_raw::stored(&raw_path), 3);
    {
        let mut journal = service.journal.lock();
        let expired = super::now() - super::RETENTION - super::EXPIRY_BATCH - 1;
        for row in &mut journal.records {
            if row.id == pre_ok_id {
                let r = Arc::make_mut(row);
                r.first_at = expired;
                r.last_at = expired;
            }
        }
    }
    let trigger_evict = make("fixture-evict-with-raw", b"fixture evict with raw");
    let trigger_evict_id = trigger_evict.id.clone();
    service.emit(trigger_evict);
    assert!(changes.recv().await.unwrap().error.is_none());
    assert!(service.raw(&pre_ok_id).unwrap().is_none());
    assert!(crate::event_raw::read(&raw_path, &pre_ok_id).is_err());
    assert_eq!(
        service.raw(&fresh_raw_id).unwrap().unwrap().body,
        "fixture fresh raw"
    );
    assert_eq!(
        service.raw(&trigger_evict_id).unwrap().unwrap().body,
        "fixture evict with raw"
    );
    assert!(
        crate::event_raw::read(&raw_path, "sentinel-delete-ids").is_ok(),
        "clean 7-day eviction must use exact delete_ids rather than full-table retain"
    );
    assert_eq!(crate::event_raw::stored(&raw_path), 3);

    // 4. Journal write failure after SQLite batch commit marks `raw_dirty = true` so subsequent rewrite reconciles orphans.
    let journal_path = dir.path().join("diagnostics.jsonl");
    let saved_journal = dir.path().join("diagnostics-saved.jsonl");
    std::fs::rename(&journal_path, &saved_journal).unwrap();
    std::fs::create_dir(&journal_path).unwrap();
    let failed_journal_raw = make("fixture-journal-fail-raw", b"fixture journal fail raw");
    let failed_journal_raw_id = failed_journal_raw.id.clone();
    service.emit(failed_journal_raw);
    assert!(changes.recv().await.unwrap().error.is_some());
    std::fs::remove_dir(&journal_path).unwrap();
    std::fs::rename(&saved_journal, &journal_path).unwrap();
    service.sender.send(super::Job::Prune).unwrap();
    assert!(changes.recv().await.unwrap().error.is_none());
    assert!(crate::event_raw::read(&raw_path, "sentinel-delete-ids").is_err());
    assert_eq!(
        service.raw(&failed_journal_raw_id).unwrap().unwrap().body,
        "fixture journal fail raw"
    );
}

#[test]
fn source_import_during_snapshot_write_remains_pending_until_next_write() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("diagnostics.jsonl");
    let (sender, _receiver) = mpsc::sync_channel(8);
    let service = Service {
        sender,
        journal: Arc::new(Mutex::new(Journal::default())),
        events: broadcast::channel(8).0,
        raw_store: Arc::new(dir.path().join("diagnostic-errors.sqlite")),
        file_cursors: Default::default(),
        data: Default::default(),
        pi_retries: Default::default(),
    };
    let record = |model| {
        Record::new(
            Some(ClientId::Claude),
            None,
            Some(model),
            Reason::Capacity,
            Action::Returned,
            Some(429),
            None,
        )
    };
    service.add_external(vec![record("fixture-before")]);
    let snapshot = service
        .journal
        .lock()
        .prepare_rewrite(&path, false)
        .unwrap();
    assert!(!service.journal.lock().dirty);
    service.add_external(vec![record("fixture-during")]);
    let written = super::write_records_stream(&path, &snapshot);
    service.journal.lock().finish_write(written, Ok(()));
    assert!(service.journal.lock().needs_write(&path));
    assert_eq!(super::load(&path).records.len(), 1);
    let snapshot = service
        .journal
        .lock()
        .prepare_rewrite(&path, false)
        .unwrap();
    service
        .journal
        .lock()
        .finish_write(super::write_records_stream(&path, &snapshot), Ok(()));
    assert!(!service.journal.lock().needs_write(&path));
    assert_eq!(super::load(&path).records.len(), 2);
    let snapshot = service.journal.lock().prepare_rewrite(&path, true).unwrap();
    std::fs::remove_file(&path).unwrap();
    std::fs::create_dir(&path).unwrap();
    service
        .journal
        .lock()
        .finish_write(super::write_records_stream(&path, &snapshot), Ok(()));
    assert!(service.journal.lock().dirty);
    std::fs::remove_dir(&path).unwrap();
    let snapshot = service
        .journal
        .lock()
        .prepare_rewrite(&path, false)
        .unwrap();
    service
        .journal
        .lock()
        .finish_write(super::write_records_stream(&path, &snapshot), Ok(()));
    assert_eq!(super::load(&path).records.len(), 2);
}

fn fixture(model: &str) -> Record {
    Record::new(
        Some(ClientId::Codex),
        Some(PROVIDER),
        Some(model),
        Reason::ProtocolError,
        Action::Returned,
        Some(502),
        Some(1),
    )
}

fn repeat(record: &Record) -> Record {
    let mut repeated = record.clone();
    repeated.id = uuid::Uuid::new_v4().to_string();
    repeated
}

fn file_lines(path: &std::path::Path) -> Vec<serde_json::Value> {
    let text = std::fs::read_to_string(path).unwrap();
    assert!(text.is_empty() || text.ends_with('\n'));
    text.lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

fn rows(journal: &Journal) -> Vec<String> {
    journal
        .records
        .iter()
        .map(|r| serde_json::to_string(&**r).unwrap())
        .collect()
}

#[tokio::test]
async fn appended_merges_and_acknowledgments_reload_as_the_rows_in_memory() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("diagnostics.jsonl");
    let service = Service::new(dir.path());
    let mut changes = service.subscribe();
    let records: Vec<_> = ["fixture-a", "fixture-b", "fixture-c"]
        .into_iter()
        .map(fixture)
        .collect();
    for record in &records {
        service.emit(record.clone());
        changes.recv().await.unwrap();
    }
    for _ in 0..2 {
        service.emit(repeat(&records[1]));
        let merged = changes.recv().await.unwrap().record.unwrap();
        assert_eq!(merged.id, records[1].id);
    }
    service
        .sender
        .send(super::Job::NotificationAccepted(records[0].id.clone()))
        .unwrap();
    assert!(changes.recv().await.unwrap().record.unwrap().notified_at > 0);

    // Every change was added to the end; none replaced the file.
    let lines = file_lines(&path);
    assert_eq!(lines.len(), 6);
    assert_eq!(lines[4]["count"], 3);
    assert_eq!(lines[5]["id"], records[0].id.as_str());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }
    let kept = rows(&service.journal.lock());
    let page = serde_json::to_value(service.query(Filter::default()).items).unwrap();
    assert_eq!(service.journal.lock().superseded, 3);
    drop(service);

    let loaded = super::load(&path);
    assert!(loaded.error.is_none());
    assert!(!loaded.dirty);
    assert_eq!(loaded.superseded, 3);
    assert_eq!(rows(&loaded), kept);
    let reopened = Service::new(dir.path());
    assert_eq!(
        serde_json::to_value(reopened.query(Filter::default()).items).unwrap(),
        page
    );
    assert_eq!(reopened.detail(&records[1].id).unwrap().count, 3);
    assert!(reopened.detail(&records[0].id).unwrap().notified_at > 0);
}

#[tokio::test]
async fn interrupted_append_is_skipped_and_the_next_start_repairs_the_file() {
    use std::io::Write;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("diagnostics.jsonl");
    let first = fixture("fixture-a");
    let second = fixture("fixture-b");
    let line = serde_json::to_string(&second).unwrap();
    let half = &line[..line.len() / 2];
    let whole = format!("{}\n", serde_json::to_string(&first).unwrap());

    // The write stopped inside a row: the row is lost, the rest is read.
    std::fs::write(&path, format!("{whole}{half}")).unwrap();
    let cut = super::load(&path);
    assert!(cut.error.is_none());
    assert!(cut.dirty);
    assert_eq!(rows(&cut), [serde_json::to_string(&first).unwrap()]);

    // The write stopped before the line end: the row is kept, and the next
    // write replaces the file instead of continuing that line.
    std::fs::write(&path, format!("{whole}{line}")).unwrap();
    let unfinished = super::load(&path);
    assert!(unfinished.error.is_none());
    assert!(unfinished.dirty);
    assert_eq!(unfinished.records.len(), 2);

    // A damaged line that is not the unfinished last one is still reported.
    std::fs::write(&path, format!("{whole}{half}\n")).unwrap();
    assert!(super::load(&path).error.is_some());

    std::fs::write(&path, format!("{whole}{half}")).unwrap();
    let service = Service::new(dir.path());
    let mut changes = service.subscribe();
    // A queued write observes completion of the startup rewrite without sleeps.
    let third = fixture("fixture-c");
    service.emit(third.clone());
    assert!(changes.recv().await.unwrap().error.is_none());
    let lines = file_lines(&path);
    assert_eq!(lines.len(), 2);
    assert_eq!(lines[0]["id"], first.id.as_str());
    assert_eq!(lines[1]["id"], third.id.as_str());
    drop(service);
    std::fs::OpenOptions::new()
        .append(true)
        .open(&path)
        .unwrap()
        .write_all(half.as_bytes())
        .unwrap();
    let reopened = Service::new(dir.path());
    let page = reopened.query(Filter::default());
    assert!(page.error.is_none());
    assert_eq!(page.total, 2);
}

#[tokio::test]
async fn replaced_lines_past_the_limit_and_rows_long_expired_rewrite_the_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("diagnostics.jsonl");
    let service = Service::new(dir.path());
    let mut changes = service.subscribe();
    let first = fixture("fixture-a");
    let second = fixture("fixture-b");
    for record in [&first, &second, &repeat(&second)] {
        service.emit(record.clone());
        changes.recv().await.unwrap();
    }
    assert_eq!(file_lines(&path).len(), 3);

    service.journal.lock().superseded = super::SUPERSEDED_LINES;
    service.emit(repeat(&second));
    assert_eq!(changes.recv().await.unwrap().record.unwrap().count, 3);
    let lines = file_lines(&path);
    assert_eq!(lines.len(), 2);
    assert_eq!(lines[0]["id"], first.id.as_str());
    assert_eq!(lines[1]["count"], 3);
    assert_eq!(service.journal.lock().superseded, 0);

    // A row just past retention is hidden at once and leaves the file with
    // the next batch, not with the next event.
    let expire = |seconds| {
        let mut journal = service.journal.lock();
        Arc::make_mut(&mut journal.records[0]).last_at = super::now() - seconds;
    };
    expire(super::RETENTION + 1);
    service.emit(fixture("fixture-c"));
    changes.recv().await.unwrap();
    assert_eq!(file_lines(&path).len(), 3);
    assert_eq!(service.query(Filter::default()).total, 2);
    assert!(service.detail(&first.id).is_none());

    expire(super::RETENTION + super::EXPIRY_BATCH + 1);
    service.emit(fixture("fixture-d"));
    changes.recv().await.unwrap();
    let lines = file_lines(&path);
    assert_eq!(lines.len(), 3);
    assert!(lines.iter().all(|line| line["id"] != first.id.as_str()));
    assert_eq!(service.journal.lock().records.len(), 3);
    assert_eq!(service.query(Filter::default()).total, 3);
}

#[tokio::test]
async fn clear_drops_appended_lines_and_restart_drops_expired_rows_with_their_replacements() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("diagnostics.jsonl");
    let service = Service::new(dir.path());
    let mut changes = service.subscribe();
    let first = fixture("fixture-a");
    for record in [&first, &repeat(&first)] {
        service.emit(record.clone());
        changes.recv().await.unwrap();
    }
    assert_eq!(file_lines(&path).len(), 2);
    service.clear(ClearSources::default()).await.unwrap();
    assert!(changes.recv().await.unwrap().record.is_none());
    let lines = file_lines(&path);
    assert_eq!(lines.len(), 1);
    assert!(lines[0]["cleared"]["at"].is_u64());
    assert_eq!(service.journal.lock().superseded, 0);

    // Rows after a clear follow the header, which later appends leave alone.
    let second = fixture("fixture-b");
    for record in [&second, &repeat(&second)] {
        service.emit(record.clone());
        changes.recv().await.unwrap();
    }
    let lines = file_lines(&path);
    assert_eq!(lines.len(), 3);
    assert!(lines[0]["cleared"]["at"].is_u64());
    let cleared_at = service.journal.lock().cleared.as_ref().unwrap().at;
    drop(service);
    let loaded = super::load(&path);
    assert_eq!(loaded.cleared.as_ref().unwrap().at, cleared_at);
    assert!(!loaded.dirty);
    assert_eq!(loaded.records.len(), 1);
    assert_eq!(loaded.records[0].count, 2);

    // An expired row goes at startup whichever of its lines is read.
    let mut expired = second.clone();
    expired.last_at = super::now() - super::RETENTION - 1;
    expired.first_at = expired.last_at;
    let mut replaced = expired.clone();
    replaced.count = 2;
    let kept = fixture("fixture-c");
    let text: String = [&expired, &kept, &replaced]
        .into_iter()
        .map(|record| format!("{}\n", serde_json::to_string(record).unwrap()))
        .collect();
    std::fs::write(&path, text).unwrap();
    let reopened = Service::new(dir.path());
    let mut changes = reopened.subscribe();
    reopened.emit(fixture("fixture-d"));
    changes.recv().await.unwrap();
    let lines = file_lines(&path);
    assert_eq!(lines.len(), 2);
    assert_eq!(lines[0]["id"], kept.id.as_str());
    assert!(reopened.detail(&second.id).is_none());
    assert_eq!(reopened.query(Filter::default()).total, 2);
}
