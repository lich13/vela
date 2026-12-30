use super::*;
use crate::{
    tray_quota_rpc::{
        antigravity_tracks, capitalized, claude_periods, codex_track, grok_account, TrayQuotaPeriod,
    },
    usage::{
        antigravity::quota::{Period, Periods, Without},
        claude_quota, codex_quota, grok_quota,
        model::decimal_from_f64,
        Remaining,
    },
};

type Track = TrayQuotaTrack;

fn account(id: &str, title: Title, tracks: Vec<Track>, note: Option<&str>) -> Account {
    Account {
        id: id.into(),
        title,
        refreshed_at: None,
        tracks,
        note: note.map(str::to_owned),
        expired: false,
    }
}
/// A title that says no more than whose the account is.
fn titled(client: &str) -> Title {
    Title {
        client: client.into(),
        ..Title::default()
    }
}
fn periods(name: Option<&str>, periods: &[(&str, Option<f64>)]) -> Track {
    Track {
        name: name.map(str::to_owned),
        periods: periods
            .iter()
            .map(|(label, percent)| TrayQuotaPeriod {
                label: (*label).to_owned(),
                remaining: percent.and_then(decimal_from_f64),
                bounds: None,
                restarted_at: None,
            })
            .collect(),
    }
}
fn texts(entries: &[Entry]) -> Vec<(&str, bool)> {
    entries
        .iter()
        .map(|entry| match entry {
            Entry::Separator => ("---", false),
            Entry::Row(row) => (row.text.as_str(), row.enabled),
        })
        .collect()
}
fn styles(entries: &[Entry]) -> Vec<&Style> {
    entries
        .iter()
        .map(|entry| match entry {
            Entry::Separator => &Style::Separator,
            Entry::Row(row) => &row.style,
        })
        .collect()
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
fn several() -> Vec<Entry> {
    entries(&[
        account(
            "work",
            title(ClientId::Codex, Some("work"), Some("Plus"), false),
            vec![periods(None, &[("5H", Some(72.0)), ("7D", Some(31.0))])],
            None,
        ),
        account(
            "agy",
            title(ClientId::Agy, Some("work"), None, true),
            vec![
                periods(Some("Gemini"), &[("5H", Some(82.0)), ("7D", None)]),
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
            ("    5H  \u{2007}72% ▰▰▰▰▰▰▱▱", true),
            ("    7D  \u{2007}31% ▰▰▱▱▱▱▱▱", true),
            ("---", false),
            ("Antigravity · work ✓", false),
            // A track without a period is left out; a present track gets an
            // unselectable heading, and one whose service gave no number says —.
            ("  Gemini", false),
            ("    5H  \u{2007}82% ▰▰▰▰▰▰▰▱", true),
            ("    7D  —", true),
            ("    Antigravity 额度查询受限，请稍后重试", true),
            ("---", false),
            ("Codex · new", false),
            ("    读取中…", true),
            ("---", false),
            ("Grok Build", false),
            ("    —", true),
        ]
    );
    assert_eq!(texts(&entries(&[])), [(NOBODY, false)]);
}

#[test]
fn a_row_is_drawn_as_the_title_or_the_periods_it_is_and_whatever_else_as_its_text() {
    assert_eq!(
        styles(&several()),
        [
            &Style::Title(title(ClientId::Codex, Some("work"), Some("Plus"), false).shown()),
            &Style::Detail(gauge("5H", Some(("72%", 9, Tone::Normal)))),
            &Style::Detail(gauge("7D", Some(("31%", 4, Tone::Normal)))),
            &Style::Separator,
            &Style::Title(title(ClientId::Agy, Some("work"), None, true)),
            &Style::Track {
                name: "Gemini".into()
            },
            &Style::Detail(gauge("5H", Some(("82%", 10, Tone::Normal)))),
            // A period without a number has neither a bar nor a tone.
            &Style::Detail(gauge("7D", None)),
            // Why the account could not be read, that it is being read, that
            // it has no period.
            &Style::Plain,
            &Style::Separator,
            &Style::Title(title(ClientId::Codex, Some("new"), None, false)),
            &Style::Plain,
            &Style::Separator,
            &Style::Title(title(ClientId::Grok, None, None, false)),
            &Style::Plain,
        ]
    );
    assert_eq!(styles(&entries(&[])), [&Style::Plain]);
}

#[test]
fn a_row_that_turns_from_periods_into_a_failure_is_drawn_as_its_text() {
    // The second row of the menu stays the same item whatever it comes to
    // say, and what the item was drawn as before must not stay with it.
    let second = |account: &Account| {
        let mut list = entries(std::slice::from_ref(account));
        assert_eq!(list.len(), 2);
        match list.remove(1) {
            Entry::Row(row) => row,
            Entry::Separator => panic!("unexpected separator"),
        }
    };
    let mut account = listed(&[], "a".into(), titled("A"));
    assert_eq!(second(&account).text, "    读取中…");
    assert_eq!(second(&account).style, Style::Plain);

    account.tracks = vec![periods(None, &[("5H", Some(15.0))])];
    account.note = None;
    assert_eq!(
        second(&account).style,
        Style::Detail(gauge("5H", Some(("15%", 2, Tone::Orange))))
    );

    account.failed(codex_quota::OVER.into(), true);
    assert_eq!(second(&account).text, "    登录已过期，请重新登录");
    assert_eq!(second(&account).style, Style::Plain);

    account.tracks = vec![periods(None, &[("5H", Some(9.0))])];
    account.note = None;
    assert_eq!(
        second(&account).style,
        Style::Detail(gauge("5H", Some(("9%", 1, Tone::Red))))
    );
}

#[test]
fn the_menu_is_told_how_each_row_is_drawn_as_json() {
    let list = entries(&[
        account(
            "codex",
            title(ClientId::Codex, Some("work"), None, false),
            vec![periods(None, &[("5H", Some(50.0))])],
            None,
        ),
        account(
            "agy",
            title(ClientId::Agy, Some("work"), Some("Pro"), true),
            vec![periods(Some("Gemini"), &[("5H", Some(8.0)), ("7D", None)])],
            Some(READING),
        ),
    ]);
    assert_eq!(
        serde_json::to_value(styles(&list)).unwrap(),
        serde_json::json!([
            {
                "kind": "title",
                "client": "Codex",
                "name": "work",
                "plan": null,
                "current": false,
            },
            {
                "kind": "detail",
                "label": "5H",
                "left": {"percent": "50%", "filled": 6, "tone": "normal"},
            },
            {"kind": "separator"},
            {
                "kind": "title",
                "client": "Antigravity",
                "name": "work",
                "plan": "（Pro）",
                "current": true,
            },
            {"kind": "track", "name": "Gemini"},
            {
                "kind": "detail",
                "label": "5H",
                "left": {"percent": "8%", "filled": 1, "tone": "red"},
            },
            {
                "kind": "detail",
                "label": "7D",
                "left": null,
            },
            {"kind": "plain"},
        ])
    );
    // What a title or a period row lacks is told as lacking.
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
        serde_json::to_value(Style::Detail(gauge("周", Some(("20%", 2, Tone::Orange))))).unwrap(),
        serde_json::json!({
            "kind": "detail",
            "label": "周",
            "left": {"percent": "20%", "filled": 2, "tone": "orange"},
        })
    );
    assert_eq!(
        serde_json::to_value(Left::of(21.0)).unwrap(),
        serde_json::json!({"percent": "21%", "filled": 3, "tone": "normal"})
    );
}

#[test]
fn as_many_rows_of_other_accounts_differ_in_which_of_them_can_be_chosen() {
    let single = || vec![periods(None, &[("5H", Some(50.0))])];
    let double = || vec![periods(None, &[("5H", Some(50.0)), ("7D", Some(30.0))])];
    let two = entries(&[
        account("a", titled("A"), double(), None),
        account("b", titled("B"), double(), None),
    ]);
    let three = entries(&[
        account("a", titled("A"), single(), None),
        account("b", titled("B"), single(), None),
        account("c", titled("C"), single(), None),
    ]);
    let chosen = |list: &[Entry]| {
        list.iter()
            .map(|e| match e {
                Entry::Separator => None,
                Entry::Row(row) => Some(row.enabled),
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(
        chosen(&two),
        [
            Some(false),
            Some(true),
            Some(true),
            None,
            Some(false),
            Some(true),
            Some(true),
        ]
    );
    assert_eq!(
        chosen(&three),
        [
            Some(false),
            Some(true),
            None,
            Some(false),
            Some(true),
            None,
            Some(false),
            Some(true),
        ]
    );
}

#[test]
fn a_title_names_the_client_the_account_its_plan_and_the_one_signed_in_to() {
    assert_eq!(
        title(ClientId::Codex, Some("work"), Some("Plus"), true)
            .shown()
            .text(),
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
    let tracks = antigravity_tracks(&Periods::from([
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
        tracks,
        [
            Track {
                name: Some("Gemini".into()),
                periods: vec![
                    TrayQuotaPeriod {
                        label: "5H".into(),
                        remaining: Some(Decimal::from(82)),
                        bounds: None,
                        restarted_at: None,
                    },
                    TrayQuotaPeriod {
                        label: "7D".into(),
                        remaining: Some(Decimal::from(100)),
                        bounds: None,
                        restarted_at: None,
                    },
                ],
            },
            Track {
                name: Some("Claude / GPT".into()),
                periods: vec![TrayQuotaPeriod {
                    label: "7D".into(),
                    remaining: None,
                    bounds: None,
                    restarted_at: None,
                }],
            },
        ]
    );
    // Nothing saved: neither track has a period, and the menu shows neither.
    assert!(antigravity_tracks(&Periods::new())
        .iter()
        .all(|track| track.periods.is_empty()));
}

#[test]
fn an_account_listed_again_keeps_what_was_read_of_it_until_it_is_read_again() {
    let mut earlier = [
        account(
            "read",
            titled("old title"),
            vec![periods(None, &[("5H", Some(40.0))])],
            Some("查询受限，请稍后重试"),
        ),
        account("failed", titled("old title"), Vec::new(), None),
    ];
    earlier[1].failed(codex_quota::OVER.into(), true);
    let read = listed(&earlier, "read".into(), titled("new title"));
    assert_eq!(read.title, titled("new title"));
    assert_eq!(read.tracks, earlier[0].tracks);
    // Why it could not be read last time stands beside what was read before.
    assert_eq!(read.note.as_deref(), Some("查询受限，请稍后重试"));
    // Neither is it forgotten where nothing was, nor that its login is over.
    let failed = listed(&earlier, "failed".into(), titled("title"));
    assert_eq!(failed.note, earlier[1].note);
    assert!(failed.expired && failed.tracks.is_empty());
    // With nothing to show, the account says that it is being read.
    let new = listed(&earlier, "new".into(), titled("title"));
    assert!(new.tracks.is_empty() && !new.expired);
    assert_eq!(new.note.as_deref(), Some(READING));
}

#[test]
fn a_failure_is_said_under_what_was_read_before_and_a_login_that_is_over_shows_only_that() {
    let read = || {
        account(
            "a",
            titled("A"),
            vec![periods(None, &[("5H", Some(40.0))])],
            None,
        )
    };
    let mut limited = read();
    limited.failed("查询受限，请稍后重试".into(), false);
    assert_eq!(limited.tracks, read().tracks);
    assert_eq!(limited.note.as_deref(), Some("查询受限，请稍后重试"));

    let mut over = read();
    over.failed(codex_quota::OVER.into(), true);
    assert_eq!(
        texts(&entries(&[over])),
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
        week_remaining: week.and_then(decimal_from_f64),
        week_period: None,
        month_remaining: month.and_then(decimal_from_f64),
        month_end: None,
        failed: failed.map(str::to_owned),
    }
}

/// What the menu shows of Grok's account once `quota` is told over `earlier`,
/// as the account was before; none where Grok holds no official login.
fn grok_read(earlier: Option<Account>, quota: Option<grok_quota::Quota>) -> Option<Account> {
    let mut accounts: Vec<Account> = earlier.into_iter().collect();
    let told = quota
        .map(|quota| TrayQuotaAccount {
            refreshed_at: None,
            ..grok_account(quota, 0)
        })
        .into_iter()
        .collect();
    apply_grok(&mut accounts, told);
    accounts.pop()
}

#[test]
fn a_grok_period_that_could_not_be_asked_for_stays_as_it_was_read_before() {
    assert_eq!(grok_read(None, None), None);
    let read = grok_read(None, Some(grok("a", Some(66.0), Some(88.0), None))).unwrap();
    assert_eq!(read.id, "a");
    assert_eq!(read.title, title(ClientId::Grok, None, None, false));
    let both = [periods(None, &[("周", Some(66.0)), ("月", Some(88.0))])];
    assert_eq!(
        (read.tracks.as_slice(), read.note.as_deref()),
        (&both[..], None)
    );

    // The month's question failed: the week is the one just told, the month
    // the one read before, and why is said under them.
    let partly = grok("a", Some(50.0), None, Some("额度服务没有应答"));
    let partly = grok_read(Some(read.clone()), Some(partly)).unwrap();
    assert_eq!(
        partly.tracks,
        [periods(None, &[("周", Some(50.0)), ("月", Some(88.0))])]
    );
    assert_eq!(partly.note.as_deref(), Some("额度服务没有应答"));
    // Neither was answered: everything stays.
    let limited = grok("a", None, None, Some("查询受限，请稍后重试"));
    let limited = grok_read(Some(partly.clone()), Some(limited)).unwrap();
    assert_eq!(limited.tracks, partly.tracks);
    assert_eq!(limited.note.as_deref(), Some("查询受限，请稍后重试"));

    // Both answered and told no month: the plan has none any longer.
    let weekly = grok_read(Some(limited), Some(grok("a", Some(40.0), None, None))).unwrap();
    assert_eq!(weekly.tracks, [periods(None, &[("周", Some(40.0))])]);
    assert_eq!(weekly.note, None);
    // Both answered and told nothing: there is no period to show.
    let bare = grok_read(Some(weekly.clone()), Some(grok("a", None, None, None))).unwrap();
    assert_eq!(
        texts(&entries(&[bare])),
        [("Grok Build", false), ("    —", true)]
    );

    // A login that is over shows only that.
    let over = grok("a", None, None, Some(grok_quota::OVER));
    let over = grok_read(Some(weekly.clone()), Some(over)).unwrap();
    assert!(over.tracks.is_empty());
    assert_eq!(over.note.as_deref(), Some(grok_quota::OVER));
    // Signed out, the account is gone.
    assert_eq!(grok_read(Some(weekly), None), None);
}

#[test]
fn what_was_read_with_another_grok_login_is_not_shown_under_this_one() {
    let read = grok_read(None, Some(grok("a", Some(66.0), Some(88.0), None)));
    // Another account signed in, and could not be read.
    let failed = grok("b", None, None, Some("额度服务没有应答"));
    let other = grok_read(read.clone(), Some(failed)).unwrap();
    assert_eq!(other.id, "b");
    assert!(other.tracks.is_empty());
    assert_eq!(
        texts(&entries(&[other])),
        [("Grok Build", false), ("    额度服务没有应答", true)]
    );
    // Nor is a period of the other account kept beside one of this one.
    let partly = grok("b", Some(10.0), None, Some("额度服务暂不可用"));
    let other = grok_read(read, Some(partly)).unwrap();
    assert_eq!(other.tracks, [periods(None, &[("周", Some(10.0))])]);
}

#[test]
fn refreshed_time_and_local_period_ranges_align_with_decimal_percentages() {
    let day = Local
        .with_ymd_and_hms(2026, 11, 29, 14, 5, 9)
        .unwrap()
        .timestamp_millis();
    let yesterday = Local
        .with_ymd_and_hms(2026, 11, 28, 21, 0, 37)
        .unwrap()
        .timestamp_millis();
    let prev_year = Local
        .with_ymd_and_hms(2025, 12, 31, 23, 59, 58)
        .unwrap()
        .timestamp_millis();
    assert_eq!(
        format_refreshed_at(day, day).as_deref(),
        Some("刷新 14:05:09")
    );
    assert_eq!(
        format_refreshed_at(yesterday, day).as_deref(),
        Some("刷新 11/28 21:00:37")
    );
    assert_eq!(
        format_refreshed_at(prev_year, day).as_deref(),
        Some("刷新 2025/12/31 23:59:58")
    );

    let burst_end = Local
        .with_ymd_and_hms(2026, 11, 29, 2, 0, 37)
        .unwrap()
        .timestamp_millis();
    assert_eq!(
        format_bounds(
            TrayQuotaBounds::Range {
                start: yesterday,
                end: burst_end
            },
            day
        )
        .as_deref(),
        Some("21:00:37–02:00:37")
    );

    // Cross-year takes precedence even when the span is under 24 hours.
    let nye_start = Local
        .with_ymd_and_hms(2026, 12, 31, 21, 15, 4)
        .unwrap()
        .timestamp_millis();
    let nye_end = Local
        .with_ymd_and_hms(2027, 1, 1, 2, 15, 4)
        .unwrap()
        .timestamp_millis();
    assert_eq!(
        format_bounds(
            TrayQuotaBounds::Range {
                start: nye_start,
                end: nye_end
            },
            nye_start
        )
        .as_deref(),
        Some("2026/12/31 21:15:04–2027/01/01 02:15:04")
    );

    let week_start = Local
        .with_ymd_and_hms(2026, 11, 22, 9, 0, 12)
        .unwrap()
        .timestamp_millis();
    let week_end = Local
        .with_ymd_and_hms(2026, 11, 29, 9, 0, 12)
        .unwrap()
        .timestamp_millis();
    assert_eq!(
        format_bounds(
            TrayQuotaBounds::Range {
                start: week_start,
                end: week_end
            },
            day
        )
        .as_deref(),
        Some("11/22 09:00:12–11/29 09:00:12")
    );
    let same_day_until = Local
        .with_ymd_and_hms(2026, 11, 29, 18, 30, 5)
        .unwrap()
        .timestamp_millis();
    let other_day_until = Local
        .with_ymd_and_hms(2026, 12, 1, 8, 0, 5)
        .unwrap()
        .timestamp_millis();
    let next_year_until = Local
        .with_ymd_and_hms(2027, 1, 1, 9, 0, 5)
        .unwrap()
        .timestamp_millis();
    assert_eq!(
        format_bounds(
            TrayQuotaBounds::Until {
                end: same_day_until
            },
            day
        )
        .as_deref(),
        Some("至 18:30:05")
    );
    assert_eq!(
        format_bounds(
            TrayQuotaBounds::Until {
                end: other_day_until
            },
            day
        )
        .as_deref(),
        Some("至 12/01 08:00:05")
    );
    assert_eq!(
        format_bounds(
            TrayQuotaBounds::Until {
                end: next_year_until
            },
            day
        )
        .as_deref(),
        Some("至 2027/01/01 09:00:05")
    );
    assert_eq!(
        Left::from_decimal(Decimal::from_str_exact("99.875").unwrap()).percent,
        "99.88%"
    );
    assert_eq!(
        Left::from_decimal(
            crate::usage::model::ratio_percent(Decimal::from(200), Decimal::from(300)).unwrap()
        )
        .percent,
        "66.67%"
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
        .with_ymd_and_hms(2026, 11, 28, 21, 0, 19)
        .unwrap()
        .timestamp_millis();
    let end = Local
        .with_ymd_and_hms(2026, 11, 29, 2, 0, 19)
        .unwrap()
        .timestamp_millis();
    let track = codex_track(vec![Remaining {
        label: "5H".into(),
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
        vec![track],
        None,
    );
    let rendered = entries_at(&[acc], end);
    let (gauge, plain) = rendered
        .iter()
        .find_map(|entry| match entry {
            Entry::Row(row) => match &row.style {
                Style::Detail(g) => Some((g, &row.text)),
                _ => None,
            },
            Entry::Separator => None,
        })
        .expect("codex detail row");
    assert_eq!(gauge.period.as_deref(), Some("21:00:19–02:00:19"));
    assert_eq!(plain, "    5H  87.5% ▰▰▰▰▰▰▰▱  21:00:19–02:00:19");

    // When a period has bounds but no remaining percentage, its window column
    // still aligns with neighbouring percentage+bar rows.
    let mixed = account(
        "mixed-fixture",
        title(ClientId::Agy, Some("work"), None, false),
        vec![Track {
            name: Some("Gemini".into()),
            periods: vec![
                TrayQuotaPeriod {
                    label: "5H".into(),
                    remaining: Some(Decimal::from_str_exact("87.5").unwrap()),
                    bounds: Some(TrayQuotaBounds::Range { start, end }),
                    restarted_at: None,
                },
                TrayQuotaPeriod {
                    label: "7D".into(),
                    remaining: None,
                    bounds: Some(TrayQuotaBounds::Until { end }),
                    restarted_at: None,
                },
            ],
        }],
        None,
    );
    let mixed_rows = entries_at(&[mixed], end);
    let mixed_texts = texts(&mixed_rows);
    assert_eq!(
        mixed_texts[2].0,
        "    5H  87.5% ▰▰▰▰▰▰▰▱  21:00:19–02:00:19"
    );
    assert_eq!(
        mixed_texts[3].0,
        "    7D  \u{2007}\u{2007}\u{2007}\u{2007}— \u{2007}\u{2007}\u{2007}\u{2007}\u{2007}\u{2007}\u{2007}\u{2007}  至 02:00:19"
    );
    assert_eq!(
        mixed_texts[2].0.chars().position(|c| c == '2'),
        mixed_texts[3].0.chars().position(|c| c == '至'),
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
    let ag_gauges = build_gauges(&antigravity_tracks(&reloaded_ag)[0], 1_767_848_400_000);
    let near_full = ag_gauges[0].left.as_ref().unwrap();
    let near_zero = ag_gauges[1].left.as_ref().unwrap();
    assert_eq!(near_full.percent, "99.99%");
    assert_eq!(near_full.filled, DRAWN - 1);
    assert!(near_full.text().ends_with("▰▰▰▰▰▰▰▱"));
    assert_eq!(near_zero.percent, "0.01%");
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
            ..Default::default()
        },
        claude_quota::Window {
            id: "seven_day".into(),
            label: "当前 7d".into(),
            used_percent: 100.0,
            used_decimal: Decimal::from_str_exact("99.9999999999999999").unwrap(),
            resets_at: Some(7 * 86_400_000),
            ..Default::default()
        },
    ]);
    let claude_gauges = build_gauges(
        &Track {
            name: None,
            periods: claude_items,
        },
        7 * 86_400_000,
    );
    assert_eq!(claude_gauges[0].left.as_ref().unwrap().percent, "99.99%");
    assert_eq!(claude_gauges[0].left.as_ref().unwrap().filled, DRAWN - 1);
    assert_eq!(claude_gauges[1].left.as_ref().unwrap().percent, "0.01%");
    assert_eq!(claude_gauges[1].left.as_ref().unwrap().filled, 1);
}

#[test]
fn claude_lists_each_models_week_under_the_two_periods_of_the_account() {
    const WEEK_MS: i64 = 7 * 86_400_000;
    let window =
        |id: &str, used: &str, resets_at: Option<i64>, model: Option<&str>| claude_quota::Window {
            id: id.into(),
            label: String::new(),
            used_percent: 0.0,
            used_decimal: Decimal::from_str_exact(used).unwrap(),
            resets_at,
            weekly_model: model.map(str::to_owned),
            ..Default::default()
        };
    // A surface's week and a session are windows of the page, not rows here.
    let listed = claude_periods(&[
        window("five_hour", "20", None, None),
        window("seven_day", "1.2", None, None),
        window("seven_day_oauth_apps", "9", None, None),
        window(
            "weekly_scoped:fable",
            "2.2",
            Some(2 * WEEK_MS),
            Some("Fable"),
        ),
        window("session_scoped:cowork", "4", None, None),
        window("weekly_scoped:chrome", "5", None, None),
    ]);
    let labels: Vec<_> = listed.iter().map(|period| period.label.as_str()).collect();
    assert_eq!(labels, ["5H", "7D", "Fable"]);
    assert_eq!(listed[2].remaining, Decimal::from_str_exact("97.8").ok());
    assert_eq!(
        listed[2].bounds,
        Some(TrayQuotaBounds::Range {
            start: WEEK_MS,
            end: 2 * WEEK_MS
        })
    );

    let two = claude_periods(&[
        window("five_hour", "20", None, None),
        window("seven_day", "1.2", None, None),
    ]);
    assert_eq!(two.len(), 2);

    // A period that is not under way is no row, whichever it is.
    let idle = |id: &str, model: Option<&str>| claude_quota::Window {
        idle: true,
        ..window(id, "0", None, model)
    };
    let under_way = claude_periods(&[
        idle("five_hour", None),
        window("seven_day", "1.2", None, None),
        idle("weekly_scoped:fable", Some("Fable")),
    ]);
    let labels: Vec<_> = under_way
        .iter()
        .map(|period| period.label.as_str())
        .collect();
    assert_eq!(labels, ["7D"]);
    assert!(claude_periods(&[idle("five_hour", None), idle("seven_day", None)]).is_empty());

    // A period begins where its window says, and its length tells where
    // the window does not or says what cannot be.
    let began = |starts_at: Option<i64>| {
        let week = claude_quota::Window {
            starts_at,
            ..window("seven_day", "1.2", Some(2 * WEEK_MS), None)
        };
        claude_periods(&[week])[0].bounds
    };
    assert_eq!(
        began(Some(WEEK_MS + 1000)),
        Some(TrayQuotaBounds::Range {
            start: WEEK_MS + 1000,
            end: 2 * WEEK_MS
        })
    );
    for untold in [None, Some(2 * WEEK_MS), Some(3 * WEEK_MS)] {
        assert_eq!(
            began(untold),
            Some(TrayQuotaBounds::Range {
                start: WEEK_MS,
                end: 2 * WEEK_MS
            }),
            "{untold:?}"
        );
    }

    // The longer name moves what follows it to the right in every row alike.
    let rows = entries_at(
        &[account(
            "",
            titled("Claude Code"),
            vec![Track {
                name: None,
                periods: listed,
            }],
            None,
        )],
        2 * WEEK_MS,
    );
    let rows = texts(&rows);
    assert_eq!(
        rows[..3],
        [
            ("Claude Code", false),
            (
                "    5H\u{2007}\u{2007}\u{2007}  \u{2007}\u{2007}80% ▰▰▰▰▰▰▱▱",
                true
            ),
            ("    7D\u{2007}\u{2007}\u{2007}  98.8% ▰▰▰▰▰▰▰▱", true),
        ]
    );
    assert!(rows[3].0.starts_with("    Fable  97.8% ▰▰▰▰▰▰▰▱  "));
    assert_eq!(rows.len(), 4);
}

#[test]
fn two_decimal_rounding_clamping_tone_and_no_double_rounding() {
    let cases = [
        ("0", "0%", 0usize, 0usize, Tone::Red),
        ("0.004", "0.01%", 1, 1, Tone::Red),
        ("0.005", "0.01%", 1, 1, Tone::Red),
        ("10.004", "10%", 1, 1, Tone::Red),
        ("10.005", "10.01%", 1, 1, Tone::Orange),
        ("12.50", "12.5%", 2, 1, Tone::Orange),
        ("20.004", "20%", 2, 2, Tone::Orange),
        ("20.005", "20.01%", 2, 2, Tone::Normal),
        ("33.3333333", "33.33%", 4, 3, Tone::Normal),
        ("50", "50%", 6, 4, Tone::Normal),
        ("99.875", "99.88%", 11, 7, Tone::Normal),
        ("99.994", "99.99%", 11, 7, Tone::Normal),
        ("99.996", "99.99%", 11, 7, Tone::Normal),
        ("100", "100%", 12, 8, Tone::Normal),
    ];
    for (raw, expected_pct, expected_drawn, expected_cells, expected_tone) in cases {
        let left = Left::from_decimal(Decimal::from_str_exact(raw).unwrap());
        assert_eq!(left.percent, expected_pct, "raw={raw}");
        assert_eq!(left.filled, expected_drawn, "raw={raw}");
        assert_eq!(left.tone, expected_tone, "raw={raw}");
        let bar = format!(
            "{}{}",
            "▰".repeat(expected_cells),
            "▱".repeat(CELLS - expected_cells)
        );
        assert!(
            left.text().ends_with(&bar),
            "raw={raw} text={} expected bar={bar}",
            left.text()
        );
    }

    // Double-rounding regression: 1004496 / 10000001 * 100 = 10.044958995...
    // Rounding once to 2 decimals gives 10.04%, NOT 10.05% (which 4-dp pre-rounding produced).
    let ratio =
        crate::usage::model::ratio_percent(Decimal::from(1_004_496), Decimal::from(10_000_001))
            .unwrap();
    assert_eq!(Left::from_decimal(ratio).percent, "10.04%");
}

#[test]
fn tray_state_waits_for_instances_isolates_caches_and_invalidates_on_target_change() {
    use crate::instances::{Connection, InstanceState, Kind, Machine, Status, LOCAL};

    let mut state = TrayState::default();
    // Before instances resolve, menu shows loading and never lists local accounts.
    assert_eq!(texts(&state.entries_at(1000)), [(READING, false)]);
    assert!(state.begin_reading(Client::Codex, false).is_none());

    // Damaged instances.json reports the actual error, never local.
    assert!(state.apply_invalid("实例配置 instances.json 已损坏".into()));
    assert_eq!(
        texts(&state.entries_at(1000)),
        [("实例配置 instances.json 已损坏", false)]
    );

    let machine = |host: &str, fallback: Option<&str>, sudo: bool| Machine {
        id: "srv-1".into(),
        name: "Tokyo".into(),
        kind: Kind::Linux,
        ssh_host: host.into(),
        fallback_host: fallback.map(str::to_owned),
        use_sudo: sudo,
    };
    let connected = || Connection {
        status: Status::Connected,
        version: Some("0.53.0".into()),
        error: None,
        unsupported: Vec::new(),
    };

    // Resolve to Local first and populate a local account.
    let local_state = InstanceState {
        revision: "r1".into(),
        active: LOCAL.into(),
        machines: vec![machine("tokyo-a", None, true)],
        connection: Connection {
            status: Status::Local,
            version: None,
            error: None,
            unsupported: Vec::new(),
        },
    };
    let t = state.apply_instances(&local_state);
    assert!(t.redraw && t.passive_list);
    let local_gen = state.generation;
    assert!(
        state.set_accounts(LOCAL, local_gen, Client::Codex, |accounts| {
            accounts.push(account(
                "local-codex",
                title(ClientId::Codex, Some("local-work"), Some("Pro"), false),
                vec![codex_track(vec![Remaining {
                    label: "5H".into(),
                    percent: 80.0,
                    remaining: Decimal::from(80),
                    window: None,
                }])],
                None,
            ));
        })
    );
    // Local menu has zero instance header rows.
    let local_entries = state.entries_at(1000);
    let local_rows = texts(&local_entries);
    assert!(local_rows.iter().all(|(text, _)| !text.starts_with("实例")));
    assert!(local_rows
        .iter()
        .any(|(text, _)| text.contains("local-work")));

    // Switch to remote srv-1.
    let remote_state = InstanceState {
        revision: "r2".into(),
        active: "srv-1".into(),
        machines: vec![machine("tokyo-a", None, true)],
        connection: connected(),
    };
    let t = state.apply_instances(&remote_state);
    assert!(t.redraw && t.passive_list);
    let remote_gen = state.generation;
    assert_ne!(remote_gen, local_gen);

    // Late response from local_gen is discarded and cannot bleed into remote menu.
    assert!(
        !state.set_accounts(LOCAL, local_gen, Client::Codex, |accounts| {
            accounts.clear();
        })
    );

    // Populate remote account; top row is disabled `实例 · Tokyo` + separator.
    assert!(
        state.set_accounts("srv-1", remote_gen, Client::Codex, |accounts| {
            accounts.push(account(
                "remote-codex",
                title(ClientId::Codex, Some("remote-work"), Some("Plus"), false),
                vec![codex_track(vec![Remaining {
                    label: "5H".into(),
                    percent: 50.0,
                    remaining: Decimal::from(50),
                    window: None,
                }])],
                None,
            ));
        })
    );
    let remote_entries = state.entries_at(1000);
    assert!(matches!(
        &remote_entries[0],
        Entry::Row(Row {
            text,
            enabled: false,
            style: Style::Title(Title { client, .. }),
        }) if text == "实例 · Tokyo" && client == "实例"
    ));
    assert_eq!(remote_entries[1], Entry::Separator);
    assert!(texts(&remote_entries)
        .iter()
        .any(|(text, _)| text.contains("remote-work")));
    assert!(texts(&remote_entries)
        .iter()
        .all(|(text, _)| !text.contains("local-work")));

    // Editing the SAME instance ID's ssh_host invalidates its cache and bumps generation.
    let moved_active = InstanceState {
        revision: "r3".into(),
        active: "srv-1".into(),
        machines: vec![machine("tokyo-b", None, true)],
        connection: Connection {
            status: Status::Offline,
            version: None,
            error: Some("连接设置已修改，请重新连接".into()),
            unsupported: Vec::new(),
        },
    };
    let t = state.apply_instances(&moved_active);
    assert!(t.redraw && !t.passive_list);
    assert_ne!(state.generation, remote_gen);
    // Late response from tokyo-a (old generation) is rejected.
    assert!(!state.set_accounts("srv-1", remote_gen, Client::Codex, |_| {}));
    let moved_entries = state.entries_at(1000);
    let moved_rows = texts(&moved_entries);
    assert!(moved_rows
        .iter()
        .all(|(text, _)| !text.contains("remote-work")));
    assert!(moved_rows
        .iter()
        .any(|(text, _)| *text == "连接设置已修改，请重新连接"));

    // Editing an INACTIVE instance's host also purges its cache before switching back.
    let reconnected = InstanceState {
        revision: "r4".into(),
        active: "srv-1".into(),
        machines: vec![machine("tokyo-b", None, true)],
        connection: connected(),
    };
    state.apply_instances(&reconnected);
    let b_gen = state.generation;
    assert!(
        state.set_accounts("srv-1", b_gen, Client::Codex, |accounts| {
            accounts.push(account(
                "b-codex",
                title(ClientId::Codex, Some("host-b"), None, false),
                vec![],
                None,
            ));
        })
    );
    // Switch back to local, edit srv-1 host to tokyo-c while inactive, then switch back.
    state.apply_instances(&InstanceState {
        revision: "r5".into(),
        active: LOCAL.into(),
        machines: vec![machine("tokyo-b", None, true)],
        connection: Connection {
            status: Status::Local,
            version: None,
            error: None,
            unsupported: Vec::new(),
        },
    });
    state.apply_instances(&InstanceState {
        revision: "r6".into(),
        active: LOCAL.into(),
        machines: vec![machine("tokyo-c", None, true)],
        connection: Connection {
            status: Status::Local,
            version: None,
            error: None,
            unsupported: Vec::new(),
        },
    });
    state.apply_instances(&InstanceState {
        revision: "r7".into(),
        active: "srv-1".into(),
        machines: vec![machine("tokyo-c", None, true)],
        connection: connected(),
    });
    let c_entries = state.entries_at(1000);
    let c_rows = texts(&c_entries);
    assert!(c_rows.iter().all(|(text, _)| !text.contains("host-b")));

    // Offline protocol-newer error shows the actual error, NOT local.
    state.apply_instances(&InstanceState {
        revision: "r9".into(),
        active: "srv-1".into(),
        machines: vec![machine("tokyo-c", None, true)],
        connection: Connection {
            status: Status::Offline,
            version: None,
            error: Some("服务器版本不兼容（服务器为 0.99.0），请升级本机的 Vela".into()),
            unsupported: Vec::new(),
        },
    });
    assert_eq!(
        texts(&state.entries_at(1000)),
        [
            ("实例 · Tokyo", false),
            ("---", false),
            (
                "服务器版本不兼容（服务器为 0.99.0），请升级本机的 Vela",
                false
            ),
        ]
    );
}

#[test]
fn progressive_remote_codex_updates_fast_account_independently_and_masks_antigravity_email() {
    assert_eq!(
        tray_quota_rpc::mask_email_display_name("alice@example.invalid"),
        "a***@example.invalid"
    );
    assert_eq!(
        tray_quota_rpc::mask_email_display_name("work-main"),
        "work-main"
    );
    assert_eq!(
        tray_quota_rpc::mask_email_display_name("team @ ops"),
        "team @ ops"
    );

    let mut accounts = Vec::new();
    apply_codex_list(
        &mut accounts,
        vec![
            TrayQuotaAccount {
                id: "fast".into(),
                name: Some("fast-acc".into()),
                plan: Some("Pro".into()),
                current: true,
                ..Default::default()
            },
            TrayQuotaAccount {
                id: "slow".into(),
                name: Some("slow-acc".into()),
                plan: Some("Plus".into()),
                current: false,
                ..Default::default()
            },
        ],
    );
    assert_eq!(accounts.len(), 2);
    assert_eq!(accounts[0].note.as_deref(), Some(READING));
    assert_eq!(accounts[1].note.as_deref(), Some(READING));

    // Fast account arrives first; slow account stays in READING state undisturbed.
    apply_codex_account(
        &mut accounts,
        TrayQuotaAccount {
            id: "fast".into(),
            name: Some("fast-acc".into()),
            plan: Some("Pro".into()),
            current: true,
            refreshed_at: Some(1_700_000_000_000),
            tracks: vec![TrayQuotaTrack {
                name: None,
                periods: vec![TrayQuotaPeriod {
                    label: "5H".into(),
                    remaining: Some(Decimal::from_str_exact("87.5").unwrap()),
                    bounds: None,
                    restarted_at: None,
                }],
            }],
            note: None,
            expired: false,
        },
    );
    assert_eq!(accounts[0].note, None);
    assert_eq!(accounts[0].tracks[0].periods[0].label, "5H");
    assert_eq!(accounts[1].note.as_deref(), Some(READING));
}

#[tokio::test]
async fn an_antigravity_address_is_masked_for_another_machine_and_shown_whole_on_this_one() {
    let root = tempfile::tempdir().unwrap();
    let runtime = Runtime::at(
        Arc::new(crate::runtime::Silent),
        root.path().to_path_buf(),
        root.path().join(".codex"),
    )
    .unwrap();
    std::fs::write(
        root.path().join(".vela").join("antigravity-accounts.json"),
        serde_json::to_vec(&json!({"schema": 1, "entries": [{
            "id": "ag-1",
            "name": "alice@example.invalid",
            "kind": "oauth",
            "sourceType": "fixture",
            "payload": "{}",
            "updatedAt": 0,
        }]}))
        .unwrap(),
    )
    .unwrap();
    let names = |told: &TrayQuotaResponse| -> Vec<Option<String>> {
        told.accounts.iter().map(|told| told.name.clone()).collect()
    };
    let here = tray_quota_rpc::read(&runtime, Client::Antigravity, false, None)
        .await
        .unwrap();
    let there = tray_quota_rpc::get_tray_quota(&runtime, Client::Antigravity, false, None)
        .await
        .unwrap();
    assert_eq!(names(&here), [Some("alice@example.invalid".to_owned())]);
    assert_eq!(names(&there), [Some("a***@example.invalid".to_owned())]);
    let mut accounts = Vec::new();
    apply_antigravity(&mut accounts, here.accounts, false);
    assert_eq!(
        accounts[0].title,
        title(ClientId::Agy, Some("alice@example.invalid"), None, false)
    );
}

/// A Codex login of `subject` whose token ended long ago, so that asking with
/// it never leaves this machine.
fn ended_codex_login(subject: &str, refresh: &str) -> String {
    use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
    let claims = json!({"sub": subject, "email": "test@example.invalid", "exp": 1});
    let jwt = format!("e30.{}.test", URL_SAFE_NO_PAD.encode(claims.to_string()));
    json!({"auth_mode": "chatgpt", "tokens": {
        "account_id": "workspace",
        "id_token": jwt,
        "access_token": jwt,
        "refresh_token": refresh,
    }})
    .to_string()
}

#[tokio::test]
async fn this_machines_codex_logins_are_read_once_for_the_listing_and_every_question() {
    let root = tempfile::tempdir().unwrap();
    let home = root.path().join(".codex");
    std::fs::create_dir_all(&home).unwrap();
    let runtime = Runtime::at(
        Arc::new(crate::runtime::Silent),
        root.path().to_path_buf(),
        home.clone(),
    )
    .unwrap();
    runtime
        .core
        .lock()
        .import_raw(&ended_codex_login("a", "saved"), Some("work".into()))
        .unwrap();
    std::fs::write(home.join("auth.json"), ended_codex_login("b", "unsaved")).unwrap();
    let accounts = Mutex::new(Vec::new());
    let changes = AtomicU64::new(0);
    let put = |change: Change| {
        change(&mut accounts.lock());
        // Codex signs in to another login as soon as the accounts are
        // listed. Each file is of another length, which tells them apart
        // within one tick of a clock.
        if changes.fetch_add(1, Ordering::SeqCst) == 0 {
            std::fs::write(
                home.join("auth.json"),
                ended_codex_login("c", "signed-in-meanwhile"),
            )
            .unwrap();
        }
    };
    codex_here(&runtime, true, put).await.unwrap();
    let accounts = accounts.into_inner();
    assert_eq!(changes.into_inner(), 3);
    assert_eq!(accounts.len(), 2);
    // Each account was asked with the login it was listed with, the one no
    // longer signed in as well: none is left being read.
    for account in &accounts {
        assert_eq!(account.note.as_deref(), Some(codex_quota::OVER));
    }
    // The logins read again no longer hold it: asked for one by one, the way
    // another instance's accounts are, it would never have been asked.
    let again = tray_quota_rpc::read(&runtime, Client::Codex, true, Some(accounts[1].id.clone()))
        .await
        .unwrap();
    assert!(again.accounts.is_empty());
}

#[test]
fn remote_error_on_one_client_is_not_cleared_by_another_clients_success() {
    let mut state = TrayState::default();
    let server = instances::InstanceState {
        active: "srv-1".into(),
        machines: vec![instances::Machine {
            id: "srv-1".into(),
            name: "Prod".into(),
            kind: instances::Kind::Linux,
            ssh_host: "prod".into(),
            fallback_host: None,
            use_sudo: true,
        }],
        connection: instances::Connection {
            status: instances::Status::Connected,
            version: Some("0.53.0".into()),
            unsupported: vec![],
            error: None,
        },
        revision: "rev-1".into(),
    };
    state.apply_instances(&server);
    let gen = state.generation;

    // Codex fails, then Claude succeeds — Codex's error must remain visible.
    assert!(state.set_error("srv-1", gen, Client::Codex, "Codex 超时".into()));
    assert!(
        state.set_accounts("srv-1", gen, Client::Claude, |accounts| {
            accounts.push(Account {
                id: "claude".into(),
                title: title(ClientId::Claude, Some("Alice"), Some("Max"), false),
                refreshed_at: Some(1_700_000_000_000),
                tracks: vec![periods(None, &[("5H", Some(80.0))])],
                note: None,
                expired: false,
            });
        })
    );

    let texts: Vec<String> = state
        .entries_at(1_700_000_000_000)
        .into_iter()
        .filter_map(|e| match e {
            Entry::Row(r) => Some(r.text),
            Entry::Separator => None,
        })
        .collect();
    assert!(
        texts.iter().any(|t| t.contains("Codex · Codex 超时")),
        "expected Codex error row to remain visible, got {texts:?}"
    );

    // When Codex later succeeds, only Codex's error clears.
    assert!(state.set_accounts("srv-1", gen, Client::Codex, |accounts| {
        accounts.clear();
    }));
    let texts_after: Vec<String> = state
        .entries_at(1_700_000_000_000)
        .into_iter()
        .filter_map(|e| match e {
            Entry::Row(r) => Some(r.text),
            Entry::Separator => None,
        })
        .collect();
    assert!(!texts_after.iter().any(|t| t.contains("Codex 超时")));
}

#[test]
fn a_failure_to_read_this_machines_accounts_is_said_and_not_taken_for_nobody_signed_in() {
    use crate::instances::{Connection, InstanceState, Status, LOCAL};
    let mut state = TrayState::default();
    state.apply_instances(&InstanceState {
        revision: "r".into(),
        active: LOCAL.into(),
        machines: Vec::new(),
        connection: Connection {
            status: Status::Local,
            version: None,
            error: None,
            unsupported: Vec::new(),
        },
    });
    let generation = state.generation;
    let shown = |state: &TrayState| -> Vec<String> {
        state
            .entries_at(1_700_000_000_000)
            .iter()
            .map(|entry| match entry {
                Entry::Separator => "---".to_owned(),
                Entry::Row(row) => row.text.clone(),
            })
            .collect()
    };

    // Nothing read, and Claude's accounts could not be: that is what is said.
    assert!(state.set_error(LOCAL, generation, Client::Claude, "无法读取".into()));
    assert_eq!(shown(&state), ["无法读取"]);

    // Under the accounts of another client, it is said beside Claude's name.
    assert!(
        state.set_accounts(LOCAL, generation, Client::Codex, |accounts| {
            accounts.push(account(
                "work",
                title(ClientId::Codex, Some("work"), None, false),
                vec![periods(None, &[("5H", Some(80.0))])],
                None,
            ));
        })
    );
    let rows = shown(&state);
    assert_eq!(rows[0], "Codex · work");
    assert_eq!(rows[rows.len() - 2..], ["---", "Claude Code · 无法读取"]);

    // Read again, Claude's accounts say nothing of the failure any longer.
    assert!(state.set_accounts(LOCAL, generation, Client::Claude, Vec::clear));
    assert!(!shown(&state).iter().any(|row| row.contains("无法读取")));
}

/// A login of pi's as `get_tray_quota` tells it.
fn pi_login(
    id: &str,
    name: &str,
    current: bool,
    left: &[(&str, i64)],
    note: Option<&str>,
) -> TrayQuotaAccount {
    TrayQuotaAccount {
        id: id.into(),
        name: Some(name.into()),
        plan: None,
        current,
        refreshed_at: None,
        tracks: vec![TrayQuotaTrack {
            name: None,
            periods: left
                .iter()
                .map(|(label, left)| TrayQuotaPeriod {
                    label: (*label).into(),
                    remaining: Some(Decimal::from(*left)),
                    bounds: None,
                    restarted_at: None,
                })
                .collect(),
        }],
        note: note.map(str::to_owned),
        expired: false,
    }
}

#[test]
fn pi_lists_the_login_of_each_provider_after_the_other_clients_and_nothing_where_it_has_none() {
    use crate::instances::{Connection, InstanceState, Status, LOCAL};
    let mut state = TrayState::default();
    state.apply_instances(&InstanceState {
        revision: "r".into(),
        active: LOCAL.into(),
        machines: Vec::new(),
        connection: Connection {
            status: Status::Local,
            version: None,
            error: None,
            unsupported: Vec::new(),
        },
    });
    let generation = state.generation;
    let shown = |state: &TrayState| -> Vec<String> {
        state
            .entries_at(1_700_000_000_000)
            .iter()
            .map(|entry| match entry {
                Entry::Separator => "---".to_owned(),
                Entry::Row(row) => row.text.clone(),
            })
            .collect()
    };

    // Listed first, pi's logins come after Grok's.
    assert!(
        state.set_accounts(LOCAL, generation, Client::Pi, |accounts| {
            apply_pi(
                accounts,
                vec![
                    pi_login(
                        "anthropic",
                        "Anthropic · fixture",
                        true,
                        &[("5H", 64), ("7D", 30)],
                        None,
                    ),
                    // Saved, but not the one signed in to now.
                    pi_login(
                        "anthropic-2",
                        "Anthropic · other",
                        false,
                        &[("5H", 90)],
                        None,
                    ),
                    pi_login(
                        "openai-codex",
                        "OpenAI Codex · fixture",
                        true,
                        &[],
                        Some("等待 pi 续期"),
                    ),
                ],
            );
        })
    );
    assert!(
        state.set_accounts(LOCAL, generation, Client::Grok, |accounts| {
            accounts.push(account(
                "grok",
                title(ClientId::Grok, None, None, false),
                vec![periods(None, &[("周", Some(50.0))])],
                None,
            ));
        })
    );
    let rows = shown(&state);
    let at = |text: &str| rows.iter().position(|row| row == text);
    assert_eq!(at("Grok Build"), Some(0));
    let anthropic = at("pi · Anthropic · fixture").unwrap();
    let codex = at("pi · OpenAI Codex · fixture").unwrap();
    assert!(anthropic < codex);
    assert!(rows[anthropic + 1].contains("5H") && rows[anthropic + 1].contains("64%"));
    assert!(rows[anthropic + 2].contains("7D") && rows[anthropic + 2].contains("30%"));
    // A login whose quota could not be read says why, under its title.
    assert_eq!(rows[codex + 1], format!("{INDENT}等待 pi 续期"));
    assert_eq!(rows.len(), codex + 2);
    assert!(!rows.iter().any(|row| row.contains("other")));
    // Each login is the one of its provider: none is marked.
    assert!(!rows.iter().any(|row| row.contains('✓')));

    // pi with no login to tell has no rows, and the others stay.
    assert!(
        state.set_accounts(LOCAL, generation, Client::Pi, |accounts| {
            apply_pi(accounts, Vec::new());
        })
    );
    let rows = shown(&state);
    assert!(rows.iter().all(|row| !row.starts_with("pi")));
    assert_eq!(rows[0], "Grok Build");
    assert!(state.set_accounts(LOCAL, generation, Client::Grok, Vec::clear));
    assert_eq!(shown(&state), [NOBODY]);
}

#[test]
fn a_servers_failure_to_tell_pis_logins_is_said_under_pis_name() {
    let mut state = TrayState::default();
    state.apply_instances(&instances::InstanceState {
        active: "srv-1".into(),
        machines: vec![instances::Machine {
            id: "srv-1".into(),
            name: "Prod".into(),
            kind: instances::Kind::Linux,
            ssh_host: "example.invalid".into(),
            fallback_host: None,
            use_sudo: true,
        }],
        connection: instances::Connection {
            status: instances::Status::Connected,
            version: Some("0.59.0".into()),
            unsupported: vec![],
            error: None,
        },
        revision: "rev-1".into(),
    });
    let generation = state.generation;
    assert!(
        state.set_accounts("srv-1", generation, Client::Codex, |accounts| {
            accounts.push(account(
                "work",
                title(ClientId::Codex, Some("work"), None, false),
                vec![periods(None, &[("5H", Some(80.0))])],
                None,
            ));
        })
    );
    assert!(state.set_error("srv-1", generation, Client::Pi, "超时".into()));
    let rows: Vec<String> = state
        .entries_at(1_700_000_000_000)
        .into_iter()
        .filter_map(|entry| match entry {
            Entry::Row(row) => Some(row.text),
            Entry::Separator => None,
        })
        .collect();
    assert_eq!(rows.last().map(String::as_str), Some("pi · 超时"));
}

/// This machine alone, or with `active` a server that is connected.
fn showing(active: &str) -> instances::InstanceState {
    let local = active == instances::LOCAL;
    instances::InstanceState {
        revision: format!("r-{active}"),
        active: active.into(),
        machines: vec![instances::Machine {
            id: "srv-1".into(),
            name: "Tokyo".into(),
            kind: instances::Kind::Linux,
            ssh_host: "tokyo".into(),
            fallback_host: None,
            use_sudo: false,
        }],
        connection: instances::Connection {
            status: if local {
                instances::Status::Local
            } else {
                instances::Status::Connected
            },
            version: (!local).then(|| "0.66.0".into()),
            error: None,
            unsupported: Vec::new(),
        },
    }
}

#[test]
fn the_overview_is_told_what_the_menu_holds_and_whether_it_was_ever_asked() {
    const HERE: &str = instances::LOCAL;
    let mut state = TrayState::default();
    state.apply_instances(&showing(HERE));
    let told = |state: &TrayState, client: Client| {
        let told = state.official(HERE);
        assert_eq!(told.clients.len(), CLIENTS.len());
        told.clients
            .into_iter()
            .find(|told| told.client == client)
            .unwrap()
    };
    let nothing = |client| ClientQuota {
        client,
        reading: false,
        asked: false,
        accounts: Vec::new(),
        error: None,
    };
    assert_eq!(told(&state, Client::Codex), nothing(Client::Codex));

    // Listed as the app starts, an account is there before anybody asked for
    // its quota: nothing says that it is being read.
    let (instance, generation) = state.begin_reading(Client::Antigravity, false).unwrap();
    state.set_accounts(&instance, generation, Client::Antigravity, |accounts| {
        apply_antigravity(
            accounts,
            vec![TrayQuotaAccount {
                id: "one".into(),
                name: Some("alice@example.invalid".into()),
                ..Default::default()
            }],
            false,
        );
    });
    assert!(!state.end_reading(&instance, generation, Client::Antigravity));
    let listed = told(&state, Client::Antigravity);
    assert!(!listed.reading && !listed.asked);
    assert_eq!(
        listed.accounts,
        [TrayQuotaAccount {
            id: "one".into(),
            name: Some("a***@example.invalid".into()),
            ..Default::default()
        }]
    );

    // Asked, it is being read until it is answered, and a second asking
    // meanwhile starts none of its own.
    let (instance, generation) = state.begin_reading(Client::Codex, true).unwrap();
    assert!(told(&state, Client::Codex).reading);
    assert!(state.begin_reading(Client::Codex, true).is_none());
    state.set_accounts(&instance, generation, Client::Codex, |accounts| {
        accounts.push(account(
            "work",
            title(ClientId::Codex, Some("work"), Some("Pro"), true),
            vec![periods(None, &[("5H", Some(62.5))])],
            None,
        ));
        accounts.push(account(
            "old",
            title(ClientId::Codex, Some("old"), None, false),
            vec![periods(None, &[("5H", Some(10.0))])],
            None,
        ));
        accounts[1].failed(codex_quota::OVER.into(), true);
    });
    state.end_reading(&instance, generation, Client::Codex);
    let read = told(&state, Client::Codex);
    assert!(read.asked && !read.reading);
    assert_eq!(
        serde_json::to_value(&read).unwrap(),
        json!({
            "client": "codex", "reading": false, "asked": true, "error": null,
            "accounts": [
                {
                    "id": "work", "name": "work", "plan": "Pro", "current": true,
                    "refreshedAt": null, "note": null, "expired": false,
                    "tracks": [{"name": null, "periods": [
                        {"label": "5H", "remaining": "62.5", "bounds": null},
                    ]}],
                },
                {
                    "id": "old", "name": "old", "plan": null, "current": false,
                    "refreshedAt": null, "note": codex_quota::OVER, "expired": true,
                    "tracks": [],
                },
            ],
        })
    );

    // One client's failure is said of it alone.
    let (instance, generation) = state.begin_reading(Client::Claude, true).unwrap();
    state.set_error(&instance, generation, Client::Claude, "连接超时".into());
    state.end_reading(&instance, generation, Client::Claude);
    assert_eq!(
        told(&state, Client::Claude),
        ClientQuota {
            asked: true,
            error: Some("连接超时".into()),
            ..nothing(Client::Claude)
        }
    );
    assert_eq!(told(&state, Client::Codex), read);
}

#[test]
fn the_overview_asks_every_client_of_the_instance_it_was_for_or_none() {
    let mut state = TrayState::default();
    state.apply_instances(&showing(instances::LOCAL));
    let begun = state.begin_asking(instances::LOCAL, None).unwrap();
    assert_eq!(begun.len(), CLIENTS.len());
    // Whatever is shown by the time each is asked, it is this machine's.
    assert!(begun.iter().all(|(_, of, _)| of == instances::LOCAL));

    // Shown since, the server is not asked in this machine's place.
    state.apply_instances(&showing("srv-1"));
    let error = state.begin_asking(instances::LOCAL, None).unwrap_err();
    assert_eq!(error.code, code::STALE);
    assert!(!state.any_reading());
}

#[test]
fn an_accounts_page_asks_its_own_client_alone() {
    let mut state = TrayState::default();
    state.apply_instances(&showing(instances::LOCAL));
    let begun = state.begin_asking(instances::LOCAL, Some(Client::Pi));
    let begun: Vec<_> = begun.unwrap().into_iter().map(|(c, ..)| c).collect();
    assert_eq!(begun, [Client::Pi]);
    let read = state.official(instances::LOCAL).clients;
    let reading: Vec<_> = read.iter().filter(|c| c.reading).collect();
    assert_eq!(reading.len(), 1);
    assert_eq!(reading[0].client, Client::Pi);
    // Still being asked: left to answer, and the others are asked all the same.
    let again = state.begin_asking(instances::LOCAL, Some(Client::Pi));
    assert!(again.unwrap().is_empty());
    let rest = state.begin_asking(instances::LOCAL, None).unwrap();
    assert_eq!(rest.len(), CLIENTS.len() - 1);
    // Not in the place of a server shown since.
    state.apply_instances(&showing("srv-1"));
    let error = state.begin_asking(instances::LOCAL, Some(Client::Pi));
    assert_eq!(error.unwrap_err().code, code::STALE);
}

#[test]
fn an_ended_login_is_still_known_as_one_after_another_instance_was_shown() {
    let mut state = TrayState::default();
    let work = || TrayQuotaAccount {
        id: "work".into(),
        name: Some("work".into()),
        ..Default::default()
    };
    let list = |state: &mut TrayState| {
        let (instance, generation) = state.begin_reading(Client::Codex, false).unwrap();
        state.set_accounts(&instance, generation, Client::Codex, |accounts| {
            apply_codex_list(accounts, vec![work()]);
        });
        state.end_reading(&instance, generation, Client::Codex);
        let told = state.official(instances::LOCAL);
        told.clients[Client::Codex as usize].accounts[0].clone()
    };
    state.apply_instances(&showing(instances::LOCAL));
    // Listed and never asked, nothing is said of it.
    assert_eq!(list(&mut state), work());
    let (instance, generation) = state.begin_reading(Client::Codex, true).unwrap();
    state.set_accounts(&instance, generation, Client::Codex, |accounts| {
        let over = TrayQuotaAccount {
            note: Some(codex_quota::OVER.into()),
            expired: true,
            ..work()
        };
        apply_codex_account(accounts, over);
    });
    state.end_reading(&instance, generation, Client::Codex);

    state.apply_instances(&showing("srv-1"));
    state.apply_instances(&showing(instances::LOCAL));
    let again = list(&mut state);
    assert_eq!(again.note.as_deref(), Some(codex_quota::OVER));
    assert!(again.expired);
}

#[test]
fn the_overview_asks_only_the_instance_it_shows_and_what_failed_while_that_was_away_is_unasked() {
    let mut state = TrayState::default();
    assert_eq!(
        state.shows(instances::LOCAL).unwrap_err().code,
        code::STALE,
        "no instance is known to be active yet"
    );
    state.apply_invalid("实例配置 instances.json 已损坏".into());
    assert_eq!(
        state.shows(instances::LOCAL).unwrap_err().message,
        "实例配置 instances.json 已损坏"
    );
    state.apply_instances(&showing(instances::LOCAL));
    assert!(state.shows(instances::LOCAL).is_ok());
    let (here, before) = state.begin_reading(Client::Grok, true).unwrap();

    state.apply_instances(&showing("srv-1"));
    assert!(state.shows("srv-1").is_ok());
    assert_eq!(state.shows(instances::LOCAL).unwrap_err().code, code::STALE);
    // What was asked of this machine is not waited for any longer, and its
    // late answer is not taken for the server's.
    let grok = |state: &TrayState, instance: &str| {
        let told = state.official(instance);
        assert_eq!(told.instance, instance);
        told.clients[Client::Grok as usize].clone()
    };
    assert!(!grok(&state, instances::LOCAL).reading);
    assert!(!state.set_error(&here, before, Client::Grok, "晚到".into()));
    assert!(!state.end_reading(&here, before, Client::Grok));
    assert!(!grok(&state, "srv-1").asked && grok(&state, "srv-1").error.is_none());

    // The connection was lost under the question; once it is back, nothing is
    // left of it that would read as nobody being signed in.
    let (server, generation) = state.begin_reading(Client::Grok, true).unwrap();
    let mut away = showing("srv-1");
    away.connection.status = instances::Status::Offline;
    state.apply_instances(&away);
    state.set_error(&server, generation, Client::Grok, "实例连接已断开".into());
    state.end_reading(&server, generation, Client::Grok);
    assert!(grok(&state, "srv-1").asked && grok(&state, "srv-1").error.is_some());
    state.apply_instances(&showing("srv-1"));
    assert!(!grok(&state, "srv-1").asked && grok(&state, "srv-1").error.is_none());
}

#[test]
fn the_menu_is_said_in_the_language_shown_and_the_overview_as_it_was_told() {
    use crate::instances::{Connection, InstanceState, Kind, Machine, Status};
    let mut state = TrayState::default();
    state.apply_instances(&InstanceState {
        revision: "1".into(),
        active: "srv-1".into(),
        machines: vec![Machine {
            id: "srv-1".into(),
            name: "周".into(),
            kind: Kind::Linux,
            ssh_host: "example.invalid".into(),
            fallback_host: None,
            use_sudo: false,
        }],
        connection: Connection {
            status: Status::Connected,
            version: Some("0.60.0".into()),
            error: None,
            unsupported: Vec::new(),
        },
    });
    let told = |name: &str, plan: Option<&str>, note: Option<&str>| TrayQuotaAccount {
        id: name.into(),
        name: Some(name.into()),
        plan: plan.map(str::to_owned),
        current: true,
        refreshed_at: Some(1),
        tracks: vec![periods(None, &[("周", Some(50.0))])],
        note: note.map(str::to_owned),
        expired: false,
    };
    let (instance, generation) = state.begin_reading(Client::Pi, true).unwrap();
    state.set_accounts(&instance, generation, Client::Pi, |accounts| {
        let limited = "查询受限，请稍后重试";
        apply_pi(
            accounts,
            vec![
                told("xAI · 当前登录", Some("Pro"), Some(limited)),
                // A name is not a word of Vela's, whatever it says.
                told("xAI · 周", None, None),
            ],
        );
    });
    state.set_error(&instance, generation, Client::Claude, "连接超时".into());
    let words = [
        ("实例", "Instance"),
        ("当前登录", "signed in now"),
        ("{0}（{1}）", "{0} ({1})"),
        ("刷新 {0}", "Read {0}"),
        ("周", "Week"),
        (
            "查询受限，请稍后重试",
            "Too many questions, try again later",
        ),
        ("连接超时", "Timed out"),
        (READING, "Reading…"),
    ];
    let year = Local
        .timestamp_millis_opt(1)
        .unwrap()
        .format("%Y/%m/%d %H:%M:%S");
    let read = |at: i64| crate::i18n::in_english(&words, || state.entries_at(at));
    let entries = read(now_ms());
    let rows: Vec<_> = texts(&entries).into_iter().map(|(text, _)| text).collect();
    let title = |name: &str| format!("pi · {name}   Read {year}");
    let week = format!("{INDENT}Week  {}", Left::of(50.0).text());
    assert_eq!(
        rows,
        [
            "Instance · 周",
            "---",
            &title("xAI · signed in now (Pro)"),
            &week,
            "    Too many questions, try again later",
            "---",
            &title("xAI · 周"),
            &week,
            "---",
            "Claude Code · Timed out",
        ]
    );
    let overview = serde_json::to_value(state.official("srv-1")).unwrap();
    let pi = &overview["clients"][Client::Pi as usize]["accounts"][0];
    assert_eq!(pi["note"], "查询受限，请稍后重试");
    assert_eq!(pi["name"], "xAI · 当前登录");
}
