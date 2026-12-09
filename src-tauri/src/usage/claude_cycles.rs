//! The months of a Claude subscription, counted from when it began. Claude
//! Code records that time and nothing else of the billing, so these are the
//! calendar months since then and no invoice's.
use chrono::{DateTime, Datelike, Months, Utc};
use serde::Serialize;
use serde_json::Value;

/// The most months that are told of.
const LIMIT: usize = 36;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Subscription {
    /// When the subscription under way began.
    pub created_at: i64,
    /// Its months, then those of the subscriptions before it: newest first.
    pub cycles: Vec<Cycle>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Cycle {
    pub start: i64,
    /// The first moment past it.
    pub end: i64,
    /// `now` is within it.
    pub current: bool,
}

/// When the subscription of the account Claude Code recorded began. One
/// said to begin after `now` is none.
pub(super) fn created_at(account: &Value, now: i64) -> Option<i64> {
    let at = DateTime::parse_from_rfc3339(account["subscriptionCreatedAt"].as_str()?)
        .ok()?
        .timestamp_millis();
    (at > 0 && at <= now).then_some(at)
}

/// Takes `at` in among the times an account's subscription was seen to have
/// begun, which are kept in order and each once. Whether that changed them.
pub(super) fn observe(anchors: &mut Vec<i64>, at: i64) -> bool {
    let before = anchors.clone();
    anchors.push(at);
    anchors.sort_unstable();
    anchors.dedup();
    *anchors != before
}

/// Where month `k` of a subscription begins. It is counted from the
/// beginning every time, so that one begun on the 31st is back on the 31st
/// after a shorter month; the time of day stays what it was, in UTC.
fn month(began: DateTime<Utc>, k: u32) -> Option<i64> {
    began
        .checked_add_months(Months::new(k))
        .map(|at| at.timestamp_millis())
}

/// The last month of a subscription that has begun by `last`.
fn month_at(began: DateTime<Utc>, last: i64) -> u32 {
    let Some(at) = DateTime::<Utc>::from_timestamp_millis(last) else {
        return 0;
    };
    let apart = (at.year() - began.year()) * 12 + at.month() as i32 - began.month() as i32;
    // The month of the calendar `last` is in may not have come to the day
    // and time the subscription began at.
    let mut k = u32::try_from(apart).unwrap_or(0);
    while k > 0 && month(began, k).is_none_or(|start| start > last) {
        k -= 1;
    }
    k
}

/// The months of the subscriptions that began at `anchors`, newest first and
/// no more than 36: month `k` of one runs from `k` calendar months after it
/// began to `k + 1` after. A subscription ends where the next one began,
/// which cuts its last month short. Nothing that begins after `now` is
/// told, and `now` decides nothing else but which month is the current one.
pub(super) fn cycles(anchors: &[i64], now: i64) -> Vec<Cycle> {
    let mut began: Vec<i64> = anchors.iter().copied().filter(|at| *at <= now).collect();
    began.sort_unstable();
    began.dedup();
    let mut cycles = Vec::new();
    // Where the subscription after the one at hand began.
    let mut next = None;
    for anchor in began.into_iter().rev() {
        let until = next.replace(anchor);
        let Some(start) = DateTime::<Utc>::from_timestamp_millis(anchor) else {
            continue;
        };
        let mut k = month_at(start, until.map_or(now, |next| next - 1));
        loop {
            if cycles.len() == LIMIT {
                return cycles;
            }
            let (Some(from), Some(to)) = (month(start, k), month(start, k + 1)) else {
                break;
            };
            let to = until.map_or(to, |next| to.min(next));
            cycles.push(Cycle {
                start: from,
                end: to,
                current: from <= now && now < to,
            });
            if k == 0 {
                break;
            }
            k -= 1;
        }
    }
    cycles
}

/// The subscription as a window is told of it, none where it was never seen
/// to begin.
pub(super) fn subscription(anchors: &[i64], now: i64) -> Option<Subscription> {
    let created_at = anchors.iter().copied().filter(|at| *at <= now).max()?;
    Some(Subscription {
        created_at,
        cycles: cycles(anchors, now),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn at(time: &str) -> i64 {
        DateTime::parse_from_rfc3339(time)
            .unwrap()
            .timestamp_millis()
    }
    fn bounds(cycles: &[Cycle]) -> Vec<(i64, i64)> {
        cycles
            .iter()
            .map(|cycle| (cycle.start, cycle.end))
            .collect()
    }

    #[test]
    fn a_month_begun_on_the_31st_ends_with_a_shorter_month_and_comes_back() {
        let began = at("2027-01-31T10:17:05Z");
        let months = cycles(&[began], at("2027-04-02T00:00:00Z"));
        assert_eq!(
            bounds(&months),
            [
                (at("2027-03-31T10:17:05Z"), at("2027-04-30T10:17:05Z")),
                (at("2027-02-28T10:17:05Z"), at("2027-03-31T10:17:05Z")),
                (at("2027-01-31T10:17:05Z"), at("2027-02-28T10:17:05Z")),
            ]
        );
        let current: Vec<_> = months.iter().map(|month| month.current).collect();
        assert_eq!(current, [true, false, false]);
        // February has a 29th in a leap year.
        let leap = cycles(&[at("2028-01-31T10:17:05Z")], at("2028-03-01T00:00:00Z"));
        assert_eq!(
            bounds(&leap),
            [
                (at("2028-02-29T10:17:05Z"), at("2028-03-31T10:17:05Z")),
                (at("2028-01-31T10:17:05Z"), at("2028-02-29T10:17:05Z")),
            ]
        );
    }
    #[test]
    fn the_time_of_day_is_kept_in_utc_whatever_offset_it_was_written_with() {
        let account = json!({"subscriptionCreatedAt": "2026-12-05T10:17:05.250+08:00"});
        let began = created_at(&account, at("2026-12-09T00:00:00Z")).unwrap();
        assert_eq!(began, at("2026-12-05T02:17:05.250Z"));
        let months = cycles(&[began], at("2027-02-10T00:00:00Z"));
        assert_eq!(
            bounds(&months),
            [
                (
                    at("2027-02-05T02:17:05.250Z"),
                    at("2027-03-05T02:17:05.250Z")
                ),
                (
                    at("2027-01-05T02:17:05.250Z"),
                    at("2027-02-05T02:17:05.250Z")
                ),
                (
                    at("2026-12-05T02:17:05.250Z"),
                    at("2027-01-05T02:17:05.250Z")
                ),
            ]
        );
    }
    #[test]
    fn the_moment_a_month_ends_is_in_the_next_one() {
        let began = at("2026-12-05T02:17:05Z");
        let edge = at("2027-01-05T02:17:05Z");
        let before = cycles(&[began], edge - 1);
        assert_eq!(bounds(&before), [(began, edge)]);
        assert!(before[0].current);
        let on = cycles(&[began], edge);
        assert_eq!(
            bounds(&on),
            [(edge, at("2027-02-05T02:17:05Z")), (began, edge)]
        );
        assert_eq!((on[0].current, on[1].current), (true, false));
        // The very moment it began is in its first month.
        let first = cycles(&[began], began);
        assert_eq!(bounds(&first), [(began, edge)]);
        assert!(first[0].current);
    }
    #[test]
    fn the_same_months_are_told_whenever_they_are_asked_for() {
        let began = at("2026-08-31T23:59:59.999Z");
        let early = cycles(&[began], at("2026-12-09T00:00:00Z"));
        let late = cycles(&[began], at("2026-12-20T12:34:56Z"));
        assert_eq!(early, late);
        // A later month adds one in front and leaves the rest what they were.
        let next = cycles(&[began], at("2027-01-01T00:00:00Z"));
        assert_eq!(bounds(&next)[1..], bounds(&early)[..]);
        assert_eq!(early[0].start, at("2026-11-30T23:59:59.999Z"));
        assert_eq!(early[0].end, at("2026-12-31T23:59:59.999Z"));
    }
    #[test]
    fn a_subscription_ends_where_the_next_one_began() {
        let first = at("2026-08-10T08:00:00Z");
        let second = at("2026-10-25T12:00:00Z");
        let months = cycles(&[second, first], at("2026-12-09T00:00:00Z"));
        assert_eq!(
            bounds(&months),
            [
                (at("2026-11-25T12:00:00Z"), at("2026-12-25T12:00:00Z")),
                (second, at("2026-11-25T12:00:00Z")),
                // Cut short: its month would have run to 11/10.
                (at("2026-10-10T08:00:00Z"), second),
                (at("2026-09-10T08:00:00Z"), at("2026-10-10T08:00:00Z")),
                (first, at("2026-09-10T08:00:00Z")),
            ]
        );
        assert_eq!(months.iter().filter(|month| month.current).count(), 1);
        assert!(months[0].current);
        // One that began the moment a month ended leaves no empty month.
        let exact = cycles(
            &[first, at("2026-09-10T08:00:00Z")],
            at("2026-09-20T00:00:00Z"),
        );
        assert_eq!(
            bounds(&exact),
            [
                (at("2026-09-10T08:00:00Z"), at("2026-10-10T08:00:00Z")),
                (first, at("2026-09-10T08:00:00Z")),
            ]
        );
        assert!(exact.iter().all(|month| month.start < month.end));
    }
    #[test]
    fn no_more_than_36_months_are_told_newest_first() {
        let began = at("2020-01-15T00:00:00Z");
        let now = at("2026-12-09T00:00:00Z");
        let months = cycles(&[began], now);
        assert_eq!(months.len(), 36);
        assert_eq!(
            (months[0].start, months[0].end),
            (at("2026-11-15T00:00:00Z"), at("2026-12-15T00:00:00Z"))
        );
        assert!(months[0].current);
        assert_eq!(months[35].start, at("2023-12-15T00:00:00Z"));
        assert!(months.windows(2).all(|pair| pair[0].start == pair[1].end));
        // The limit is of all of them, whichever subscription they are of.
        let two = cycles(&[began, at("2026-10-15T00:00:00Z")], now);
        assert_eq!(two.len(), 36);
        assert_eq!(two[1].start, at("2026-10-15T00:00:00Z"));
        assert_eq!(two[2].end, at("2026-10-15T00:00:00Z"));
    }
    #[test]
    fn a_beginning_yet_to_come_is_none() {
        let now = at("2026-12-09T00:00:00Z");
        let later = at("2027-01-01T00:00:00Z");
        assert!(cycles(&[later], now).is_empty());
        assert_eq!(subscription(&[later], now), None);
        assert_eq!(subscription(&[], now), None);
        // Nor does it end the subscription under way.
        let began = at("2026-11-20T00:00:00Z");
        let told = subscription(&[began, later], now).unwrap();
        assert_eq!(told.created_at, began);
        assert_eq!(bounds(&told.cycles), [(began, at("2026-12-20T00:00:00Z"))]);
        for account in [
            json!({"subscriptionCreatedAt": "2027-01-01T00:00:00Z"}),
            json!({"subscriptionCreatedAt": "soon"}),
            json!({"subscriptionCreatedAt": 1_797_000_000_000_i64}),
            json!({"subscriptionCreatedAt": null}),
            json!({}),
            Value::Null,
        ] {
            assert_eq!(created_at(&account, now), None, "{account}");
        }
    }
    #[test]
    fn a_beginning_seen_again_changes_nothing() {
        let mut anchors = Vec::new();
        assert!(observe(&mut anchors, 300));
        assert!(observe(&mut anchors, 100));
        assert!(!observe(&mut anchors, 300));
        assert!(!observe(&mut anchors, 100));
        assert_eq!(anchors, [100, 300]);
        assert!(observe(&mut anchors, 200));
        assert_eq!(anchors, [100, 200, 300]);
    }
    #[test]
    fn the_subscription_is_told_in_the_names_a_window_reads() {
        let began = at("2026-12-05T02:17:05Z");
        let told = subscription(&[began], at("2026-12-09T00:00:00Z")).unwrap();
        assert_eq!(
            serde_json::to_value(&told).unwrap(),
            json!({"createdAt": began, "cycles": [
                {"start": began, "end": at("2027-01-05T02:17:05Z"), "current": true}
            ]})
        );
    }
}
