//! What an account of New API says of its subscriptions: the windows each
//! has, what is left of them and when each starts over. A provider turned
//! away for want of one rests until it does.
use super::{n, now, plan, string, Plan, PlanKind, QuotaView, Subscription, Value};
use std::collections::HashMap;

/// A window counts as spent with this share of it left: a request is turned
/// away for more than is left, which a long one may well ask for.
const NEARLY_SPENT: f64 = 0.2;

/// Whether the subscriptions of an account take requests again.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::gateway) enum Windows {
    Open,
    /// None does before this moment, in Unix seconds.
    SpentUntil(u64),
}

/// The active subscriptions in `account`, the answer to
/// `/api/subscription/self`, named and limited by their plans in `plans`.
pub(super) fn subscriptions(account: &Value, plans: Option<&Value>) -> Vec<Subscription> {
    let plans: HashMap<i64, &Value> = plans
        .and_then(|plans| plans["data"].as_array())
        .into_iter()
        .flatten()
        .filter_map(|item| Some((item["plan"]["id"].as_i64()?, &item["plan"])))
        .collect();
    active(account)
        .map(|sub| {
            let bought = sub["plan_id"].as_i64().and_then(|id| plans.get(&id));
            let mut windows: Vec<_> = sub["quota_limit_usage"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|window| self::window(window, bought.copied()))
                .collect();
            // The shortest is told of first, whichever the site lists first.
            windows.sort_by_key(|(seconds, _)| *seconds);
            let mut windows: Vec<_> = windows.into_iter().map(|(_, plan)| plan).collect();
            // A total of zero is none at all.
            if let Some(total) = n(sub, "amount_total").filter(|total| *total > 0.) {
                let used = n(sub, "amount_used");
                windows.push(limited(
                    "套餐额度",
                    used,
                    Some(total),
                    sub,
                    "next_reset_time",
                ));
            }
            Subscription {
                name: bought.and_then(|plan| string(plan, "title")),
                status: Some("active".into()),
                expires_at: moment(sub, "end_time"),
                active: Some(true),
                plans: windows,
            }
        })
        .collect()
}
/// Whether any subscription in `account` is active.
pub(super) fn subscribed(account: &Value) -> bool {
    active(account).next().is_some()
}
/// Whether requests are charged to the subscriptions before the balance.
pub(super) fn charged_first(account: &Value) -> bool {
    !account["data"]["billing_preference"]
        .as_str()
        .is_some_and(|preference| preference.starts_with("wallet"))
}
/// The amount to tell of a subscription by: its window with the least left.
pub(super) fn headline(subscriptions: &[Subscription]) -> Option<Plan> {
    let [only] = subscriptions else { return None };
    let tightest = tightest(only)?;
    Some(Plan {
        name: only.name.clone().unwrap_or_else(|| "订阅".into()),
        kind: Some(PlanKind::Subscription),
        ..tightest.clone()
    })
}

fn active(account: &Value) -> impl Iterator<Item = &Value> {
    account["data"]["subscriptions"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|item| &item["subscription"])
        .filter(|sub| sub["status"] == "active")
        .take(32)
}
fn window(window: &Value, bought: Option<&Value>) -> Option<(i64, Plan)> {
    let key = window["key"].as_str()?;
    let limit = bought
        .and_then(|plan| plan["quota_limits"].as_array())
        .into_iter()
        .flatten()
        .find(|limit| match key.strip_prefix("custom:") {
            Some(seconds) => {
                limit["period"] == "custom"
                    && limit["custom_seconds"].as_i64() == seconds.parse().ok()
            }
            None => limit["period"] == key,
        })
        .and_then(|limit| n(limit, "amount"))
        .filter(|amount| *amount > 0.);
    let (start, end) = (
        window["window_start"].as_i64(),
        window["window_end"].as_i64(),
    );
    let seconds = end? - start?;
    let name = match key {
        "daily" => "每日".into(),
        "weekly" => "每周".into(),
        "monthly" => "每月".into(),
        _ if seconds % 86_400 == 0 => format!("{} 天", seconds / 86_400),
        _ if seconds % 3_600 == 0 => format!("{} 小时", seconds / 3_600),
        _ => "用量窗口".into(),
    };
    let used = n(window, "used");
    Some((seconds, limited(&name, used, limit, window, "window_end")))
}
fn limited(name: &str, used: Option<f64>, total: Option<f64>, of: &Value, reset: &str) -> Plan {
    let remaining = total.zip(used).map(|(total, used)| (total - used).max(0.));
    let mut plan = plan(name, remaining, used, total, "额度单位", false);
    plan.reset_at = moment(of, reset);
    plan
}
fn moment(value: &Value, key: &str) -> Option<String> {
    let seconds = value[key].as_i64().filter(|seconds| *seconds > 0)?;
    chrono::DateTime::from_timestamp(seconds, 0).map(|at| at.to_rfc3339())
}
/// The window a request is turned away by first: every one is charged the
/// same amount.
fn tightest(subscription: &Subscription) -> Option<&Plan> {
    subscription
        .plans
        .iter()
        .filter_map(|plan| Some((plan.remaining?, plan)))
        .min_by(|(a, _), (b, _)| a.total_cmp(b))
        .map(|(_, plan)| plan)
}

impl QuotaView {
    /// None where the quota was not read just now or tells of no window.
    pub(in crate::gateway) fn windows(&self) -> Option<Windows> {
        if self.state != "ok" {
            return None;
        }
        let mut until = None;
        for subscription in self.subscriptions.iter().filter(|s| s.active == Some(true)) {
            let Some(plan) = tightest(subscription) else {
                continue;
            };
            let Some(resets) = plan.reset_at.as_deref().and_then(|at| {
                let at = chrono::DateTime::parse_from_rfc3339(at).ok()?;
                u64::try_from(at.timestamp()).ok()
            }) else {
                continue;
            };
            let spent = plan.remaining? <= plan.total? * NEARLY_SPENT;
            if !spent || resets <= now() {
                return Some(Windows::Open);
            }
            until = Some(until.map_or(resets, |until: u64| until.min(resets)));
        }
        until.map(Windows::SpentUntil)
    }
}

#[cfg(test)]
#[path = "quota_windows_tests.rs"]
mod tests;
