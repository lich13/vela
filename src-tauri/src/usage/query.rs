//! Indexed projections for queries. JSON bodies are read only for one detail/page.
use super::{
    model::*,
    store::{Dashboard, Group},
};
use crate::storage::Result;
use chrono::TimeZone;
use rusqlite::{
    functions::{Aggregate, Context, FunctionFlags},
    params,
    types::Value,
    Connection, Row,
};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
const DAY: i64 = 86_400_000;
fn db<T>(value: rusqlite::Result<T>) -> Result<T> {
    value.map_err(|error| database(error, "用量查询失败"))
}
struct DecimalSum;
impl Aggregate<Decimal, String> for DecimalSum {
    fn init(&self, _: &mut Context<'_>) -> rusqlite::Result<Decimal> {
        Ok(Decimal::ZERO)
    }
    fn step(&self, ctx: &mut Context<'_>, total: &mut Decimal) -> rusqlite::Result<()> {
        // Borrow SQLite's text. Aggregating each panel must not allocate one
        // temporary String for every attempt (including the common zero cost).
        if let Some(value) = ctx
            .get_raw(0)
            .as_str()
            .ok()
            .filter(|v| *v != "0")
            .and_then(decimal)
        {
            *total = total
                .checked_add(value)
                .ok_or(rusqlite::Error::InvalidQuery)?;
        }
        Ok(())
    }
    fn finalize(&self, _: &mut Context<'_>, total: Option<Decimal>) -> rusqlite::Result<String> {
        let total = total.unwrap_or_default();
        Ok(if total.is_zero() {
            "0".into()
        } else {
            total.to_string()
        })
    }
}
/// The requests among a group's rows an attempt of which has no price, each
/// counted once: given the request of such a row, none of any other, and how
/// many requests that stands for.
struct UnpricedRequests;
impl Aggregate<(BTreeSet<String>, i64), i64> for UnpricedRequests {
    fn init(&self, _: &mut Context<'_>) -> rusqlite::Result<(BTreeSet<String>, i64)> {
        Ok(Default::default())
    }
    fn step(
        &self,
        ctx: &mut Context<'_>,
        (seen, total): &mut (BTreeSet<String>, i64),
    ) -> rusqlite::Result<()> {
        if let Some(request) = ctx.get::<Option<String>>(0)? {
            if seen.insert(request) {
                *total += ctx.get::<i64>(1)?;
            }
        }
        Ok(())
    }
    fn finalize(
        &self,
        _: &mut Context<'_>,
        found: Option<(BTreeSet<String>, i64)>,
    ) -> rusqlite::Result<i64> {
        Ok(found.map_or(0, |(_, total)| total))
    }
}
/// Whether the attempt of a row consumed what its model is priced by and has
/// no price: one that failed with nothing counted wants none, and neither
/// does a tool's request, a model the user will not have priced, or one that
/// names no model, which nothing could price. `model` is the attempt's, as
/// text.
pub(super) fn unpriced(row: &str, model: &str) -> String {
    format!("(CASE WHEN {row}.unpriced>0 AND {row}.input+{row}.output+coalesce({row}.cache_read,0)+coalesce({row}.cache_write,0)>0 THEN usage_priceable({model}) ELSE 0 END)")
}
#[derive(Debug)]
struct BadList;
impl std::fmt::Display for BadList {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("not a list of times")
    }
}
impl std::error::Error for BadList {}
/// Has `unpriced` ask `prices` which models the user will not have priced.
pub(super) fn ask_prices(c: &Connection, prices: Option<super::pricing::Pricing>) -> Result<()> {
    let known = parking_lot::Mutex::new((String::new(), std::collections::HashMap::new()));
    db(c.create_scalar_function(
        "usage_priceable",
        1,
        FunctionFlags::SQLITE_UTF8,
        move |ctx| {
            let Some(model) = ctx.get::<Option<String>>(0)? else {
                return Ok(false);
            };
            let mut known = known.lock();
            let stamp = prices.as_ref().map(|p| p.stamp()).unwrap_or_default();
            if known.0 != stamp {
                *known = (stamp, Default::default());
            }
            if let Some(priceable) = known.1.get(&model) {
                return Ok(*priceable);
            }
            let priceable = !Operation::ALL
                .iter()
                .any(|op| op.tool() && op.as_str() == model)
                && prices.as_ref().is_none_or(|p| !p.declines(&model));
            known.1.insert(model, priceable);
            Ok(priceable)
        },
    ))
}
pub(super) fn local_day_start(date: chrono::NaiveDate) -> Option<chrono::DateTime<chrono::Local>> {
    for minutes in (0..=180).step_by(15) {
        let Some(naive) = date.and_hms_opt(minutes / 60, minutes % 60, 0) else {
            continue;
        };
        let mapped = chrono::Local.from_local_datetime(&naive);
        if let Some(dt) = mapped.earliest().or_else(|| mapped.latest()) {
            return Some(dt);
        }
    }
    None
}
pub fn bucket(at: i64, step: i64) -> i64 {
    let Some(local) = chrono::Local.timestamp_millis_opt(at).single() else {
        return at.div_euclid(step) * step;
    };
    if step == DAY {
        return local_day_start(local.date_naive())
            .map(|t| t.timestamp_millis())
            .unwrap_or(at);
    }
    let offset = i64::from(local.offset().local_minus_utc()) * 1000;
    (at + offset).div_euclid(step) * step - offset
}
pub fn register(c: &Connection) -> Result<()> {
    super::storage_v12::register(c)?;
    super::storage_v12::register_values(c)?;
    db(c.create_aggregate_function(
        "decimal_sum",
        1,
        FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DETERMINISTIC,
        DecimalSum,
    ))?;
    db(c.create_aggregate_function(
        "unpriced_requests",
        2,
        FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DETERMINISTIC,
        UnpricedRequests,
    ))?;
    ask_prices(c, None)?;
    db(c.create_scalar_function(
        "usage_slot",
        2,
        FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DETERMINISTIC,
        |ctx| {
            // Which of the slots that begin at the times of a JSON list one
            // time is in, the list being the same for all of a query.
            let starts =
                ctx.get_or_create_aux(1, |v| -> std::result::Result<Vec<i64>, BadList> {
                    serde_json::from_str(v.as_str().map_err(|_| BadList)?).map_err(|_| BadList)
                })?;
            let at: i64 = ctx.get(0)?;
            let slot = starts.partition_point(|start| *start <= at);
            Ok(slot.saturating_sub(1) as i64)
        },
    ))?;
    db(
        c.create_scalar_function("usage_day_end", 1, FunctionFlags::SQLITE_UTF8, |ctx| {
            let at: i64 = ctx.get(0)?;
            let next = chrono::Local
                .timestamp_millis_opt(at)
                .single()
                .and_then(|v| v.date_naive().succ_opt())
                .and_then(local_day_start)
                .map(|t| t.timestamp_millis())
                .unwrap_or(at.saturating_add(DAY));
            Ok(next)
        }),
    )
}
pub(super) const RECORD_ROWS: &str = "(SELECT r.rid,usage_text(r.key) id,r.client client_code,r.source source_code,usage_label(r.source) source,r.time,r.effective,r.duplicate,r.archived_duplicate,r.sequence local_sequence,r.session,r.entry,r.compaction,dim.provider provider_id,dim.model model_id,dim.status status,dim.operation op_code FROM v12_records r LEFT JOIN v12_attempt_rows a ON a.owner=r.rid AND a.ordinal=r.last LEFT JOIN v12_session_rows b ON b.owner=r.rid AND b.ordinal=r.last LEFT JOIN v12_dimensions dim ON dim.shape=coalesce(a.shape,b.shape))";
/// Identical expression for daily JSON rollups; live records filter directly on `op_code` and `compaction`.
fn operation_expression(body: &str, root: &str) -> String {
    // Operations of their own come before the compaction a request is
    // flagged with, as they do on live records.
    let own = Operation::ALL[2..]
        .iter()
        .map(|op| format!("'{}'", op.as_str()))
        .collect::<Vec<_>>()
        .join(",");
    format!("CASE WHEN json_extract({body},'{root}.attempts[#-1].operation') IN ({own}) THEN json_extract({body},'{root}.attempts[#-1].operation') WHEN json_extract({body},'{root}.attempts[#-1].operation')='compaction' OR json_extract({body},'{root}.attempts[#-1].compactionKind') IS NOT NULL THEN 'compaction' ELSE 'model' END")
}
pub(super) fn metrics_schema(c: &Connection, table: &str) -> Result<()> {
    db(c.execute_batch(&format!("CREATE TABLE IF NOT EXISTS {table}(
      kind INTEGER NOT NULL,owner TEXT NOT NULL,ordinal INTEGER NOT NULL,
      provider TEXT,model TEXT,requests INTEGER NOT NULL,attempts INTEGER NOT NULL,
      success INTEGER NOT NULL,status_known INTEGER NOT NULL,sessions INTEGER NOT NULL,
      input INTEGER,output INTEGER,cache_read INTEGER,cache_write INTEGER,
      cache_write_5m INTEGER,cache_write_1h INTEGER,image_input INTEGER,image_output INTEGER,audio_input INTEGER,audio_output INTEGER,
      cost TEXT NOT NULL,unpriced INTEGER NOT NULL,duration_ms INTEGER NOT NULL,measured_outputs INTEGER NOT NULL,generation_ms INTEGER NOT NULL,
      first_token_sum_ms INTEGER NOT NULL DEFAULT 0,first_token_samples INTEGER NOT NULL DEFAULT 0,
      cache_read_eligible INTEGER NOT NULL DEFAULT 0,cache_input_eligible INTEGER NOT NULL DEFAULT 0,
      PRIMARY KEY(kind,owner,ordinal)) WITHOUT ROWID;")))
}

/// What a daily rollup projects for one attempt: who served it and the value
/// of every summed column.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Sum {
    pub provider: Option<String>,
    pub model: Option<String>,
    pub totals: Totals,
}

/// The rows of a rollup that stands for `count` requests like `r`. Its stored
/// totals are authoritative for the final attempt; earlier attempts contribute
/// tokens and cost only.
pub(super) fn rows(r: &Record, count: u64, totals: &Totals) -> Vec<Sum> {
    r.attempts
        .iter()
        .enumerate()
        .map(|(i, a)| {
            let final_record = i + 1 == r.attempts.len();
            let known = final_record && r.known_success().is_some();
            let success = final_record && r.known_success() == Some(true);
            let last = |n: u64| if final_record { n } else { 0 };
            let mul = |n: Option<u64>| n.map(|n| n.saturating_mul(count));
            let tokens = &a.tokens;
            let cost = (a
                .price
                .as_ref()
                .and_then(|p| decimal(&p.cost))
                .unwrap_or_default()
                * Decimal::from(count))
            .to_string();
            Sum {
                provider: a.provider.clone(),
                model: a.grouping_model().map(str::to_owned),
                totals: Totals {
                    requests: last(count),
                    attempts: count.saturating_mul(a.repeat_count),
                    success: if success { count } else { 0 },
                    status_known: if known { count } else { 0 },
                    sessions: if r.source != "proxy" { last(count) } else { 0 },
                    tokens: Tokens {
                        input: mul(tokens.input),
                        output: mul(tokens.output),
                        cache_read: mul(tokens.cache_read),
                        cache_write: mul(tokens.cache_write),
                        cache_write_5m: mul(tokens.cache_write_5m),
                        cache_write_1h: mul(tokens.cache_write_1h),
                        image_input: mul(tokens.image_input),
                        image_output: mul(tokens.image_output),
                        audio_input: mul(tokens.audio_input),
                        audio_output: mul(tokens.audio_output),
                        ..Tokens::default()
                    },
                    cost,
                    unpriced: count.saturating_mul(a.unpriced_count()),
                    duration_ms: last(totals.duration_ms),
                    measured_outputs: last(totals.measured_outputs),
                    generation_ms: last(totals.generation_ms),
                    first_token_sum_ms: last(totals.first_token_sum_ms),
                    first_token_samples: last(totals.first_token_samples),
                    cache_read_eligible: last(totals.cache_read_eligible),
                    cache_input_eligible: last(totals.cache_input_eligible),
                },
            }
        })
        .collect()
}

/// Replaces what the rollup `owner` projects: one row for each attempt.
pub(super) fn write(c: &Connection, owner: &str, rows: &[Sum]) -> Result<()> {
    let kind = 1i64;
    let table = "usage_daily_metrics";
    db(c.execute(
        &format!("DELETE FROM {table} WHERE kind=?1 AND owner=?2"),
        params![kind, owner],
    ))?;
    let mut stmt=db(c.prepare_cached(&format!("INSERT INTO {table} VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19,?20,?21,?22,?23,?24,?25,?26,?27,?28,?29)")))?;
    for (i, row) in rows.iter().enumerate() {
        let t = &row.totals;
        let int = |n: Option<u64>| n.map(|n| n.min(i64::MAX as u64) as i64);
        db(stmt.execute(params![
            kind,
            owner,
            i as i64,
            row.provider,
            row.model,
            t.requests,
            t.attempts,
            t.success,
            t.status_known,
            t.sessions,
            int(t.tokens.input),
            int(t.tokens.output),
            int(t.tokens.cache_read),
            int(t.tokens.cache_write),
            int(t.tokens.cache_write_5m),
            int(t.tokens.cache_write_1h),
            int(t.tokens.image_input),
            int(t.tokens.image_output),
            int(t.tokens.audio_input),
            int(t.tokens.audio_output),
            t.cost,
            t.unpriced,
            t.duration_ms,
            t.measured_outputs,
            t.generation_ms,
            t.first_token_sum_ms,
            t.first_token_samples,
            t.cache_read_eligible,
            t.cache_input_eligible
        ]))?;
    }
    Ok(())
}

/// Project one daily rollup of `count` requests like its example.
pub fn project(c: &Connection, owner: &str, r: &Record, count: u64, totals: &Totals) -> Result<()> {
    write(c, owner, &rows(r, count, totals))
}

/// What the rollup `owner` projects now, in the order of its attempts; nothing
/// unless its rows are numbered from zero without a gap.
pub(super) fn projected(c: &Connection, owner: &str) -> Result<Vec<Sum>> {
    let mut stmt = db(c.prepare_cached(
        "SELECT ordinal,provider,model,requests,attempts,success,status_known,sessions,input,output,cache_read,cache_write,cache_write_5m,cache_write_1h,image_input,image_output,audio_input,audio_output,cost,unpriced,duration_ms,measured_outputs,generation_ms,first_token_sum_ms,first_token_samples,cache_read_eligible,cache_input_eligible FROM usage_daily_metrics WHERE kind=1 AND owner=?1 ORDER BY ordinal",
    ))?;
    let rows = db(stmt.query_map([owner], |r| {
        Ok((
            r.get::<_, i64>(0)?,
            Sum {
                provider: r.get(1)?,
                model: r.get(2)?,
                totals: totals(r, 3)?,
            },
        ))
    }))?;
    let mut sums = Vec::new();
    for row in rows {
        let (ordinal, sum) = db(row)?;
        if ordinal != sums.len() as i64 {
            return Ok(Vec::new());
        }
        sums.push(sum);
    }
    Ok(sums)
}

fn gateway_kind(alias: &str) -> String {
    format!("CASE WHEN EXISTS(SELECT 1 FROM v12_original o WHERE o.owner={alias}.rid AND o.metrics_changed) THEN 2 ELSE 0 END")
}
/// Which metrics of a record `r` those of `f` are.
fn metric_kind(f: &Filter) -> String {
    if f.source.as_deref() == Some("proxy") {
        gateway_kind("r")
    } else {
        "0".into()
    }
}
pub fn eligible(f: &Filter, alias: &str, review: bool) -> String {
    let effective = if review {
        format!("{alias}.effective IN (1,2)")
    } else {
        format!("{alias}.effective=1")
    };
    if f.source.as_deref() == Some("sessions") {
        return format!("{alias}.source_code NOT IN (0,3) AND ({effective} OR ({alias}.effective=0 AND (({alias}.duplicate IS NOT NULL AND EXISTS(SELECT 1 FROM v12_rows target WHERE target.rid={alias}.duplicate AND target.source=0) AND NOT EXISTS(SELECT 1 FROM v12_rows peer WHERE peer.source<>0 AND peer.duplicate={alias}.duplicate AND (peer.time<{alias}.time OR (peer.time={alias}.time AND usage_text(peer.key)<{alias}.id)))) OR ({alias}.duplicate IS NULL AND {alias}.archived_duplicate IS NOT NULL AND EXISTS(SELECT 1 FROM receipts target WHERE target.id=usage_key({alias}.archived_duplicate) AND target.source='proxy') AND NOT EXISTS(SELECT 1 FROM v12_rows peer WHERE peer.source<>0 AND peer.archived_duplicate={alias}.archived_duplicate AND (peer.time<{alias}.time OR (peer.time={alias}.time AND usage_text(peer.key)<{alias}.id)))))))");
    }
    match f.source.as_deref() {
        Some("proxy") => format!("{effective} AND {alias}.source_code=0"),
        Some("grok_sessions") => format!("{effective} AND {alias}.source_code=3"),
        _ => format!("{effective} AND {alias}.source_code<>3"),
    }
}
/// An attempt of the request `{alias}` that was the provider's and the
/// model's of `f`, as far as it names them.
fn any_attempt_of(f: &Filter, alias: &str, args: &mut Vec<Value>) -> Option<String> {
    let mut terms = Vec::new();
    for (column, value) in [("provider", &f.provider), ("model", &f.model)] {
        let Some(value) = value.as_ref().filter(|v| !v.is_empty()) else {
            continue;
        };
        let Ok(blob) = super::storage_v12::dictionary_blob(&serde_json::json!(value)) else {
            return Some("0=1".into());
        };
        let known =
            "(SELECT id FROM v12_dictionary WHERE usage_hint(value)=usage_hint(?) AND value=?)";
        terms.push(if column == "provider" && value == "session" {
            format!("(d.provider IS NULL OR d.provider={known})")
        } else {
            format!("d.{column}={known}")
        });
        args.extend([Value::Blob(blob.clone()), Value::Blob(blob)]);
    }
    if terms.is_empty() {
        return None;
    }
    // Whichever table keeps the attempts of its source.
    Some(format!(
        "EXISTS(SELECT 1 FROM (SELECT shape FROM v12_attempt_rows WHERE owner={alias}.rid UNION ALL SELECT shape FROM v12_session_rows WHERE owner={alias}.rid) a JOIN v12_dimensions d ON d.shape=a.shape WHERE {})",
        terms.join(" AND ")
    ))
}
/// What `f` asks of a record `{alias}`, a row of a list where `list` says so:
/// a list goes by the status as well, and by any attempt where that is asked.
pub fn conditions(f: &Filter, alias: &str, list: bool) -> (String, Vec<Value>) {
    let any_attempt = list && f.any_attempt;
    let mut terms = vec![format!("{alias}.time>=?"), format!("{alias}.time<=?")];
    let mut args = vec![
        Value::Integer(f.start.unwrap_or(0)),
        Value::Integer(f.end.unwrap_or(i64::MAX)),
    ];
    for (column, value) in [
        ("client", &f.client),
        ("provider", &f.provider),
        ("model", &f.model),
    ] {
        if let Some(value) = value.as_ref().filter(|v| !v.is_empty()) {
            if column == "client" {
                if let Some(keys) = f.linked.as_ref().filter(|_| value == "pi") {
                    terms.push(format!("({alias}.client_code=usage_label(?) OR {alias}.source_code=0 AND {alias}.entry IN (SELECT usage_key(value) FROM json_each(?)))"));
                    args.push(Value::Text(value.clone()));
                    args.push(Value::Text(keys.clone()));
                } else {
                    terms.push(format!("{alias}.client_code=usage_label(?)"));
                    args.push(Value::Text(value.clone()));
                }
            } else if any_attempt {
                // Told by `any_attempt_of`.
            } else if column == "provider" && value == "session" {
                if let Ok(blob) = super::storage_v12::dictionary_blob(&serde_json::json!("session"))
                {
                    terms.push(format!(
                        "({alias}.provider_id IS NULL OR {alias}.provider_id=(SELECT id FROM v12_dictionary WHERE usage_hint(value)=usage_hint(?) AND value=?))"
                    ));
                    args.push(Value::Blob(blob.clone()));
                    args.push(Value::Blob(blob));
                } else {
                    terms.push(format!("{alias}.provider_id IS NULL"));
                }
            } else if column == "model" && f.source.as_deref() == Some("proxy") {
                terms.push(format!("EXISTS(SELECT 1 FROM usage_metrics original WHERE original.kind=({}) AND original.owner={alias}.rid AND original.requests>0 AND original.model=?)", gateway_kind(alias)));
                args.push(Value::Text(value.clone()));
            } else if column == "model" && grok_model_filter(f).is_some() {
                terms.push(format!("EXISTS(SELECT 1 FROM usage_metrics native WHERE native.kind=0 AND native.owner={alias}.rid AND native.model=?)"));
                args.push(Value::Text(value.clone()));
            } else {
                let id_col = if column == "provider" {
                    "provider_id"
                } else {
                    "model_id"
                };
                if let Ok(blob) = super::storage_v12::dictionary_blob(&serde_json::json!(value)) {
                    terms.push(format!(
                        "{alias}.{id_col}=(SELECT id FROM v12_dictionary WHERE usage_hint(value)=usage_hint(?) AND value=?)"
                    ));
                    args.push(Value::Blob(blob.clone()));
                    args.push(Value::Blob(blob));
                } else {
                    terms.push("0=1".into());
                }
            }
        }
    }
    if any_attempt {
        terms.extend(any_attempt_of(f, alias, &mut args));
    }
    // A request that came in with the client's own key keeps none.
    match f.entry_key.as_deref().filter(|v| !v.is_empty()) {
        Some(OWN_ENTRY_KEY) => terms.push(format!("{alias}.entry IS NULL")),
        Some(id) => {
            terms.push(format!("{alias}.entry=usage_key(?)"));
            args.push(Value::Text(id.into()));
        }
        None => (),
    }
    if let Some(session_id) = f.session_id.as_deref().filter(|v| !v.is_empty()) {
        terms.push(format!("{alias}.session=usage_key(?)"));
        args.push(Value::Text(session_id.into()));
    }
    if let Some(operation) = f.operation.as_deref().filter(|v| !v.is_empty()) {
        terms.push(format!(
            "({})=?",
            Operation::sql_name(
                &format!("{alias}.op_code"),
                Some(&format!("{alias}.compaction"))
            )
        ));
        args.push(Value::Text(operation.into()));
    }
    if list {
        match f.status.as_deref() {
            Some("none") => terms.push(format!("{alias}.status IS NULL")),
            Some("2xx") => terms.push(format!("{alias}.status BETWEEN 200 AND 299")),
            Some("4xx") => terms.push(format!("{alias}.status BETWEEN 400 AND 499")),
            Some("5xx") => terms.push(format!("{alias}.status BETWEEN 500 AND 599")),
            Some(v) if !v.is_empty() => {
                terms.push(format!("{alias}.status=?"));
                args.push(Value::Integer(v.parse().unwrap_or(-1)));
            }
            _ => (),
        }
    }
    (terms.join(" AND "), args)
}
/// What a group of the rows of `m` sums up to, as `totals` reads it. Costs and
/// tokens are counted where they arose, a request where it ended, and one
/// without a price once wherever any of its attempts is without.
pub(super) fn sums(f: &Filter) -> String {
    let requests = if grok_model_filter(f).is_some() {
        "matched_rounds"
    } else {
        "requests"
    };
    let sessions = if requests == "requests" {
        "sessions"
    } else {
        requests
    };
    let without = unpriced("m", "m.model");
    format!("coalesce(sum({requests}),0),coalesce(sum(attempts),0),coalesce(sum(success),0),coalesce(sum(status_known),0),coalesce(sum({sessions}),0),sum(input),sum(output),sum(cache_read),sum(cache_write),sum(cache_write_5m),sum(cache_write_1h),sum(image_input),sum(image_output),sum(audio_input),sum(audio_output),decimal_sum(cost),
      unpriced_requests(CASE WHEN {without} AND source<>'grok' THEN kind||':'||owner END,CASE WHEN m.unpriced>0 AND kind=1 THEN (SELECT max(d.requests) FROM usage_daily_metrics d WHERE d.kind=1 AND d.owner=m.owner) ELSE 1 END),
      coalesce(sum(duration_ms),0),
      coalesce(sum(CASE WHEN kind=1 THEN measured_outputs WHEN requests>0 AND output>0 AND generation_ms>0 THEN output ELSE 0 END),0),coalesce(sum(generation_ms),0),coalesce(sum(first_token_sum_ms),0),coalesce(sum(first_token_samples),0),coalesce(sum(cache_read_eligible),0),coalesce(sum(cache_input_eligible),0)")
}
pub(super) fn totals(row: &Row<'_>, i: usize) -> rusqlite::Result<Totals> {
    Ok(Totals {
        requests: row.get(i)?,
        attempts: row.get(i + 1)?,
        success: row.get(i + 2)?,
        status_known: row.get(i + 3)?,
        sessions: row.get(i + 4)?,
        tokens: Tokens {
            inclusive_input: None,
            reasoning: None,
            image_cache_read: None,
            input: row.get(i + 5)?,
            output: row.get(i + 6)?,
            cache_read: row.get(i + 7)?,
            cache_write: row.get(i + 8)?,
            cache_write_5m: row.get(i + 9)?,
            cache_write_1h: row.get(i + 10)?,
            image_input: row.get(i + 11)?,
            image_output: row.get(i + 12)?,
            audio_input: row.get(i + 13)?,
            audio_output: row.get(i + 14)?,
        },
        cost: row.get(i + 15)?,
        unpriced: row.get(i + 16)?,
        duration_ms: row.get(i + 17)?,
        measured_outputs: row.get(i + 18)?,
        generation_ms: row.get(i + 19)?,
        first_token_sum_ms: row.get(i + 20)?,
        first_token_samples: row.get(i + 21)?,
        cache_read_eligible: row.get(i + 22)?,
        cache_input_eligible: row.get(i + 23)?,
    })
}
/// The metrics of the owners in `selected`, with these of its columns. Each
/// part of them is read by the owners selected, which is what joining the view
/// did; the view itself would be made whole first. A CROSS JOIN keeps the
/// owners outside, as SQLite would otherwise read a part through and look each
/// of its rows up among them.
fn metrics_of_selected(columns: &str) -> String {
    super::storage_v12::metric_parts()
        .iter()
        .map(|part| format!("SELECT {columns},x.* FROM selected s CROSS JOIN ({part}) x ON x.kind=s.kind AND x.owner=s.owner"))
        .collect::<Vec<_>>()
        .join(" UNION ALL ")
}
/// What the requests a list of `f` is of cost, each with all its attempts,
/// and how many of them have no price.
pub(super) fn listed_cost(c: &Connection, f: &Filter) -> Result<(String, u64)> {
    let (condition, args) = conditions(f, "r", true);
    let eligible = eligible(f, "r", false);
    let kind = metric_kind(f);
    let joined = metrics_of_selected("s.source");
    let without = unpriced("m", "m.model");
    let sql = format!(
        "WITH selected AS (SELECT {kind} kind,r.rid owner,r.source FROM {RECORD_ROWS} r WHERE {eligible} AND {condition}), m AS ({joined})
         SELECT decimal_sum(cost),unpriced_requests(CASE WHEN {without} AND source<>'grok' THEN owner||'' END,1) FROM m"
    );
    db(
        c.query_row(&sql, rusqlite::params_from_iter(args.iter()), |r| {
            Ok((r.get(0)?, r.get(1)?))
        }),
    )
}
/// The attempts `f` counts, and the rollups', as `m`. `Totals` are its `sums`.
pub(super) fn selection(f: &Filter) -> (String, Vec<Value>) {
    let (condition, mut args) = conditions(f, "r", false);
    let end_bound = f.end.unwrap_or_else(now).saturating_add(1);
    let mut daily = vec![
        "d.day>=?".to_string(),
        "d.day<=?".to_string(),
        "usage_day_end(d.day)<=?".to_string(),
    ];
    args.push(Value::Integer(f.start.unwrap_or(0)));
    args.push(Value::Integer(end_bound));
    args.push(Value::Integer(end_bound));
    for (key, value) in [
        ("client", &f.client),
        ("provider", &f.provider),
        ("model", &f.model),
    ] {
        if let Some(v) = value.as_ref().filter(|v| !v.is_empty()) {
            if let Some(keys) = f.linked.as_ref().filter(|_| key == "client" && v == "pi") {
                daily.push("(json_extract(d.body,'$.client')=? OR json_extract(d.body,'$.source')='proxy' AND json_extract(d.body,'$.entryKey') IN (SELECT value FROM json_each(?)))".into());
                args.push(Value::Text(v.clone()));
                args.push(Value::Text(keys.clone()));
            } else if key == "provider" && v == "session" {
                daily
                    .push("coalesce(json_extract(d.body,'$.provider'),'session')='session'".into());
            } else if key == "model" && grok_model_filter(f).is_some() {
                daily.push("EXISTS(SELECT 1 FROM usage_metrics native WHERE native.kind=1 AND native.owner=d.id AND native.model=?)".into());
                args.push(Value::Text(v.clone()));
            } else {
                daily.push(format!("json_extract(d.body,'$.{key}')=?"));
                args.push(Value::Text(v.clone()));
            }
        }
    }
    match f.entry_key.as_deref().filter(|v| !v.is_empty()) {
        Some(OWN_ENTRY_KEY) => daily.push("json_extract(d.body,'$.entryKey') IS NULL".into()),
        Some(id) => {
            daily.push("json_extract(d.body,'$.entryKey')=?".into());
            args.push(Value::Text(id.into()));
        }
        None => (),
    }
    if f.session_id.as_deref().is_some_and(|v| !v.is_empty()) {
        daily.push("0=1".into());
    }
    if let Some(operation) = f.operation.as_deref().filter(|v| !v.is_empty()) {
        daily.push(format!("{}=?", operation_expression("d.body", "$.example")));
        args.push(Value::Text(operation.into()));
    }
    let eligible = eligible(f, "r", false);
    let kind = metric_kind(f);
    daily.push("coalesce(json_extract(d.body,'$.scope'),'all')=?".into());
    args.push(Value::Text(
        f.source
            .as_deref()
            .filter(|s| matches!(*s, "proxy" | "sessions" | "grok_sessions"))
            .unwrap_or("all")
            .into(),
    ));
    // A native prompt can contain several models. Select the complete prompt
    // for logs, but aggregate only the requested model's counters. Its round
    // count comes from the prompt, independently of the final model's ordinal.
    let (round_count, subset) = if let Some(model) = grok_model_filter(f) {
        args.push(Value::Text(model.into()));
        (
            ",max(x.requests) OVER (PARTITION BY x.kind,x.owner) matched_rounds",
            " WHERE model=?",
        )
    } else {
        ("", "")
    };
    let joined = metrics_of_selected("s.time,s.source,s.client,s.entry_key");
    // The key goes along as text, so that one key's records and rollups make
    // one group.
    let cte=format!("WITH selected AS (SELECT {kind} kind,usage_text(r.entry) entry_key,r.rid owner,r.time,r.source,r.client_code client FROM {RECORD_ROWS} r WHERE {eligible} AND {condition} UNION ALL SELECT 1,json_extract(d.body,'$.entryKey'),d.id,d.day,json_extract(d.body,'$.source'),usage_label(json_extract(d.body,'$.client')) FROM daily d WHERE {}), joined AS ({joined}), m AS (SELECT * FROM (SELECT x.*{round_count} FROM joined x){subset}) ",daily.join(" AND "));
    (cte, args)
}
fn grok_model_filter(f: &Filter) -> Option<&str> {
    (f.source.as_deref() == Some("grok_sessions"))
        .then(|| f.model.as_deref().filter(|model| !model.is_empty()))
        .flatten()
}
pub fn dashboard(c: &Connection, f: &Filter, detail_since: i64) -> Result<Dashboard> {
    // Every key is listed whichever one is chosen, so that the choice does not
    // remove the others. The selection is therefore of all of them, and each
    // other aggregate narrows it to the chosen one.
    let (cte, mut args) = selection(&Filter {
        entry_key: None,
        ..f.clone()
    });
    let chosen = match f.entry_key.as_deref().filter(|v| !v.is_empty()) {
        Some(OWN_ENTRY_KEY) => "entry_key IS NULL".to_owned(),
        Some(id) => {
            // Numbered after the selection's own, and so bound once for all.
            args.push(Value::Text(id.into()));
            format!("entry_key=?{}", args.len())
        }
        None => "1".to_owned(),
    };
    // Each panel reads the same narrow materialized projection, rather than
    // repeating the indexed record/attempt join for every panel.
    let cte = cte.replace("m AS (", "m AS MATERIALIZED (");
    let sum = sums(f);
    // `m` is named once, and each of its rows is counted in every panel it
    // belongs to: SQLite copies a common table into each place that names it,
    // and five copies of all `m` is made of are more than it takes. The
    // totals are there even where nothing is, as a sum of nothing; a group
    // is there only where something is. A key's group counts what the
    // totals count, so the groups add up to them.
    let sql=format!("{cte}, panels(panel) AS (VALUES('totals'),('provider'),('model'),('source'),('key'))
      SELECT panel,CASE panel WHEN 'provider' THEN coalesce(provider,'session') WHEN 'model' THEN coalesce(model,'{UNKNOWN_MODEL}') WHEN 'source' THEN source WHEN 'key' THEN coalesce(entry_key,'{OWN_ENTRY_KEY}') ELSE '' END panel_group,{sum}
      FROM panels LEFT JOIN m ON panel='key' OR {chosen}
      GROUP BY panel,panel_group HAVING panel='totals' OR count(m.kind)>0");
    let mut stmt = db(c.prepare(&sql))?;
    let rows = db(
        stmt.query_map(rusqlite::params_from_iter(args.iter()), |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                totals(r, 2)?,
            ))
        }),
    )?;
    let mut total = Totals::default();
    let mut providers = Vec::new();
    let mut models = Vec::new();
    let mut entry_keys = Vec::new();
    let mut sources = BTreeMap::new();
    for row in rows {
        let (kind, id, value) = db(row)?;
        match kind.as_str() {
            "totals" => total = value,
            "provider" => providers.push(Group { id, totals: value }),
            "model" => models.push(Group { id, totals: value }),
            "key" => entry_keys.push(Group { id, totals: value }),
            "source" => {
                sources.insert(id, value.requests);
            }
            _ => return Err(failure("用量分组无效")),
        }
    }
    let order = |a: &Group, b: &Group| {
        b.totals
            .requests
            .cmp(&a.totals.requests)
            .then_with(|| a.id.cmp(&b.id))
    };
    providers.sort_by(order);
    models.sort_by(order);
    entry_keys.sort_by(order);
    Ok(Dashboard {
        totals: total,
        providers,
        models,
        entry_keys,
        detail_since,
        sources,
    })
}

pub fn calculator_totals(c: &Connection, filter: &Filter) -> Result<Totals> {
    // Attribute billed attempts to their actual supplier, even when a later
    // supplier completed the request. The normal dashboard selects final owners.
    let scope = Filter {
        provider: None,
        model: None,
        source: Some("proxy".into()),
        ..filter.clone()
    };
    let (cte, mut args) = selection(&scope);
    let mut conditions = Vec::new();
    for (field, value) in [("provider", &filter.provider), ("model", &filter.model)] {
        if let Some(value) = value.as_ref().filter(|v| !v.is_empty()) {
            conditions.push(format!("{field}=?"));
            args.push(Value::Text(value.clone()));
        }
    }
    let restriction = if conditions.is_empty() {
        String::new()
    } else {
        format!(" WHERE {}", conditions.join(" AND "))
    };
    let sum = sums(&scope);
    let sql = format!("{cte} SELECT {sum} FROM m{restriction}");
    db(
        c.query_row(&sql, rusqlite::params_from_iter(args.iter()), |row| {
            totals(row, 0)
        }),
    )
}

pub fn calculator_models(c: &Connection, client: &str) -> Result<Vec<String>> {
    let scope = Filter {
        client: (!client.is_empty()).then(|| client.into()),
        ..Filter::default()
    };
    let (cte, args) = selection(&scope);
    let sql = format!(
        "{cte} SELECT model, coalesce(sum(attempts), 0) AS n FROM m
         WHERE model IS NOT NULL AND model <> '' AND model <> '{UNKNOWN_MODEL}' AND model NOT IN ({})
         GROUP BY model ORDER BY n DESC, model ASC",
        Operation::sql_tools()
    );
    let mut stmt = db(c.prepare(&sql))?;
    let rows = db(
        stmt.query_map(rusqlite::params_from_iter(args.iter()), |row| {
            row.get::<_, String>(0)
        }),
    )?;
    rows.map(db).collect()
}

/// The models anything was used as.
pub(super) fn used_models(c: &Connection) -> Result<BTreeSet<String>> {
    let mut stmt = db(c.prepare(&format!(
        "SELECT usage_value(value) FROM v12_dictionary WHERE id IN (SELECT model FROM v12_dimensions)
         UNION SELECT model FROM usage_daily_metrics WHERE model IS NOT NULL
         EXCEPT SELECT value FROM json_each(json_array({},'','{UNKNOWN_MODEL}'))",
        Operation::sql_tools()
    )))?;
    let rows = db(stmt.query_map([], |r| r.get(0)))?;
    db(rows.collect())
}

pub fn overview_key(c: &Connection, f: &Filter) -> Result<String> {
    let mut f = f.clone();
    f.status = None;
    f.page = 0;
    f.sort = None;
    f.any_attempt = false;
    // Advancing a live end time beyond the latest stored data does not change
    // its result. Real writes (including dedup/compaction) change data_version.
    if let Some(end) = f.end {
        let latest: i64 = db(
            c.query_row("SELECT coalesce(max(time),0) FROM v12_rows", [], |r| {
                r.get(0)
            }),
        )?;
        let last_day: Option<i64> =
            db(c.query_row("SELECT max(day) FROM daily", [], |r| r.get(0)))?;
        let daily_end = match last_day {
            Some(day) => {
                db(c.query_row("SELECT usage_day_end(?1)-1", [day], |r| r.get::<_, i64>(0)))?
            }
            None => 0,
        };
        f.end = Some(end.min(latest.max(daily_end)));
    }
    Ok(format!(
        "{}:{}:{}:{}",
        version(c)?,
        chrono::Local::now().offset().local_minus_utc(),
        f.linked.as_deref().unwrap_or_default(),
        serde_json::to_string(&f).map_err(|_| failure("用量筛选无效"))?
    ))
}
pub fn version(c: &Connection) -> Result<u64> {
    db(c.query_row(
        "SELECT coalesce((SELECT value FROM metadata WHERE key='data_version'),'0')",
        [],
        |r| {
            let s: String = r.get(0)?;
            Ok(s.parse().unwrap_or(0))
        },
    ))
}
pub fn changed(c: &Connection) -> Result<()> {
    db(c.execute("INSERT INTO metadata(key,value) VALUES('data_version','1') ON CONFLICT(key) DO UPDATE SET value=cast(value as integer)+1",[])).map(|_|())
}
