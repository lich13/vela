//! End-to-end checks for the v12 usage storage layout.
//!
//! These fixtures are synthetic and intentionally use a private temporary
//! directory.  The tests exercise the public Store API; physical v12 tables
//! are not part of the contract.

use super::{
    model::*,
    pricing::Pricing,
    sessions,
    store::Store,
    test_support::{self, between, local_boundary},
};
use rusqlite::{params, Connection};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs::{self, File},
    io::Write,
};

const DAY: i64 = 86_400_000;
const BASE: i64 = 20_000 * DAY;

fn attempt(
    id: &str,
    source: &str,
    at: i64,
    response_id: Option<&str>,
    input: u64,
    output: u64,
) -> Attempt {
    let proxy = source == "proxy";
    let tokens = Tokens {
        input: Some(input),
        output: Some(output),
        ..Tokens::default()
    };
    Attempt {
        id: id.into(),
        response_id: response_id.map(str::to_owned),
        outcome: if proxy { "success" } else { "completed" }.into(),
        first_token_ms: proxy.then_some(10),
        ..test_support::attempt(id, source, at, tokens)
    }
}

fn record(
    id: &str,
    source: &str,
    at: i64,
    response_id: Option<&str>,
    input: u64,
    output: u64,
) -> Record {
    let attempt = attempt(
        &format!("{id}-attempt"),
        source,
        at,
        response_id,
        input,
        output,
    );
    Record {
        finished_at: Some(at),
        ..test_support::record(id, source, at, vec![attempt])
    }
}

fn priced_record(id: &str, event_at: i64, input: u64, output: u64, cost: &str) -> Record {
    let mut record = record(
        id,
        "proxy",
        event_at,
        Some(&format!("{id}-response")),
        input,
        output,
    );
    record.started_at = event_at - 100;
    record.finished_at = Some(event_at);
    let attempt = &mut record.attempts[0];
    attempt.started_at = event_at - 100;
    attempt.price = Some(PriceSnapshot {
        version: "fixture-v12-price".into(),
        source: "fixture".into(),
        model: "fixture-model".into(),
        multiplier: "1".into(),
        rates: BTreeMap::from([
            ("input".into(), "0.01".into()),
            ("output".into(), "0.02".into()),
        ]),
        cost: cost.into(),
        basis: Some(json!({
            "input_cost_per_token": "0.01",
            "output_cost_per_token": "0.02"
        })),
    });
    attempt.thread_hash = Some(format!("{id}-thread"));
    attempt.upstream_request_hash = Some(format!("{id}-upstream"));
    attempt.routing_evidence = Some(RoutingEvidence::default());
    attempt.transfer = Some(TransferMetadata {
        received_at: Some(event_at - 90),
        sent_at: event_at - 95,
        first_byte_at: Some(event_at - 80),
        terminal_at: Some(event_at),
        ended_at: event_at,
        upstream_bytes: 10,
        downstream_bytes: 20,
        terminal_handed_off: true,
        upstream_eof: true,
        client_request_hash: Some(format!("{id}-client")),
        response_hash: Some(format!("{id}-response-hash")),
        ..TransferMetadata::default()
    });
    record
}

fn all_time() -> Filter {
    between(BASE - DAY, BASE + 100 * DAY)
}

fn page_value(store: &Store, filter: &Filter) -> Value {
    let page = store.logs(filter).unwrap();
    json!({
        "rows": page.rows,
        "total": page.total,
        "page": page.page,
        "detailSince": page.detail_since,
    })
}

fn dashboard_value(store: &Store, filter: &Filter) -> Value {
    let dashboard = store.dashboard(filter).unwrap();
    json!({
        "totals": dashboard.totals,
        "providers": dashboard.providers,
        "models": dashboard.models,
        "detailSince": dashboard.detail_since,
        "sources": dashboard.sources,
    })
}

fn views(store: &Store) -> Value {
    let filter = all_time();
    let proxy = Filter {
        source: Some("proxy".into()),
        ..filter.clone()
    };
    let sessions = Filter {
        source: Some("sessions".into()),
        ..filter.clone()
    };
    json!({
        "all": page_value(store, &filter),
        "proxy": page_value(store, &proxy),
        "sessions": page_value(store, &sessions),
        "dashboard": dashboard_value(store, &filter),
        "mergeProxy": store.detail("fixture-v12-merge-proxy").unwrap(),
        "mergeSession": store.detail("fixture-v12-merge-session").unwrap(),
    })
}

fn empty_store() -> (tempfile::TempDir, Store) {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path()).unwrap();
    (dir, store)
}

fn compact_diagnostics_until_done(store: &mut Store) {
    for _ in 0..32 {
        if !store.compact_storage_batch().unwrap() {
            return;
        }
    }
    panic!("v12 diagnostic compaction did not finish");
}

#[test]
fn existing_metrics_view_upgrades_and_skips_generation_for_zero_output() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(dir.path()).unwrap();
    let rows: Vec<_> = [Some(0), None, Some(20)]
        .into_iter()
        .enumerate()
        .map(|(i, output)| {
            let mut row = record(
                &format!("fixture-zero-output-{i}"),
                "antigravity",
                BASE,
                None,
                100,
                0,
            );
            row.client = "antigravity".into();
            row.attempts[0].tokens.output = output;
            row.attempts[0].generation_ms = Some(900);
            row
        })
        .collect();
    store.write_batch(&rows, None).unwrap();
    let sql: String = store
        .connection
        .query_row(
            "SELECT sql FROM sqlite_schema WHERE name='usage_metrics'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    // The previous view evaluated generation even when measured output was zero.
    let old = sql.replace(
        "0 measured_outputs,",
        "coalesce(output,0) measured_outputs,",
    );
    store
        .connection
        .execute_batch(&format!("DROP VIEW usage_metrics;{old};"))
        .unwrap();
    drop(store);
    let store = Store::open(dir.path()).unwrap();
    let totals = store.dashboard(&all_time()).unwrap().totals;
    assert_eq!(totals.tokens.output, Some(20));
    assert_eq!(totals.measured_outputs, 20);
    assert_eq!(totals.generation_ms, 2700);
    let calls = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let capture = calls.clone();
    store
        .connection
        .create_scalar_function(
            "usage_generation_ms",
            2,
            rusqlite::functions::FunctionFlags::SQLITE_UTF8,
            move |_| {
                capture.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                Ok(900_i64)
            },
        )
        .unwrap();
    let mut filter = all_time();
    filter.client = Some("antigravity".into());
    let totals = store.dashboard(&filter).unwrap().totals;
    assert_eq!(totals.measured_outputs, 20);
    assert_eq!(totals.generation_ms, 2700);
    assert_eq!(calls.load(std::sync::atomic::Ordering::Relaxed), 3);
}

#[test]
fn diagnostic_templates_are_inserted_only_when_used_and_reused_losslessly() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path()).unwrap();
    let tx = store.connection.unchecked_transaction().unwrap();
    let count = || {
        tx.query_row("SELECT count(*) FROM v12_templates", [], |r| {
            r.get::<_, u64>(0)
        })
        .unwrap()
    };
    let scalars = Value::Array(
        (0..150u64)
            .map(|i| json!(i.wrapping_mul(2654435761)))
            .collect(),
    );
    let id = super::storage_v12::save_archive(&tx, &scalars).unwrap();
    assert_eq!(super::storage_v12::load_archive(&tx, id).unwrap(), scalars);
    assert_eq!(count(), 0);
    for offset in [0, 1] {
        let fields = Value::Object(
            (0..150u64)
                .map(|i| {
                    (
                        format!("fixture-field-{i}"),
                        json!(i.wrapping_mul(2654435761) + offset),
                    )
                })
                .collect(),
        );
        let id = super::storage_v12::save_archive(&tx, &fields).unwrap();
        assert_eq!(super::storage_v12::load_archive(&tx, id).unwrap(), fields);
        assert_eq!(count(), 1);
    }
    tx.commit().unwrap();
}

#[test]
fn v12_migration_preserves_raw_and_merged_views_across_restarts() {
    let dir = tempfile::tempdir().unwrap();
    let mut old = Store::open(dir.path()).unwrap();
    let proxy = record(
        "fixture-v12-merge-proxy",
        "proxy",
        BASE,
        Some("fixture-v12-shared-response"),
        100,
        20,
    );
    let session = record(
        "fixture-v12-merge-session",
        "codex",
        BASE + 1,
        Some("fixture-v12-shared-response"),
        100,
        20,
    );
    old.write_batch(
        &[session, proxy],
        Some(("fixture-v12-cursor", "cursor-before")),
    )
    .unwrap();
    let before = views(&old);
    drop(old);

    let mut resumed = Store::open(dir.path()).unwrap();
    while resumed.compact_storage_batch().unwrap() {}
    resumed.reclaim_space().unwrap();
    assert_eq!(views(&resumed), before);
    assert_eq!(
        resumed.cursor("fixture-v12-cursor").unwrap().as_deref(),
        Some("cursor-before")
    );
}

#[test]
fn v12_migration_preserves_zero_tokens_and_price_snapshot() {
    let dir = tempfile::tempdir().unwrap();
    let mut old = Store::open(dir.path()).unwrap();
    let priced = priced_record("fixture-v12-priced-zero", BASE, 0, 0, "0.1234");
    old.write_batch(std::slice::from_ref(&priced), None)
        .unwrap();
    let before = serde_json::to_value(old.detail(&priced.id).unwrap()).unwrap();
    drop(old);

    let mut migrated = Store::open(dir.path()).unwrap();
    while migrated.compact_storage_batch().unwrap() {}
    migrated.reclaim_space().unwrap();
    let after = serde_json::to_value(migrated.detail(&priced.id).unwrap()).unwrap();
    assert_eq!(after, before);
}

#[test]
fn v12_snapshot_stays_on_one_committed_view_while_writer_switches_rows() {
    let (dir, mut store) = empty_store();
    let initial = record(
        "fixture-v12-snapshot-initial",
        "codex",
        BASE,
        Some("fixture-v12-snapshot-initial-response"),
        10,
        2,
    );
    store
        .write_batch(std::slice::from_ref(&initial), None)
        .unwrap();
    drop(store);

    let reader = Store::reader(dir.path()).unwrap();
    let mut writer = Store::open(dir.path()).unwrap();
    reader
        .snapshot(|snapshot| {
            assert_eq!(snapshot.logs(&all_time()).unwrap().total, 1);
            let next = record(
                "fixture-v12-snapshot-next",
                "codex",
                BASE + 1,
                Some("fixture-v12-snapshot-next-response"),
                20,
                3,
            );
            writer.write_batch(std::slice::from_ref(&next), None)?;
            assert_eq!(snapshot.logs(&all_time()).unwrap().total, 1);
            Ok(())
        })
        .unwrap();
    assert_eq!(reader.logs(&all_time()).unwrap().total, 2);
}

#[test]
fn v12_zero_and_ambiguous_merges_are_reversible_by_source_rebuild() {
    let (_dir, mut store) = empty_store();
    let zero_proxy = record(
        "fixture-v12-zero-proxy",
        "proxy",
        BASE,
        Some("fixture-v12-zero-response"),
        0,
        0,
    );
    let mut zero_session = record(
        "fixture-v12-zero-session",
        "codex",
        BASE + 1,
        Some("fixture-v12-zero-response"),
        100,
        7,
    );
    let ambiguous_a = record("fixture-v12-ambiguous-a", "proxy", BASE + 2, None, 20, 3);
    let ambiguous_b = record("fixture-v12-ambiguous-b", "proxy", BASE + 3, None, 20, 3);
    let mut ambiguous_session = record(
        "fixture-v12-ambiguous-session",
        "codex",
        BASE + 4,
        None,
        20,
        3,
    );
    for session in [&mut zero_session, &mut ambiguous_session] {
        session.session_id = Some("fixture-v12-emptied".into());
    }
    store
        .write_batch(
            &[
                zero_proxy,
                zero_session,
                ambiguous_a,
                ambiguous_b,
                ambiguous_session,
            ],
            None,
        )
        .unwrap();

    assert_eq!(
        store
            .detail("fixture-v12-zero-proxy")
            .unwrap()
            .final_attempt()
            .unwrap()
            .tokens
            .input,
        Some(0)
    );
    assert_eq!(
        store
            .detail("fixture-v12-ambiguous-session")
            .unwrap()
            .deduplication,
        "ambiguous"
    );

    store.rebuild_empty("codex", "fixture-v12-emptied").unwrap();
    assert!(store.detail("fixture-v12-zero-session").is_err());
    assert!(store.detail("fixture-v12-ambiguous-session").is_err());
    assert_eq!(
        store
            .detail("fixture-v12-zero-proxy")
            .unwrap()
            .final_attempt()
            .unwrap()
            .tokens
            .input,
        Some(0)
    );
}

#[test]
fn v12_donor_cache_does_not_recompute_reported_input_or_gateway_view() {
    let (_dir, mut store) = empty_store();
    let response = "fixture-v12-cache-donor-response";
    let mut gateway = record(
        "fixture-v12-cache-original",
        "proxy",
        BASE,
        Some(response),
        10,
        2,
    );
    gateway.attempts[0].tokens.inclusive_input = Some(10);
    gateway.attempts[0].tokens.cache_read = None;
    gateway.attempts[0].tokens.cache_write = None;
    gateway.gateway_reported = gateway.final_attempt().cloned();
    let original_gateway = gateway.gateway_reported.clone();

    let mut donor = record(
        "fixture-v12-cache-donor",
        "codex",
        BASE + 1,
        Some(response),
        10,
        7,
    );
    donor.attempts[0].tokens.cache_read = Some(3);
    donor.attempts[0].tokens.cache_write = Some(0);

    store.write_batch(&[gateway.clone(), donor], None).unwrap();
    let merged = store.detail(&gateway.id).unwrap();
    let merged_attempt = merged.final_attempt().unwrap();
    assert_eq!(merged_attempt.tokens.input, Some(10));
    assert_eq!(merged_attempt.tokens.inclusive_input, Some(10));
    assert_eq!(merged_attempt.tokens.cache_read, Some(3));
    assert_eq!(merged_attempt.tokens.output, Some(2));
    assert_eq!(
        serde_json::to_value(merged.gateway_reported).unwrap(),
        serde_json::to_value(original_gateway).unwrap()
    );
}

#[test]
fn v12_filter_and_compaction_keep_seven_and_thirty_day_boundaries_inclusive() {
    let (_dir, mut store) = empty_store();
    let at = BASE + 80 * DAY + 1234;
    let cutoff_30 = local_boundary(at - 30 * DAY, 0, 0);
    let cutoff_7 = local_boundary(at - 7 * DAY, 0, 0);
    let rows = [
        record(
            "fixture-v12-before-30",
            "proxy",
            cutoff_30 - 1,
            Some("fixture-v12-before-30-response"),
            1,
            1,
        ),
        record(
            "fixture-v12-at-30",
            "proxy",
            cutoff_30,
            Some("fixture-v12-at-30-response"),
            2,
            1,
        ),
        record(
            "fixture-v12-at-7",
            "proxy",
            cutoff_7,
            Some("fixture-v12-at-7-response"),
            3,
            1,
        ),
        record(
            "fixture-v12-after-7",
            "proxy",
            cutoff_7 + 1,
            Some("fixture-v12-after-7-response"),
            4,
            1,
        ),
    ];
    store.write_batch(&rows, None).unwrap();

    let window = Filter {
        start: Some(cutoff_30),
        end: Some(cutoff_7),
        ..Filter::default()
    };
    let page = store.logs(&window).unwrap();
    assert_eq!(page.total, 2);
    assert_eq!(
        page.rows
            .iter()
            .map(|row| row.id.as_str())
            .collect::<Vec<_>>(),
        vec!["fixture-v12-at-7", "fixture-v12-at-30"]
    );
    assert_eq!(
        store
            .logs(&Filter {
                start: Some(cutoff_30),
                end: Some(cutoff_30),
                ..Filter::default()
            })
            .unwrap()
            .total,
        1
    );
    assert_eq!(
        store
            .logs(&Filter {
                start: Some(cutoff_7),
                end: Some(cutoff_7),
                ..Filter::default()
            })
            .unwrap()
            .total,
        1
    );

    store.compact(at).unwrap();
    assert_eq!(store.detail_since().unwrap(), cutoff_30);
    assert!(store.detail("fixture-v12-before-30").is_err());
    assert!(store.detail("fixture-v12-at-30").is_ok());
    assert!(store.detail("fixture-v12-at-7").is_ok());
    assert_eq!(store.dashboard(&all_time()).unwrap().totals.requests, 4);
}

#[test]
fn v12_seven_day_cold_archive_preserves_zero_tokens_and_price_snapshot() {
    let (_dir, mut store) = empty_store();
    let at = BASE + 80 * DAY;
    let cold = priced_record("fixture-v12-cold-zero", at - 8 * DAY, 0, 0, "0.1234");
    let hot = priced_record("fixture-v12-hot", at - 6 * DAY, 12, 3, "0.5678");
    store
        .write_batch(&[cold.clone(), hot.clone()], None)
        .unwrap();
    let cold_before = store.detail(&cold.id).unwrap();
    let hot_before = store.detail(&hot.id).unwrap();

    let before_version = super::query::version(&store.connection).unwrap();
    store.compact(at).unwrap();

    let cold_after = store.detail(&cold.id).unwrap();
    assert!(cold_after.detail_archived);
    assert_eq!(cold_after.tokens(), cold_before.tokens());
    assert_eq!(
        serde_json::to_value(&cold_after.attempts[0].price).unwrap(),
        serde_json::to_value(&cold_before.attempts[0].price).unwrap()
    );
    assert!(cold_after.attempts[0].thread_hash.is_none());
    assert!(cold_after.attempts[0].upstream_request_hash.is_none());
    let transfer = cold_after.attempts[0].transfer.as_ref().unwrap();
    assert!(transfer.client_request_hash.is_none());
    assert!(transfer.response_hash.is_none());
    assert!(!hot_before.detail_archived);

    let hot_after = store.detail(&hot.id).unwrap();
    assert!(!hot_after.detail_archived);
    assert_eq!(hot_after.tokens(), hot_before.tokens());
    assert_eq!(
        hot_after.attempts[0].thread_hash,
        hot_before.attempts[0].thread_hash
    );
    assert_eq!(
        serde_json::to_value(&hot_after.attempts[0].price).unwrap(),
        serde_json::to_value(&hot_before.attempts[0].price).unwrap()
    );
    let changed_version = super::query::version(&store.connection).unwrap();
    assert!(changed_version > before_version);
    // Advance/reset the cursor, then scan unchanged records again.
    for _ in 0..3 {
        super::storage_v12::cold_batch(&mut store.connection, at, "[]").unwrap();
        assert_eq!(
            super::query::version(&store.connection).unwrap(),
            changed_version
        );
    }
}

#[test]
fn v12_cold_archive_rejects_incomplete_transfer_states() {
    let (_dir, mut store) = empty_store();
    let at = BASE + 80 * DAY;
    let mut terminal_failed = priced_record(
        "fixture-v12-cold-terminal-status",
        at - 8 * DAY,
        10,
        2,
        "0.1",
    );
    terminal_failed.attempts[0]
        .transfer
        .as_mut()
        .unwrap()
        .terminal_status = Some("failed".into());

    let mut failed_event = priced_record(
        "fixture-v12-cold-terminal-event",
        at - 8 * DAY,
        10,
        2,
        "0.1",
    );
    failed_event.attempts[0]
        .transfer
        .as_mut()
        .unwrap()
        .terminal_event = Some("response.failed".into());

    let mut disconnected =
        priced_record("fixture-v12-cold-disconnected", at - 8 * DAY, 10, 2, "0.1");
    disconnected.attempts[0]
        .transfer
        .as_mut()
        .unwrap()
        .upstream_end = Some("DISCONNECTED".into());

    let mut not_handed_off = priced_record(
        "fixture-v12-cold-not-handed-off",
        at - 8 * DAY,
        10,
        2,
        "0.1",
    );
    not_handed_off.attempts[0]
        .transfer
        .as_mut()
        .unwrap()
        .terminal_handed_off = false;

    let mut abnormal_ws = priced_record("fixture-v12-cold-abnormal-ws", at - 8 * DAY, 10, 2, "0.1");
    abnormal_ws.attempts[0]
        .transfer
        .as_mut()
        .unwrap()
        .ws_close_code = Some(1006);

    let mut unpriced = priced_record("fixture-v12-cold-unpriced", at - 8 * DAY, 10, 2, "0.1");
    unpriced.attempts[0].price = None;

    let mut failed_attempt = priced_record(
        "fixture-v12-cold-failed-attempt",
        at - 8 * DAY,
        10,
        2,
        "0.1",
    );
    let mut retry = failed_attempt.attempts[0].clone();
    retry.id = "fixture-v12-cold-failed-attempt-retry".into();
    retry.status = Some(500);
    retry.outcome = "failed".into();
    failed_attempt.attempts.push(retry);

    let mut normal = priced_record("fixture-v12-cold-normal", at - 8 * DAY, 10, 2, "0.1");
    normal.attempts[0].transfer.as_mut().unwrap().ws_close_code = Some(1000);
    let recent = priced_record("fixture-v12-cold-recent", at - 6 * DAY, 10, 2, "0.1");
    store
        .write_batch(
            &[
                terminal_failed.clone(),
                failed_event.clone(),
                disconnected.clone(),
                not_handed_off.clone(),
                abnormal_ws.clone(),
                unpriced.clone(),
                failed_attempt.clone(),
                normal.clone(),
                recent.clone(),
            ],
            None,
        )
        .unwrap();

    store.compact(at).unwrap();

    for row in [
        terminal_failed,
        failed_event,
        disconnected,
        not_handed_off,
        abnormal_ws,
        unpriced,
        failed_attempt,
    ] {
        assert!(
            !store.detail(&row.id).unwrap().detail_archived,
            "{} must retain diagnostic detail",
            row.id
        );
    }
    assert!(store.detail(&normal.id).unwrap().detail_archived);
    assert!(!store.detail(&recent.id).unwrap().detail_archived);
}

#[test]
fn v12_short_hint_collisions_keep_full_record_and_entity_ids_distinct() {
    const FIRST: &str = "1975542fda9b754583df5cae86a69cdf9a1af17c55c9121e6194312e27659f6c";
    const SECOND: &str = "678b2eea8ee668c10b705efa4dce68ddde3011f715ad4070b31612700832e674";
    let (dir, mut store) = empty_store();

    let mut first = record(FIRST, "proxy", BASE, Some(FIRST), 10, 2);
    first.session_id = Some(FIRST.into());
    let mut second = record(SECOND, "proxy", BASE + 1, Some(SECOND), 20, 3);
    second.session_id = Some(SECOND.into());
    store
        .write_batch(&[first.clone(), second.clone()], None)
        .unwrap();

    let first_before = store.detail(FIRST).unwrap();
    let second_before = store.detail(SECOND).unwrap();
    assert_eq!(first_before.id, FIRST);
    assert_eq!(second_before.id, SECOND);
    assert_eq!(
        first_before.final_attempt().unwrap().response_id.as_deref(),
        Some(FIRST)
    );
    assert_eq!(
        second_before
            .final_attempt()
            .unwrap()
            .response_id
            .as_deref(),
        Some(SECOND)
    );
    assert_eq!(first_before.session_id.as_deref(), Some(FIRST));
    assert_eq!(second_before.session_id.as_deref(), Some(SECOND));

    let mut updated_first = first_before;
    updated_first.attempts[0].tokens.input = Some(777);
    updated_first.attempts[0].tokens.output = Some(9);
    store.write_batch(&[updated_first], None).unwrap();
    let first_after = store.detail(FIRST).unwrap();
    let second_after = store.detail(SECOND).unwrap();
    assert_eq!(first_after.attempts[0].tokens.input, Some(777));
    assert_eq!(first_after.attempts[0].tokens.output, Some(9));
    assert_eq!(
        second_after.attempts[0].tokens.input,
        second.attempts[0].tokens.input
    );
    assert_eq!(
        second_after.attempts[0].tokens.output,
        second.attempts[0].tokens.output
    );
    assert_eq!(store.logs(&all_time()).unwrap().total, 2);

    drop(store);
    let database = Connection::open(dir.path().join("usage.sqlite")).unwrap();
    super::storage_v12::register(&database).unwrap();
    let first_hint: i64 = database
        .query_row("SELECT usage_hint(usage_key(?1))", [FIRST], |row| {
            row.get(0)
        })
        .unwrap();
    let second_hint: i64 = database
        .query_row("SELECT usage_hint(usage_key(?1))", [SECOND], |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!(first_hint, i64::from(4_155_425_621_u32 & 0x7fff));
    assert_eq!(second_hint, first_hint);
    let records: i64 = database
        .query_row(
            "SELECT count(*) FROM v12_records WHERE usage_hint(key)=?1",
            [first_hint],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(records, 2);
    let responses: i64 = database
        .query_row(
            "SELECT count(*) FROM v12_records WHERE usage_hint(response)=?1",
            [first_hint],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(responses, 2);
    for id in [FIRST, SECOND] {
        let exact: i64 = database
            .query_row(
                "SELECT count(*) FROM v12_records WHERE response=usage_key(?1)",
                [id],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(
            exact, 1,
            "response {id} must retain its complete identifier"
        );
    }
}

#[test]
fn v12_source_rebuild_invalidates_missing_file_cursor_without_touching_other_source() {
    let (dir, mut store) = empty_store();
    let pricing = Pricing::new(dir.path()).unwrap();
    let home = dir.path().join("fixture-v12-cursor-home");
    let codex_path = home.join("sessions").join("001-codex.jsonl");
    let claude_path = home.join("projects").join("fixture").join("claude.jsonl");
    fs::create_dir_all(codex_path.parent().unwrap()).unwrap();
    fs::create_dir_all(claude_path.parent().unwrap()).unwrap();
    let write_jsonl = |path: &std::path::Path, rows: &[Value]| {
        let mut file = File::create(path).unwrap();
        for row in rows {
            serde_json::to_writer(&mut file, row).unwrap();
            file.write_all(b"\n").unwrap();
        }
    };
    write_jsonl(
        &codex_path,
        &[
            json!({
                "type": "session_meta",
                "timestamp": BASE,
                "payload": {"id": "fixture-v12-cursor-codex"}
            }),
            json!({
                "type": "event_msg",
                "timestamp": BASE + 1,
                "payload": {
                    "type": "token_count",
                    "info": {
                        "model": "fixture-model",
                        "total_token_usage": {
                            "input_tokens": 10,
                            "cached_input_tokens": 0,
                            "output_tokens": 2
                        }
                    }
                }
            }),
        ],
    );
    write_jsonl(
        &claude_path,
        &[
            json!({
                "type": "user",
                "sessionId": "fixture-v12-cursor-claude",
                "uuid": "fixture-v12-cursor-claude-user",
                "timestamp": BASE + 10,
                "message": {"content": "fixture.example.invalid"}
            }),
            json!({
                "type": "assistant",
                "sessionId": "fixture-v12-cursor-claude",
                "uuid": "fixture-v12-cursor-claude-assistant",
                "parentUuid": "fixture-v12-cursor-claude-user",
                "timestamp": BASE + 11,
                "message": {
                    "id": "fixture-v12-cursor-claude-message",
                    "model": "fixture-model",
                    "stop_reason": "end_turn",
                    "usage": {
                        "input_tokens": 10,
                        "output_tokens": 2,
                        "cache_read_input_tokens": 0,
                        "cache_creation_input_tokens": 0
                    }
                }
            }),
        ],
    );

    sessions::sync(
        &mut store,
        &pricing,
        &Settings::default(),
        "codex",
        &home,
        false,
    )
    .unwrap();
    sessions::sync(
        &mut store,
        &pricing,
        &Settings::default(),
        "claude",
        &home,
        false,
    )
    .unwrap();
    let codex_cursor = safe_id(&format!("codex:{}", codex_path.to_string_lossy()));
    let claude_cursor = safe_id(&format!("claude:{}", claude_path.to_string_lossy()));
    let codex_before = store.cursor(&codex_cursor).unwrap().unwrap();
    let claude_before = store.cursor(&claude_cursor).unwrap().unwrap();
    let codex_before_page = store
        .logs(&Filter {
            client: Some("codex".into()),
            source: Some("sessions".into()),
            start: Some(BASE),
            end: Some(BASE + 100),
            ..Filter::default()
        })
        .unwrap();
    assert_eq!(codex_before_page.total, 1);
    let codex_id = codex_before_page.rows[0].id.clone();

    let moved_path = home.join("001-codex.jsonl");
    fs::rename(&codex_path, &moved_path).unwrap();
    sessions::sync(
        &mut store,
        &pricing,
        &Settings::default(),
        "codex",
        &home,
        true,
    )
    .unwrap();
    // What the file told stays, and its cursor does not.
    assert!(store.detail(&codex_id).is_ok());
    assert!(store.cursor(&codex_cursor).unwrap().is_none());
    assert_eq!(
        store.cursor(&claude_cursor).unwrap().as_deref(),
        Some(claude_before.as_str())
    );

    fs::rename(&moved_path, &codex_path).unwrap();
    let restored = sessions::sync(
        &mut store,
        &pricing,
        &Settings::default(),
        "codex",
        &home,
        false,
    )
    .unwrap();
    assert_eq!(restored.imported, 1);
    assert_eq!(
        store
            .logs(&Filter {
                client: Some("codex".into()),
                source: Some("sessions".into()),
                start: Some(BASE),
                end: Some(BASE + 100),
                ..Filter::default()
            })
            .unwrap()
            .total,
        1
    );
    let codex_after = store.cursor(&codex_cursor).unwrap().unwrap();
    assert_ne!(codex_before, codex_after);

    let replay = sessions::sync(
        &mut store,
        &pricing,
        &Settings::default(),
        "codex",
        &home,
        false,
    )
    .unwrap();
    assert_eq!(replay.imported, 0);
    assert_eq!(
        store
            .logs(&Filter {
                client: Some("codex".into()),
                source: Some("sessions".into()),
                start: Some(BASE),
                end: Some(BASE + 100),
                ..Filter::default()
            })
            .unwrap()
            .total,
        1
    );
    sessions::sync(
        &mut store,
        &pricing,
        &Settings::default(),
        "claude",
        &home,
        false,
    )
    .unwrap();
    assert_eq!(
        store.cursor(&claude_cursor).unwrap().as_deref(),
        Some(claude_before.as_str())
    );
}

#[test]
fn v12_corrupt_narrow_body_keeps_the_record_and_isolated_detail_failure() {
    let (dir, mut store) = empty_store();
    let broken = record(
        "fixture-v12-narrow-corrupt",
        "codex",
        BASE,
        Some("fixture-v12-narrow-corrupt-response"),
        10,
        2,
    );
    let healthy = record(
        "fixture-v12-narrow-healthy",
        "codex",
        BASE + 1,
        Some("fixture-v12-narrow-healthy-response"),
        20,
        3,
    );
    store
        .write_batch(&[broken.clone(), healthy.clone()], None)
        .unwrap();
    drop(store);

    let database = Connection::open(dir.path().join("usage.sqlite")).unwrap();
    let rid: i64 = database
        .query_row(
            "SELECT rid FROM v12_records ORDER BY rid LIMIT 1",
            [],
            |row| row.get(0),
        )
        .unwrap();
    database
        .execute(
            "UPDATE v12_records SET body=?1 WHERE rid=?2",
            params![vec![0xff_u8], rid],
        )
        .unwrap();
    drop(database);

    let reopened = Store::open(dir.path()).unwrap();
    assert!(reopened.detail(&broken.id).is_err());
    assert!(reopened.detail(&healthy.id).is_ok());
    drop(reopened);
    let database = Connection::open(dir.path().join("usage.sqlite")).unwrap();
    let body: Vec<u8> = database
        .query_row("SELECT body FROM v12_records WHERE rid=?1", [rid], |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!(body, vec![0xff_u8]);
}

#[test]
fn v12_reclaim_with_a_busy_writer_is_nonfatal() {
    let (dir, mut store) = empty_store();
    let row = record(
        "fixture-v12-busy-reclaim",
        "codex",
        BASE,
        Some("fixture-v12-busy-response"),
        10,
        2,
    );
    store.write_batch(std::slice::from_ref(&row), None).unwrap();
    let lock = Connection::open(dir.path().join("usage.sqlite")).unwrap();
    lock.execute_batch("BEGIN IMMEDIATE").unwrap();
    assert!(store.reclaim_space().is_ok());
    lock.execute_batch("ROLLBACK").unwrap();
    assert!(store.detail(&row.id).is_ok());
}

#[test]
fn v12_interrupted_rebuild_keeps_old_source_until_finish() {
    let (dir, mut store) = empty_store();
    let mut old = record(
        "fixture-v12-interrupted-old",
        "codex",
        BASE,
        Some("fixture-v12-interrupted-old-response"),
        10,
        2,
    );
    old.session_id = Some("fixture-v12-interrupted-session".into());
    let other = record(
        "fixture-v12-interrupted-other",
        "claude",
        BASE + 1,
        Some("fixture-v12-interrupted-other-response"),
        10,
        2,
    );
    store
        .write_batch(
            &[old.clone(), other.clone()],
            Some(("fixture-v12-interrupted-cursor", "old")),
        )
        .unwrap();
    let before = json!({
        "total": store.logs(&Filter::default()).unwrap().total,
        "dashboard": dashboard_value(&store, &all_time()),
    });

    let replacement = record(
        "fixture-v12-interrupted-new",
        "codex",
        BASE + 2,
        Some("fixture-v12-interrupted-new-response"),
        20,
        3,
    );
    let cursor = r#"{"session":"fixture-v12-interrupted-session"}"#;
    store.begin_rebuild("codex").unwrap();
    store
        .stage_rebuild(
            "codex",
            std::slice::from_ref(&replacement),
            Some(("fixture-v12-interrupted-cursor", cursor)),
        )
        .unwrap();
    drop(store);

    let mut resumed = Store::open(dir.path()).unwrap();
    assert_eq!(
        json!({
            "total": resumed.logs(&Filter::default()).unwrap().total,
            "dashboard": dashboard_value(&resumed, &all_time()),
        }),
        before
    );
    assert!(resumed.detail(&old.id).is_ok());
    assert!(resumed.detail(&replacement.id).is_err());
    assert_eq!(
        resumed
            .cursor("fixture-v12-interrupted-cursor")
            .unwrap()
            .as_deref(),
        Some("old")
    );

    resumed.finish_rebuild("codex").unwrap();
    assert!(resumed.detail(&old.id).is_err());
    assert!(resumed.detail(&replacement.id).is_ok());
    assert!(resumed.detail(&other.id).is_ok());
    assert_eq!(
        resumed
            .cursor("fixture-v12-interrupted-cursor")
            .unwrap()
            .as_deref(),
        Some(cursor)
    );
}

#[test]
fn v12_diagnostic_block_compaction_preserves_detail_fields() {
    let (dir, mut store) = empty_store();
    let row = priced_record(
        "fixture-v12-diagnostic-block-equivalence",
        BASE,
        123,
        45,
        "0.12345",
    );
    store.write_batch(std::slice::from_ref(&row), None).unwrap();
    let before = serde_json::to_value(store.detail(&row.id).unwrap()).unwrap();

    let database_path = dir.path().join("usage.sqlite");
    let database = Connection::open(&database_path).unwrap();
    let blob_rows: i64 = database
        .query_row(
            "SELECT count(*) FROM (SELECT body FROM v12_records UNION ALL SELECT body FROM v12_attempt_rows UNION ALL SELECT body FROM v12_session_rows UNION ALL SELECT body FROM v12_original) WHERE typeof(body)='blob'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert!(
        blob_rows > 0,
        "at least one diagnostic payload must start unpacked"
    );
    drop(database);

    compact_diagnostics_until_done(&mut store);
    let after = serde_json::to_value(store.detail(&row.id).unwrap()).unwrap();
    assert_eq!(after, before);

    let database = Connection::open(database_path).unwrap();
    let blocks: i64 = database
        .query_row("SELECT count(*) FROM v12_diagnostics", [], |r| r.get(0))
        .unwrap();
    let packed_rows: i64 = database
        .query_row(
            "SELECT count(*) FROM (SELECT body FROM v12_records UNION ALL SELECT body FROM v12_attempt_rows UNION ALL SELECT body FROM v12_session_rows UNION ALL SELECT body FROM v12_original) WHERE typeof(body)='integer'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert!(blocks > 0);
    assert!(packed_rows > 0);
}

#[test]
fn v12_estimated_duration_survives_storage_and_compaction_and_enters_no_total() {
    let (_dir, mut store) = empty_store();
    let mut estimated = record("fixture-estimated", "antigravity", BASE, None, 100, 20);
    estimated.attempts[0].duration_ms = 0;
    estimated.attempts[0].parse_reasons = vec!["attempt_time_unreported".into()];
    estimated.attempts[0].estimated_duration_ms = Some(24_000);
    let plain = record("fixture-plain", "antigravity", BASE + 1, None, 100, 20);
    store.write_batch(&[estimated, plain], None).unwrap();
    for _ in 0..2 {
        let estimate = |id| store.detail(id).unwrap().attempts[0].estimated_duration_ms;
        assert_eq!(estimate("fixture-estimated"), Some(24_000));
        assert_eq!(estimate("fixture-plain"), None);
        assert_eq!(
            store.dashboard(&all_time()).unwrap().totals.duration_ms,
            100
        );
        compact_diagnostics_until_done(&mut store);
    }
}

#[test]
fn v12_estimated_first_token_survives_storage_and_compaction_and_enters_no_total() {
    let (_dir, mut store) = empty_store();
    let mut estimated = record("fixture-estimated", "claude", BASE, None, 100, 20);
    estimated.attempts[0].estimated_first_token_ms = Some(718);
    let plain = record("fixture-plain", "claude", BASE + 1, None, 100, 20);
    store.write_batch(&[estimated, plain], None).unwrap();
    for _ in 0..2 {
        let estimate = |id| store.detail(id).unwrap().attempts[0].estimated_first_token_ms;
        assert_eq!(estimate("fixture-estimated"), Some(718));
        assert_eq!(estimate("fixture-plain"), None);
        let totals = store.dashboard(&all_time()).unwrap().totals;
        assert_eq!(
            (totals.first_token_sum_ms, totals.first_token_samples),
            (0, 0)
        );
        compact_diagnostics_until_done(&mut store);
    }
}

#[test]
fn v12_antigravity_reasoning_survives_compaction_and_old_snapshots() {
    let (dir, mut writer) = empty_store();
    let mut row = record("fixture-ag-reasoning", "antigravity", BASE, None, 100, 20);
    row.client = "antigravity".into();
    row.attempts[0].tokens.reasoning = Some(9);
    row.attempts[0].generation_ms = Some(900);
    super::antigravity::normalize_record(&mut row);
    writer
        .write_batch(std::slice::from_ref(&row), None)
        .unwrap();
    let reasoning = |store: &Store| {
        let mut values = Vec::new();
        super::storage_v12::scan_client_attempts(
            &store.connection,
            "antigravity",
            BASE,
            BASE + 1000,
            None,
            |attempt| {
                values.push(attempt.tokens.reasoning);
                Ok(())
            },
        )
        .unwrap();
        values
    };
    assert_eq!(reasoning(&writer), vec![Some(9)]);
    compact_diagnostics_until_done(&mut writer);
    assert_eq!(reasoning(&writer), vec![Some(9)]);
    let generation = |store: &Store| -> u64 {
        store
            .connection
            .query_row(
                "SELECT coalesce(sum(generation_ms),0) FROM usage_metrics",
                [],
                |r| r.get(0),
            )
            .unwrap()
    };
    assert_eq!(generation(&writer), 900);
    let reader = Store::reader(dir.path()).unwrap();
    reader
        .snapshot(|snapshot| {
            assert_eq!(reasoning(snapshot), vec![Some(9)]);
            assert_eq!(generation(snapshot), 900);
            row.attempts[0].tokens.reasoning = Some(7);
            row.attempts[0].generation_ms = Some(700);
            writer.write_batch(std::slice::from_ref(&row), None)?;
            compact_diagnostics_until_done(&mut writer);
            assert_eq!(reasoning(&writer), vec![Some(7)]);
            assert_eq!(generation(&writer), 700);
            assert_eq!(generation(snapshot), 900);
            assert_eq!(reasoning(snapshot), vec![Some(9)]);
            Ok(())
        })
        .unwrap();
    assert_eq!(reasoning(&reader), vec![Some(7)]);
    assert_eq!(generation(&reader), 700);
}

#[test]
fn v12_diagnostic_slots_survive_update_delete_cold_and_prune() {
    let (dir, mut store) = empty_store();
    let at = BASE + 80 * DAY;
    let old_at = at - 8 * DAY;
    let mut deleted = priced_record("fixture-v12-diagnostic-delete", old_at, 10, 2, "0.1");
    deleted.client = "codex".into();
    deleted.source = "codex".into();
    deleted.session_id = Some("fixture-v12-emptied".into());
    let survivor = priced_record("fixture-v12-diagnostic-survivor", old_at, 20, 3, "0.2");
    store
        .write_batch(&[deleted.clone(), survivor.clone()], None)
        .unwrap();
    compact_diagnostics_until_done(&mut store);

    let survivor_before = store.detail(&survivor.id).unwrap();
    let mut replacement = deleted.clone();
    replacement.attempts[0].tokens.output = Some(9);
    replacement.attempts[0]
        .transfer
        .as_mut()
        .unwrap()
        .response_hash = Some("fixture-v12-diagnostic-updated-hash".into());
    store
        .write_batch(std::slice::from_ref(&replacement), None)
        .unwrap();
    compact_diagnostics_until_done(&mut store);
    assert_eq!(
        serde_json::to_value(store.detail(&survivor.id).unwrap()).unwrap(),
        serde_json::to_value(&survivor_before).unwrap()
    );

    store.rebuild_empty("codex", "fixture-v12-emptied").unwrap();
    assert!(store.detail(&deleted.id).is_err());
    assert_eq!(
        serde_json::to_value(store.detail(&survivor.id).unwrap()).unwrap(),
        serde_json::to_value(&survivor_before).unwrap()
    );

    store.compact(at).unwrap();
    let cold = store.detail(&survivor.id).unwrap();
    assert!(cold.detail_archived);
    assert_eq!(cold.tokens(), survivor_before.tokens());
    assert_eq!(
        serde_json::to_value(&cold.attempts[0].price).unwrap(),
        serde_json::to_value(&survivor_before.attempts[0].price).unwrap()
    );

    let database = Connection::open(dir.path().join("usage.sqlite")).unwrap();
    database
        .execute(
            "INSERT OR REPLACE INTO metadata(key,value) VALUES('storage_repack','1')",
            [],
        )
        .unwrap();
    drop(database);
    store.reclaim_space().unwrap();
    let after_prune = store.detail(&survivor.id).unwrap();
    assert_eq!(
        serde_json::to_value(&after_prune).unwrap(),
        serde_json::to_value(&cold).unwrap()
    );
    assert!(store.detail(&deleted.id).is_err());
}

#[test]
fn v12_old_snapshot_reads_a_retired_diagnostic_block() {
    let (dir, mut writer) = empty_store();
    let row = priced_record("fixture-v12-diagnostic-snapshot", BASE, 11, 4, "0.11");
    writer
        .write_batch(std::slice::from_ref(&row), None)
        .unwrap();
    compact_diagnostics_until_done(&mut writer);

    let reader = Store::reader(dir.path()).unwrap();
    let expected = serde_json::to_value(reader.detail(&row.id).unwrap()).unwrap();
    reader
        .snapshot(|snapshot| {
            assert_eq!(
                serde_json::to_value(snapshot.detail(&row.id).unwrap()).unwrap(),
                expected
            );
            let mut updated = row.clone();
            updated.attempts[0].transfer.as_mut().unwrap().response_hash =
                Some("fixture-v12-diagnostic-snapshot-new".into());
            writer.write_batch(std::slice::from_ref(&updated), None)?;
            compact_diagnostics_until_done(&mut writer);
            assert_eq!(
                serde_json::to_value(snapshot.detail(&row.id).unwrap()).unwrap(),
                expected
            );
            Ok(())
        })
        .unwrap();
    assert_ne!(
        serde_json::to_value(writer.detail(&row.id).unwrap()).unwrap(),
        expected
    );
}

#[test]
fn v12_corrupt_diagnostic_block_fails_read_and_maintenance_without_delete() {
    let (dir, mut store) = empty_store();
    let row = priced_record("fixture-v12-diagnostic-corrupt-block", BASE, 7, 2, "0.07");
    let survivor = priced_record(
        "fixture-v12-diagnostic-corrupt-survivor",
        BASE + 1,
        8,
        3,
        "0.08",
    );
    store
        .write_batch(&[row.clone(), survivor.clone()], None)
        .unwrap();
    compact_diagnostics_until_done(&mut store);

    let database_path = dir.path().join("usage.sqlite");
    let database = Connection::open(&database_path).unwrap();
    let block: i64 = database
        .query_row(
            "SELECT id FROM v12_diagnostics ORDER BY id LIMIT 1",
            [],
            |r| r.get(0),
        )
        .unwrap();
    drop(database);

    let mut updated = row.clone();
    updated.attempts[0].transfer.as_mut().unwrap().response_hash =
        Some("fixture-v12-diagnostic-corrupt-updated".into());
    store
        .write_batch(std::slice::from_ref(&updated), None)
        .unwrap();
    compact_diagnostics_until_done(&mut store);
    drop(store);

    let database = Connection::open(&database_path).unwrap();
    database
        .execute(
            "UPDATE v12_diagnostics SET body=?1 WHERE id=?2",
            params![vec![0xff_u8], block],
        )
        .unwrap();
    drop(database);

    let mut reopened = Store::open(dir.path()).unwrap();
    assert!(reopened.detail(&survivor.id).is_err());
    let database = Connection::open(&database_path).unwrap();
    database
        .execute(
            "INSERT OR REPLACE INTO metadata(key,value) VALUES('storage_repack','1')",
            [],
        )
        .unwrap();
    drop(database);
    compact_diagnostics_until_done(&mut reopened);
    assert!(reopened.reclaim_space().is_err());
    drop(reopened);

    let database = Connection::open(database_path).unwrap();
    let body: Vec<u8> = database
        .query_row(
            "SELECT body FROM v12_diagnostics WHERE id=?1",
            [block],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(body, vec![0xff_u8]);
}

#[test]
fn v12_uuid_identifiers_survive_diagnostic_compaction_losslessly() {
    const RECORD_ID: &str = "123e4567-e89b-12d3-a456-426614174000";
    const RESPONSE_ID: &str = "123e4567-e89b-12d3-a456-426614174001";
    const SESSION_ID: &str = "123e4567-e89b-12d3-a456-426614174002";
    const ATTEMPT_ID: &str = "123e4567-e89b-12d3-a456-426614174003";

    let (_dir, mut store) = empty_store();
    let mut row = priced_record(RECORD_ID, BASE, 8, 3, "0.08");
    row.session_id = Some(SESSION_ID.into());
    row.attempts[0].id = ATTEMPT_ID.into();
    row.attempts[0].response_id = Some(RESPONSE_ID.into());
    row.attempts[0].thread_hash = Some("123e4567-e89b-12d3-a456-426614174004".into());
    store.write_batch(std::slice::from_ref(&row), None).unwrap();
    let before = store.detail(RECORD_ID).unwrap();
    compact_diagnostics_until_done(&mut store);
    let after = store.detail(RECORD_ID).unwrap();

    assert_eq!(after.id, RECORD_ID);
    assert_eq!(after.session_id.as_deref(), Some(SESSION_ID));
    assert_eq!(after.attempts[0].id, ATTEMPT_ID);
    assert_eq!(after.attempts[0].response_id.as_deref(), Some(RESPONSE_ID));
    assert_eq!(
        after.attempts[0].thread_hash.as_deref(),
        Some("123e4567-e89b-12d3-a456-426614174004")
    );
    assert_eq!(
        serde_json::to_value(&after).unwrap(),
        serde_json::to_value(&before).unwrap()
    );
}

#[test]
fn native_reads_backfill_counts_and_archive_match_legacy() {
    let dir = tempfile::tempdir().unwrap();
    let pricing = Pricing::new(&dir.path().join("prices")).unwrap();
    let rows: Vec<_> = (0..137)
        .map(|i| {
            let mut r = record(
                &format!("fixture-native-read-{i}"),
                "codex",
                BASE + i,
                None,
                100 + i as u64,
                20,
            );
            r.attempts[0].requested_model = Some("gpt-4o".into());
            r.attempts[0].response_model = Some("gpt-4o".into());
            r.attempts[0].pricing_model = Some("gpt-4o".into());
            r
        })
        .collect();
    let mut store = Store::open(&dir.path().join("native")).unwrap();
    store.write_batch(&rows, None).unwrap();
    store
        .connection
        .execute("UPDATE v12_rows SET effective=2 WHERE time%3=0", [])
        .unwrap();
    store
        .connection
        .execute("UPDATE v12_rows SET effective=0 WHERE time%3=1", [])
        .unwrap();
    assert_eq!(store.source_counts("codex").unwrap(), (46, 46, 0));
    assert_eq!(store.source_counts("missing").unwrap(), (0, 0, 0));
    store.backfill(&pricing).unwrap();
    assert!(store.detail(&rows[0].id).unwrap().attempts[0]
        .price
        .is_some());
    store
        .logs(&Filter {
            page: 2,
            ..Default::default()
        })
        .unwrap();
    let before = store.dashboard(&Filter::default()).unwrap().totals;
    for chunk in rows.chunks(50) {
        store
            .archive_batch(&chunk.iter().map(|r| r.id.clone()).collect::<Vec<_>>())
            .unwrap();
    }
    let after = store.dashboard(&Filter::default()).unwrap().totals;
    assert_eq!(
        serde_json::to_value(&before).unwrap(),
        serde_json::to_value(&after).unwrap()
    );
}

#[test]
fn native_archive_preserves_all_scopes_operations_and_receipts() {
    let dir = tempfile::tempdir().unwrap();
    let mut rows = Vec::new();
    for (i, source) in ["proxy", "codex", "grok"].into_iter().enumerate() {
        for (j, operation) in [
            Operation::Model,
            Operation::Compaction,
            Operation::WebSearch,
        ]
        .into_iter()
        .enumerate()
        {
            let n = i * 3 + j;
            let mut row = priced_record(
                &format!("fixture-archive-op-{n}"),
                BASE + (n % 2) as i64 * DAY,
                100 + n as u64,
                20,
                "0.012",
            );
            row.source = source.into();
            if source == "grok" {
                row.client = "grok".into();
            }
            row.attempts[0].operation = operation;
            rows.push(row);
        }
    }
    let mut duplicate = rows[0].clone();
    duplicate.id = "fixture-archive-duplicate".into();
    duplicate.source = "codex".into();
    duplicate.attempts[0].id = "fixture-duplicate-attempt".into();
    rows.push(duplicate);
    let root = dir.path().join("native");
    let mut store = Store::open(&root).unwrap();
    store.write_batch(&rows, None).unwrap();
    assert!(store
        .detail("fixture-archive-duplicate")
        .unwrap()
        .duplicate_of
        .is_some());
    let filters: Vec<_> = [None, Some("proxy"), Some("sessions"), Some("grok_sessions")]
        .into_iter()
        .flat_map(|scope| {
            [None, Some("model"), Some("compaction"), Some("web_search")]
                .into_iter()
                .map(move |op| Filter {
                    source: scope.map(str::to_owned),
                    operation: op.map(str::to_owned),
                    ..Filter::default()
                })
        })
        .collect();
    let totals = |s: &Store| {
        filters
            .iter()
            .map(|f| serde_json::to_value(s.dashboard(f).unwrap().totals).unwrap())
            .collect::<Vec<_>>()
    };
    let before = totals(&store);
    store
        .archive_batch(&rows.iter().map(|r| r.id.clone()).collect::<Vec<_>>())
        .unwrap();
    assert_eq!(totals(&store), before);
    let receipts: Vec<(String, String, Option<String>, String)> = store
        .connection
        .prepare("SELECT usage_text(id),operation,usage_text(signature),source FROM receipts ORDER BY usage_text(id)")
        .unwrap()
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    for row in &rows {
        assert_eq!(
            receipts.iter().find(|r| r.0 == row.id).unwrap().1,
            row.final_attempt().unwrap().operation.as_str()
        );
    }
    drop(store);
    assert_eq!(totals(&Store::open(&root).unwrap()), before);
}

#[test]
fn migration_preserves_links_to_already_archived_records() {
    let dir = tempfile::tempdir().unwrap();
    let mut old = Store::open(dir.path()).unwrap();
    let proxy = record(
        "fixture-archived-proxy",
        "proxy",
        BASE,
        Some("fixture-archived-response"),
        100,
        20,
    );
    let session = record(
        "fixture-archived-session",
        "codex",
        BASE + 1,
        Some("fixture-archived-response"),
        100,
        20,
    );
    old.write_batch(&[proxy.clone(), session.clone()], None)
        .unwrap();
    old.archive_batch(std::slice::from_ref(&proxy.id)).unwrap();
    assert_eq!(
        old.detail(&session.id).unwrap().duplicate_of.as_deref(),
        Some(proxy.id.as_str())
    );
    let snapshot = |store: &Store| json!({"page":page_value(store,&all_time()),"dashboard":dashboard_value(store,&all_time()),"detail":store.detail(&session.id).unwrap()});
    let before = snapshot(&old);
    drop(old);
    let mut resumed = Store::open(dir.path()).unwrap();
    while resumed.compact_storage_batch().unwrap() {}
    assert_eq!(
        resumed.detail(&session.id).unwrap().duplicate_of.as_deref(),
        Some(proxy.id.as_str())
    );
    assert_eq!(snapshot(&resumed), before);
}

#[test]
fn requested_models_count_what_gateway_clients_asked_for_not_what_was_priced() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(dir.path()).unwrap();
    let row = |id: &str, client: &str, source: &str, at: i64, asked: &[&str]| Record {
        id: id.into(),
        client: client.into(),
        source: source.into(),
        started_at: at,
        completed: true,
        attempts: asked
            .iter()
            .enumerate()
            .map(|(n, model)| Attempt {
                requested_model: Some((*model).into()),
                upstream_model: Some("fixture-upstream".into()),
                ..attempt(&format!("{id}-{n}"), source, at, None, 5, 3)
            })
            .collect(),
        ..Default::default()
    };
    store
        .write_batch(
            &[
                // A retried request counts once, under its final attempt.
                row("a", "claude", "proxy", BASE + 1, &["claude-opus-4-8"; 2]),
                row("b", "claude", "proxy", BASE + 2, &["claude-opus-4-8"]),
                row("c", "claude", "proxy", BASE + 3, &["claude-haiku-4-5"]),
                row("d", "claude", "proxy", BASE - DAY, &["claude-old"]),
                row("e", "codex", "proxy", BASE + 4, &["gpt-fixture"]),
                row("f", "claude", "claude", BASE + 5, &["claude-session"]),
            ],
            None,
        )
        .unwrap();
    let models = |limit| {
        super::storage_v12::requested_models(&store.connection, "claude", BASE, limit).unwrap()
    };
    assert_eq!(
        models(50),
        [
            ("claude-opus-4-8".to_owned(), 2),
            ("claude-haiku-4-5".to_owned(), 1)
        ]
    );
    assert_eq!(models(1).len(), 1);
}

fn attempt_shapes(store: &Store) -> u64 {
    store
        .connection
        .query_row(
            "SELECT count(DISTINCT shape) FROM v12_attempt_rows",
            [],
            |r| r.get(0),
        )
        .unwrap()
}

fn shapes_holding_raw_input(store: &Store) -> usize {
    let mut stmt = store
        .connection
        .prepare("SELECT value FROM v12_dictionary")
        .unwrap();
    let values: Vec<Vec<u8>> = stmt
        .query_map([], |r| r.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    values
        .iter()
        .filter_map(|value| super::body_wire::decode(&value[32..]))
        .filter(|shape| shape.get("rawInputTokens").is_some())
        .count()
}

/// Every request as storage holds it apart from where a shape or a diagnostic
/// is kept: the loaded value, the row of the request, and the measures and
/// first token of each attempt.
fn stored_requests(store: &Store) -> Value {
    let c = &store.connection;
    let texts = |sql: &str| -> Vec<String> {
        let mut stmt = c.prepare(sql).unwrap();
        let width = stmt.column_count();
        let rows = stmt
            .query_map([], |r| {
                (0..width)
                    .map(|i| {
                        r.get::<_, rusqlite::types::Value>(i)
                            .map(|v| format!("{v:?}"))
                    })
                    .collect::<rusqlite::Result<Vec<_>>>()
            })
            .unwrap();
        rows.map(|row| row.unwrap().join("|")).collect()
    };
    let rids: Vec<i64> = c
        .prepare("SELECT rid FROM v12_rows ORDER BY rid")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    json!({
        "loaded": rids.iter().map(|rid| super::storage_v12::load(c, *rid).unwrap()).collect::<Vec<_>>(),
        "rows": texts("SELECT rid,key,client,source,time,response,signature,effective,duplicate,archived_duplicate,sequence,shape,session,state FROM v12_rows ORDER BY rid"),
        "attempts": texts("SELECT owner,ordinal,measure,first_token FROM v12_attempt_rows UNION ALL SELECT owner,ordinal,measure,first_token FROM v12_session_rows ORDER BY 1,2"),
        "measures": texts("SELECT * FROM v12_measures ORDER BY id"),
        "reported": texts("SELECT owner,ordinal,inclusive_input,input,output,cache_read,cache_write,cache_write_5m,cache_write_1h,image_input,image_output,audio_input,audio_output,cost,unpriced,duration,first_token,repeat_count,provider,model,status,stream,operation,mask & ~12,metrics_changed FROM v12_original ORDER BY 1,2"),
    })
}

/// Stores every attempt the way releases before the counter moved did: the
/// counter inside the shape, a shape per row, and absent from the diagnostic.
fn move_raw_input_into_shapes(connection: &Connection) -> usize {
    let mut moved = 0;
    for (index, table) in ["v12_attempt_rows", "v12_session_rows", "v12_original"]
        .into_iter()
        .enumerate()
    {
        let rows: Vec<(i64, i64, i64, Vec<u8>)> = connection
            .prepare(&format!(
                "SELECT a.owner,a.ordinal,a.shape,d.value FROM {table} a JOIN v12_dictionary d ON d.id=a.shape ORDER BY a.owner,a.ordinal"
            ))
            .unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        for (owner, ordinal, shape, value) in rows {
            let mut fields = super::body_wire::decode(&value[32..]).unwrap();
            assert!(fields.get("rawInputTokens").is_none());
            fields["rawInputTokens"] = json!(1_000_000 * (index as i64 + 1) + owner * 10 + ordinal);
            let payload = super::body_wire::encode_v13(&fields);
            let mut bytes = Sha256::digest(&payload).to_vec();
            bytes.extend(payload);
            connection
                .execute("INSERT INTO v12_dictionary(value) VALUES(?1)", [&bytes])
                .unwrap();
            let legacy = connection.last_insert_rowid();
            if table != "v12_original" {
                connection
                    .execute(
                        "INSERT INTO v12_dimensions SELECT ?1,provider,model,status,stream,operation FROM v12_dimensions WHERE shape=?2",
                        params![legacy, shape],
                    )
                    .unwrap();
            }
            connection
                .execute(
                    &format!("UPDATE {table} SET shape=?1 WHERE owner=?2 AND ordinal=?3"),
                    params![legacy, owner, ordinal],
                )
                .unwrap();
            moved += 1;
        }
    }
    moved
}

#[test]
fn requests_differing_only_in_the_raw_input_counter_share_one_attempt_shape() {
    let (dir, mut store) = empty_store();
    let rows: Vec<_> = [Some(11_u64), Some(2_200), None]
        .into_iter()
        .enumerate()
        .map(|(i, raw)| {
            let mut row = priced_record(
                &format!("fixture-raw-input-{i}"),
                BASE + i as i64 * 1_000,
                100,
                20,
                "1.4",
            );
            row.attempts[0].raw_input_tokens = raw;
            row.attempts[0].input_basis = Some("inclusive".into());
            row
        })
        .collect();
    store.write_batch(&rows, None).unwrap();
    assert_eq!(attempt_shapes(&store), 1);
    assert_eq!(shapes_holding_raw_input(&store), 0);
    let saved: Vec<_> = rows
        .iter()
        .map(|row| serde_json::to_value(store.detail(&row.id).unwrap()).unwrap())
        .collect();
    for (row, saved) in rows.iter().zip(&saved) {
        assert_eq!(
            saved["attempts"][0]["rawInputTokens"],
            json!(row.attempts[0].raw_input_tokens)
        );
        assert_eq!(saved["attempts"][0]["inputBasis"], "inclusive");
    }

    compact_diagnostics_until_done(&mut store);
    drop(store);
    let store = Store::open(dir.path()).unwrap();
    for (row, saved) in rows.iter().zip(&saved) {
        assert_eq!(
            &serde_json::to_value(store.detail(&row.id).unwrap()).unwrap(),
            saved
        );
    }
}

#[test]
fn gateway_reported_metadata_keeps_its_own_raw_input_counter() {
    let (_dir, mut store) = empty_store();
    let cases = [
        (Some(40_u64), Some(55_u64), false),
        (None, Some(55), false),
        (Some(40), None, true),
        (Some(40), Some(40), true),
    ];
    let mut rows = Vec::new();
    for (i, (reported, completed, metering)) in cases.into_iter().enumerate() {
        let mut row = priced_record(
            &format!("fixture-raw-original-{i}"),
            BASE + i as i64 * 1_000,
            100,
            20,
            "1.4",
        );
        row.attempts[0].raw_input_tokens = completed;
        let mut original = row.attempts[0].clone();
        original.raw_input_tokens = reported;
        if metering {
            // The gateway's own values may also differ in what was measured.
            original.tokens.output = None;
            original.price = None;
        }
        row.gateway_reported = Some(original);
        let tx = store.connection.transaction().unwrap();
        super::storage_v12::save(&tx, &row, 1, i as i64 + 1).unwrap();
        tx.commit().unwrap();
        rows.push(row);
    }
    // Where the counter is the only difference, no shape is added for it.
    assert_eq!(attempt_shapes(&store), 1);
    assert_eq!(shapes_holding_raw_input(&store), 0);
    for packed in [false, true] {
        if packed {
            compact_diagnostics_until_done(&mut store);
        }
        for row in &rows {
            assert_eq!(
                serde_json::to_value(store.detail(&row.id).unwrap()).unwrap(),
                serde_json::to_value(row).unwrap(),
                "{} packed={packed}",
                row.id
            );
        }
    }
}

#[test]
fn shapes_saved_with_the_raw_input_counter_are_converted_in_resumable_batches() {
    let (dir, mut store) = empty_store();
    let mut rows: Vec<_> = (0..5)
        .map(|i| {
            priced_record(
                &format!("fixture-legacy-shape-{i}"),
                BASE + i * 1_000,
                100 + i as u64,
                20,
                "1.4",
            )
        })
        .collect();
    let mut retried = priced_record("fixture-legacy-shape-retried", BASE + 6_000, 30, 4, "0.5");
    let mut failed = retried.attempts[0].clone();
    failed.id = "fixture-legacy-shape-failed-attempt".into();
    failed.status = Some(503);
    failed.outcome = "failed".into();
    retried.attempts.insert(0, failed);
    rows.push(retried);
    // A gateway row without usage, completed by its session: the merged attempt
    // and the gateway's original metadata each have a shape of their own.
    let mut gateway = record(
        "fixture-legacy-shape-gateway",
        "proxy",
        BASE + 7_000,
        Some("fixture-legacy-shape-response"),
        0,
        0,
    );
    gateway.attempts[0].tokens = Tokens::default();
    rows.push(gateway);
    rows.push(record(
        "fixture-legacy-shape-session",
        "codex",
        BASE + 7_001,
        Some("fixture-legacy-shape-response"),
        100,
        20,
    ));
    store.write_batch(&rows, None).unwrap();
    // An Antigravity request stored before cache reads nobody reported were
    // written as zero: it loads with zero and is counted with none.
    let mut app = record(
        "fixture-legacy-shape-app",
        "antigravity",
        BASE + 8_000,
        None,
        100,
        20,
    );
    app.client = "antigravity".into();
    let tx = store.connection.transaction().unwrap();
    super::storage_v12::save(&tx, &app, 1, 1_000).unwrap();
    tx.commit().unwrap();
    rows.push(app);
    assert!(store
        .detail("fixture-legacy-shape-gateway")
        .unwrap()
        .gateway_reported
        .is_some());
    compact_diagnostics_until_done(&mut store);
    store.reclaim_space().unwrap();
    let current_shapes = attempt_shapes(&store);

    let moved = move_raw_input_into_shapes(&store.connection);
    assert_eq!(moved, 11);
    assert_eq!(shapes_holding_raw_input(&store), moved);
    store
        .connection
        .execute("DELETE FROM metadata WHERE key='storage_shapes'", [])
        .unwrap();
    let snapshot = |store: &Store| {
        let scope = |source: &str| Filter {
            source: Some(source.into()),
            ..all_time()
        };
        json!({
            "details": rows.iter().map(|row| store.detail(&row.id).unwrap()).collect::<Vec<_>>(),
            "all": page_value(store, &all_time()),
            "proxy": page_value(store, &scope("proxy")),
            "sessions": page_value(store, &scope("sessions")),
            "dashboard": dashboard_value(store, &all_time()),
            "proxyDashboard": dashboard_value(store, &scope("proxy")),
            "sessionsDashboard": dashboard_value(store, &scope("sessions")),
            "appDashboard": dashboard_value(store, &Filter {
                client: Some("antigravity".into()),
                ..all_time()
            }),
            "stored": stored_requests(store),
        })
    };
    let before = snapshot(&store);
    let app = serde_json::to_value(store.detail("fixture-legacy-shape-app").unwrap()).unwrap();
    assert_eq!(app["attempts"][0]["tokens"]["cacheRead"], 0);
    assert_eq!(
        before["appDashboard"]["totals"]["tokens"]["cacheRead"],
        Value::Null,
        "cache reads nobody reported are not a count of zero"
    );
    let counters: Vec<_> = before["details"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|row| {
            row["attempts"]
                .as_array()
                .unwrap()
                .iter()
                .chain(row.get("gatewayReported"))
                .map(|attempt| attempt["rawInputTokens"].as_u64().unwrap())
                .collect::<Vec<_>>()
        })
        .collect();
    assert_eq!(counters.len(), moved);
    assert_eq!(
        counters
            .iter()
            .collect::<std::collections::BTreeSet<_>>()
            .len(),
        moved
    );

    // One small batch, then the process stops before the rest.
    assert!(super::storage_v12::reshape_batch(&store.connection, 2).unwrap());
    store.reclaim_space().unwrap();
    assert_eq!(
        store.maintenance_status().as_deref(),
        Some("用量存储正在回收空间"),
        "pruning waits for the last batch"
    );
    assert!(shapes_holding_raw_input(&store) >= moved);
    drop(store);

    let mut store = Store::open(dir.path()).unwrap();
    assert_eq!(snapshot(&store), before);
    let mut batches = 0;
    while store.compact_storage_batch().unwrap() {
        batches += 1;
        assert!(batches < 64, "shape conversion did not finish");
    }
    assert_eq!(snapshot(&store), before);
    store.reclaim_space().unwrap();
    assert_eq!(store.maintenance_status(), None);
    assert_eq!(snapshot(&store), before);
    assert_eq!(shapes_holding_raw_input(&store), 0);
    assert_eq!(attempt_shapes(&store), current_shapes);
    assert!(!store.compact_storage_batch().unwrap());
    drop(store);
    assert_eq!(snapshot(&Store::open(dir.path()).unwrap()), before);
}

fn stored_count(store: &Store, sql: &str) -> i64 {
    store
        .connection
        .query_row(sql, [], |row| row.get(0))
        .unwrap()
}
fn set_ago(store: &Store, key: &str, ago: i64) {
    store
        .connection
        .execute(
            "INSERT OR REPLACE INTO metadata VALUES(?1,?2)",
            rusqlite::params![key, (super::model::now() - ago).to_string()],
        )
        .unwrap();
}
const HOUR: i64 = 3_600_000;
const UNPACKED: &str =
    "SELECT count(*) FROM v12_attempt_rows WHERE typeof(body)='blob' AND body<>x'00'";
const DIRTY: &str = "SELECT count(*) FROM metadata WHERE key='storage_dirty'";
const ORPHANS: &str = "SELECT count(*) FROM price_bases WHERE hash LIKE 'fixture-orphan%'";

#[test]
fn diagnostics_are_packed_once_they_fill_a_block_or_an_hour_after_the_last() {
    let (dir, mut store) = empty_store();
    let rows: Vec<_> = (0..310)
        .map(|n| {
            let mut row = record(
                &format!("fixture-pack-{n}"),
                "proxy",
                BASE + n,
                None,
                100,
                10,
            );
            row.attempts[0].thread_hash = Some(format!("fixture-thread-{n}"));
            row
        })
        .collect();
    let details = |store: &Store| -> Vec<_> {
        rows.iter()
            .filter_map(|row| store.detail(&row.id).ok())
            .collect()
    };
    store.write_batch(&rows[..5], None).unwrap();
    compact_diagnostics_until_done(&mut store);
    assert_eq!(stored_count(&store, UNPACKED), 0);

    // Too few to fill a block wait, read as they are, and hold up nothing.
    store.write_batch(&rows[5..10], None).unwrap();
    let before = details(&store);
    assert!(!store.compact_storage_batch().unwrap());
    assert!(!store.archive_details_step(BASE).unwrap());
    assert_eq!(stored_count(&store, UNPACKED), 5);
    store
        .connection
        .execute_batch(
            "INSERT INTO price_bases(hash,body) VALUES('fixture-orphan','{}');
             INSERT OR IGNORE INTO metadata VALUES('storage_dirty','1');",
        )
        .unwrap();
    store.reclaim_space().unwrap();
    assert_eq!(stored_count(&store, ORPHANS), 0);
    assert_eq!(stored_count(&store, UNPACKED), 5);
    assert_eq!(json!(details(&store)), json!(before));

    // The blocks they fill are packed at once, and the rest wait on. Packing
    // leaves nothing to look for.
    store.write_batch(&rows[10..], None).unwrap();
    let before = details(&store);
    store
        .connection
        .execute("DELETE FROM metadata WHERE key='storage_dirty'", [])
        .unwrap();
    compact_diagnostics_until_done(&mut store);
    assert_eq!(stored_count(&store, UNPACKED), 305 - 256);
    assert_eq!(stored_count(&store, DIRTY), 0);
    set_ago(&store, "storage_packed", HOUR - 60_000);
    assert!(!store.compact_storage_batch().unwrap());
    set_ago(&store, "storage_packed", HOUR);
    assert!(store.compact_storage_batch().unwrap());
    assert_eq!(stored_count(&store, UNPACKED), 0);
    assert_eq!(json!(details(&store)), json!(before));
    drop(store);
    assert_eq!(
        json!(details(&Store::open(dir.path()).unwrap())),
        json!(before)
    );
}

#[test]
fn what_nothing_refers_to_is_looked_for_once_a_day() {
    let (_dir, mut store) = empty_store();
    compact_diagnostics_until_done(&mut store);
    let tidy = |store: &mut Store| {
        compact_diagnostics_until_done(store);
        store.reclaim_space().unwrap();
    };
    let mut row = record("fixture-orphans", "proxy", BASE, None, 100, 10);
    let mut save = |store: &mut Store, output: u64| {
        row.attempts[0].tokens.output = Some(output);
        store.write_batch(std::slice::from_ref(&row), None).unwrap();
        store
            .connection
            .execute(
                "INSERT INTO price_bases(hash,body) VALUES(?1,'{}')",
                [format!("fixture-orphan-{output}")],
            )
            .unwrap();
    };
    // A record written again leaves its former values behind.
    save(&mut store, 1);
    save(&mut store, 2);
    assert_eq!(stored_count(&store, DIRTY), 1);
    assert!(store.needs_reclaim().unwrap());
    tidy(&mut store);
    assert_eq!(stored_count(&store, ORPHANS), 0);
    assert_eq!(stored_count(&store, DIRTY), 0);
    assert_eq!(stored_count(&store, "SELECT count(*) FROM v12_measures"), 1);

    // Within the day what is left behind waits, and so does the mark.
    save(&mut store, 3);
    tidy(&mut store);
    assert!(!store.needs_reclaim().unwrap());
    assert_eq!(stored_count(&store, ORPHANS), 1);
    assert_eq!(stored_count(&store, DIRTY), 1);
    set_ago(&store, "storage_pruned", DAY);
    assert!(store.needs_reclaim().unwrap());
    tidy(&mut store);
    assert_eq!(stored_count(&store, ORPHANS), 0);
    assert_eq!(stored_count(&store, DIRTY), 0);

    // A file that is written again as a whole does not wait for the day.
    save(&mut store, 4);
    store
        .connection
        .execute("INSERT INTO metadata VALUES('storage_repack','1')", [])
        .unwrap();
    tidy(&mut store);
    assert_eq!(stored_count(&store, ORPHANS), 0);
}

#[test]
fn a_short_log_is_left_to_sqlite_where_no_page_is_free() {
    let (dir, mut store) = empty_store();
    compact_diagnostics_until_done(&mut store);
    store.reclaim_space().unwrap();
    assert_eq!(stored_count(&store, "PRAGMA freelist_count"), 0);
    let row = record("fixture-log", "proxy", BASE, None, 100, 10);
    store.write_batch(&[row], None).unwrap();
    let file = || std::fs::read(dir.path().join("usage.sqlite")).unwrap();
    let before = file();
    store.reclaim_space().unwrap();
    assert!(file() == before, "the log was copied over");
    assert_eq!(store.maintenance_status(), None);
}

#[test]
fn the_days_before_a_boundary_are_summed_up_once_and_again_for_a_late_record() {
    let (_dir, mut store) = empty_store();
    let cutoff = BASE + 10 * DAY;
    let row = |name: &str, at: i64| priced_record(name, at, 100, 10, "0.1");
    let sum_up = |store: &mut Store| {
        let mut steps = 0;
        while store.archive_daily_step(cutoff).unwrap() {
            steps += 1;
        }
        steps
    };
    store
        .write_batch(
            &[row("fixture-early", BASE), row("fixture-new", cutoff)],
            None,
        )
        .unwrap();
    assert_eq!(sum_up(&mut store), 1);
    let written = |store: &Store| stored_count(store, "SELECT total_changes()");
    let before = written(&store);
    assert_eq!(sum_up(&mut store), 0);
    assert_eq!(written(&store), before);
    // One from after the boundary changes nothing of that; a late one from
    // before it does.
    store
        .write_batch(&[row("fixture-newer", cutoff + 1)], None)
        .unwrap();
    assert_eq!(sum_up(&mut store), 0);
    store
        .write_batch(&[row("fixture-late", BASE + DAY)], None)
        .unwrap();
    assert_eq!(sum_up(&mut store), 1);
    assert_eq!(stored_count(&store, "SELECT count(*) FROM v12_rows"), 2);
    // So does the next day.
    let next = cutoff + DAY;
    assert!(store.archive_daily_step(next).unwrap());
    assert_eq!(stored_count(&store, "SELECT count(*) FROM v12_rows"), 0);
}
