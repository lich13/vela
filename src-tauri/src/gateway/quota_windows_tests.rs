use super::*;
use serde_json::json;

const FIVE_HOURS: i64 = 18_000;
const WEEK: i64 = 604_800;

fn account(used: i64, start: i64) -> Value {
    json!({"success": true, "data": {
        "billing_preference": "subscription_first",
        "all_subscriptions": [],
        "subscriptions": [
            {"subscription": {
                "plan_id": 2, "status": "active", "amount_total": 0, "amount_used": used,
                "end_time": start + 31 * 86_400, "next_reset_time": 0,
                "quota_limit_usage": [
                    {"key": "weekly", "used": used, "window_start": start, "window_end": start + WEEK},
                    {"key": "custom:18000", "used": used, "window_start": start, "window_end": start + FIVE_HOURS},
                ],
            }},
            {"subscription": {"plan_id": 7, "status": "cancelled", "amount_total": 0}},
        ],
    }})
}
fn plans() -> Value {
    json!({"success": true, "data": [
        {"plan": {"id": 7, "title": "Fixture Max", "quota_limits": []}},
        {"plan": {"id": 2, "title": "Fixture Pro", "quota_limits": [
            {"period": "weekly", "custom_seconds": 0, "amount": 160_000_000},
            {"period": "custom", "custom_seconds": 18_000, "amount": 25_000_000},
        ]}},
    ]})
}
fn view(subscriptions: Vec<Subscription>) -> QuotaView {
    QuotaView {
        state: "ok".into(),
        subscriptions,
        ..QuotaView::empty("fixture", "1")
    }
}

#[test]
fn an_active_subscription_has_its_name_its_windows_and_when_each_starts_over() {
    let read = subscriptions(&account(24_700_000, 1_798_681_779), Some(&plans()));
    let [only] = read.as_slice() else {
        panic!("one is active")
    };
    assert_eq!(only.name.as_deref(), Some("Fixture Pro"));
    assert_eq!(
        only.expires_at.as_deref(),
        Some("2027-01-31T01:49:39+00:00")
    );
    let told: Vec<_> = only
        .plans
        .iter()
        .map(|p| (p.name.as_str(), p.remaining, p.total, p.reset_at.as_deref()))
        .collect();
    assert_eq!(
        told,
        [
            (
                "5 小时",
                Some(300_000.),
                Some(25_000_000.),
                Some("2026-12-31T06:49:39+00:00")
            ),
            (
                "每周",
                Some(135_300_000.),
                Some(160_000_000.),
                Some("2027-01-07T01:49:39+00:00")
            ),
        ]
    );
    let headline = headline(&read).unwrap();
    assert_eq!(headline.name, "Fixture Pro");
    assert_eq!(headline.kind, Some(PlanKind::Subscription));
    assert_eq!(headline.remaining, Some(300_000.));

    // A plan no longer on sale leaves its limits unknown, not spent.
    let unnamed = subscriptions(&account(24_700_000, 1_798_681_779), None);
    assert_eq!(unnamed[0].name, None);
    assert_eq!(unnamed[0].plans[0].remaining, None);
    assert!(super::headline(&unnamed).is_none());
    assert_eq!(view(unnamed).windows(), None);
}

#[test]
fn an_account_is_spent_until_the_window_that_turns_requests_away_starts_over() {
    let start = now() as i64 - 600;
    let read = |used, start| view(subscriptions(&account(used, start), Some(&plans())));
    let ends = (start + FIVE_HOURS) as u64 + BEHIND;
    assert_eq!(
        read(24_700_000, start).windows(),
        Some(Windows::SpentUntil {
            at: ends,
            window: Some(Window::FiveHours)
        })
    );
    // A tenth of it takes most requests yet.
    assert_eq!(read(22_500_000, start).windows(), Some(Windows::Open));
    // That one has started over since.
    assert_eq!(
        read(24_700_000, start - FIVE_HOURS).windows(),
        Some(Windows::Open)
    );
    // Another that still has room takes the request.
    let mut two = read(24_700_000, start);
    two.subscriptions
        .extend(read(1_000_000, start).subscriptions);
    assert_eq!(two.windows(), Some(Windows::Open));
    // With both of its windows spent the longer one is waited for, whether or
    // not the short one is told of as it was before it started over.
    for start in [start, start - FIVE_HOURS] {
        assert_eq!(
            read(160_000_000, start).windows(),
            Some(Windows::SpentUntil {
                at: (start + WEEK) as u64 + BEHIND,
                window: Some(Window::Week)
            })
        );
    }
    // What was read before says nothing of now.
    let mut old = read(24_700_000, start);
    old.state = "error".into();
    assert_eq!(old.windows(), None);
}

#[test]
fn several_subscriptions_are_told_of_by_the_one_with_the_most_left() {
    let of = |used| subscriptions(&account(used, now() as i64 - 600), Some(&plans()));
    let mut both = of(24_700_000);
    both.extend(of(5_000_000));
    assert_eq!(headline(&both).unwrap().remaining, Some(20_000_000.));
    assert!(headline(&[]).is_none());
}

#[test]
fn an_account_charged_to_its_balance_first_says_so() {
    let mut account = account(0, 1);
    assert!(charged_first(&account));
    account["data"]["billing_preference"] = json!("wallet_first");
    assert!(!charged_first(&account));
}
