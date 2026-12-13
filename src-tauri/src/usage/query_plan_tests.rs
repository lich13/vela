//! Synthetic-only checks for the usage query plans and projection grains.
//! The trace records only SQL text needed for EXPLAIN; output is restricted to
//! plan nodes, index names, row counts, and synthetic storage size.

use super::super::model::{Attempt, Filter, Operation, Record, Tokens, Totals, OWN_ENTRY_KEY};
use super::*;
use rusqlite::{ffi, Connection};
use std::{
    collections::BTreeSet,
    ffi::CStr,
    os::raw::{c_int, c_void},
    panic::{catch_unwind, AssertUnwindSafe},
    ptr,
};

const DAY_MS: i64 = 86_400_000;
const BASE: i64 = 1_700_000_000_000;
const PLAN_ROWS: u64 = 64;

fn fixture_record(index: u64, source: &str, at: i64) -> Record {
    let operation = match index % 3 {
        1 => Operation::WebSearch,
        2 => Operation::Compaction,
        _ => Operation::Model,
    };
    let model = format!("fixture-model-{}", index % 8);
    let status: Option<u16> = (source == "proxy").then_some(match index % 4 {
        0 => 200,
        1 => 201,
        2 => 429,
        _ => 500,
    });
    Record {
        id: format!("fixture-query-{index:06}"),
        client: format!("fixture-client-{}", index % 8),
        source: source.into(),
        started_at: at,
        completed: true,
        attempts: vec![Attempt {
            id: format!("fixture-query-attempt-{index:06}"),
            provider: (source == "proxy").then(|| format!("fixture-provider-{}", index % 8)),
            requested_model: Some(model.clone()),
            response_model: Some(model.clone()),
            pricing_model: Some(model),
            response_id: Some(format!("fixture-query-response-{index:06}")),
            status,
            outcome: if status.is_some() {
                "success"
            } else {
                "session"
            }
            .into(),
            started_at: at,
            duration_ms: 500 + index % 200,
            first_token_ms: (source == "proxy").then_some(50),
            stream: source == "proxy",
            transport: if source == "proxy" { "http" } else { "session" }.into(),
            operation,
            tokens: Tokens {
                input: Some(100 + index % 100),
                output: Some(2 + index % 7),
                ..Tokens::default()
            },
            ..Attempt::default()
        }],
        ..Record::default()
    }
}

fn logical_record(id: &str, source: &str, response: &str, input: u64, at: i64) -> Record {
    Record {
        id: id.into(),
        client: "fixture-client".into(),
        source: source.into(),
        started_at: at,
        completed: true,
        attempts: vec![Attempt {
            id: format!("{id}-attempt"),
            provider: (source == "proxy").then(|| "fixture-provider".into()),
            requested_model: Some("fixture-model".into()),
            response_model: Some("fixture-model".into()),
            pricing_model: Some("fixture-model".into()),
            response_id: Some(response.into()),
            status: (source == "proxy").then_some(200),
            outcome: "success".into(),
            started_at: at,
            duration_ms: 1_000,
            first_token_ms: (source == "proxy").then_some(100),
            stream: source == "proxy",
            transport: if source == "proxy" { "http" } else { "session" }.into(),
            operation: Operation::Model,
            tokens: Tokens {
                input: Some(input),
                output: Some(2),
                ..Tokens::default()
            },
            ..Attempt::default()
        }],
        ..Record::default()
    }
}

#[derive(Default)]
struct TraceCapture {
    statements: Vec<String>,
    failed: bool,
}

struct SqliteAllocation(*mut std::os::raw::c_char);

impl Drop for SqliteAllocation {
    fn drop(&mut self) {
        unsafe { ffi::sqlite3_free(self.0.cast::<c_void>()) };
    }
}

fn plan_candidate(sql: &str) -> bool {
    let sql = sql.trim_start().to_ascii_lowercase();
    let touches_usage = [
        " records",
        " daily",
        " usage_metrics",
        " receipts",
        " v12_records",
        " v12_rows",
    ]
    .iter()
    .any(|table| sql.contains(table));
    touches_usage
        && (sql.starts_with("select ")
            || sql.starts_with("with ")
            || sql.starts_with("delete from records ")
            || sql.starts_with("delete from v12_records ")
            || sql.starts_with("delete from usage_metrics ")
            || sql.starts_with("insert or ignore into receipts(")
            || sql.starts_with("insert or ignore into receipts "))
}

unsafe extern "C" fn trace_statement(
    event: u32,
    context: *mut c_void,
    statement: *mut c_void,
    _detail: *mut c_void,
) -> c_int {
    if event != ffi::SQLITE_TRACE_STMT || context.is_null() || statement.is_null() {
        return ffi::SQLITE_OK;
    }
    let capture = context.cast::<TraceCapture>();
    let result = catch_unwind(AssertUnwindSafe(|| {
        let expanded = ffi::sqlite3_expanded_sql(statement.cast::<ffi::sqlite3_stmt>());
        if expanded.is_null() {
            (*capture).failed = true;
            return;
        }
        let expanded = SqliteAllocation(expanded);
        let sql = CStr::from_ptr(expanded.0).to_string_lossy().into_owned();
        if plan_candidate(&sql) {
            (*capture).statements.push(sql);
        }
    }));
    if result.is_err() {
        (*capture).failed = true;
    }
    ffi::SQLITE_OK
}

struct TraceGuard<'a> {
    store: &'a mut Store,
    capture: Box<TraceCapture>,
    active: bool,
}

impl<'a> TraceGuard<'a> {
    fn new(store: &'a mut Store) -> Self {
        let mut capture = Box::<TraceCapture>::default();
        let context = (&mut *capture as *mut TraceCapture).cast::<c_void>();
        let result = unsafe {
            ffi::sqlite3_trace_v2(
                store.connection.handle(),
                ffi::SQLITE_TRACE_STMT,
                Some(trace_statement),
                context,
            )
        };
        assert_eq!(result, ffi::SQLITE_OK, "could not enable SQLite trace");
        Self {
            store,
            capture,
            active: true,
        }
    }

    fn store(&mut self) -> &mut Store {
        self.store
    }

    fn disable(&mut self) {
        if !self.active {
            return;
        }
        unsafe {
            ffi::sqlite3_trace_v2(self.store.connection.handle(), 0, None, ptr::null_mut());
        }
        self.active = false;
    }

    fn finish(mut self) -> TraceCapture {
        self.disable();
        std::mem::take(&mut *self.capture)
    }
}

impl Drop for TraceGuard<'_> {
    fn drop(&mut self) {
        self.disable();
    }
}

fn trace_store<T>(store: &mut Store, action: impl FnOnce(&mut Store) -> T) -> (T, TraceCapture) {
    let mut trace = TraceGuard::new(store);
    let result = action(trace.store());
    let capture = trace.finish();
    (result, capture)
}

struct PlanObservation {
    case: String,
    kind: &'static str,
    indexes: Vec<String>,
    details: Vec<String>,
}

/// Whether a step of a plan reads every attempt kept, or every rollup: as a
/// whole view made first, or as a table scanned through.
fn reads_everything(detail: &str) -> bool {
    let names = |tables: &[&str]| tables.iter().any(|table| detail.contains(table));
    let made = (detail.starts_with("MATERIALIZE ") || detail.starts_with("CO-ROUTINE "))
        && names(&[
            "usage_metrics",
            "v12_all_attempts",
            "v12_attempts",
            "v12_sessions",
            "v12_raw_attempts",
        ]);
    let scanned = detail.starts_with("SCAN ")
        && (detail == "SCAN a"
            || detail.starts_with("SCAN a ")
            || names(&[
                "v12_attempt_rows",
                "v12_session_rows",
                "v12_original",
                "usage_daily_metrics",
            ]));
    made || scanned
}

fn query_kind(sql: &str) -> &'static str {
    let sql = sql.trim_start().to_ascii_lowercase();
    if sql.contains("order by time desc,local_sequence desc,id desc") {
        "logs-page-sort"
    } else if sql.contains("panels(panel)") {
        "dashboard-aggregates"
    } else if sql.starts_with("insert or ignore into receipts(")
        || sql.starts_with("insert or ignore into receipts ")
    {
        "prune-receipts"
    } else if sql.starts_with("delete from usage_metrics ") {
        "prune-metrics"
    } else if sql.starts_with("delete from records ") || sql.starts_with("delete from v12_records ")
    {
        "prune-records"
    } else if sql.contains("from receipts") {
        "receipt-dedup"
    } else if sql.contains("signature=") || sql.contains("signature in") {
        "signature-dedup"
    } else if sql.contains("response=") {
        "response-dedup"
    } else if sql.contains("from usage_metrics") {
        "metrics-read"
    } else {
        "records-read"
    }
}

fn explain_captured(
    connection: &Connection,
    label: &str,
    capture: TraceCapture,
) -> Vec<PlanObservation> {
    assert!(!capture.failed, "SQLite trace callback failed for {label}");
    let mut observations = Vec::new();
    for sql in capture.statements {
        let kind = query_kind(&sql);
        let explain = format!("EXPLAIN QUERY PLAN {sql}");
        let mut statement = connection
            .prepare(&explain)
            .unwrap_or_else(|_| panic!("EXPLAIN QUERY PLAN could not prepare {kind} in {label}"));
        let details = statement
            .query_map([], |row| row.get::<_, String>(3))
            .unwrap_or_else(|_| panic!("EXPLAIN QUERY PLAN could not read {kind} in {label}"))
            .collect::<rusqlite::Result<Vec<_>>>()
            .unwrap_or_else(|_| panic!("EXPLAIN QUERY PLAN returned an invalid row in {label}"));
        assert!(
            !details.is_empty(),
            "no query-plan rows for {kind} in {label}"
        );
        let indexes = details
            .iter()
            .filter(|detail| detail.to_ascii_lowercase().contains("using index"))
            .cloned()
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect::<Vec<_>>();
        let scans = details
            .iter()
            .filter(|detail| detail.to_ascii_lowercase().starts_with("scan "))
            .count();
        let temp_btrees = details
            .iter()
            .filter(|detail| detail.contains("USE TEMP B-TREE"))
            .count();
        println!(
            "usage_query_plan case={label} kind={kind} nodes={} index_nodes={} scans={} temp_btrees={temp_btrees}",
            details.len(),
            indexes.len(),
            scans,
        );
        for index in &indexes {
            println!("usage_query_plan_index case={label} plan={index}");
        }
        for detail in &details {
            println!("usage_query_plan_detail case={label} kind={kind} {detail}");
        }
        observations.push(PlanObservation {
            case: label.into(),
            kind,
            indexes,
            details,
        });
    }
    assert!(
        !observations.is_empty(),
        "no production usage SQL captured for {label}"
    );
    observations
}

fn assert_sql_contains(capture: &TraceCapture, needle: &str, label: &str) {
    assert!(
        capture.statements.iter().any(|sql| sql
            .to_ascii_lowercase()
            .contains(&needle.to_ascii_lowercase())),
        "expected production SQL shape {needle:?} was not captured for {label}"
    );
}

fn inspect_logs(store: &mut Store, label: &str, filter: &Filter) -> Vec<PlanObservation> {
    let (page, capture) = trace_store(store, |store| {
        store
            .logs(filter)
            .expect("synthetic logs query should succeed")
    });
    assert!(page.total <= PLAN_ROWS + 2, "fixture log count is bounded");
    explain_captured(&store.connection, label, capture)
}

fn inspect_dashboard(store: &mut Store, label: &str, filter: &Filter) -> Vec<PlanObservation> {
    let (dashboard, capture) = trace_store(store, |store| {
        store
            .dashboard(filter)
            .expect("synthetic dashboard query should succeed")
    });
    assert!(
        dashboard.totals.requests <= PLAN_ROWS + 2,
        "fixture total is bounded"
    );
    explain_captured(&store.connection, label, capture)
}

#[test]
fn sqlite_query_plans_cover_usage_reads_dedup_and_prune() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(dir.path()).unwrap();
    let recent_start = BASE + 15 * DAY_MS;
    let recent_end = recent_start + PLAN_ROWS as i64 * 1_000 + 1_000;
    for start in (0..PLAN_ROWS).step_by(256) {
        let end = (start + 256).min(PLAN_ROWS);
        let rows = (start..end)
            .map(|index| {
                let source = match index % 10 {
                    6..=8 => "proxy",
                    9 => "grok",
                    _ => "codex",
                };
                fixture_record(index, source, recent_start + index as i64 * 1_000)
            })
            .collect::<Vec<_>>();
        store.write_batch(&rows, None).unwrap();
    }
    println!(
        "usage_query_fixture records={PLAN_ROWS} body_bytes={}",
        store
            .connection
            .query_row(
                "SELECT coalesce(sum(length(body)),0) FROM records",
                [],
                |row| row.get::<_, u64>(0)
            )
            .unwrap()
    );

    let range = |source: Option<&str>| Filter {
        source: source.map(str::to_owned),
        start: Some(recent_start),
        end: Some(recent_end),
        page: 2,
        ..Filter::default()
    };
    let mut observations = Vec::new();

    let all_logs = range(None);
    let (page, captured) = trace_store(&mut store, |store| store.logs(&all_logs).unwrap());
    assert_eq!(page.rows.len(), 20);
    assert_sql_contains(
        &captured,
        "order by time desc,local_sequence desc,id desc",
        "logs-page-sort",
    );
    observations.extend(explain_captured(
        &store.connection,
        "logs-page-sort",
        captured,
    ));

    for (label, source) in [
        ("proxy", Some("proxy")),
        ("sessions", Some("sessions")),
        ("grok_sessions", Some("grok_sessions")),
    ] {
        observations.extend(inspect_logs(
            &mut store,
            &format!("logs-{label}"),
            &range(source),
        ));
        observations.extend(inspect_dashboard(
            &mut store,
            &format!("dashboard-{label}"),
            &range(source),
        ));
    }
    observations.extend(inspect_dashboard(&mut store, "dashboard-all", &range(None)));
    let (_, capture) = trace_store(&mut store, |store| {
        store.claude_stats(&range(None), recent_end).unwrap()
    });
    observations.extend(explain_captured(&store.connection, "client-stats", capture));

    for (label, filter) in [
        (
            "client",
            Filter {
                client: Some("fixture-client-3".into()),
                ..range(None)
            },
        ),
        (
            "provider",
            Filter {
                source: Some("proxy".into()),
                provider: Some("fixture-provider-5".into()),
                ..range(Some("proxy"))
            },
        ),
        (
            "model",
            Filter {
                source: Some("sessions".into()),
                model: Some("fixture-model-4".into()),
                ..range(Some("sessions"))
            },
        ),
        (
            "operation",
            Filter {
                operation: Some("web_search".into()),
                ..range(None)
            },
        ),
        (
            "status",
            Filter {
                status: Some("2xx".into()),
                ..range(None)
            },
        ),
        (
            "combined",
            Filter {
                source: Some("proxy".into()),
                client: Some("fixture-client-5".into()),
                provider: Some("fixture-provider-5".into()),
                model: Some("fixture-model-5".into()),
                operation: Some("web_search".into()),
                status: Some("2xx".into()),
                ..range(Some("proxy"))
            },
        ),
    ] {
        observations.extend(inspect_logs(
            &mut store,
            &format!("logs-filter-{label}"),
            &filter,
        ));
        let mut dashboard_filter = filter.clone();
        dashboard_filter.status = None;
        observations.extend(inspect_dashboard(
            &mut store,
            &format!("dashboard-filter-{label}"),
            &dashboard_filter,
        ));
    }

    let old_proxy = logical_record(
        "fixture-pruned-proxy",
        "proxy",
        "fixture-pruned-response",
        19,
        BASE,
    );
    store.write_batch(&[old_proxy], None).unwrap();
    let (_, prune_capture) = trace_store(&mut store, |store| {
        store.compact(BASE + 40 * DAY_MS).unwrap()
    });
    assert_sql_contains(&prune_capture, "insert or ignore into receipts", "prune");
    assert_sql_contains(&prune_capture, "delete from v12_records", "prune");
    observations.extend(explain_captured(&store.connection, "prune", prune_capture));

    let late_session = logical_record(
        "fixture-late-session",
        "codex",
        "fixture-pruned-response",
        19,
        recent_start,
    );
    let (_, dedup_capture) = trace_store(&mut store, |store| {
        store.write_batch(&[late_session], None).unwrap()
    });
    assert_sql_contains(&dedup_capture, "from receipts", "dedup-receipts");
    assert_sql_contains(&dedup_capture, "signature in", "dedup-signature");
    assert_sql_contains(&dedup_capture, "response=", "dedup-response");
    observations.extend(explain_captured(
        &store.connection,
        "dedup-after-prune",
        dedup_capture,
    ));

    let late_state: (i64, Option<String>) = store
        .connection
        .query_row(
            "SELECT effective,duplicate_of FROM records WHERE id='fixture-late-session'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    assert_eq!(late_state, (0, Some("fixture-pruned-proxy".into())));
    let record_count: u64 = store
        .connection
        .query_row("SELECT count(*) FROM records", [], |row| row.get(0))
        .unwrap();
    let body_bytes: u64 = store
        .connection
        .query_row(
            "SELECT coalesce(sum(length(body)),0) FROM records",
            [],
            |row| row.get(0),
        )
        .unwrap();
    println!("usage_query_fixture_after_prune records={record_count} body_bytes={body_bytes}");

    assert!(observations
        .iter()
        .any(|plan| plan.kind == "logs-page-sort"));
    assert!(observations
        .iter()
        .any(|plan| plan.kind == "dashboard-aggregates"));
    assert!(observations
        .iter()
        .any(|plan| plan.kind == "prune-receipts"));
    assert!(observations.iter().any(|plan| plan.kind == "prune-records"));
    assert!(observations.iter().any(|plan| plan.kind == "receipt-dedup"));
    assert!(observations
        .iter()
        .any(|plan| plan.indexes.iter().any(|node| node.contains("v12_time"))));
    // The overview and a client's stats read the attempts of the requests of
    // their range, and no more. A gateway model filter still looks each
    // request's attempts up in the whole view.
    let by_range = |case: &str| {
        case == "client-stats"
            || (case.starts_with("dashboard-") && case != "dashboard-filter-combined")
    };
    assert!(observations.iter().any(|plan| plan.case == "dashboard-all"));
    for plan in observations.iter().filter(|plan| by_range(&plan.case)) {
        for detail in &plan.details {
            assert!(
                !reads_everything(detail),
                "{} {} reads more than its range: {detail}",
                plan.case,
                plan.kind
            );
        }
    }
}

#[test]
fn record_upsert_and_source_projection_grains_preserve_usage_once() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(dir.path()).unwrap();
    let first = logical_record(
        "fixture-upsert-record",
        "codex",
        "fixture-upsert-response",
        10,
        BASE,
    );
    store
        .write_batch(std::slice::from_ref(&first), None)
        .unwrap();
    let mut updated = first.clone();
    updated.attempts[0].tokens.input = Some(20);
    store.write_batch(&[updated.clone()], None).unwrap();
    store.write_batch(&[updated], None).unwrap();

    let proxy = logical_record(
        "fixture-proxy-record",
        "proxy",
        "fixture-cross-source-response",
        10,
        BASE,
    );
    let session = logical_record(
        "fixture-session-record",
        "codex",
        "fixture-cross-source-response",
        10,
        BASE,
    );
    let grok = logical_record(
        "fixture-grok-record",
        "grok",
        "fixture-grok-response",
        10,
        BASE,
    );
    store
        .write_batch(&[proxy.clone(), session.clone(), grok.clone()], None)
        .unwrap();

    let record_pk: i64 = store
        .connection
        .query_row(
            "SELECT pk FROM pragma_table_info('v12_rows') WHERE name='rid'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(record_pk, 1, "record rows use rid as the primary key");
    let upsert_owner: i64 = store
        .connection
        .query_row(
            "SELECT rid FROM v12_records WHERE usage_text(key)=?1",
            ["fixture-upsert-record"],
            |row| row.get(0),
        )
        .unwrap();
    let (record_count, upsert_tokens): (u64, u64) = store
        .connection
        .query_row(
            "SELECT count(*),(SELECT input FROM usage_metrics WHERE kind=0 AND owner=?1 AND ordinal=0) FROM records",
            [upsert_owner],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    assert_eq!(
        record_count, 4,
        "same-ID writes upsert instead of duplicating"
    );
    assert_eq!(
        upsert_tokens, 20,
        "the latest same-ID usage is projected once"
    );

    let linked: (String, i64, String) = store
        .connection
        .query_row(
            "SELECT id,effective,duplicate_of FROM records WHERE id='fixture-session-record'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .unwrap();
    assert_eq!(linked, (session.id.clone(), 0, proxy.id.clone()));
    assert_ne!(
        proxy.id, session.id,
        "effective=0 retains a distinct source record"
    );

    let kind_counts = {
        let mut kind_statement = store
            .connection
            .prepare(
                "SELECT kind,count(*),coalesce(sum(requests),0) FROM usage_metrics GROUP BY kind ORDER BY kind",
            )
            .unwrap();
        kind_statement
            .query_map([], |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, u64>(1)?,
                    row.get::<_, u64>(2)?,
                ))
            })
            .unwrap()
            .collect::<rusqlite::Result<Vec<_>>>()
            .unwrap()
    };
    assert_eq!(
        kind_counts,
        vec![(0, 4, 4)],
        "identical gateway metrics share kind=0"
    );

    let view_requests = |store: &Store, source: Option<&str>| {
        store
            .dashboard(&Filter {
                source: source.map(str::to_owned),
                ..Filter::default()
            })
            .unwrap()
            .totals
            .requests
    };
    assert_eq!(
        view_requests(&store, None),
        2,
        "combined billing counts the pair once"
    );
    assert_eq!(view_requests(&store, Some("proxy")), 1);
    assert_eq!(
        view_requests(&store, Some("sessions")),
        2,
        "session view retains its own row"
    );
    assert_eq!(view_requests(&store, Some("grok_sessions")), 1);

    for (source, expected) in [
        (None, vec!["fixture-proxy-record", "fixture-upsert-record"]),
        (Some("proxy"), vec!["fixture-proxy-record"]),
        (
            Some("sessions"),
            vec!["fixture-session-record", "fixture-upsert-record"],
        ),
        (Some("grok_sessions"), vec!["fixture-grok-record"]),
    ] {
        let mut ids = store
            .logs(&Filter {
                source: source.map(str::to_owned),
                ..Filter::default()
            })
            .unwrap()
            .rows
            .into_iter()
            .map(|row| row.id)
            .collect::<Vec<_>>();
        ids.sort();
        let mut expected = expected;
        expected.sort();
        assert_eq!(ids, expected);
    }

    let before = [None, Some("proxy"), Some("sessions"), Some("grok_sessions")]
        .into_iter()
        .map(|source| (source, view_requests(&store, source)))
        .collect::<Vec<_>>();
    store.compact(BASE + 40 * DAY_MS).unwrap();
    let after = [None, Some("proxy"), Some("sessions"), Some("grok_sessions")]
        .into_iter()
        .map(|source| (source, view_requests(&store, source)))
        .collect::<Vec<_>>();
    assert_eq!(after, before, "daily migration preserves each source view");

    let (remaining_records, receipt_count): (u64, u64) = store
        .connection
        .query_row(
            "SELECT (SELECT count(*) FROM records),(SELECT count(*) FROM receipts)",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    assert_eq!(remaining_records, 0);
    assert_eq!(
        receipt_count, 4,
        "prune keeps correlation receipts for every ID"
    );
    let kind_counts = {
        let mut kind_statement = store
            .connection
            .prepare(
                "SELECT kind,count(*),coalesce(sum(requests),0) FROM usage_metrics GROUP BY kind ORDER BY kind",
            )
            .unwrap();
        kind_statement
            .query_map([], |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, u64>(1)?,
                    row.get::<_, u64>(2)?,
                ))
            })
            .unwrap()
            .collect::<rusqlite::Result<Vec<_>>>()
            .unwrap()
    };
    assert_eq!(kind_counts, vec![(1, 6, 6)]);
}

#[test]
fn source_counts_uses_partial_covering_index_and_caches_by_data_version() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(dir.path()).unwrap();
    store
        .write_batch(
            &[
                logical_record("p1", "proxy", "resp-1", 10, BASE),
                logical_record("s1", "codex", "resp-1", 10, BASE),
            ],
            None,
        )
        .unwrap();
    let mut explain = store
        .connection
        .prepare("EXPLAIN QUERY PLAN SELECT count(*) FILTER (WHERE effective=0),count(*) FILTER (WHERE effective=2) FROM v12_rows WHERE source=usage_label(?1) AND effective IN (0,2)")
        .unwrap();
    let details: Vec<String> = explain
        .query_map(["codex"], |row| row.get::<_, String>(3))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap();
    assert!(
        details
            .iter()
            .any(|detail| detail.contains("v12_source_non_effective")),
        "expected partial index in EXPLAIN QUERY PLAN, got: {details:?}"
    );
    drop(explain);

    let counts = store.source_counts("codex").unwrap();
    assert_eq!(counts, (1, 0, 0));
    let (_, second_trace) = trace_store(&mut store, |db| db.source_counts("codex").unwrap());
    assert!(
        second_trace.statements.is_empty(),
        "cached source_counts must not scan usage tables when data_version is unchanged"
    );

    let mut latest_explain = store
        .connection
        .prepare("EXPLAIN QUERY PLAN SELECT coalesce(max(time),0) FROM v12_rows")
        .unwrap();
    let latest_details: Vec<String> = latest_explain
        .query_map([], |row| row.get::<_, String>(3))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap();
    assert!(
        latest_details
            .iter()
            .any(|detail| detail.contains("v12_time")),
        "expected v12_time index seek for overview_key max(time), got: {latest_details:?}"
    );
}

#[test]
fn backfill_handles_nul_digest_deepseek_models_and_incremental_pack_skips_repack_vacuum() {
    use super::super::model::PriceSnapshot;
    use super::super::pricing::Pricing;
    use std::collections::BTreeMap;

    let nul_model = (0..10_000u32)
        .map(|n| format!("deepseek/deepseek-chat-{n:04}"))
        .find(|m| {
            let blob = storage_v12::dictionary_blob(&serde_json::json!(m)).unwrap();
            blob[..32].contains(&0)
        })
        .expect("a deepseek model with 0x00 in its 32-byte digest prefix");

    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(dir.path()).unwrap();
    let pricing = Pricing::new(dir.path()).unwrap();
    let basis = serde_json::json!({
        "billing_engine": "models_dev_fixture",
        "models_dev_match": {"providers": ["deepseek"], "model": "deepseek-chat", "matchedBy": "alias"}
    });
    let mut rec = logical_record("fixture-deepseek-nul", "proxy", "resp-ds-nul", 1_000, BASE);
    rec.attempts[0].requested_model = Some(nul_model.clone());
    rec.attempts[0].response_model = Some(nul_model.clone());
    rec.attempts[0].pricing_model = Some(nul_model.clone());
    rec.attempts[0].price = Some(PriceSnapshot {
        version: "v-old".into(),
        source: "models.dev".into(),
        model: "deepseek/deepseek-chat".into(),
        multiplier: "1".into(),
        rates: BTreeMap::from([("input".into(), "0.000009".into())]),
        cost: "0.009".into(),
        basis: Some(basis.clone()),
    });
    store.write_batch(&[rec], None).unwrap();

    let basis_rows: i64 = store
        .connection
        .query_row("SELECT count(*) FROM price_bases", [], |r| r.get(0))
        .unwrap();
    assert_eq!(
        basis_rows, 1,
        "attempt shape detaches price.basis into price_bases"
    );
    assert_eq!(
        store.detail("fixture-deepseek-nul").unwrap().attempts[0]
            .price
            .as_ref()
            .and_then(|p| p.basis.clone()),
        Some(basis),
        "loading restores detached price.basis losslessly"
    );

    assert!(store.archive_details_step(BASE + 1_000).unwrap().packed);
    let repack_set: bool = store
        .connection
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM metadata WHERE key='storage_repack')",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert!(
        !repack_set,
        "incremental diagnostic packing must not set storage_repack full VACUUM"
    );

    store.backfill(&pricing).unwrap();
    let upgraded = store.detail("fixture-deepseek-nul").unwrap();
    assert_ne!(
        upgraded.attempts[0]
            .price
            .as_ref()
            .map(|p| p.source.as_str()),
        Some("models.dev"),
        "0x00 digest prefix must not truncate deepseek model lookup during backfill"
    );
}

/// What each row of `m` carried before it was read by part: whether any
/// attempt of its request had no price, looked up in the whole view.
const UNPRICED_IN_VIEW: &str = ",CASE WHEN x.requests>0 AND (x.unpriced>0 OR EXISTS(SELECT 1 FROM usage_metrics a WHERE a.kind=x.kind AND a.owner=x.owner AND a.unpriced>0)) THEN x.requests ELSE 0 END unpriced_requests";

fn grok_model(f: &Filter) -> bool {
    f.source.as_deref() == Some("grok_sessions")
        && f.model.as_deref().is_some_and(|model| !model.is_empty())
}

/// `m` as `query::selection` words it now, and as it was worded before: the
/// owners selected joined to the whole view, and a grok model's rounds
/// looked up in it.
fn selections(f: &Filter, unpriced: bool) -> ([String; 2], Vec<rusqlite::types::Value>) {
    let extra = if unpriced {
        query::UNPRICED_REQUESTS
    } else {
        ""
    };
    let (now, args) = query::selection(f, extra);
    let now = query::native_sql(now);
    let selected = &now[..now.find(", joined AS (").expect("selection reads by part")];
    let (rounds, subset) = if grok_model(f) {
        (",(SELECT max(turn.requests) FROM usage_metrics turn WHERE turn.kind=x.kind AND turn.owner=x.owner) matched_rounds", " WHERE x.model=?")
    } else {
        ("", "")
    };
    let extra = if unpriced { UNPRICED_IN_VIEW } else { "" };
    let before = format!("{selected}, m AS (SELECT s.time,s.source,s.entry_key,x.*{rounds}{extra} FROM selected s JOIN usage_metrics x ON x.kind=s.kind AND x.owner=s.owner{subset}) ");
    ([now, before], args)
}

/// The overview as it was read before: `m` from the whole view, and each
/// panel from the whole of `m`.
fn dashboard_before(c: &Connection, f: &Filter) -> String {
    let grok = grok_model(f);
    let all = Filter {
        entry_key: None,
        ..f.clone()
    };
    let ([_, cte], mut args) = selections(&all, !grok);
    let chosen = match f.entry_key.as_deref() {
        Some(OWN_ENTRY_KEY) => " WHERE entry_key IS NULL".to_owned(),
        Some(id) => {
            args.push(rusqlite::types::Value::Text(id.into()));
            format!(" WHERE entry_key=?{}", args.len())
        }
        None => String::new(),
    };
    let cte = cte.replace("m AS (", "m AS MATERIALIZED (");
    let sum = if grok {
        query::SUM
            .replace("sum(requests)", "sum(matched_rounds)")
            .replace("sum(sessions)", "sum(matched_rounds)")
    } else {
        query::SUM.to_owned()
    };
    let sum = sum.replace("sum(measured_outputs)", "sum(CASE WHEN kind=1 THEN measured_outputs WHEN requests>0 AND output>0 AND generation_ms>0 THEN output ELSE 0 END)");
    let total_sum = if grok {
        sum.clone()
    } else {
        sum.replace(
            "coalesce(sum(unpriced),0)",
            "coalesce(sum(unpriced_requests),0)",
        )
    };
    let count = if grok { "matched_rounds" } else { "requests" };
    let source_sum=format!("coalesce(sum({count}),0),0,0,0,0,NULL,NULL,NULL,NULL,NULL,NULL,NULL,NULL,NULL,NULL,'0',0,0,0,0,0,0,0,0");
    let own = OWN_ENTRY_KEY;
    let sql = format!("{cte}
      SELECT 'totals','',{total_sum} FROM m{chosen}
      UNION ALL SELECT 'provider',coalesce(provider,'session'),{sum} FROM m{chosen} GROUP BY coalesce(provider,'session')
      UNION ALL SELECT 'model',coalesce(model,'unknown'),{sum} FROM m{chosen} GROUP BY coalesce(model,'unknown')
      UNION ALL SELECT 'source',source,{source_sum} FROM m{chosen} GROUP BY source
      UNION ALL SELECT 'key',coalesce(entry_key,'{own}'),{total_sum} FROM m GROUP BY coalesce(entry_key,'{own}')");
    let mut statement = c.prepare(&sql).unwrap();
    let rows = statement
        .query_map(rusqlite::params_from_iter(args.iter()), |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                query::totals(r, 2)?,
            ))
        })
        .unwrap()
        .collect::<rusqlite::Result<Vec<_>>>()
        .unwrap();
    let mut dashboard = Dashboard {
        totals: Totals::default(),
        providers: Vec::new(),
        models: Vec::new(),
        entry_keys: Vec::new(),
        detail_since: 0,
        sources: BTreeMap::new(),
    };
    for (panel, id, totals) in rows {
        match panel.as_str() {
            "totals" => dashboard.totals = totals,
            "provider" => dashboard.providers.push(Group { id, totals }),
            "model" => dashboard.models.push(Group { id, totals }),
            "key" => dashboard.entry_keys.push(Group { id, totals }),
            _ => {
                dashboard.sources.insert(id, totals.requests);
            }
        }
    }
    for groups in [
        &mut dashboard.providers,
        &mut dashboard.models,
        &mut dashboard.entry_keys,
    ] {
        groups.sort_by(|a, b| {
            b.totals
                .requests
                .cmp(&a.totals.requests)
                .then_with(|| a.id.cmp(&b.id))
        });
    }
    serde_json::to_string(&dashboard).unwrap()
}

/// The rows of `m`, as `query::selection` reads them now and as it read them
/// before.
fn metric_rows(c: &Connection, f: &Filter, unpriced: bool) -> [Vec<String>; 2] {
    let (ctes, args) = selections(f, unpriced);
    ctes.map(|cte| {
        let mut statement = c.prepare(&format!("{cte} SELECT * FROM m")).unwrap();
        let width = statement.column_count();
        let mut rows = statement
            .query_map(rusqlite::params_from_iter(args.iter()), |row| {
                (0..width)
                    .map(|i| {
                        row.get::<_, rusqlite::types::Value>(i)
                            .map(|value| format!("{value:?}"))
                    })
                    .collect::<rusqlite::Result<Vec<_>>>()
                    .map(|values| values.join("|"))
            })
            .unwrap()
            .collect::<rusqlite::Result<Vec<_>>>()
            .unwrap();
        rows.sort();
        rows
    })
}

#[test]
fn metrics_read_by_part_are_the_metrics_read_from_the_whole_view() {
    use super::super::model::PriceSnapshot;
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(dir.path()).unwrap();
    let priced = |mut attempt: Attempt| {
        attempt.price = Some(PriceSnapshot {
            version: "fixture".into(),
            source: "fixture".into(),
            model: "fixture-model".into(),
            multiplier: "1".into(),
            rates: BTreeMap::from([("input".into(), "0.0001".into())]),
            cost: "0.01".into(),
            basis: None,
        });
        attempt
    };
    let recent = BASE + 39 * DAY_MS;
    for (at, prefix) in [(BASE, "old"), (recent, "new")] {
        let mut records = Vec::new();
        for index in 0..20u64 {
            let source = match index % 5 {
                0 | 1 => "proxy",
                2 => "grok",
                _ => "codex",
            };
            let mut record = fixture_record(index, source, at + index as i64 * 1_000);
            record.id = format!("fixture-{prefix}-{index:03}");
            record.attempts[0].response_id = Some(format!("{}-response", record.id));
            if index % 2 == 0 {
                record.attempts[0] = priced(record.attempts[0].clone());
            }
            if source != "codex" && index % 4 < 2 {
                // A retry before it, of a model of its own and with no price.
                let mut retry = record.attempts[0].clone();
                retry.id = format!("{}-retry", record.id);
                retry.response_id = Some(format!("{}-retry-response", record.id));
                retry.requested_model = Some("fixture-model-retry".into());
                retry.response_model = retry.requested_model.clone();
                retry.pricing_model = retry.requested_model.clone();
                retry.price = None;
                record.attempts.insert(0, retry);
            }
            if source == "proxy" && index % 3 == 0 {
                // The session's own line of the request, which tells what the
                // gateway did not: what the gateway said is kept as it was.
                let mut twin = fixture_record(index, "codex", at + index as i64 * 1_000);
                twin.id = format!("{}-session", record.id);
                twin.attempts[0].response_id = record.attempts.last().unwrap().response_id.clone();
                twin.attempts[0].tokens.cache_read = Some(3);
                records.push(twin);
            }
            records.push(record);
        }
        store.write_batch(&records, None).unwrap();
        if prefix == "old" {
            // The old ones are kept as daily totals only.
            store.compact(BASE + 40 * DAY_MS).unwrap();
        }
    }
    let (originals, changed): (u64, u64) = store
        .connection
        .query_row(
            "SELECT count(*),coalesce(sum(metrics_changed),0) FROM v12_original",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    assert!(changed > 0, "{originals} gateway originals, none changed");

    let filters = [
        Filter::default(),
        Filter {
            source: Some("proxy".into()),
            ..Filter::default()
        },
        Filter {
            source: Some("sessions".into()),
            ..Filter::default()
        },
        Filter {
            source: Some("grok_sessions".into()),
            ..Filter::default()
        },
        Filter {
            source: Some("grok_sessions".into()),
            model: Some("fixture-model-retry".into()),
            ..Filter::default()
        },
        Filter {
            source: Some("proxy".into()),
            model: Some("fixture-model-0".into()),
            ..Filter::default()
        },
        Filter {
            source: Some("proxy".into()),
            provider: Some("fixture-provider-0".into()),
            ..Filter::default()
        },
        Filter {
            client: Some("fixture-client-3".into()),
            ..Filter::default()
        },
        Filter {
            operation: Some("web_search".into()),
            start: Some(recent),
            ..Filter::default()
        },
    ];
    let mut kinds = BTreeSet::new();
    for filter in &filters {
        let label = serde_json::to_string(filter).unwrap();
        for unpriced in [false, true] {
            let [now, before] = metric_rows(&store.connection, filter, unpriced);
            assert!(!before.is_empty(), "{label} selects some metrics");
            assert_eq!(now, before, "{label}, unpriced {unpriced}");
            kinds.extend(
                before
                    .iter()
                    .map(|row| row.split('|').nth(3).unwrap().to_owned()),
            );
        }
        // And the overview made of them, to the last digit.
        for entry_key in [None, Some(OWN_ENTRY_KEY), Some("fixture-unknown-key")] {
            let filter = Filter {
                entry_key: entry_key.map(str::to_owned),
                ..filter.clone()
            };
            let now = query::dashboard(&store.connection, &filter, 0).unwrap();
            let before = dashboard_before(&store.connection, &filter);
            assert_eq!(serde_json::to_string(&now).unwrap(), before, "{label}");
        }
    }
    // Requests, gateway reports and daily totals are all compared.
    assert_eq!(kinds.len(), 3, "{kinds:?}");
}
