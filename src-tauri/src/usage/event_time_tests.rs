// 覆盖事件时间及跨来源查询的时间筛选。
//! v0.22 usage event-time migration and pricing snapshot fixtures.
//!
//! Timestamps, model names, provider names, and price data are synthetic.
use super::{
    bodies,
    model::{Attempt, Filter, PriceSnapshot, Record, Tokens, TransferMetadata},
    store::Store,
    test_support,
};
use rusqlite::Connection;
use serde_json::json;

fn price(cost: &str) -> PriceSnapshot {
    PriceSnapshot {
        multiplier: "1.5".into(),
        basis: Some(json!({"input_cost_per_token":"0.00001","fixture":true})),
        ..test_support::price("fixture-price-v022", cost)
    }
}

fn attempt(
    id: &str,
    source: &str,
    started_at: i64,
    terminal_at: Option<i64>,
    price: Option<PriceSnapshot>,
) -> Attempt {
    let tokens = Tokens {
        input: Some(10),
        output: Some(2),
        inclusive_input: Some(10),
        ..Tokens::default()
    };
    Attempt {
        response_id: Some(format!("{id}-response")),
        duration_ms: 1_000,
        transfer: (source == "proxy").then(|| TransferMetadata {
            sent_at: started_at,
            terminal_at,
            ended_at: terminal_at.unwrap_or_default(),
            terminal_handed_off: terminal_at.is_some(),
            ..TransferMetadata::default()
        }),
        price,
        ..test_support::attempt(id, source, started_at, tokens)
    }
}

fn record(
    id: &str,
    source: &str,
    started_at: i64,
    finished_at: Option<i64>,
    terminal_at: Option<i64>,
    price: Option<PriceSnapshot>,
) -> Record {
    let attempt = attempt(id, source, started_at, terminal_at, price);
    Record {
        finished_at,
        ..test_support::record(id, source, started_at, vec![attempt])
    }
}

#[test]
fn event_time_uses_terminal_finish_local_finish_then_legacy_start() {
    let terminal = record(
        "fixture-terminal",
        "proxy",
        1_000,
        Some(1_250),
        Some(1_300),
        None,
    );
    assert_eq!(terminal.event_time(), 1_300);

    let mut ended = record("fixture-ended", "proxy", 2_000, Some(2_250), None, None);
    ended.attempts[0].transfer.as_mut().unwrap().ended_at = 2_400;
    assert_eq!(ended.event_time(), 2_400);

    let local = record("fixture-local", "proxy", 3_000, Some(3_250), Some(0), None);
    assert_eq!(local.event_time(), 3_250);

    let legacy = record("fixture-legacy", "proxy", 4_000, None, Some(0), None);
    assert_eq!(legacy.event_time(), 4_000);

    let session = record("fixture-session", "codex", 5_000, Some(5_500), None, None);
    assert_eq!(session.event_time(), 5_500);
}

#[test]
fn store_filters_and_sorts_logs_by_finished_event_time() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(dir.path()).unwrap();
    let first = record(
        "fixture-finished-late",
        "codex",
        1_000,
        Some(3_000),
        None,
        None,
    );
    let second = record(
        "fixture-finished-early",
        "codex",
        2_000,
        Some(2_500),
        None,
        None,
    );
    store.write_batch(&[first, second], None).unwrap();

    let page = store.logs(&Filter::default()).unwrap();
    assert_eq!(
        page.rows
            .iter()
            .map(|row| row.id.as_str())
            .collect::<Vec<_>>(),
        ["fixture-finished-late", "fixture-finished-early",]
    );
    assert_eq!(page.rows[0].started_at, 1_000);

    let filtered = store
        .logs(&Filter {
            start: Some(2_750),
            end: Some(3_250),
            ..Filter::default()
        })
        .unwrap();
    assert_eq!(filtered.total, 1);
    assert_eq!(filtered.rows[0].id, "fixture-finished-late");
}

#[test]
fn compact_merges_same_day_finished_times_without_changing_totals_or_price() {
    const DAY: i64 = 86_400_000;
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(dir.path()).unwrap();
    let day = 40 * DAY;
    let first = record(
        "fixture-compact-first",
        "proxy",
        day + 1_000,
        Some(day + 20_000),
        Some(day + 20_000),
        Some(price("0.10")),
    );
    let second = record(
        "fixture-compact-second",
        "proxy",
        day + 2_000,
        Some(day + 70_000),
        Some(day + 70_000),
        Some(price("0.10")),
    );
    store.write_batch(&[first, second], None).unwrap();

    store.compact(80 * DAY).unwrap();

    let database = Connection::open(dir.path().join("usage.sqlite")).unwrap();
    let (count, body): (u64, String) = database
        .query_row(
            "SELECT count(*),body FROM daily WHERE json_extract(body,'$.scope')='all'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    assert_eq!(count, 1);
    let daily = bodies::unpack(&database, &body).unwrap();
    let sums = &daily["sums"][0]["totals"];
    assert_eq!(sums["requests"], 2);
    assert_eq!(sums["cost"].to_string(), "0.20");
    assert_eq!(daily["example"]["finishedAt"], serde_json::Value::Null);
}
