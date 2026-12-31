//! What was used over time, split by model, provider, client or key.
use super::{
    model::{decimal, Filter, Totals, OWN_ENTRY_KEY, UNKNOWN_MODEL},
    query,
    store::db,
};
use crate::storage::Result;
use chrono::{Datelike, Days, Months, NaiveDate, TimeZone};
use rusqlite::{types::Value, Connection};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

const HOUR: i64 = 3_600_000;
const DAY: i64 = 24 * HOUR;
/// How many series are told apart.
const SERIES: usize = 100;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Split {
    Model,
    Provider,
    Client,
    EntryKey,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Unit {
    Hour,
    Day,
    Month,
}
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Series {
    /// A model, a provider's or client's id, or a key's (`OWN_ENTRY_KEY` for
    /// the client's own). Empty for the ones past the first hundred, summed.
    pub id: String,
    pub totals: Totals,
    /// Slot, cost in dollars, tokens and requests, of the slots with any.
    pub points: Vec<(usize, String, u64, u64)>,
}
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Trend {
    pub unit: Unit,
    /// Where each slot begins; the last one ends at `end`.
    pub slots: Vec<i64>,
    pub end: i64,
    pub totals: Totals,
    /// The costliest first.
    pub series: Vec<Series>,
    /// The same filter over the time before (`earlier`). None where the
    /// filter has no beginning, or nothing is known of then.
    pub previous: Option<Totals>,
    /// From when to when `previous` is of. An older Vela tells nothing of it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub previous_span: Option<(i64, i64)>,
    pub detail_since: i64,
    /// Requests that are counted but no longer kept one by one: no hour has
    /// them.
    pub archived: u64,
}

/// The unit a time from `start` to `end` is looked at by, and where each slot
/// of it begins by the clock of this machine. A day or a month is as long as
/// that clock has it, whatever it is set forward or back by.
fn slots(start: i64, end: i64) -> (Unit, Vec<i64>) {
    let date = |at: i64| {
        chrono::Local
            .timestamp_millis_opt(at)
            .single()
            .map_or(NaiveDate::MIN, |t| t.date_naive())
    };
    let begin = |date: NaiveDate| query::local_day_start(date).map(|t| t.timestamp_millis());
    let long = end.saturating_sub(start);
    if long <= 48 * HOUR {
        let first = query::bucket(start, HOUR);
        return (
            Unit::Hour,
            (0..)
                .map(|n| first + n * HOUR)
                .take_while(|at| *at <= end)
                .collect(),
        );
    }
    let (unit, first) = if long <= 124 * DAY {
        (Unit::Day, date(start))
    } else {
        let date = date(start);
        (Unit::Month, date.with_day(1).unwrap_or(date))
    };
    let next = |date: &NaiveDate| match unit {
        Unit::Month => date.checked_add_months(Months::new(1)),
        _ => date.succ_opt(),
    };
    let starts = std::iter::successors(Some(first), next)
        .map_while(begin)
        .take_while(|at| *at <= end)
        .collect();
    (unit, starts)
}

/// The time what `f` counts up to `end` is told beside: the same hours of the
/// day before where that is a day at most, as a day still under way is not to
/// be told beside the night before it; and else as long a time right before.
/// None where `f` has no beginning.
pub(super) fn earlier(f: &Filter, end: i64) -> Option<(i64, i64)> {
    let start = f.start.filter(|start| *start > 0)?.min(end);
    // As the clock of this machine has it, which may be set forward or back
    // in between.
    let day_before = |at: i64| {
        chrono::Local
            .timestamp_millis_opt(at)
            .single()
            .and_then(|t| t.checked_sub_days(Days::new(1)))
            .map_or(at - DAY, |t| t.timestamp_millis())
    };
    let before = if day_before(end) <= start {
        // A whole day and the one before share no moment.
        (day_before(start), day_before(end).min(start - 1))
    } else {
        (start - (end - start) - 1, start - 1)
    };
    Some((before.0.max(0), before.1))
}
fn known_before(c: &Connection, start: i64) -> Result<bool> {
    db(c.query_row(
        "SELECT EXISTS(SELECT 1 FROM v12_rows WHERE time<?1) OR EXISTS(SELECT 1 FROM daily WHERE day<?1)",
        [start],
        |r| r.get(0),
    ))
}
/// What `f` counts, and nothing of whose it is.
fn totals(c: &Connection, f: &Filter) -> Result<Totals> {
    let (cte, args) = query::selection(f);
    let sql = format!("{cte} SELECT {} FROM m", query::sums(f));
    db(
        c.query_row(&sql, rusqlite::params_from_iter(args.iter()), |r| {
            query::totals(r, 0)
        }),
    )
}

/// `f` over time, up to `end`.
pub fn trend(
    c: &Connection,
    f: &Filter,
    split: Split,
    end: i64,
    detail_since: i64,
) -> Result<Trend> {
    let (cte, mut args) = query::selection(f);
    let start = match f.start.filter(|start| *start > 0) {
        Some(start) => start,
        None => db(c.query_row(
            &format!("{cte} SELECT min(time) FROM selected"),
            rusqlite::params_from_iter(args.iter()),
            |r| r.get::<_, Option<i64>>(0),
        ))?
        .unwrap_or(end),
    }
    .min(end);
    let (unit, starts) = slots(start, end);
    args.push(Value::Text(
        serde_json::to_string(&starts).unwrap_or_default(),
    ));
    let of = args.len();
    let id = match split {
        Split::Model => format!("coalesce(model,'{UNKNOWN_MODEL}')"),
        Split::Provider => "coalesce(provider,'session')".into(),
        Split::Client => "usage_label(client)".into(),
        Split::EntryKey => format!("coalesce(entry_key,'{OWN_ENTRY_KEY}')"),
    };
    // Each row is counted in the whole, in its series and in its slot of it,
    // as `query::dashboard` counts one in each of its panels. What is only
    // the sum of a day is in no hour of it.
    let slotted = if unit == Unit::Hour { "kind<>1" } else { "1" };
    let sql = format!("{}, panels(panel) AS (VALUES('totals'),('archived'),('series'),('point'))
      SELECT panel,CASE WHEN panel IN ('series','point') THEN {id} ELSE '' END series,CASE WHEN panel='point' AND m.kind IS NOT NULL THEN usage_slot(time,?{of}) ELSE 0 END slot,{}
      FROM panels LEFT JOIN m ON CASE panel WHEN 'archived' THEN kind=1 WHEN 'point' THEN {slotted} ELSE 1 END
      GROUP BY panel,series,slot HAVING panel='totals' OR count(m.kind)>0",
        cte.replace("m AS (", "m AS MATERIALIZED ("),
        query::sums(f));
    let mut statement = db(c.prepare(&sql))?;
    let rows = db(
        statement.query_map(rusqlite::params_from_iter(args.iter()), |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, usize>(2)?,
                query::totals(r, 3)?,
            ))
        }),
    )?;
    let mut whole = Totals::default();
    let mut archived = 0;
    let mut found: BTreeMap<String, (Totals, Points)> = BTreeMap::new();
    for row in rows {
        let (panel, id, slot, sum) = db(row)?;
        match panel.as_str() {
            "totals" => whole = sum,
            "archived" => archived = sum.requests,
            "series" => found.entry(id).or_default().0 = sum,
            _ => found.entry(id).or_default().1.add(slot, &sum),
        }
    }
    let previous_span = match earlier(f, end) {
        Some(span) => known_before(c, span.1 + 1)?.then_some(span),
        None => None,
    };
    let previous = match previous_span {
        Some((start, end)) => Some(totals(
            c,
            &Filter {
                start: Some(start),
                end: Some(end),
                ..f.clone()
            },
        )?),
        None => None,
    };
    Ok(Trend {
        unit,
        slots: starts,
        end,
        totals: whole,
        series: ranked(found),
        previous,
        previous_span,
        detail_since,
        archived,
    })
}

/// What each slot of a series comes to: its cost, tokens and requests.
#[derive(Default)]
struct Points(BTreeMap<usize, (Decimal, u64, u64)>);
impl Points {
    fn add(&mut self, slot: usize, sum: &Totals) {
        let (cost, tokens, requests) = self.0.entry(slot).or_default();
        *cost += decimal(&sum.cost).unwrap_or_default();
        *tokens += sum.tokens.total().unwrap_or(0);
        *requests += sum.requests;
    }
}
/// The series, the costliest first, and the ones past the last told apart as
/// one without a name.
fn ranked(found: BTreeMap<String, (Totals, Points)>) -> Vec<Series> {
    let weight = |sum: &Totals| {
        (
            decimal(&sum.cost).unwrap_or_default(),
            sum.tokens.total().unwrap_or(0),
            sum.requests,
        )
    };
    let mut found: Vec<_> = found.into_iter().collect();
    found.sort_by_cached_key(|(id, (sum, _))| (std::cmp::Reverse(weight(sum)), id.clone()));
    let rest = found.split_off(found.len().min(SERIES));
    if !rest.is_empty() {
        let mut others = (Totals::default(), Points::default());
        for (_, (sum, points)) in rest {
            others.0.add(&sum);
            for (slot, (cost, tokens, requests)) in points.0 {
                let into = others.1 .0.entry(slot).or_default();
                *into = (into.0 + cost, into.1 + tokens, into.2 + requests);
            }
        }
        found.push((String::new(), others));
    }
    found
        .into_iter()
        .map(|(id, (totals, points))| Series {
            id,
            totals,
            points: points
                .0
                .into_iter()
                .map(|(slot, (cost, tokens, requests))| {
                    (slot, cost.normalize().to_string(), tokens, requests)
                })
                .collect(),
        })
        .collect()
}
