use super::*;
use crate::usage::{
    claude_cycles::{Cycle, Subscription},
    claude_quota::Identity,
    model::{safe_id, Attempt, Record, Tokens},
    Service,
};
use serde_json::json;

const MINUTE: i64 = 60_000;
const HOUR: i64 = 60 * MINUTE;
const DAY: i64 = 24 * HOUR;
/// 2026-12-09T02:00:00Z
const NOW: i64 = 1_796_781_600_000;
const UNAVAILABLE: &str = "Claude 额度服务暂不可用，请重试";

fn at(time: &str) -> i64 {
    chrono::DateTime::parse_from_rfc3339(time)
        .unwrap()
        .timestamp_millis()
}
fn service() -> (tempfile::TempDir, Service) {
    let dir = tempfile::tempdir().unwrap();
    let service = Service::new(dir.path());
    (dir, service)
}
fn window(id: &str, used: &str, starts_at: Option<i64>, resets_at: Option<i64>) -> Window {
    Window {
        id: id.into(),
        label: format!("周期 {id}"),
        used_percent: used.parse().unwrap(),
        used_decimal: Decimal::from_str_exact(used).unwrap(),
        starts_at,
        resets_at,
        ..Default::default()
    }
}
fn model_week(id: &str, model: &str, starts_at: i64, resets_at: i64) -> Window {
    Window {
        weekly_model: Some(model.into()),
        ..window(id, "1", Some(starts_at), Some(resets_at))
    }
}
fn who(key: &str, subscription_created_at: Option<i64>) -> Option<Identity> {
    Some(Identity {
        key: key.into(),
        subscription_created_at,
    })
}
/// What a read of the account `key` that went through at `at` came to.
fn read(key: &str, at: i64, windows: Vec<Window>) -> View {
    View {
        account: Some("fixture@example.invalid".into()),
        plan: Some("Max 20x".into()),
        windows,
        updated_at: Some(at),
        account_key: Some(key.into()),
        identity: who(key, None),
        ..Default::default()
    }
}
/// What a read that came to nothing does, of the account `key` where the
/// login told one.
fn failed(key: Option<&str>, error: &str) -> View {
    View {
        error: Some(error.into()),
        account_key: key.map(str::to_owned),
        identity: key.and_then(|key| who(key, None)),
        ..Default::default()
    }
}
fn saved(key: &str, name: &str) -> UsageAccount {
    UsageAccount {
        key: key.into(),
        name: name.into(),
        subscription_created_at: None,
    }
}
/// A settings directory Claude Code wrote no session file in.
fn no_sessions(service: &Service) -> PathBuf {
    service.0.data_dir.join("claude-home")
}
/// The answer as a window gets it, with no account told from another.
fn told(
    service: &Service,
    live: View,
    asked: Option<&str>,
    accounts: &[UsageAccount],
    now: i64,
) -> View {
    let home = no_sessions(service);
    assemble_with(
        service,
        live,
        asked,
        accounts,
        Some(&Unrecorded),
        &home,
        now,
    )
}
fn metadata(service: &Service, key: &str) -> Option<String> {
    service.read(|db| db.metadata_value(key)).unwrap()
}
fn ids(view: &View) -> Vec<&str> {
    view.windows.iter().map(|w| w.id.as_str()).collect()
}
fn listed(view: &View) -> Vec<(&str, &str, bool)> {
    view.accounts
        .iter()
        .map(|a| (a.key.as_str(), a.name.as_str(), a.current))
        .collect()
}

#[test]
fn what_is_kept_beside_the_records_is_written_only_where_it_differs() {
    let (_dir, service) = service();
    let save = |value: &str| {
        service
            .query(|db| db.save_metadata_value("claude_quota:fixture", value))
            .unwrap()
    };
    let version = || service.read(|db| query::version(&db.connection)).unwrap();
    let before = version();
    assert_eq!(metadata(&service, "claude_quota:fixture"), None);
    assert!(save("one"));
    assert!(!save("one"));
    assert!(save("two"));
    assert_eq!(
        metadata(&service, "claude_quota:fixture").as_deref(),
        Some("two")
    );
    // Keeping a read is no change to the records: what a page read of them
    // stays good, and so does what the sessions were counted to have used.
    let week = (NOW - 3 * DAY, NOW + 4 * DAY);
    let live = read(
        "a",
        NOW,
        vec![window("seven_day", "10", Some(week.0), Some(week.1))],
    );
    told(&service, live, None, &[], NOW);
    assert!(metadata(&service, "claude_quota:a").is_some());
    assert_eq!(version(), before);
}

#[test]
fn what_was_read_is_kept_exact_and_answers_where_claude_cannot_be_read() {
    let (_dir, service) = service();
    let burst = (NOW - HOUR, NOW + 4 * HOUR);
    let week = (NOW - 3 * DAY, NOW + 4 * DAY);
    let mut live = read(
        "a",
        NOW,
        vec![
            window(
                "five_hour",
                "0.0000000000000001",
                Some(burst.0),
                Some(burst.1),
            ),
            window(
                "seven_day",
                "99.9999999999999999",
                Some(week.0),
                Some(week.1),
            ),
            Window {
                severity: Some("warning".into()),
                locked_reason: Some("limit_reached".into()),
                ..model_week("weekly_scoped:fable", "Fable", week.0 + DAY, week.1 + DAY)
            },
            // When this one ends nobody said: once kept, it cannot be told
            // to be under way still.
            window("weekly_scoped:chrome", "5", None, None),
            Window {
                idle: true,
                ..window("seven_day_opus", "0", None, None)
            },
        ],
    );
    live.extra = Some(Extra {
        used: "12.34".into(),
        limit: Some("50.00".into()),
        currency: "USD".into(),
        used_percent: Some(24.68),
    });
    live.breakdown = vec![Share {
        key: "claude_code".into(),
        name: "Claude Code".into(),
        percent: 100.0,
        percent_of_limit: 9.0,
    }];
    let fresh = told(&service, live.clone(), None, &[], NOW);
    assert!(!fresh.stale);
    assert_eq!(fresh.windows.len(), 5);
    assert_eq!(fresh.updated_at, Some(NOW));
    // Kept: nothing a window was not told, no idle period, no usage.
    let body: serde_json::Value =
        serde_json::from_str(&metadata(&service, "claude_quota:a").unwrap()).unwrap();
    assert_eq!(
        body,
        json!({
            "account": "f***@example.invalid", "plan": "Max 20x",
            "windows": [
                {"id": "five_hour", "label": "周期 five_hour", "used": "0.0000000000000001", "resetsAt": burst.1, "startsAt": burst.0},
                {"id": "seven_day", "label": "周期 seven_day", "used": "99.9999999999999999", "resetsAt": week.1, "startsAt": week.0},
                {"id": "weekly_scoped:fable", "label": "周期 weekly_scoped:fable", "used": "1", "resetsAt": week.1 + DAY, "startsAt": week.0 + DAY,
                    "severity": "warning", "lockedReason": "limit_reached", "weeklyModel": "Fable"},
                {"id": "weekly_scoped:chrome", "label": "周期 weekly_scoped:chrome", "used": "5", "resetsAt": null, "startsAt": null}
            ],
            "extra": {"used": "12.34", "limit": "50.00", "currency": "USD", "usedPercent": 24.68},
            "breakdown": [{"key": "claude_code", "name": "Claude Code", "percent": 100.0, "percentOfLimit": 9.0}]
        })
    );
    assert_eq!(
        metadata(&service, "claude_quota_refreshed:a").as_deref(),
        Some(NOW.to_string().as_str())
    );

    // Nothing is in memory, as after a restart, and the read fails.
    let back = told(
        &service,
        failed(Some("a"), UNAVAILABLE),
        None,
        &[],
        NOW + 60_000,
    );
    assert!(back.stale);
    assert_eq!(back.error.as_deref(), Some(UNAVAILABLE));
    assert_eq!(back.updated_at, Some(NOW));
    // Kept masked, and told so where nothing read tells the whole address.
    assert_eq!(back.account.as_deref(), Some("f***@example.invalid"));
    assert_eq!(back.plan.as_deref(), Some("Max 20x"));
    assert_eq!(back.account_key.as_deref(), Some("a"));
    assert_eq!(
        ids(&back),
        ["five_hour", "seven_day", "weekly_scoped:fable"]
    );
    // The used share is the exact one the tray would read.
    assert_eq!(
        back.windows[0].used_decimal.to_string(),
        "0.0000000000000001"
    );
    assert_eq!(
        back.windows[1].used_decimal.to_string(),
        "99.9999999999999999"
    );
    assert_eq!(back.windows[1].used_percent, 100.0);
    let fable = &back.windows[2];
    assert_eq!(
        (
            fable.starts_at,
            fable.resets_at,
            fable.severity.as_deref(),
            fable.locked_reason.as_deref(),
            fable.weekly_model.as_deref(),
        ),
        (
            Some(week.0 + DAY),
            Some(week.1 + DAY),
            Some("warning"),
            Some("limit_reached"),
            Some("Fable"),
        )
    );
    assert_eq!(back.extra, live.extra);
    assert_eq!(back.breakdown, live.breakdown);
    // The same periods begin when they began, whenever they are told.
    let again = told(
        &service,
        failed(Some("a"), UNAVAILABLE),
        None,
        &[],
        NOW + 2 * HOUR,
    );
    let begins = |view: &View| -> Vec<_> {
        view.windows
            .iter()
            .map(|w| (w.starts_at, w.resets_at))
            .collect()
    };
    assert_eq!(begins(&again), begins(&back));
    assert_eq!(begins(&back)[..2], begins(&fresh)[..2]);

    // A period that has ended is left out, and none is made up after it.
    let later = told(&service, failed(Some("a"), UNAVAILABLE), None, &[], burst.1);
    assert_eq!(ids(&later), ["seven_day", "weekly_scoped:fable"]);
    assert_eq!(later.breakdown.len(), 1);
    // The breakdown is of the seven days and goes with them.
    let after = told(&service, failed(Some("a"), UNAVAILABLE), None, &[], week.1);
    assert_eq!(ids(&after), ["weekly_scoped:fable"]);
    assert!(after.breakdown.is_empty());
    let over = told(
        &service,
        failed(Some("a"), UNAVAILABLE),
        None,
        &[],
        week.1 + DAY,
    );
    assert!(over.windows.is_empty());
    assert_eq!((over.stale, over.updated_at), (true, Some(NOW)));

    // Nobody signed in is nobody's quota, whatever was kept.
    let out = told(&service, failed(None, SIGNED_OUT), None, &[], NOW + 60_000);
    assert!(out.windows.is_empty() && !out.stale);
    assert_eq!(out.error.as_deref(), Some(SIGNED_OUT));
    assert_eq!((out.account_key, out.updated_at), (None, None));
    // Nor is a login nobody can be told from.
    let unknown = told(&service, failed(None, UNAVAILABLE), None, &[], NOW + 60_000);
    assert!(unknown.windows.is_empty() && !unknown.stale);
    // And another account's read is not this one's.
    let other = told(
        &service,
        failed(Some("b"), UNAVAILABLE),
        None,
        &[],
        NOW + 60_000,
    );
    assert!(other.windows.is_empty() && !other.stale);
    assert_eq!(other.updated_at, None);

    // What is held of an earlier read does not replace the later one kept.
    let earlier = read(
        "a",
        NOW - 1000,
        vec![window("seven_day", "1", Some(week.0), Some(week.1))],
    );
    assert_eq!(told(&service, earlier, None, &[], NOW).windows.len(), 1);
    let same = read(
        "a",
        NOW,
        vec![window("seven_day", "2", Some(week.0), Some(week.1))],
    );
    told(&service, same, None, &[], NOW);
    let kept = told(&service, failed(Some("a"), UNAVAILABLE), None, &[], NOW);
    assert_eq!(kept.windows.len(), 3);
    // A later one does.
    let newer = read(
        "a",
        NOW + 1000,
        vec![window("seven_day", "42.5", Some(week.0), Some(week.1))],
    );
    told(&service, newer, None, &[], NOW + 1000);
    let kept = told(
        &service,
        failed(Some("a"), UNAVAILABLE),
        None,
        &[],
        NOW + 2000,
    );
    assert_eq!(ids(&kept), ["seven_day"]);
    assert_eq!(kept.windows[0].used_percent, 42.5);
    assert_eq!((kept.updated_at, &kept.extra), (Some(NOW + 1000), &None));
    assert!(kept.breakdown.is_empty());
}

#[test]
fn a_login_that_ran_out_is_told_in_the_tray_with_what_was_kept_and_no_more() {
    let (_dir, service) = service();
    let week = (NOW - 3 * DAY, NOW + 4 * DAY);
    let first = read(
        "a",
        NOW,
        vec![window("seven_day", "10", Some(week.0), Some(week.1))],
    );
    told(&service, first, None, &[], NOW);
    // Claude Code has not run for a while: its login ran out, and still
    // tells whose it is and the whole address.
    let ran_out = || View {
        account: Some("fixture@example.invalid".into()),
        ..failed(Some("a"), claude_quota::EXPIRED)
    };
    let page = told(&service, ran_out(), None, &[], NOW + HOUR);
    assert!(page.stale);
    assert_eq!(ids(&page), ["seven_day"]);
    assert_eq!(page.updated_at, Some(NOW));
    assert_eq!(page.account.as_deref(), Some("fixture@example.invalid"));
    assert_eq!(page.error.as_deref(), Some(claude_quota::EXPIRED));
    let tray = for_tray(page);
    assert_eq!(ids(&tray), ["seven_day"]);
    assert_eq!(tray.error, None);
    // Nothing kept is under way any more: the tray says why there is none.
    let ended = for_tray(told(&service, ran_out(), None, &[], week.1));
    assert!(ended.windows.is_empty());
    assert_eq!(ended.error.as_deref(), Some(claude_quota::EXPIRED));
    // Any other failure is told beside what was kept.
    let down = for_tray(told(
        &service,
        failed(Some("a"), UNAVAILABLE),
        None,
        &[],
        NOW + HOUR,
    ));
    assert_eq!(ids(&down), ["seven_day"]);
    assert_eq!(down.error.as_deref(), Some(UNAVAILABLE));
    // A read that went through is told as it is.
    let fresh = read(
        "a",
        NOW + HOUR,
        vec![window("seven_day", "12", Some(week.0), Some(week.1))],
    );
    let fresh = for_tray(told(&service, fresh, None, &[], NOW + HOUR));
    assert!(!fresh.stale);
    assert_eq!(fresh.account.as_deref(), Some("fixture@example.invalid"));
}

#[test]
fn periods_held_since_the_last_read_are_told_as_such_and_what_was_kept_stays() {
    let (_dir, service) = service();
    let week = (NOW - 3 * DAY, NOW + 4 * DAY);
    let first = read(
        "a",
        NOW,
        vec![window("seven_day", "10", Some(week.0), Some(week.1))],
    );
    told(&service, first, None, &[], NOW);
    // Claude limits the asking: the service still holds what it read, which
    // may by now be more than what was kept.
    let mut held = read(
        "a",
        NOW,
        vec![
            window("five_hour", "3", None, None),
            window("seven_day", "10", Some(week.0), Some(week.1)),
        ],
    );
    held.error = Some("Claude 额度查询受限，请稍后重试".into());
    let limited = told(&service, held, None, &[], NOW + 60_000);
    assert!(limited.stale);
    assert_eq!(ids(&limited), ["five_hour", "seven_day"]);
    assert_eq!(limited.updated_at, Some(NOW));
    assert!(limited.error.is_some());
    // A read that failed keeps nothing.
    let kept = told(&service, failed(Some("a"), UNAVAILABLE), None, &[], NOW);
    assert_eq!(ids(&kept), ["seven_day"]);

    // Still held once the week is over: it is no longer told as the week
    // under way, and what the week's use came from goes with it. A period
    // that told no end stays.
    let mut over = read(
        "a",
        NOW,
        vec![
            window("five_hour", "3", None, None),
            window("seven_day", "10", Some(week.0), Some(week.1)),
        ],
    );
    over.breakdown = vec![Share {
        key: "claude_code".into(),
        name: "Claude Code".into(),
        percent: 100.0,
        percent_of_limit: 10.0,
    }];
    over.error = Some(UNAVAILABLE.into());
    let under_way = told(&service, over.clone(), None, &[], week.1 - 1);
    assert_eq!(ids(&under_way), ["five_hour", "seven_day"]);
    assert_eq!(under_way.breakdown.len(), 1);
    let ended = told(&service, over, None, &[], week.1);
    assert!(ended.stale);
    assert_eq!(ids(&ended), ["five_hour"]);
    assert!(ended.breakdown.is_empty());
    assert_eq!(ended.updated_at, Some(NOW));
}

#[test]
fn the_months_of_the_subscription_are_counted_from_every_beginning_seen() {
    let (_dir, service) = service();
    let week = (NOW - 3 * DAY, NOW + 4 * DAY);
    let windows = || vec![window("seven_day", "10", Some(week.0), Some(week.1))];
    let began = at("2026-10-05T02:17:05Z");
    let months = |view: &View| -> Vec<(i64, i64, bool)> {
        view.subscription
            .as_ref()
            .map(|told| {
                told.cycles
                    .iter()
                    .map(|c| (c.start, c.end, c.current))
                    .collect()
            })
            .unwrap_or_default()
    };

    // Claude Code keeps no such time: none is told, and that is said.
    let untold = told(&service, read("a", NOW, windows()), None, &[], NOW);
    assert_eq!(untold.subscription, None);
    assert!(serde_json::to_value(&untold).unwrap()["subscription"].is_null());
    assert_eq!(metadata(&service, "claude_subscription:a"), None);

    let mut live = read("a", NOW, windows());
    live.identity = who("a", Some(began));
    let first = told(&service, live.clone(), None, &[], NOW);
    assert_eq!(
        first.subscription,
        Some(Subscription {
            created_at: began,
            cycles: vec![
                Cycle {
                    start: at("2026-12-05T02:17:05Z"),
                    end: at("2027-01-05T02:17:05Z"),
                    current: true
                },
                Cycle {
                    start: at("2026-11-05T02:17:05Z"),
                    end: at("2026-12-05T02:17:05Z"),
                    current: false
                },
                Cycle {
                    start: began,
                    end: at("2026-11-05T02:17:05Z"),
                    current: false
                },
            ],
        })
    );
    let kept: serde_json::Value =
        serde_json::from_str(&metadata(&service, "claude_subscription:a").unwrap()).unwrap();
    assert_eq!(kept, json!([{"createdAt": began, "seenAt": NOW}]));
    // Seen again, it is not written again, and the months are the same
    // whenever they are asked for.
    let again = told(&service, live.clone(), None, &[], NOW + 5 * DAY);
    assert_eq!(months(&again), months(&first));
    let body = metadata(&service, "claude_subscription:a").unwrap();
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&body).unwrap(),
        kept
    );

    // A read that fails, and one where the file tells no time any more,
    // still tell the months of the beginning that was kept.
    let failing = told(&service, failed(Some("a"), UNAVAILABLE), None, &[], NOW);
    assert_eq!(months(&failing), months(&first));
    assert!(failing.stale);
    let bare = told(&service, read("a", NOW, windows()), None, &[], NOW);
    assert_eq!(months(&bare), months(&first));
    // Nobody signed in, or nobody that can be told: none.
    for nobody in [failed(None, SIGNED_OUT), failed(None, UNAVAILABLE)] {
        let view = told(&service, nobody, None, &[], NOW);
        assert_eq!(view.subscription, None);
        assert!(serde_json::to_value(&view).unwrap()["subscription"].is_null());
    }
    // One said to begin later than now is not taken in.
    let mut ahead = read("b", NOW, windows());
    ahead.identity = who("b", Some(NOW + DAY));
    assert_eq!(told(&service, ahead, None, &[], NOW).subscription, None);
    assert_eq!(metadata(&service, "claude_subscription:b"), None);

    // Subscribed anew: the months before it end where it began.
    let anew = at("2026-11-20T08:00:00Z");
    live.identity = who("a", Some(anew));
    let second = told(&service, live, None, &[], NOW + HOUR);
    assert_eq!(second.subscription.as_ref().unwrap().created_at, anew);
    assert_eq!(
        months(&second),
        [
            (anew, at("2026-12-20T08:00:00Z"), true),
            (at("2026-11-05T02:17:05Z"), anew, false),
            (began, at("2026-11-05T02:17:05Z"), false),
        ]
    );
    let kept: serde_json::Value =
        serde_json::from_str(&metadata(&service, "claude_subscription:a").unwrap()).unwrap();
    assert_eq!(
        kept,
        json!([{"createdAt": began, "seenAt": NOW}, {"createdAt": anew, "seenAt": NOW + HOUR}])
    );
}

#[test]
fn a_saved_account_that_is_not_signed_in_is_answered_with_what_was_kept_of_it() {
    let (_dir, service) = service();
    let week = (NOW - 3 * DAY, NOW + 4 * DAY);
    let burst = (NOW - HOUR, NOW + 4 * HOUR);
    let began = at("2026-11-20T08:00:00Z");
    let both = [saved("a", "工作"), saved("b", "个人")];
    // While the second account was the one signed in.
    let mut b = read(
        "b",
        NOW - DAY,
        vec![
            window("five_hour", "50", Some(burst.0 - DAY), Some(burst.1 - DAY)),
            window("seven_day", "20", Some(week.0), Some(week.1)),
        ],
    );
    b.account = Some("s***@example.invalid".into());
    b.plan = Some("Pro".into());
    b.identity = who("b", Some(began));
    let was = told(&service, b, None, &both, NOW - DAY);
    assert_eq!(listed(&was), [("a", "工作", false), ("b", "个人", true)]);
    assert_eq!(was.account_key.as_deref(), Some("b"));

    // Now the first is, and the second is asked for.
    let a = || {
        read(
            "a",
            NOW,
            vec![window("seven_day", "70", Some(week.0), Some(week.1))],
        )
    };
    let of_b = told(&service, a(), Some("b"), &both, NOW);
    assert!(of_b.stale);
    assert_eq!(of_b.error, None);
    assert_eq!(of_b.account_key.as_deref(), Some("b"));
    assert_eq!(of_b.account.as_deref(), Some("s***@example.invalid"));
    assert_eq!(of_b.plan.as_deref(), Some("Pro"));
    assert_eq!(of_b.updated_at, Some(NOW - DAY));
    // Its five hours ended since.
    assert_eq!(ids(&of_b), ["seven_day"]);
    assert_eq!(of_b.windows[0].used_percent, 20.0);
    assert_eq!(listed(&of_b), [("a", "工作", true), ("b", "个人", false)]);
    assert_eq!(of_b.subscription.as_ref().unwrap().created_at, began);
    // Nothing of that answer is kept as the signed-in account's.
    assert_eq!(metadata(&service, "claude_quota:a"), None);
    // The signed-in account's failing read is not the other account's.
    let quiet = told(
        &service,
        failed(Some("a"), UNAVAILABLE),
        Some("b"),
        &both,
        NOW,
    );
    assert_eq!(ids(&quiet), ["seven_day"]);
    assert_eq!((quiet.error, quiet.stale), (None, true));
    // Nor does it take anybody to be signed in.
    let alone = told(&service, failed(None, SIGNED_OUT), Some("b"), &both, NOW);
    assert_eq!(ids(&alone), ["seven_day"]);
    assert_eq!(listed(&alone), [("a", "工作", false), ("b", "个人", false)]);

    // The signed-in account by its key is the signed-in account.
    let of_a = told(&service, a(), Some("a"), &both, NOW);
    assert_eq!(
        (of_a.stale, of_a.account_key.as_deref()),
        (false, Some("a"))
    );
    assert_eq!(of_a.windows[0].used_percent, 70.0);
    assert!(metadata(&service, "claude_quota:a").is_some());

    // A saved account nothing was ever read of.
    let three = [saved("a", "工作"), saved("b", "个人"), saved("c", "备用")];
    let of_c = told(&service, a(), Some("c"), &three, NOW);
    assert!(of_c.windows.is_empty() && of_c.stale);
    assert_eq!(
        (of_c.account_key.as_deref(), &of_c.account, of_c.updated_at),
        (Some("c"), &None, None)
    );
    assert_eq!(of_c.subscription, None);
    assert_eq!(of_c.accounts.len(), 3);
    // What the vault saw recorded of an account tells its months.
    let seen = [
        saved("a", "工作"),
        UsageAccount {
            subscription_created_at: Some(began),
            ..saved("c", "备用")
        },
    ];
    let of_c = told(&service, a(), Some("c"), &seen, NOW);
    assert_eq!(
        of_c.subscription.as_ref().map(|told| told.created_at),
        Some(began)
    );

    // An account that is not saved, or no longer: nothing kept under its
    // key is told, and the accounts still are, so that a window can go back
    // to the signed-in one.
    let gone = told(&service, a(), Some("b"), &[saved("a", "工作")], NOW);
    assert!(gone.windows.is_empty());
    assert_eq!(
        (
            &gone.account,
            &gone.plan,
            gone.updated_at,
            &gone.subscription
        ),
        (&None, &None, None, &None)
    );
    assert_eq!(gone.account_key.as_deref(), Some("b"));
    assert_eq!(listed(&gone), [("a", "工作", true)]);
    let never = told(&service, a(), Some("never-saved"), &[], NOW);
    assert!(never.windows.is_empty());
    assert_eq!(listed(&never), [("a", "fixture@example.invalid", true)]);
    assert!(serde_json::to_value(&never).unwrap()["subscription"].is_null());
}

#[test]
fn the_accounts_are_the_saved_ones_and_whoever_is_signed_in() {
    let (_dir, service) = service();
    let week = (NOW - 3 * DAY, NOW + 4 * DAY);
    let a = || {
        read(
            "a",
            NOW,
            vec![window("seven_day", "70", Some(week.0), Some(week.1))],
        )
    };
    // Nothing is saved: the signed-in account alone, under its address.
    let only = told(&service, a(), None, &[], NOW);
    assert_eq!(listed(&only), [("a", "fixture@example.invalid", true)]);
    // After a failing read its address comes from what was kept, masked.
    let kept = told(&service, failed(Some("a"), UNAVAILABLE), None, &[], NOW);
    assert_eq!(listed(&kept), [("a", "f***@example.invalid", true)]);
    // With no address anywhere it still has a name.
    let nameless = told(&service, failed(Some("z"), UNAVAILABLE), None, &[], NOW);
    assert_eq!(listed(&nameless), [("z", "当前账号", true)]);
    // Nobody that can be told is no account at all.
    for nobody in [failed(None, SIGNED_OUT), failed(None, UNAVAILABLE)] {
        assert!(told(&service, nobody, None, &[], NOW).accounts.is_empty());
    }
    // Signed in and not saved yet: first, before the saved ones.
    let unsaved = told(&service, a(), None, &[saved("b", "个人")], NOW);
    assert_eq!(
        listed(&unsaved),
        [("a", "fixture@example.invalid", true), ("b", "个人", false)]
    );
    // Saved: in the vault's order and under the vault's name.
    let both = told(
        &service,
        a(),
        None,
        &[saved("b", "个人"), saved("a", "工作")],
        NOW,
    );
    assert_eq!(listed(&both), [("b", "个人", false), ("a", "工作", true)]);
    assert_eq!(
        serde_json::to_value(&both).unwrap()["accounts"],
        json!([{"key": "b", "name": "个人", "current": false}, {"key": "a", "name": "工作", "current": true}])
    );
}

#[tokio::test]
async fn only_the_signed_in_account_is_ever_asked_of_claude() {
    let (_dir, service) = service();
    let week = (NOW - 3 * DAY, NOW + 4 * DAY);
    let a = || {
        read(
            "a",
            NOW,
            vec![window("seven_day", "70", Some(week.0), Some(week.1))],
        )
    };
    let signed_in = || View {
        account: Some("fixture@example.invalid".into()),
        account_key: Some("a".into()),
        identity: who("a", None),
        ..Default::default()
    };
    let home = || no_sessions(&service);
    // Nobody named: the signed-in account is read, and who that is needs no
    // looking up first.
    let plain = answer(
        &service,
        None,
        home(),
        async { panic!("whose login it is was not asked") },
        async { a() },
    )
    .await;
    assert_eq!(ids(&plain), ["seven_day"]);
    assert_eq!(plain.account_key.as_deref(), Some("a"));
    assert_eq!(listed(&plain), [("a", "fixture@example.invalid", true)]);
    let empty = answer(
        &service,
        Some(String::new()),
        home(),
        async { panic!("whose login it is was not asked") },
        async { a() },
    )
    .await;
    assert_eq!(empty.account_key.as_deref(), Some("a"));
    // Another account: Claude is asked nothing, and the accounts are told
    // even where that one is not among them.
    let other = answer(
        &service,
        Some("b".into()),
        home(),
        async { signed_in() },
        async { panic!("another account's quota must not be asked for") },
    )
    .await;
    assert!(other.windows.is_empty() && other.stale);
    assert_eq!(other.account_key.as_deref(), Some("b"));
    assert_eq!(listed(&other), [("a", "fixture@example.invalid", true)]);
    let nobody = answer(
        &service,
        Some("b".into()),
        home(),
        async { View::default() },
        async { panic!("another account's quota must not be asked for") },
    )
    .await;
    assert!(nobody.accounts.is_empty() && nobody.windows.is_empty());
    assert!(serde_json::to_value(&nobody).unwrap()["subscription"].is_null());
    // The signed-in account by its key is read like nobody was named.
    let named = answer(
        &service,
        Some("a".into()),
        home(),
        async { signed_in() },
        async { a() },
    )
    .await;
    assert_eq!((ids(&named), named.stale), (vec!["seven_day"], false));
}

/// A request one session of Claude Code made without a gateway, as its
/// session file tells of it. Each has tokens of its own, so that none is
/// taken for another's copy.
fn session(id: &str, at: i64, model: &str) -> Record {
    Record {
        id: safe_id(id),
        client: "claude".into(),
        source: "claude".into(),
        session_id: Some(safe_id(&format!("session-{id}"))),
        started_at: at - 1000,
        finished_at: Some(at),
        completed: true,
        attempts: vec![Attempt {
            id: safe_id(&format!("{id}-attempt")),
            requested_model: Some(model.into()),
            response_model: Some(model.into()),
            pricing_model: Some(model.into()),
            response_id: Some(format!("response-{id}")),
            started_at: at - 1000,
            duration_ms: 1000,
            status: Some(200),
            outcome: "success".into(),
            tokens: Tokens {
                input: Some(100),
                output: Some(20),
                cache_read: Some(80),
                cache_write: Some(0),
                ..Default::default()
            },
            ..Default::default()
        }],
        ..Default::default()
    }
}
fn write(service: &Service, rows: &[Record]) {
    service.query(|db| db.write_batch(rows, None)).unwrap();
}
/// What each window is told its sessions used: requests and tokens.
fn counted(
    service: &Service,
    windows: &[Window],
    key: Option<&str>,
    timeline: &impl Timeline,
) -> Vec<Option<(u64, u64)>> {
    used(service, windows, key, timeline)
        .into_iter()
        .map(|usage| usage.map(|usage| (usage.requests, usage.tokens)))
        .collect()
}
fn used(
    service: &Service,
    windows: &[Window],
    key: Option<&str>,
    timeline: &impl Timeline,
) -> Vec<Option<WindowUsage>> {
    let mut windows = windows.to_vec();
    service
        .read(|db| fill_usage(db, &service.0.claude_usage, &mut windows, key, timeline))
        .unwrap();
    windows.into_iter().map(|window| window.usage).collect()
}
/// Who was signed in from when.
struct Switches(Vec<(i64, &'static str)>);
impl Timeline for Switches {
    fn account_at(&self, at: i64) -> Option<&str> {
        self.0
            .iter()
            .rev()
            .find(|(from, _)| *from <= at)
            .map(|(_, key)| *key)
    }
    fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

#[test]
fn direct_session_usage_is_counted_from_a_periods_start_up_to_its_end() {
    let (_dir, service) = service();
    let burst = (NOW - 2 * HOUR, NOW + 3 * HOUR);
    let week = (NOW - 3 * DAY, NOW + 4 * DAY);
    let windows = [
        window("five_hour", "10", Some(burst.0), Some(burst.1)),
        window("seven_day", "20", Some(week.0), Some(week.1)),
    ];
    // Nothing recorded is nothing used, which is not the same as unknown.
    assert_eq!(
        used(&service, &windows, Some("a"), &Unrecorded),
        vec![
            Some(WindowUsage {
                requests: 0,
                tokens: 0,
                reasoning_tokens: 0,
                reasoning_reported: false,
                cost_usd: "0".into(),
                unpriced_requests: 0,
            });
            2
        ]
    );
    let mut gateway = session("gateway", NOW, "claude-sonnet-4-6");
    gateway.source = "proxy".into();
    gateway.attempts[0].provider = Some("fixture-provider".into());
    write(
        &service,
        &[
            session("before-week", week.0 - 1, "claude-sonnet-4-6"),
            session("week-start", week.0, "claude-sonnet-4-6"),
            session("before-burst", burst.0 - 1, "claude-sonnet-4-6"),
            session("burst-start", burst.0, "claude-sonnet-4-6"),
            session("burst-last", burst.1 - 1, "claude-sonnet-4-6"),
            session("burst-end", burst.1, "claude-sonnet-4-6"),
            session("week-last", week.1 - 1, "claude-sonnet-4-6"),
            session("week-end", week.1, "claude-sonnet-4-6"),
            // What a gateway sent on went to another provider's quota.
            gateway,
        ],
    );
    assert_eq!(
        counted(&service, &windows, Some("a"), &Unrecorded),
        [Some((2, 400)), Some((6, 1200))]
    );
    // Whatever range or filter the page is on, the periods are their own:
    // nothing of either is asked here.
    assert_eq!(
        counted(&service, &windows[1..], None, &Unrecorded),
        [Some((6, 1200))]
    );
}

#[test]
fn direct_session_usage_of_a_models_week_counts_that_family_alone() {
    let (_dir, service) = service();
    let week = (NOW - 3 * DAY, NOW + 4 * DAY);
    let (start, end) = week;
    write(
        &service,
        &[
            session("sonnet", NOW - HOUR, "claude-sonnet-4-6"),
            session("opus", NOW - 2 * HOUR, "claude-opus-4-1-20250805"),
            session("opus-long", NOW - 3 * HOUR, "claude-opus-4-6[1m]"),
            session("fable", NOW - 4 * HOUR, "claude-fable-5-2"),
            session("unknown", NOW - 5 * HOUR, "fixture-model"),
        ],
    );
    let windows = [
        window("seven_day", "20", Some(start), Some(end)),
        model_week("seven_day_opus", "Opus", start, end),
        model_week("weekly_scoped:fable", "Fable", start, end),
        model_week("weekly_scoped:claude sonnet", "Claude Sonnet", start, end),
        // A model nothing here knows the family of: no figure, not zero.
        model_week("weekly_scoped:mythos", "Mythos", start, end),
        // A surface's week is of no session of Claude Code.
        window("seven_day_oauth_apps", "5", Some(start), Some(end)),
        window("weekly_scoped:chrome", "5", Some(start), Some(end)),
        // Neither end, one end, or ends the wrong way round.
        window("session_scoped:cowork", "5", None, Some(end)),
        window("five_hour", "5", None, None),
        Window {
            starts_at: Some(end),
            resets_at: Some(start),
            ..window("seven_day", "5", None, None)
        },
        Window {
            idle: true,
            ..window("five_hour", "0", Some(start), Some(end))
        },
    ];
    assert_eq!(
        counted(&service, &windows, None, &Unrecorded),
        [
            Some((5, 1000)),
            Some((2, 400)),
            Some((1, 200)),
            Some((1, 200)),
            None,
            None,
            None,
            None,
            None,
            None,
            None,
        ]
    );
}

#[test]
fn direct_session_usage_counts_a_retried_and_an_unpriced_request_once() {
    let (_dir, service) = service();
    let week = (NOW - 3 * DAY, NOW + 4 * DAY);
    let windows = [window("seven_day", "20", Some(week.0), Some(week.1))];
    let price = |tokens: &Tokens| {
        service
            .prices()
            .unwrap()
            .quote(Some("claude-sonnet-4-6"), "1")
            .calculate(tokens, None)
    };
    // Priced, and it says how much of its output was thinking.
    let mut priced = session("priced", NOW - HOUR, "claude-sonnet-4-6");
    priced.attempts[0].tokens.reasoning = Some(8);
    priced.attempts[0].price = price(&priced.attempts[0].tokens);
    let cost = priced.attempts[0].price.as_ref().unwrap().cost.clone();
    // Tried twice, and neither attempt has a price.
    let mut retried = session("retried", NOW - 2 * HOUR, "claude-sonnet-4-6");
    let mut first = retried.attempts[0].clone();
    first.id = safe_id("retried-first");
    first.response_id = Some("response-retried-first".into());
    first.status = Some(503);
    retried.attempts.insert(0, first);
    write(&service, &[priced.clone()]);
    let alone = used(&service, &windows, None, &Unrecorded);
    assert_eq!(
        alone,
        [Some(WindowUsage {
            requests: 1,
            tokens: 200,
            reasoning_tokens: 8,
            reasoning_reported: true,
            cost_usd: decimal(&cost).unwrap().normalize().to_string(),
            unpriced_requests: 0,
        })]
    );
    write(&service, &[retried]);
    let both = used(&service, &windows, None, &Unrecorded);
    assert_eq!(
        both,
        [Some(WindowUsage {
            requests: 2,
            tokens: 600,
            unpriced_requests: 1,
            ..alone[0].clone().unwrap()
        })]
    );
}

#[test]
fn direct_session_usage_goes_to_whoever_was_signed_in_when_it_ran() {
    let (_dir, service) = service();
    let week = (NOW - 3 * DAY, NOW + 4 * DAY);
    let windows = [window("seven_day", "20", Some(week.0), Some(week.1))];
    write(
        &service,
        &[
            session("early", NOW - 3 * HOUR, "claude-sonnet-4-6"),
            session("at-switch", NOW - 2 * HOUR, "claude-sonnet-4-6"),
            session("late", NOW - HOUR, "claude-sonnet-4-6"),
        ],
    );
    let switches = Switches(vec![(week.0, "a"), (NOW - 2 * HOUR, "b")]);
    let of = |key, timeline: &Switches| {
        // Two timelines that both tell accounts apart look alike to what is
        // held; in use a timeline only ever grows at its end.
        service.0.claude_usage.forget();
        counted(&service, &windows, key, timeline)
    };
    assert_eq!(of(Some("a"), &switches), [Some((1, 200))]);
    assert_eq!(of(Some("b"), &switches), [Some((2, 400))]);
    // An account that was never the one signed in used nothing.
    assert_eq!(of(Some("c"), &switches), [Some((0, 0))]);
    // Before anybody is known to have been signed in, nothing is anybody's.
    let recent = Switches(vec![(NOW - 2 * HOUR, "b")]);
    assert_eq!(of(Some("a"), &recent), [Some((0, 0))]);
    assert_eq!(of(Some("b"), &recent), [Some((2, 400))]);
    // Accounts are told apart and this login is nobody's: no figure.
    assert_eq!(of(None, &switches), [None]);
    // Nothing recorded tells none apart: every session counts, whoever
    // asks.
    let nothing = Switches(Vec::new());
    assert_eq!(of(Some("a"), &nothing), [Some((3, 600))]);
    assert_eq!(of(None, &nothing), [Some((3, 600))]);
    assert_eq!(
        counted(&service, &windows, Some("a"), &Unrecorded),
        [Some((3, 600))]
    );
}

#[test]
fn direct_session_usage_is_counted_again_only_when_something_changed() {
    let (_dir, service) = service();
    let week = (NOW - 3 * DAY, NOW + 4 * DAY);
    let windows = [window("seven_day", "20", Some(week.0), Some(week.1))];
    write(
        &service,
        &[session("first", NOW - HOUR, "claude-sonnet-4-6")],
    );
    let of = |windows: &[Window], key| counted(&service, windows, key, &Unrecorded);
    assert_eq!(of(&windows, Some("a")), [Some((1, 200))]);
    // What is held answers: marked here, the mark comes back.
    let mark = |requests: u64| {
        service.0.claude_usage.0.lock().as_mut().unwrap().1[0].requests = requests;
    };
    mark(77);
    assert_eq!(of(&windows, Some("a")), [Some((77, 200))]);
    // A record written since is counted.
    write(
        &service,
        &[session("second", NOW - 2 * HOUR, "claude-sonnet-4-6")],
    );
    assert_eq!(of(&windows, Some("a")), [Some((2, 400))]);
    // So is a period that moved, and another account's.
    mark(77);
    let moved = [window("seven_day", "20", Some(week.0 + 1), Some(week.1))];
    assert_eq!(of(&moved, Some("a")), [Some((2, 400))]);
    mark(77);
    assert_eq!(of(&moved, Some("b")), [Some((2, 400))]);
    // And whether accounts are told apart at all.
    mark(77);
    let switches = Switches(vec![(week.0, "b")]);
    assert_eq!(
        counted(&service, &moved, Some("b"), &switches),
        [Some((2, 400))]
    );
    mark(77);
    assert_eq!(
        counted(&service, &moved, Some("b"), &switches),
        [Some((77, 400))]
    );
    // Forgotten with the quota held in memory.
    service.0.claude_usage.forget();
    assert_eq!(
        counted(&service, &moved, Some("b"), &switches),
        [Some((2, 400))]
    );
}

#[test]
fn a_window_is_told_the_answer_in_the_names_it_reads() {
    let (_dir, service) = service();
    let week = (
        at("2026-12-05T05:59:59.609Z"),
        at("2026-12-12T05:59:59.609Z"),
    );
    let began = at("2026-12-05T02:17:05Z");
    write(&service, &[session("one", NOW - HOUR, "claude-sonnet-4-6")]);
    let mut live = read(
        "1c8b05034b5dde36",
        NOW,
        vec![
            Window {
                idle: true,
                ..window("five_hour", "0", None, None)
            },
            window("seven_day", "8.9", Some(week.0), Some(week.1)),
        ],
    );
    live.windows[0].label = "当前 5h".into();
    live.windows[1].label = "当前 7d".into();
    live.identity = who("1c8b05034b5dde36", Some(began));
    live.breakdown = vec![Share {
        key: "claude_code".into(),
        name: "Claude Code".into(),
        percent: 100.0,
        percent_of_limit: 9.0,
    }];
    // Read just now.
    let fresh = told(&service, live, None, &[], NOW);
    assert_eq!(
        serde_json::to_value(&fresh).unwrap(),
        json!({
            "account": "fixture@example.invalid",
            "plan": "Max 20x",
            "windows": [
                {"id": "five_hour", "label": "当前 5h", "usedPercent": 0.0, "resetsAt": null, "startsAt": null,
                    "restartedAt": null, "idle": true, "severity": null, "lockedReason": null, "usage": null},
                {"id": "seven_day", "label": "当前 7d", "usedPercent": 8.9, "resetsAt": week.1, "startsAt": week.0,
                    "restartedAt": null, "severity": null, "lockedReason": null,
                    "usage": {"requests": 1, "tokens": 200, "reasoningTokens": 0, "reasoningReported": false, "costUsd": "0", "unpricedRequests": 1}}
            ],
            "error": null,
            "updatedAt": NOW,
            "accountKey": "1c8b05034b5dde36",
            "accounts": [{"key": "1c8b05034b5dde36", "name": "fixture@example.invalid", "current": true}],
            "stale": false,
            "extra": null,
            "breakdown": [{"key": "claude_code", "name": "Claude Code", "percent": 100.0, "percentOfLimit": 9.0}],
            "subscription": {"createdAt": began, "cycles": [
                {"start": began, "end": at("2027-01-05T02:17:05Z"), "current": true}
            ]}
        })
    );
    // What was kept of it, where the login has run out since.
    let expired = claude_quota::EXPIRED;
    let kept = told(
        &service,
        failed(Some("1c8b05034b5dde36"), expired),
        None,
        &[],
        NOW + HOUR,
    );
    assert_eq!(
        serde_json::to_value(&kept).unwrap(),
        json!({
            "account": "f***@example.invalid",
            "plan": "Max 20x",
            "windows": [
                {"id": "seven_day", "label": "当前 7d", "usedPercent": 8.9, "resetsAt": week.1, "startsAt": week.0,
                    "restartedAt": null, "severity": null, "lockedReason": null,
                    "usage": {"requests": 1, "tokens": 200, "reasoningTokens": 0, "reasoningReported": false, "costUsd": "0", "unpricedRequests": 1}}
            ],
            "error": expired,
            "updatedAt": NOW,
            "accountKey": "1c8b05034b5dde36",
            "accounts": [{"key": "1c8b05034b5dde36", "name": "f***@example.invalid", "current": true}],
            "stale": true,
            "extra": null,
            "breakdown": [{"key": "claude_code", "name": "Claude Code", "percent": 100.0, "percentOfLimit": 9.0}],
            "subscription": {"createdAt": began, "cycles": [
                {"start": began, "end": at("2027-01-05T02:17:05Z"), "current": true}
            ]}
        })
    );
    // Nobody signed in.
    let out = told(&service, failed(None, SIGNED_OUT), None, &[], NOW + HOUR);
    assert_eq!(
        serde_json::to_value(&out).unwrap(),
        json!({
            "account": null, "plan": null, "windows": [], "error": SIGNED_OUT,
            "accountKey": null, "accounts": [], "stale": false, "extra": null,
            "breakdown": [], "subscription": null
        })
    );
}

#[test]
fn a_period_reset_ahead_of_its_time_counts_from_the_reset_after_a_restart_as_well() {
    let (_dir, service) = service();
    let week = (NOW - 3 * DAY, NOW + 4 * DAY);
    let fable = (NOW - 2 * DAY, NOW + 5 * DAY);
    let windows = |used: &str, fable_used: &str| {
        vec![
            window("seven_day", used, Some(week.0), Some(week.1)),
            Window {
                weekly_model: Some("Fable".into()),
                ..window(
                    "weekly_scoped:fable",
                    fable_used,
                    Some(fable.0),
                    Some(fable.1),
                )
            },
        ]
    };
    /// When each period is told to have begun and to have been reset, and
    /// what the sessions used within it.
    type Told<'a> = (&'a str, Option<i64>, Option<i64>, Option<(u64, u64)>);
    fn begun(view: &View) -> Vec<Told<'_>> {
        view.windows
            .iter()
            .map(|w| {
                let usage = w.usage.as_ref().map(|u| (u.requests, u.tokens));
                (w.id.as_str(), w.starts_at, w.restarted_at, usage)
            })
            .collect()
    }
    write(
        &service,
        &[
            session("before", NOW - HOUR, "claude-sonnet-4-6"),
            session("fable", NOW - 2 * HOUR, "claude-fable-5-2"),
        ],
    );
    let first = told(
        &service,
        read("a", NOW, windows("80", "30")),
        None,
        &[],
        NOW,
    );
    assert_eq!(
        begun(&first),
        [
            ("seven_day", Some(week.0), None, Some((2, 400))),
            ("weekly_scoped:fable", Some(fable.0), None, Some((1, 200))),
        ]
    );

    // The week is given back: its use counts from the read before, and
    // Fable's week, which was not, goes on as it was.
    write(
        &service,
        &[session("after", NOW + HOUR / 2, "claude-sonnet-4-6")],
    );
    let reset = told(
        &service,
        read("a", NOW + HOUR, windows("0", "30")),
        None,
        &[],
        NOW + HOUR,
    );
    assert_eq!(
        begun(&reset),
        [
            ("seven_day", Some(NOW), Some(NOW), Some((1, 200))),
            ("weekly_scoped:fable", Some(fable.0), None, Some((1, 200))),
        ]
    );
    // The tray tells the week from then as well.
    let tray = crate::tray_quota_rpc::claude_periods(&for_tray(reset.clone()).windows);
    assert_eq!(
        tray[0].bounds,
        Some(crate::tray_quota_rpc::TrayQuotaBounds::Range {
            start: NOW,
            end: week.1
        })
    );
    // Kept with the read, beside when that was.
    let body: serde_json::Value =
        serde_json::from_str(&metadata(&service, "claude_quota:a").unwrap()).unwrap();
    assert_eq!(
        body["windows"],
        json!([
            {"id": "seven_day", "label": "周期 seven_day", "used": "0", "resetsAt": week.1, "startsAt": NOW, "restartedAt": NOW},
            {"id": "weekly_scoped:fable", "label": "周期 weekly_scoped:fable", "used": "30", "resetsAt": fable.1, "startsAt": fable.0, "weeklyModel": "Fable"}
        ])
    );
    assert_eq!(
        metadata(&service, "claude_quota_refreshed:a").as_deref(),
        Some((NOW + HOUR).to_string().as_str())
    );

    // Nothing in memory, as after a restart: what was kept is told.
    let back = told(
        &service,
        failed(Some("a"), UNAVAILABLE),
        None,
        &[],
        NOW + 2 * HOUR,
    );
    assert!(back.stale);
    assert_eq!(begun(&back), begun(&reset));
    // A read since, of more use, is still of the week reset then.
    write(
        &service,
        &[session("later", NOW + 5 * HOUR / 2, "claude-sonnet-4-6")],
    );
    let grown = told(
        &service,
        read("a", NOW + 3 * HOUR, windows("5", "30")),
        None,
        &[],
        NOW + 3 * HOUR,
    );
    assert_eq!(
        begun(&grown)[0],
        ("seven_day", Some(NOW), Some(NOW), Some((2, 400)))
    );
    // Reset once more within the week: from the later reset on.
    let again = told(
        &service,
        read("a", NOW + 4 * HOUR, windows("1", "30")),
        None,
        &[],
        NOW + 4 * HOUR,
    );
    assert_eq!(
        begun(&again)[0],
        (
            "seven_day",
            Some(NOW + 3 * HOUR),
            Some(NOW + 3 * HOUR),
            Some((0, 0))
        )
    );
    // The week that follows is another: none of it was reset.
    let next = told(
        &service,
        read(
            "a",
            week.1 + HOUR,
            vec![window(
                "seven_day",
                "1",
                Some(week.1),
                Some(week.1 + 7 * DAY),
            )],
        ),
        None,
        &[],
        week.1 + HOUR,
    );
    assert_eq!(
        (next.windows[0].starts_at, next.windows[0].restarted_at),
        (Some(week.1), None)
    );
}

fn stamp(at: i64) -> String {
    chrono::DateTime::from_timestamp_millis(at)
        .unwrap()
        .to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}
/// The line Claude Code writes of a request Claude turned away at `at`
/// because the limit `limit` was used up, said to reset at `resets_at`.
fn used_up(session: &str, line: &str, at: i64, limit: &str, resets_at: i64) -> Value {
    let limits = json!({"rateLimitType": limit, "resetsAt": resets_at / 1000});
    json!({
        "type": "assistant", "sessionId": session, "uuid": line, "parentUuid": null,
        "timestamp": stamp(at), "isApiErrorMessage": true, "error": "rate_limit",
        "apiErrorStatus": 429, "apiError": "usage_limit_reached",
        "quotaLimits": limits.clone(),
        "apiErrorParams": {"rate_limit_info": limits, "plan_limit_line": "fixture"},
        "message": {"id": "fixture-synthetic", "model": "<synthetic>", "role": "assistant",
            "stop_reason": "stop_sequence", "usage": {"input_tokens": 0, "output_tokens": 0},
            "content": [{"type": "text", "text": "fixture-content.example.invalid"}]}
    })
}
/// Writes `lines` as the session file `relative` of the settings directory
/// `home`, last written to at `written`.
fn session_file(home: &Path, relative: &str, written: i64, lines: &[Value]) {
    let path = home.join("projects").join(relative);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let body: String = lines.iter().map(|line| format!("{line}\n")).collect();
    std::fs::write(&path, body).unwrap();
    let written = std::time::UNIX_EPOCH + std::time::Duration::from_millis(written as u64);
    let file = std::fs::File::options().write(true).open(&path).unwrap();
    file.set_modified(written).unwrap();
}

#[test]
fn the_requests_claude_turned_an_account_away_with_are_read_from_its_session_files() {
    let (dir, service) = service();
    let home = dir.path().join("claude-home");
    let (then, at) = (NOW, NOW + HOUR);
    let week_end = NOW + 4 * DAY;
    let burst_end = NOW + 4 * HOUR;
    let week =
        |line: &str, when: i64| used_up("fixture-session", line, when, "seven_day", week_end);
    // Another error of the API, an error that names none, and a line that
    // only carries one within it.
    let mut overloaded = week("overloaded", then + 11 * MINUTE);
    overloaded["apiError"] = "overloaded_error".into();
    overloaded["apiErrorStatus"] = 529.into();
    let mut unnamed = week("unnamed", then + 12 * MINUTE);
    unnamed.as_object_mut().unwrap().remove("apiError");
    let carried = json!({
        "type": "user", "sessionId": "fixture-session", "uuid": "carried",
        "timestamp": stamp(then + 13 * MINUTE),
        "toolUseResult": week("within", then + 13 * MINUTE)
    });
    // Which limit and when it resets, told only the second time over.
    let mut second_hand = used_up(
        "fixture-session",
        "second-hand",
        then + 20 * MINUTE,
        "seven_day_fable",
        week_end,
    );
    second_hand.as_object_mut().unwrap().remove("quotaLimits");
    // Neither told, and one of the two told neither time.
    let partly = |line: &str, when: i64, limits: Value| {
        let mut line = week(line, when);
        line["quotaLimits"] = limits.clone();
        line["apiErrorParams"]["rate_limit_info"] = limits;
        line
    };
    let untold = partly("untold", then + 21 * MINUTE, Value::Null);
    let nameless = partly(
        "nameless",
        then + 22 * MINUTE,
        json!({"resetsAt": week_end / 1000}),
    );
    let endless = partly(
        "endless",
        then + 23 * MINUTE,
        json!({"rateLimitType": "seven_day"}),
    );
    session_file(
        &home,
        "fixture/fixture-session.jsonl",
        at,
        &[
            // A line of the conversation, far longer than any error's.
            json!({"type": "user", "sessionId": "fixture-session", "uuid": "long",
                "timestamp": stamp(then - 2 * MINUTE),
                "message": {"role": "user", "content": "x".repeat(100_000)}}),
            week("before", then - MINUTE),
            week("as-read-before", then),
            week("first", then + 10 * MINUTE),
            overloaded,
            unnamed,
            carried,
            second_hand,
            untold,
            nameless,
            endless,
            week("other-account", then + 45 * MINUTE),
            week("as-read", at),
            week("after", at + 1),
        ],
    );
    // A subagent of the session writes a file of its own.
    session_file(
        &home,
        "fixture/fixture-session/subagents/agent-fixture.jsonl",
        at,
        &[used_up(
            "fixture-session",
            "agent",
            then + 25 * MINUTE,
            "five_hour",
            burst_end,
        )],
    );
    // A session whose request a gateway sent on: the gateway recorded the
    // refusal of another provider a second before.
    session_file(
        &home,
        "fixture/fixture-gateway.jsonl",
        at,
        &[used_up(
            "fixture-gateway",
            "sent-on",
            then + 30 * MINUTE,
            "seven_day",
            week_end,
        )],
    );
    let mut sent_on = session("sent-on", then + 30 * MINUTE - 1000, "claude-sonnet-4-6");
    sent_on.source = "proxy".into();
    sent_on.completed = false;
    sent_on.attempts[0].provider = Some("fixture-provider".into());
    sent_on.attempts[0].status = Some(429);
    sent_on.attempts[0].outcome = "rejected".into();
    sent_on.attempts[0].tokens = Tokens::default();
    write(&service, &[sent_on]);
    // A file nothing was written to since the read before is not opened.
    session_file(
        &home,
        "fixture/fixture-old.jsonl",
        then - 1000,
        &[used_up(
            "fixture-old",
            "old",
            then + 5 * MINUTE,
            "seven_day",
            week_end,
        )],
    );

    let refusal = |after: i64, limit: &str, resets_at: i64| Refusal {
        at: then + after,
        limit: limit.into(),
        resets_at,
    };
    let sorted = |mut told: Vec<Refusal>| {
        told.sort_by_key(|refusal| refusal.at);
        told
    };
    let of =
        |key: &str, timeline: &Switches| sorted(refusals(&service, &home, key, timeline, then, at));
    // Who was signed in when: the second account from forty minutes on.
    let switches = Switches(vec![(NOW - DAY, "a"), (then + 40 * MINUTE, "b")]);
    let of_a = [
        refusal(10 * MINUTE, "seven_day", week_end),
        refusal(20 * MINUTE, "seven_day_fable", week_end),
        refusal(25 * MINUTE, "five_hour", burst_end),
    ];
    let of_b = [
        refusal(45 * MINUTE, "seven_day", week_end),
        refusal(HOUR, "seven_day", week_end),
    ];
    assert_eq!(of("a", &switches), of_a);
    assert_eq!(of("b", &switches), of_b);
    assert!(of("c", &switches).is_empty());
    // Nothing recorded tells no account from another: whose request any was
    // cannot be said, and none is whoever's is asked for.
    assert!(refusals(&service, &home, "a", &Unrecorded, then, at).is_empty());
    // No session file at all.
    let nowhere = no_sessions(&service).join("nowhere");
    assert!(refusals(&service, &nowhere, "a", &switches, then, at).is_empty());

    // A sync makes of each such line the record that the way it went is
    // asked of, and keeps those that went straight to Claude: the same ones.
    service
        .sync_roots(vec![("claude".to_owned(), Ok(home.clone()))], None)
        .unwrap();
    let mut recorded: Vec<_> = turned_away(&home, then, at)
        .into_iter()
        .map(|turned| {
            let kept = service.read(|db| Ok(db.detail(&turned.id).is_ok()));
            (turned.refusal.at - then, kept.unwrap())
        })
        .collect();
    recorded.sort();
    assert_eq!(
        recorded,
        [
            (10 * MINUTE, true),
            (20 * MINUTE, true),
            (25 * MINUTE, true),
            (30 * MINUTE, false),
            (45 * MINUTE, true),
            (HOUR, true),
        ]
    );
    assert_eq!(of("a", &switches), of_a);
    assert_eq!(of("b", &switches), of_b);
}

#[test]
fn a_week_given_back_counts_from_the_request_claude_turned_away_before_it() {
    let (dir, service) = service();
    let home = dir.path().join("claude-home");
    let week = (NOW - 3 * DAY, NOW + 4 * DAY);
    // Fable's week ends with the whole week, the five hours long before.
    let windows = |used: &str, fable: &str| {
        vec![
            window("five_hour", "40", Some(NOW - HOUR), Some(NOW + 4 * HOUR)),
            window("seven_day", used, Some(week.0), Some(week.1)),
            Window {
                used_percent: fable.parse().unwrap(),
                used_decimal: Decimal::from_str_exact(fable).unwrap(),
                ..model_week("weekly_scoped:fable", "Fable", week.0, week.1)
            },
        ]
    };
    /// When a window began and was reset, and what was used within it.
    type Begun = (Option<i64>, Option<i64>, Option<(u64, u64)>);
    let begun = |view: &View| -> Vec<Begun> {
        view.windows
            .iter()
            .map(|w| {
                let usage = w.usage.as_ref().map(|u| (u.requests, u.tokens));
                (w.starts_at, w.restarted_at, usage)
            })
            .collect()
    };
    let switches = Switches(vec![(week.0, "a")]);
    let first = assemble_with(
        &service,
        read("a", NOW, windows("100", "60")),
        None,
        &[],
        Some(&switches),
        &home,
        NOW,
    );
    assert_eq!(
        begun(&first),
        [
            (Some(NOW - HOUR), None, Some((0, 0))),
            (Some(week.0), None, Some((0, 0))),
            (Some(week.0), None, Some((0, 0))),
        ]
    );
    // The week ran out twenty minutes later. Told after it: the five hours
    // under the week's end, and a week that ends another day.
    let turned = NOW + 20 * MINUTE + 755;
    session_file(
        &home,
        "fixture/fixture-session.jsonl",
        NOW + HOUR,
        &[
            used_up("fixture-session", "week", turned, "seven_day", week.1),
            used_up(
                "fixture-session",
                "burst",
                turned + MINUTE,
                "five_hour",
                week.1,
            ),
            used_up(
                "fixture-session",
                "next-week",
                turned + 2 * MINUTE,
                "seven_day",
                week.1 + 7 * DAY,
            ),
        ],
    );
    // A request before the one turned away, one written down the moment it
    // was, and one after the week was given back.
    write(
        &service,
        &[
            session("before", turned - 1000, "claude-sonnet-4-6"),
            session("as-turned-away", turned, "claude-sonnet-4-6"),
            session("after", turned + 1000, "claude-sonnet-4-6"),
        ],
    );
    let reset = assemble_with(
        &service,
        read("a", NOW + HOUR, windows("0", "2")),
        None,
        &[],
        Some(&switches),
        &home,
        NOW + HOUR,
    );
    // Both weeks count from a moment after that request, and only what came
    // after it is the week's use: the five hours, never reset, count all.
    assert_eq!(
        begun(&reset),
        [
            (Some(NOW - HOUR), None, Some((3, 600))),
            (Some(turned + 1), Some(turned + 1), Some((1, 200))),
            (Some(turned + 1), Some(turned + 1), Some((0, 0))),
        ]
    );
    let body: Value = serde_json::from_str(&metadata(&service, "claude_quota:a").unwrap()).unwrap();
    assert_eq!(body["windows"][1]["restartedAt"], json!(turned + 1));
    assert_eq!(body["windows"][2]["restartedAt"], json!(turned + 1));
    // Kept with the read, it is what a later read tells as well.
    let later = assemble_with(
        &service,
        read("a", NOW + 2 * HOUR, windows("3", "2")),
        None,
        &[],
        Some(&switches),
        &home,
        NOW + 2 * HOUR,
    );
    assert_eq!(begun(&later), begun(&reset));

    // Where nothing tells who was signed in when, whose request it was that
    // was turned away cannot be said: the read before is all there is.
    let (_other, unread) = self::service();
    for (at, used) in [(NOW, "100"), (NOW + HOUR, "0")] {
        let view = assemble_with(
            &unread,
            read("a", at, windows(used, "60")),
            None,
            &[],
            None::<&Switches>,
            &home,
            at,
        );
        let reset = (at > NOW).then_some(NOW);
        assert_eq!(view.windows[1].restarted_at, reset);
    }
}

#[test]
fn a_week_given_back_on_a_server_counts_from_the_last_request_turned_away() {
    // As it was seen on a server, which reads the quota only when asked: the
    // read before was nearly an hour ahead of the reset, and a session and
    // its subagent were each turned away for the whole week, a moment apart.
    let then = at("2026-12-13T10:54:58.222Z");
    assert_eq!(then, 1_797_159_298_222);
    let end = 1_797_660_000 * 1000;
    let week = (end - 7 * DAY, end);
    let windows = |used: &str, fable: &str| {
        vec![
            window("seven_day", used, Some(week.0), Some(week.1)),
            Window {
                used_percent: fable.parse().unwrap(),
                used_decimal: Decimal::from_str_exact(fable).unwrap(),
                ..model_week("weekly_scoped:fable", "Fable", week.0, week.1)
            },
        ]
    };
    let (dir, service) = service();
    let home = dir.path().join("claude-home");
    let switches = Switches(vec![(week.0, "a")]);
    let assemble = |live: View, now: i64| {
        assemble_with(&service, live, None, &[], Some(&switches), &home, now)
    };
    assemble(read("a", then, windows("97", "40")), then);
    let read_at = at("2026-12-13T11:50:31Z");
    session_file(
        &home,
        "fixture/fixture-session.jsonl",
        read_at,
        &[used_up(
            "fixture-session",
            "main",
            at("2026-12-13T11:48:56.755Z"),
            "seven_day",
            end,
        )],
    );
    session_file(
        &home,
        "fixture/fixture-session/subagents/agent-fixture.jsonl",
        read_at,
        &[used_up(
            "fixture-session",
            "agent",
            at("2026-12-13T11:48:56.439Z"),
            "seven_day",
            end,
        )],
    );
    let reset = assemble(read("a", read_at, windows("0", "0")), read_at);
    let begun: Vec<_> = reset
        .windows
        .iter()
        .map(|w| (w.id.as_str(), w.starts_at, w.restarted_at))
        .collect();
    let after = Some(1_797_162_536_756);
    assert_eq!(
        begun,
        [
            ("seven_day", after, after),
            ("weekly_scoped:fable", after, after),
        ]
    );
}

#[test]
fn the_session_files_are_read_only_once_a_period_of_the_signed_in_account_fell() {
    let week = (NOW - 3 * DAY, NOW + 4 * DAY);
    let live = |used: &str, at: i64| {
        read(
            "a",
            at,
            vec![window("seven_day", used, Some(week.0), Some(week.1))],
        )
    };
    let kept = Kept {
        snapshot: Some((Snapshot::of(&live("80", NOW)), NOW)),
        anchors: Vec::new(),
    };
    // Less is used than the read kept told: between the two reads.
    let between = Some((NOW, NOW + HOUR));
    assert_eq!(fell(&live("0", NOW + HOUR), None, &kept), between);
    assert_eq!(fell(&live("0", NOW + HOUR), Some("a"), &kept), between);
    // More is, the same read is told again, or nothing was kept.
    assert_eq!(fell(&live("85", NOW + HOUR), None, &kept), None);
    assert_eq!(fell(&live("0", NOW), None, &kept), None);
    assert_eq!(fell(&live("0", NOW + HOUR), None, &Kept::default()), None);
    // Another account is asked for, or the read came to nothing.
    assert_eq!(fell(&live("0", NOW + HOUR), Some("b"), &kept), None);
    assert_eq!(fell(&failed(Some("a"), UNAVAILABLE), None, &kept), None);
    assert_eq!(fell(&failed(None, SIGNED_OUT), None, &kept), None);
}

#[test]
fn a_read_put_together_after_a_later_one_was_kept_leaves_that_one_kept() {
    let (_dir, service) = service();
    let week = (NOW - 3 * DAY, NOW + 4 * DAY);
    let live = |used: &str, at: i64| {
        read(
            "a",
            at,
            vec![window("seven_day", used, Some(week.0), Some(week.1))],
        )
    };
    told(&service, live("80", NOW), None, &[], NOW);
    // The tray and the page read the quota a moment apart, and both set what
    // they read against the read kept before either is kept. The first takes
    // longer to put together, and the later read is kept first.
    let before = service.read(|db| kept(db, "a")).unwrap();
    let first = compose(
        live("0", NOW + HOUR),
        None,
        before.clone(),
        &[],
        &[],
        NOW + HOUR,
    );
    let second = compose(
        live("1", NOW + HOUR + MINUTE),
        None,
        before,
        &[],
        &[],
        NOW + HOUR + MINUTE,
    );
    for composed in [&second, &first] {
        service
            .query(|db| keep(db, "a", composed.snapshot.as_ref(), None))
            .unwrap();
    }
    let now_kept = service.read(|db| kept(db, "a")).unwrap();
    assert_eq!(now_kept.snapshot, second.snapshot);
    assert_eq!(
        metadata(&service, "claude_quota_refreshed:a"),
        Some((NOW + HOUR + MINUTE).to_string())
    );
}
