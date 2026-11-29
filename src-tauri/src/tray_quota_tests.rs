use super::*;
use crate::usage::antigravity::quota::Period;

fn account(id: &str, title: Title, lines: Vec<Line>, note: Option<&str>) -> Account {
    Account {
        id: id.into(),
        title,
        refreshed_at: None,
        lines,
        note: note.map(str::to_owned),
    }
}
/// A title that says no more than whose the account is.
fn titled(client: &'static str) -> Title {
    Title {
        client,
        ..Title::default()
    }
}
fn periods(name: Option<&'static str>, periods: &[(&str, Option<f64>)]) -> Line {
    Line {
        name,
        periods: periods
            .iter()
            .map(|(label, percent)| PeriodItem {
                label: (*label).to_owned(),
                bounds: None,
                remaining: percent.and_then(decimal_from_f64),
            })
            .collect(),
    }
}
fn texts(rows: &[Row]) -> Vec<(&str, bool)> {
    rows.iter()
        .map(|row| (row.text.as_str(), row.enabled))
        .collect()
}
fn styles(rows: &[Row]) -> Vec<&Style> {
    rows.iter().map(|row| &row.style).collect()
}
fn gauge(label: &str, left: Option<(&str, usize, Tone)>) -> Gauge {
    Gauge {
        label: label.into(),
        period: None,
        left: left.map(|(percent, filled, tone)| Left {
            percent: percent.into(),
            filled,
            tone,
        }),
    }
}
/// Accounts of every kind the menu lists: read, partly read with a failure
/// beside it, not read yet, and with no period at all.
fn several() -> Vec<Row> {
    rows(&[
        account(
            "work",
            title(ClientId::Codex, Some("work"), Some("Plus"), false),
            vec![periods(None, &[("5h", Some(72.0)), ("7d", Some(31.0))])],
            None,
        ),
        account(
            "agy",
            title(ClientId::Agy, Some("work"), None, true),
            vec![
                periods(Some("Gemini"), &[("5h", Some(82.0)), ("7d", None)]),
                periods(Some("Claude / GPT"), &[]),
            ],
            Some("Antigravity 额度查询受限，请稍后重试"),
        ),
        account(
            "new",
            title(ClientId::Codex, Some("new"), None, false),
            Vec::new(),
            Some(READING),
        ),
        account(
            "bare",
            title(ClientId::Grok, None, None, false),
            vec![periods(None, &[])],
            None,
        ),
    ])
}

#[test]
fn a_bar_is_empty_only_where_it_reads_0_and_full_only_where_it_reads_100() {
    let text = |percent: f64| Left::of(percent).text();
    assert_eq!(text(0.0), "\u{2007}\u{2007}0% ▱▱▱▱▱▱▱▱");
    assert_eq!(text(0.4), "0.4% ▰▱▱▱▱▱▱▱");
    assert_eq!(text(0.5), "0.5% ▰▱▱▱▱▱▱▱");
    assert_eq!(text(1.0), "\u{2007}\u{2007}1% ▰▱▱▱▱▱▱▱");
    assert_eq!(text(50.0), "\u{2007}50% ▰▰▰▰▱▱▱▱");
    assert_eq!(text(72.4), "72.4% ▰▰▰▰▰▰▱▱");
    assert_eq!(text(99.0), "\u{2007}99% ▰▰▰▰▰▰▰▱");
    assert_eq!(text(99.6), "99.6% ▰▰▰▰▰▰▰▱");
    assert_eq!(text(100.0), "100% ▰▰▰▰▰▰▰▰");
    // A service that counts past its own limit is not shown past the ends.
    assert_eq!(Left::of(-3.0), Left::of(0.0));
    assert_eq!(Left::of(140.0), Left::of(100.0));
}

#[test]
fn the_bar_that_is_drawn_has_twelve_cells_and_goes_by_the_number_as_well() {
    let filled = |percent: f64| Left::of(percent).filled;
    assert_eq!(filled(0.0), 0);
    assert_eq!(filled(0.4), 1);
    assert_eq!(filled(0.5), 1);
    assert_eq!(filled(4.0), 1);
    assert_eq!(filled(12.0), 1);
    assert_eq!(filled(13.0), 2);
    assert_eq!(filled(50.0), 6);
    assert_eq!(filled(72.4), 9);
    assert_eq!(filled(96.0), 11);
    assert_eq!(filled(99.6), 11);
    assert_eq!(filled(100.0), 12);
    assert_eq!(filled(140.0), 12);
}

#[test]
fn a_bar_is_red_with_a_tenth_left_or_less_and_orange_with_a_fifth_or_less() {
    let tone = |percent: f64| Left::of(percent).tone;
    assert_eq!(tone(0.0), Tone::Red);
    assert_eq!(tone(10.0), Tone::Red);
    assert_eq!(tone(10.4), Tone::Orange);
    assert_eq!(tone(11.0), Tone::Orange);
    assert_eq!(tone(20.0), Tone::Orange);
    assert_eq!(tone(20.4), Tone::Normal);
    assert_eq!(tone(21.0), Tone::Normal);
    assert_eq!(tone(100.0), Tone::Normal);
}

#[test]
fn every_account_has_a_title_that_cannot_be_chosen_and_rows_under_it_that_can() {
    assert_eq!(
        texts(&several()),
        [
            ("Codex · work（Plus）", false),
            // What a period is called, the number, the bar.
            (
                "    5h \u{2007}72% ▰▰▰▰▰▰▱▱   7d \u{2007}31% ▰▰▱▱▱▱▱▱",
                true
            ),
            ("Antigravity · work ✓", false),
            // A row without a period is left out; one whose service gave no
            // number says so.
            ("    5h \u{2007}82% ▰▰▰▰▰▰▰▱   7d —   Gemini", true),
            ("    Antigravity 额度查询受限，请稍后重试", true),
            ("Codex · new", false),
            ("    读取中…", true),
            ("Grok Build", false),
            ("    —", true),
        ]
    );
    assert_eq!(texts(&rows(&[])), [(NOBODY, false)]);
}

#[test]
fn a_row_is_drawn_as_the_title_or_the_periods_it_is_and_whatever_else_as_its_text() {
    assert_eq!(
        styles(&several()),
        [
            &Style::Title(title(ClientId::Codex, Some("work"), Some("Plus"), false)),
            &Style::Detail {
                name: None,
                periods: vec![
                    gauge("5h", Some(("72%", 9, Tone::Normal))),
                    gauge("7d", Some(("31%", 4, Tone::Normal))),
                ],
            },
            &Style::Title(title(ClientId::Agy, Some("work"), None, true)),
            // A period without a number has neither a bar nor a tone.
            &Style::Detail {
                name: Some("Gemini"),
                periods: vec![
                    gauge("5h", Some(("82%", 10, Tone::Normal))),
                    gauge("7d", None)
                ],
            },
            // Why the account could not be read, that it is being read, that
            // it has no period.
            &Style::Plain,
            &Style::Title(title(ClientId::Codex, Some("new"), None, false)),
            &Style::Plain,
            &Style::Title(title(ClientId::Grok, None, None, false)),
            &Style::Plain,
        ]
    );
    assert_eq!(styles(&rows(&[])), [&Style::Plain]);
}

#[test]
fn a_row_that_turns_from_periods_into_a_failure_is_drawn_as_its_text() {
    // The second row of the menu stays the same item whatever it comes to
    // say, and what the item was drawn as before must not stay with it.
    let second = |account: &Account| {
        let mut rows = rows(std::slice::from_ref(account));
        assert_eq!(rows.len(), 2);
        rows.remove(1)
    };
    let mut account = listed(&[], "a".into(), titled("A"));
    assert_eq!(second(&account).text, "    读取中…");
    assert_eq!(second(&account).style, Style::Plain);

    account.lines = vec![periods(None, &[("5h", Some(15.0))])];
    account.note = None;
    assert_eq!(
        second(&account).style,
        Style::Detail {
            name: None,
            periods: vec![gauge("5h", Some(("15%", 2, Tone::Orange)))],
        }
    );

    account.failed(codex_quota::OVER.into(), true);
    assert_eq!(second(&account).text, "    登录已过期，请重新登录");
    assert_eq!(second(&account).style, Style::Plain);

    account.lines = vec![periods(None, &[("5h", Some(9.0))])];
    account.note = None;
    assert_eq!(
        second(&account).style,
        Style::Detail {
            name: None,
            periods: vec![gauge("5h", Some(("9%", 1, Tone::Red)))],
        }
    );
}

#[test]
fn the_menu_is_told_how_each_row_is_drawn_as_json() {
    let rows = rows(&[account(
        "agy",
        title(ClientId::Agy, Some("work"), Some("Pro"), true),
        vec![periods(Some("Gemini"), &[("5h", Some(8.0)), ("7d", None)])],
        Some(READING),
    )]);
    assert_eq!(
        serde_json::to_value(styles(&rows)).unwrap(),
        serde_json::json!([
            {
                "kind": "title",
                "client": "Antigravity",
                "name": "work",
                "plan": "Pro",
                "current": true,
            },
            {
                "kind": "detail",
                "name": "Gemini",
                "periods": [
                    {"label": "5h", "left": {"percent": "8%", "filled": 1, "tone": "red"}},
                    {"label": "7d", "left": null},
                ],
            },
            {"kind": "plain"},
        ])
    );
    // What a title or a row of periods lacks is told as lacking.
    assert_eq!(
        serde_json::to_value(Style::Title(titled("Grok Build"))).unwrap(),
        serde_json::json!({
            "kind": "title",
            "client": "Grok Build",
            "name": null,
            "plan": null,
            "current": false,
        })
    );
    assert_eq!(
        serde_json::to_value(Style::Detail {
            name: None,
            periods: vec![gauge("周", Some(("20%", 2, Tone::Orange)))],
        })
        .unwrap(),
        serde_json::json!({
            "kind": "detail",
            "name": null,
            "periods": [
                {"label": "周", "left": {"percent": "20%", "filled": 2, "tone": "orange"}},
            ],
        })
    );
    assert_eq!(
        serde_json::to_value(Left::of(21.0)).unwrap(),
        serde_json::json!({"percent": "21%", "filled": 3, "tone": "normal"})
    );
}

#[test]
fn as_many_rows_of_other_accounts_differ_in_which_of_them_can_be_chosen() {
    // Two accounts of two rows each and three of one: six rows either way.
    let line = || vec![periods(None, &[("5h", Some(50.0))])];
    let two = rows(&[
        account("a", titled("A"), [line(), line()].concat(), None),
        account("b", titled("B"), [line(), line()].concat(), None),
    ]);
    let three = rows(&[
        account("a", titled("A"), line(), None),
        account("b", titled("B"), line(), None),
        account("c", titled("C"), line(), None),
    ]);
    assert_eq!(two.len(), three.len());
    let chosen = |rows: &[Row]| rows.iter().map(|row| row.enabled).collect::<Vec<_>>();
    assert_eq!(chosen(&two), [false, true, true, false, true, true]);
    assert_eq!(chosen(&three), [false, true, false, true, false, true]);
}

#[test]
fn a_title_names_the_client_the_account_its_plan_and_the_one_signed_in_to() {
    assert_eq!(
        title(ClientId::Codex, Some("work"), Some("Plus"), true).text(),
        "Codex · work（Plus） ✓"
    );
    assert_eq!(
        title(ClientId::Claude, Some("f***@example.invalid"), None, false).text(),
        "Claude Code · f***@example.invalid"
    );
    assert_eq!(
        title(ClientId::Grok, None, None, false).text(),
        "Grok Build"
    );
    assert_eq!(capitalized("max"), "Max");
    assert_eq!(capitalized(""), "");
}

#[test]
fn an_antigravity_account_shows_the_quotas_it_has() {
    let period = |percent: Option<f64>, without: Option<Without>| Period {
        start: 0,
        end: 1,
        remaining_percent: percent,
        without,
        ..Period::default()
    };
    let lines = antigravity_lines(&Periods::from([
        ("gemini-5h".to_owned(), period(Some(82.0), None)),
        // Untouched: it has no reset yet, and all of it is left.
        (
            "gemini-weekly".to_owned(),
            period(Some(100.0), Some(Without::NoReset)),
        ),
        ("3p-5h".to_owned(), period(None, Some(Without::Disabled))),
        ("3p-weekly".to_owned(), period(None, None)),
    ]));
    assert_eq!(
        lines,
        [
            Line {
                name: Some("Gemini"),
                periods: vec![
                    PeriodItem {
                        label: "5h".into(),
                        bounds: None,
                        remaining: Some(Decimal::from(82)),
                    },
                    PeriodItem {
                        label: "7d".into(),
                        bounds: None,
                        remaining: Some(Decimal::from(100)),
                    },
                ],
            },
            Line {
                name: Some("Claude / GPT"),
                periods: vec![PeriodItem {
                    label: "7d".into(),
                    bounds: None,
                    remaining: None,
                }],
            },
        ]
    );
    // Nothing saved: neither row has a period, and the menu shows neither.
    assert!(antigravity_lines(&Periods::new())
        .iter()
        .all(|line| line.periods.is_empty()));
}

#[test]
fn an_account_listed_again_keeps_what_was_read_of_it_until_it_is_read_again() {
    let earlier = [
        account(
            "read",
            titled("old title"),
            vec![periods(None, &[("5h", Some(40.0))])],
            Some("查询受限，请稍后重试"),
        ),
        account(
            "failed",
            titled("old title"),
            Vec::new(),
            Some("登录已过期，请重新登录"),
        ),
    ];
    let read = listed(&earlier, "read".into(), titled("new title"));
    assert_eq!(read.title, titled("new title"));
    assert_eq!(read.lines, earlier[0].lines);
    // Why it could not be read last time stands beside what was read before.
    assert_eq!(read.note.as_deref(), Some("查询受限，请稍后重试"));
    // With nothing to show, the account says that it is being read.
    for id in ["failed", "new"] {
        let account = listed(&earlier, id.into(), titled("title"));
        assert!(account.lines.is_empty());
        assert_eq!(account.note.as_deref(), Some(READING));
    }
}

#[test]
fn a_failure_is_said_under_what_was_read_before_and_a_login_that_is_over_shows_only_that() {
    let read = || {
        account(
            "a",
            titled("A"),
            vec![periods(None, &[("5h", Some(40.0))])],
            None,
        )
    };
    let mut limited = read();
    limited.failed("查询受限，请稍后重试".into(), false);
    assert_eq!(limited.lines, read().lines);
    assert_eq!(limited.note.as_deref(), Some("查询受限，请稍后重试"));

    let mut over = read();
    over.failed(codex_quota::OVER.into(), true);
    assert_eq!(
        texts(&rows(&[over])),
        [("A", false), ("    登录已过期，请重新登录", true)]
    );
}

fn grok(
    login: &str,
    week: Option<f64>,
    month: Option<f64>,
    failed: Option<&str>,
) -> grok_quota::Quota {
    grok_quota::Quota {
        login: login.into(),
        week,
        week_remaining: week.and_then(decimal_from_f64),
        week_period: None,
        month,
        month_remaining: month.and_then(decimal_from_f64),
        month_end: None,
        failed: failed.map(str::to_owned),
    }
}

#[test]
fn a_grok_period_that_could_not_be_asked_for_stays_as_it_was_read_before() {
    assert_eq!(grok_account(None, None, None), None);
    let read = grok_account(None, Some(grok("a", Some(66.0), Some(88.0), None)), None).unwrap();
    assert_eq!(read.id, "a");
    assert_eq!(read.title, title(ClientId::Grok, None, None, false));
    let both = [periods(None, &[("周", Some(66.0)), ("月", Some(88.0))])];
    assert_eq!(
        (read.lines.as_slice(), read.note.as_deref()),
        (&both[..], None)
    );

    // The month's question failed: the week is the one just told, the month
    // the one read before, and why is said under them.
    let partly = grok("a", Some(50.0), None, Some("额度服务没有应答"));
    let partly = grok_account(Some(read.clone()), Some(partly), None).unwrap();
    assert_eq!(
        partly.lines,
        [periods(None, &[("周", Some(50.0)), ("月", Some(88.0))])]
    );
    assert_eq!(partly.note.as_deref(), Some("额度服务没有应答"));
    // Neither was answered: everything stays.
    let limited = grok("a", None, None, Some("查询受限，请稍后重试"));
    let limited = grok_account(Some(partly.clone()), Some(limited), None).unwrap();
    assert_eq!(limited.lines, partly.lines);
    assert_eq!(limited.note.as_deref(), Some("查询受限，请稍后重试"));

    // Both answered and told no month: the plan has none any longer.
    let weekly =
        grok_account(Some(limited), Some(grok("a", Some(40.0), None, None)), None).unwrap();
    assert_eq!(weekly.lines, [periods(None, &[("周", Some(40.0))])]);
    assert_eq!(weekly.note, None);
    // Both answered and told nothing: there is no period to show.
    let bare = grok_account(
        Some(weekly.clone()),
        Some(grok("a", None, None, None)),
        None,
    )
    .unwrap();
    assert_eq!(
        texts(&rows(&[bare])),
        [("Grok Build", false), ("    —", true)]
    );

    // A login that is over shows only that.
    let over = grok("a", None, None, Some(grok_quota::OVER));
    let over = grok_account(Some(weekly.clone()), Some(over), None).unwrap();
    assert!(over.lines.is_empty());
    assert_eq!(over.note.as_deref(), Some(grok_quota::OVER));
    // Signed out, the account is gone.
    assert_eq!(grok_account(Some(weekly), None, None), None);
}

#[test]
fn what_was_read_with_another_grok_login_is_not_shown_under_this_one() {
    let read = grok_account(None, Some(grok("a", Some(66.0), Some(88.0), None)), None);
    // Another account signed in, and could not be read.
    let failed = grok("b", None, None, Some("额度服务没有应答"));
    let other = grok_account(read.clone(), Some(failed), None).unwrap();
    assert_eq!(other.id, "b");
    assert!(other.lines.is_empty());
    assert_eq!(
        texts(&rows(&[other])),
        [("Grok Build", false), ("    额度服务没有应答", true)]
    );
    // Nor is a period of the other account kept beside one of this one.
    let partly = grok("b", Some(10.0), None, Some("额度服务暂不可用"));
    let other = grok_account(read, Some(partly), None).unwrap();
    assert_eq!(other.lines, [periods(None, &[("周", Some(10.0))])]);
}

#[test]
fn refreshed_time_and_local_period_ranges_align_with_decimal_percentages() {
    let day = Local
        .with_ymd_and_hms(2026, 11, 29, 14, 5, 9)
        .unwrap()
        .timestamp_millis();
    let yesterday = Local
        .with_ymd_and_hms(2026, 11, 28, 21, 0, 0)
        .unwrap()
        .timestamp_millis();
    assert_eq!(
        format_refreshed_at(day, day).as_deref(),
        Some("刷新 14:05:09")
    );
    assert_eq!(
        format_refreshed_at(yesterday, day).as_deref(),
        Some("刷新 11/28 21:00")
    );

    let burst_end = Local
        .with_ymd_and_hms(2026, 11, 29, 2, 0, 0)
        .unwrap()
        .timestamp_millis();
    assert_eq!(
        format_bounds(Bounds::Range(yesterday, burst_end)).as_deref(),
        Some("21:00–02:00")
    );
    let week_start = Local
        .with_ymd_and_hms(2026, 11, 22, 9, 0, 0)
        .unwrap()
        .timestamp_millis();
    let week_end = Local
        .with_ymd_and_hms(2026, 11, 29, 9, 0, 0)
        .unwrap()
        .timestamp_millis();
    assert_eq!(
        format_bounds(Bounds::Range(week_start, week_end)).as_deref(),
        Some("11/22–11/29 09:00")
    );
    assert_eq!(
        format_bounds(Bounds::Until(week_end)).as_deref(),
        Some("至 11/29 09:00")
    );
    assert_eq!(
        Left::from_decimal(Decimal::from_str_exact("99.875").unwrap()).percent,
        "99.875%"
    );
    assert_eq!(
        Left::from_decimal(
            crate::usage::model::ratio_percent(Decimal::from(200), Decimal::from(300)).unwrap()
        )
        .percent,
        "66.6667%"
    );
}

#[test]
fn a_menu_opened_while_the_accounts_are_only_being_listed_is_asked_for_once_they_are() {
    use Reading::*;
    // Nothing under way: a reading is started.
    assert_eq!(Idle.begin(false), (Listing, true));
    assert_eq!(Idle.begin(true), (Asking, true));
    // The listing at the start is under way when the menu first opens: no
    // second reading is started, and the one under way goes on to ask.
    assert_eq!(Listing.begin(true), (ListingThenAsking, false));
    assert_eq!(ListingThenAsking.end(), (Asking, true));
    assert_eq!(Asking.end(), (Idle, false));
    // Whatever else comes while one is under way is left to it.
    assert_eq!(Listing.begin(false), (Listing, false));
    for under_way in [ListingThenAsking, Asking] {
        for ask in [false, true] {
            assert_eq!(under_way.begin(ask), (under_way, false));
        }
    }
    // A listing nobody asked more of ends there.
    assert_eq!(Listing.end(), (Idle, false));
    assert_eq!(Idle.end(), (Idle, false));
}

#[test]
fn codex_remaining_windows_keep_millisecond_bounds_without_double_scaling() {
    use chrono::{Local, TimeZone};
    let start = Local
        .with_ymd_and_hms(2026, 11, 28, 21, 0, 0)
        .unwrap()
        .timestamp_millis();
    let end = Local
        .with_ymd_and_hms(2026, 11, 29, 2, 0, 0)
        .unwrap()
        .timestamp_millis();
    let line = Line::of(vec![Remaining {
        label: "5h".into(),
        percent: 87.5,
        remaining: Decimal::from_str_exact("87.5").unwrap(),
        window: Some((start, end)),
    }]);
    let acc = account(
        "codex-fixture",
        title(
            ClientId::Codex,
            Some("fixture@example.invalid"),
            Some("Pro"),
            false,
        ),
        vec![line],
        None,
    );
    let rendered = rows_at(&[acc], end);
    let (periods, plain) = rendered
        .iter()
        .find_map(|row| match &row.style {
            Style::Detail { periods, .. } => Some((periods, &row.text)),
            _ => None,
        })
        .expect("codex detail row");
    assert_eq!(periods[0].period.as_deref(), Some("21:00–02:00"));
    assert!(
        plain.contains("21:00–02:00") && plain.contains("87.5%"),
        "unexpected plain row: {plain}"
    );
}

#[test]
fn near_zero_and_near_hundred_decimals_stay_non_empty_and_non_full_without_f64_rounding() {
    let raw_ag: serde_json::Value = serde_json::from_str(
        r#"{"response":{"groups":[{"buckets":[
            {"bucketId":"gemini-5h","resetTime":"2026-01-08T05:00:00Z","remainingFraction":0.999999999999999999},
            {"bucketId":"gemini-weekly","resetTime":"2026-01-09T00:00:00Z","remainingFraction":0.000000000000000001}
        ]}]}}"#,
    )
    .unwrap();
    let parsed_ag = crate::usage::antigravity::quota::parse(&raw_ag);
    // Round-trip through JSON (as `usage.sqlite` metadata does) preserves exact Decimal.
    let saved_json = serde_json::to_string(&parsed_ag).unwrap();
    let reloaded_ag: Periods = serde_json::from_str(&saved_json).unwrap();
    let ag_gauges = build_gauges(&antigravity_lines(&reloaded_ag)[0]);
    let near_full = ag_gauges[0].left.as_ref().unwrap();
    let near_zero = ag_gauges[1].left.as_ref().unwrap();
    assert_eq!(near_full.percent, "99.9999999999999999%");
    assert_eq!(near_full.filled, DRAWN - 1);
    assert!(near_full.text().ends_with("▰▰▰▰▰▰▰▱"));
    assert_eq!(near_zero.percent, "0.0000000000000001%");
    assert_eq!(near_zero.filled, 1);
    assert_eq!(near_zero.tone, Tone::Red);
    assert!(near_zero.text().ends_with("▰▱▱▱▱▱▱▱"));

    // Claude windows keep exact `used_decimal` while exposing `used_percent: f64` for RPC.
    let claude_items = claude_periods(&[
        claude_quota::Window {
            id: "five_hour".into(),
            label: "当前 5h".into(),
            used_percent: 0.0,
            used_decimal: Decimal::from_str_exact("0.0000000000000001").unwrap(),
            resets_at: Some(5 * 3_600_000),
        },
        claude_quota::Window {
            id: "seven_day".into(),
            label: "当前 7d".into(),
            used_percent: 100.0,
            used_decimal: Decimal::from_str_exact("99.9999999999999999").unwrap(),
            resets_at: Some(7 * 86_400_000),
        },
    ]);
    let claude_gauges = build_gauges(&Line {
        name: None,
        periods: claude_items,
    });
    assert_eq!(
        claude_gauges[0].left.as_ref().unwrap().percent,
        "99.9999999999999999%"
    );
    assert_eq!(claude_gauges[0].left.as_ref().unwrap().filled, DRAWN - 1);
    assert_eq!(
        claude_gauges[1].left.as_ref().unwrap().percent,
        "0.0000000000000001%"
    );
    assert_eq!(claude_gauges[1].left.as_ref().unwrap().filled, 1);
}
