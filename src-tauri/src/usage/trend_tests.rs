//! What was used over time, and lists by any attempt.
use super::{
    model::*,
    query,
    store::Store,
    test_support::{attempt, between, local_boundary, price, record},
    trend::{Split, Trend, Unit},
};

const HOUR: i64 = 3_600_000;
const DAY: i64 = 24 * HOUR;
const KEY: &str = "00000000-0000-4000-8000-0000000000e1";
/// Some time in the past, as the time of now ends what is shown.
const AT: i64 = 1_760_000_000_000;

fn tokens(input: u64, output: u64) -> Tokens {
    Tokens {
        input: Some(input),
        output: Some(output),
        ..Tokens::default()
    }
}
/// An attempt of `model` at `provider` that cost `cost`.
fn asked(id: &str, provider: &str, model: &str, at: i64, cost: &str) -> Attempt {
    Attempt {
        provider: Some(provider.into()),
        requested_model: Some(model.into()),
        response_model: Some(model.into()),
        pricing_model: Some(model.into()),
        price: (!cost.is_empty()).then(|| price("fixture-v1", cost)),
        ..attempt(id, "proxy", at, tokens(100, 10))
    }
}
/// A request the first provider failed after costing something, and the
/// second served.
fn moved(id: &str, at: i64) -> Record {
    let first = asked(&format!("{id}-first"), "fixture-p1", "fixture-a", at, "3");
    let second = asked(id, "fixture-p2", "fixture-b", at + 500, "1");
    record(id, "proxy", at, vec![first, second])
}
fn one(id: &str, at: i64) -> Record {
    let a = asked(id, "fixture-p1", "fixture-a", at, "2");
    record(id, "proxy", at, vec![a])
}
fn store() -> (tempfile::TempDir, Store) {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path()).unwrap();
    (dir, store)
}
fn json(totals: &Totals) -> String {
    serde_json::to_string(totals).unwrap()
}
/// The slots of the series `id`, each with its cost, tokens and requests.
fn points<'a>(trend: &'a Trend, id: &str) -> Vec<(usize, &'a str, u64, u64)> {
    let series = trend.series.iter().find(|s| s.id == id).unwrap();
    let points = series.points.iter();
    points
        .map(|(slot, c, t, r)| (*slot, &**c, *t, *r))
        .collect()
}

#[test]
fn what_is_shown_over_time_adds_up_to_what_the_overview_says() {
    let (_dir, mut db) = store();
    let mut rows = Vec::new();
    let days = [0, 1, 2, 5, 40, 200].map(|back| local_boundary(AT, -back, 9));
    for (n, at) in days.into_iter().enumerate() {
        rows.push(one(&format!("one-{n}"), at));
        rows.push(moved(&format!("moved-{n}"), at + HOUR));
        let mut other = one(&format!("other-{n}"), at + 2 * HOUR);
        other.client = "claude".into();
        other.entry_key = Some(KEY.into());
        other.attempts[0].price = None;
        rows.push(other);
        // One the client's session tells as well, and one only it tells.
        let same = format!("one-{n}");
        let mut told = record(
            &format!("told-{n}"),
            "codex",
            at,
            vec![attempt(&same, "codex", at, tokens(100, 10))],
        );
        told.attempts[0].id = format!("told-{n}-attempt");
        rows.push(told);
        let id = format!("direct-{n}");
        rows.push(record(
            &id,
            "codex",
            at + 3 * HOUR,
            vec![attempt(&id, "codex", at + 3 * HOUR, tokens(50, 5))],
        ));
        let mut search = one(&format!("search-{n}"), at + 4 * HOUR);
        search.attempts[0].operation = Operation::WebSearch;
        rows.push(search);
        let mut prompt = record(
            &format!("prompt-{n}"),
            "grok",
            at + 5 * HOUR,
            vec![attempt("prompt", "grok", at + 5 * HOUR, tokens(70, 7))],
        );
        prompt.client = "grok".into();
        prompt.attempts[0].id = format!("prompt-{n}-attempt");
        prompt.attempts[0].transport = "session_prompt".into();
        rows.push(prompt);
    }
    db.write_batch(&rows, None).unwrap();
    let old: Vec<_> = ["one-5", "moved-5", "other-5", "one-2"]
        .map(String::from)
        .into();
    db.archive_batch(&old).unwrap();

    let end = local_boundary(AT, 1, 0) - 1;
    let named = |set: &dyn Fn(&mut Filter)| {
        let mut f = Filter::default();
        set(&mut f);
        f
    };
    let filters = [
        Filter::default(),
        named(&|f| f.client = Some("codex".into())),
        named(&|f| f.provider = Some("fixture-p1".into())),
        named(&|f| f.provider = Some("session".into())),
        named(&|f| f.model = Some("fixture-b".into())),
        named(&|f| f.source = Some("proxy".into())),
        named(&|f| f.source = Some("sessions".into())),
        named(&|f| f.source = Some("grok_sessions".into())),
        named(&|f| f.entry_key = Some(KEY.into())),
        named(&|f| f.entry_key = Some(OWN_ENTRY_KEY.into())),
        named(&|f| f.operation = Some("web_search".into())),
    ];
    for (back, unit) in [
        (Some(1), Unit::Hour),
        (Some(6), Unit::Day),
        (Some(300), Unit::Month),
        (None, Unit::Month),
    ] {
        for f in &filters {
            let f = Filter {
                start: back.map(|back| local_boundary(AT, -back, 0)),
                end: Some(end),
                ..f.clone()
            };
            let board = db.dashboard(&f).unwrap();
            for split in [
                Split::Model,
                Split::Provider,
                Split::Client,
                Split::EntryKey,
            ] {
                let told = format!(
                    "{:?} {back:?} {split:?}",
                    serde_json::to_string(&f).unwrap()
                );
                let trend = db.trend(&f, split).unwrap();
                assert_eq!(json(&trend.totals), json(&board.totals), "{told}");
                if back.is_some() || board.totals.requests > 0 {
                    assert_eq!(trend.unit, unit, "{told}");
                }
                let mut sum = (rust_decimal::Decimal::ZERO, 0, 0);
                for (_, cost, tokens, requests) in trend.series.iter().flat_map(|s| &s.points) {
                    sum.0 += decimal(cost).unwrap();
                    sum.1 += tokens;
                    sum.2 += requests;
                }
                let whole = &board.totals;
                if trend.archived == 0 || trend.unit != Unit::Hour {
                    assert_eq!(Some(sum.0), decimal(&whole.cost), "{told}");
                    assert_eq!(sum.1, whole.tokens.total().unwrap_or(0), "{told}");
                    assert_eq!(sum.2, whole.requests, "{told}");
                }
            }
        }
    }
}

#[test]
fn a_cost_is_where_it_arose_and_a_request_where_it_ended() {
    let (_dir, mut db) = store();
    let at = local_boundary(AT, 0, 9);
    db.write_batch(&[moved("moved", at), one("one", at + 2 * HOUR)], None)
        .unwrap();
    let day = between(local_boundary(AT, 0, 0), local_boundary(AT, 1, 0) - 1);
    let trend = db.trend(&day, Split::Provider).unwrap();
    assert_eq!((trend.unit, trend.slots.len()), (Unit::Hour, 24));
    assert_eq!(trend.slots[9], at);
    let ids: Vec<_> = trend.series.iter().map(|s| &*s.id).collect();
    assert_eq!(ids, ["fixture-p1", "fixture-p2"], "the costliest first");
    assert_eq!(
        points(&trend, "fixture-p1"),
        [(9, "3", 110, 0), (11, "2", 110, 1)]
    );
    assert_eq!(points(&trend, "fixture-p2"), [(9, "1", 110, 1)]);
}

#[test]
fn a_day_kept_as_a_sum_is_in_no_hour_and_told_of() {
    let (_dir, mut db) = store();
    let at = local_boundary(AT, 0, 9);
    db.write_batch(&[one("kept", at), one("old", at + HOUR)], None)
        .unwrap();
    db.archive_batch(&["old".into()]).unwrap();
    let start = local_boundary(AT, 0, 0);
    for (from, unit, cost, requests) in [
        (start, Unit::Hour, "2", 1),
        (start - 3 * DAY, Unit::Day, "4", 2),
        (start - 200 * DAY, Unit::Month, "4", 2),
    ] {
        let trend = db
            .trend(&between(from, start + DAY - 1), Split::Model)
            .unwrap();
        assert_eq!((trend.unit, trend.archived), (unit, 1));
        assert_eq!(trend.totals.requests, 2);
        let slot = trend.slots.partition_point(|begin| *begin <= at) - 1;
        assert_eq!(
            points(&trend, "fixture-a"),
            [(slot, cost, 110 * requests, requests)]
        );
    }
}

#[test]
fn nothing_is_shown_of_a_time_with_nothing_in_it() {
    let (_dir, mut db) = store();
    let start = local_boundary(AT, 0, 0);
    let filters = [
        Filter::default(),
        between(start, start + DAY - 1),
        between(start - 200 * DAY, start + DAY - 1),
    ];
    for f in &filters {
        let trend = db.trend(f, Split::Model).unwrap();
        assert!(trend.series.is_empty() && trend.previous.is_none());
        assert_eq!((trend.totals.requests, trend.archived), (0, 0));
    }
    // Nor by the hour of a day kept as a sum only.
    db.write_batch(&[one("old", local_boundary(AT, 0, 9))], None)
        .unwrap();
    db.archive_batch(&["old".into()]).unwrap();
    let trend = db.trend(&filters[1], Split::Model).unwrap();
    assert_eq!((trend.unit, trend.archived), (Unit::Hour, 1));
    assert!(trend.series.iter().all(|s| s.points.is_empty()));
}

#[test]
fn the_time_before_is_as_long_and_known_only_after_the_first_record() {
    let (_dir, mut db) = store();
    let at = local_boundary(AT, 0, 9);
    let rows = [
        one("before", at - 4 * DAY),
        moved("within", at),
        one("first", at - 40 * DAY),
    ];
    db.write_batch(&rows, None).unwrap();
    let start = local_boundary(AT, -1, 0);
    let end = local_boundary(AT, 1, 0) - 1;
    let before = |start: Option<i64>, end: i64| {
        let f = Filter {
            start,
            end: Some(end),
            ..Filter::default()
        };
        let trend = db.trend(&f, Split::Model).unwrap();
        trend.previous.map(|t| (t.requests, t.cost))
    };
    let days = |n: i64| start - n * DAY;
    // Two days long, and the two right before have nothing: that is known.
    assert_eq!(before(Some(start), end), Some((0, "0".into())));
    assert_eq!(before(Some(days(2)), end), Some((1, "2".into())));
    assert_eq!(before(Some(days(60)), end), None);
    assert_eq!(before(None, end), None);
}

#[test]
fn a_day_at_most_is_told_beside_the_same_hours_of_the_day_before() {
    let (_dir, mut db) = store();
    let day = |back: i64, hour| local_boundary(AT, -back, hour);
    let rows = [
        one("long ago", day(9, 9)),
        one("the morning before", day(1, 9)),
        one("the evening before", day(1, 20)),
        one("the morning", day(0, 9)),
    ];
    db.write_batch(&rows, None).unwrap();
    let before = |start: i64, end: i64| {
        let trend = db.trend(&between(start, end), Split::Model).unwrap();
        (trend.previous.map(|t| t.requests), trend.previous_span)
    };
    // Today until noon: what the evening before came to is not in it.
    assert_eq!(
        before(day(0, 0), day(0, 12)),
        (Some(1), Some((day(1, 0), day(1, 12))))
    );
    // A day long, whether its last moment is the first of the next or not.
    for end in [day(0, 12), day(0, 12) - 1] {
        assert_eq!(
            before(day(1, 12), end),
            (Some(1), Some((day(2, 12), day(1, 12) - 1)))
        );
    }
    // Over midnight.
    assert_eq!(
        before(day(1, 22), day(0, 10)),
        (Some(1), Some((day(2, 22), day(1, 10))))
    );
    assert_eq!(
        before(day(0, 18), day(-1, 6)),
        (Some(1), Some((day(1, 18), day(0, 6))))
    );
    // Longer than a day, it is as long a time right before.
    assert_eq!(
        before(day(1, 0), day(0, 12)),
        (Some(0), Some((day(1, 0) - 36 * HOUR - 1, day(1, 0) - 1)))
    );
    // Nothing is known of the same hours, though something is of later ones.
    assert_eq!(before(day(8, 0), day(8, 12)).0, Some(1));
    assert_eq!(before(day(9, 10), day(9, 20)), (None, None));
}

#[test]
fn a_list_may_go_by_any_attempt_of_a_request() {
    let (_dir, mut db) = store();
    let at = local_boundary(AT, 0, 9);
    db.write_batch(&[moved("moved", at), one("one", at + HOUR)], None)
        .unwrap();
    let ids = |provider: Option<&str>, model: Option<&str>, any_attempt: bool| {
        let page = db
            .logs(&Filter {
                provider: provider.map(str::to_owned),
                model: model.map(str::to_owned),
                any_attempt,
                ..Filter::default()
            })
            .unwrap();
        let ids: Vec<_> = page.rows.iter().map(|r| r.id.clone()).collect();
        assert_eq!(page.total as usize, ids.len());
        ids
    };
    assert_eq!(ids(Some("fixture-p1"), None, false), ["one"]);
    assert_eq!(ids(Some("fixture-p1"), None, true), ["one", "moved"]);
    assert_eq!(ids(None, Some("fixture-a"), true), ["one", "moved"]);
    // One attempt has to be both.
    assert!(ids(Some("fixture-p1"), Some("fixture-b"), true).is_empty());
    assert_eq!(ids(Some("fixture-p2"), Some("fixture-b"), true), ["moved"]);
    assert_eq!(ids(None, None, true).len(), 2);
}

#[test]
fn a_list_tells_what_all_it_lists_cost() {
    let (_dir, mut db) = store();
    let cost = |db: &Store, f: Filter| {
        let page = db.logs(&f).unwrap();
        (page.total, page.cost, page.unpriced)
    };
    assert_eq!(cost(&db, Filter::default()), (0, "0".into(), 0));

    let at = local_boundary(AT, 0, 9);
    let mut failed = one("failed", at + HOUR);
    failed.attempts[0].status = Some(500);
    failed.attempts[0].outcome = "failure".into();
    let unpriced = asked("unpriced", "fixture-p2", "fixture-c", at + 2 * HOUR, "");
    let mut rows = vec![
        moved("moved", at),
        failed,
        record("unpriced", "proxy", at + 2 * HOUR, vec![unpriced]),
    ];
    // More than a page of it holds.
    rows.extend((0..30).map(|n| one(&format!("one-{n}"), at + 3 * HOUR + n)));
    db.write_batch(&rows, None).unwrap();
    let of = |provider: &str| Filter {
        provider: Some(provider.into()),
        any_attempt: true,
        ..Filter::default()
    };
    // Of a request that was moved, what it cost with either of them.
    assert_eq!(cost(&db, Filter::default()), (33, "66".into(), 1));
    assert_eq!(cost(&db, of("fixture-p1")), (32, "66".into(), 0));
    assert_eq!(cost(&db, of("fixture-p2")), (2, "4".into(), 1));
    let status = Filter {
        status: Some("5xx".into()),
        ..Filter::default()
    };
    assert_eq!(cost(&db, status.clone()), (1, "2".into(), 0));
    // What is kept only as the sum of its day is not listed.
    db.archive_batch(&["failed".into()]).unwrap();
    assert_eq!(cost(&db, status), (0, "0".into(), 0));
    assert_eq!(cost(&db, Filter::default()), (32, "64".into(), 1));
    // One that may be another's is, and is in no sum.
    let marked = db.connection.execute(
        "UPDATE v12_rows SET effective=2 WHERE key=usage_key('moved')",
        [],
    );
    assert_eq!(marked.unwrap(), 1);
    query::changed(&db.connection).unwrap();
    assert_eq!(cost(&db, Filter::default()), (32, "60".into(), 1));
}

#[test]
fn a_day_under_way_is_told_beside_the_same_moment_of_the_day_before() {
    let (_dir, mut db) = store();
    let noon = |back: i64| local_boundary(AT, -back, 12);
    let rows = [
        one("long ago", noon(9)),
        one("the noon before", noon(1) + 20_000),
        one("today", local_boundary(AT, 0, 9)),
    ];
    db.write_batch(&rows, None).unwrap();
    // Nothing came since, and it is the same minute still.
    for (second, requests) in [(5, 0), (45, 1)] {
        let f = between(local_boundary(AT, 0, 0), noon(0) + second * 1000);
        let trend = db.trend(&f, Split::Model).unwrap();
        assert_eq!(trend.previous.unwrap().requests, requests);
    }
}

/// The zone is the process's, so one of its own runs this in New York.
#[cfg(unix)]
#[test]
fn a_day_is_as_long_as_the_clock_has_it() {
    const ZONE: &str = "America/New_York";
    if std::env::var("TZ").as_deref() != Ok(ZONE) {
        let run = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "usage::trend_tests::a_day_is_as_long_as_the_clock_has_it",
            ])
            .env("TZ", ZONE)
            .output()
            .unwrap();
        let said = String::from_utf8_lossy(&run.stdout);
        assert!(run.status.success() && said.contains("1 passed"), "{said}");
        return;
    }
    let (_dir, mut db) = store();
    let at = |text: &str| {
        chrono::DateTime::parse_from_rfc3339(text)
            .unwrap()
            .timestamp_millis()
    };
    let near = [
        at("2025-03-08T23:30:00-05:00"),
        at("2025-03-09T00:30:00-05:00"),
        at("2025-03-09T23:30:00-04:00"),
        at("2025-03-10T00:30:00-04:00"),
    ];
    let rows = near.map(|at| one(&at.to_string(), at));
    db.write_batch(&rows, None).unwrap();
    let f = between(
        at("2025-03-07T00:00:00-05:00"),
        at("2025-03-10T23:59:59-04:00"),
    );
    let trend = db.trend(&f, Split::Model).unwrap();
    let lengths: Vec<_> = trend
        .slots
        .windows(2)
        .map(|w| (w[1] - w[0]) / HOUR)
        .collect();
    assert_eq!(lengths, [24, 24, 23]);
    // Noon is noon the day before too, however many hours ago that was.
    for (day, start, noon) in [
        ("2025-03-09", "05:00", "04:00"),
        ("2025-11-02", "04:00", "05:00"),
    ] {
        let f = between(
            at(&format!("{day}T00:00:00-{start}")),
            at(&format!("{day}T12:00:00-{noon}")),
        );
        let (from, to) = super::trend::earlier(&f, f.end.unwrap()).unwrap();
        assert_eq!(from, f.start.unwrap() - DAY);
        assert_eq!(to, from + 12 * HOUR);
    }
    let slots: Vec<_> = points(&trend, "fixture-a")
        .iter()
        .map(|p| (p.0, p.3))
        .collect();
    assert_eq!(slots, [(1, 1), (2, 2), (3, 1)]);
    let f = between(
        at("2025-01-15T00:00:00-05:00"),
        at("2025-08-01T00:00:00-04:00"),
    );
    let trend = db.trend(&f, Split::Model).unwrap();
    assert_eq!(trend.slots[0], at("2025-01-01T00:00:00-05:00"));
    assert_eq!(trend.slots[3], at("2025-04-01T00:00:00-04:00"));
    assert_eq!(trend.slots.len(), 8);
}
