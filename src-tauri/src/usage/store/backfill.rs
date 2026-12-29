//! Prices given later to what was kept without one.
use super::super::{bodies, builtin_pricing, model::*, pricing::Pricing, query, storage_v12};
use super::archive::Daily;
use super::{db, Store};
use crate::storage::Result;
use rusqlite::{params, Connection, OptionalExtension};

#[derive(Default)]
pub(in crate::usage) struct BackfillCursor {
    after: String,
    daily: bool,
}
impl Store {
    pub(in crate::usage) fn backfill_batch(
        &mut self,
        pricing: &Pricing,
        cursor: &mut BackfillCursor,
    ) -> Result<bool> {
        let tx = db(self.connection.transaction())?;
        let (last, changed) = if cursor.daily {
            price_rollups(&tx, pricing, &cursor.after)?
        } else {
            price_records(&tx, pricing, &cursor.after)?
        };
        if changed {
            query::changed(&tx)?;
        }
        db(tx.commit())?;
        let done = last.is_none() && cursor.daily;
        cursor.daily |= last.is_none();
        cursor.after = last.unwrap_or_default();
        Ok(!done)
    }
}
/// Prices the next records after the one `after`. Tells the last it looked
/// at, none once all are through, and whether any has a price now.
fn price_records(
    tx: &Connection,
    pricing: &Pricing,
    after: &str,
) -> Result<(Option<String>, bool)> {
    let deepseek_done = db(tx
        .query_row(
            "SELECT value=?1 FROM metadata WHERE key='deepseek_builtin_backfill_version'",
            [builtin_pricing::VERSION],
            |r| r.get::<_, bool>(0),
        )
        .optional())?
    .unwrap_or(false);
    let rids = unpriced(tx, after.parse().unwrap_or(0), !deepseek_done)?;
    let mut changed = false;
    for rid in &rids {
        let mut r = storage_v12::load_record(tx, *rid)?;
        let mut updated = false;
        let client = r.client.clone();
        for a in &mut r.attempts {
            let upgrade_deepseek = a.price.as_ref().is_some_and(|p| {
                p.source == "models.dev"
                    && builtin_pricing::canonical(&p.model)
                        .is_some_and(|m| m.starts_with("deepseek-"))
            });
            if (a.price.is_none() || upgrade_deepseek) && a.compacted_unpriced.is_none() {
                a.price = a.calculate_price(pricing, &client);
                updated |= a.price.is_some();
            }
        }
        if updated {
            storage_v12::update(tx, &r)?;
            changed = true;
        }
    }
    if changed {
        // An old record kept its details for want of a price.
        storage_v12::cold_restart(tx)?;
    }
    if rids.is_empty() && !deepseek_done {
        db(tx.execute(
            "INSERT OR REPLACE INTO metadata VALUES('deepseek_builtin_backfill_version',?1)",
            [builtin_pricing::VERSION],
        ))?;
    }
    Ok((rids.last().map(i64::to_string), changed))
}
/// The next records with an attempt that has no price, and with `deepseek`
/// those that asked for a model of DeepSeek's, whichever price they have.
fn unpriced(tx: &Connection, after: i64, deepseek: bool) -> Result<Vec<i64>> {
    let deepseek_models: Vec<i64> = if deepseek {
        let mut stmt = db(tx.prepare_cached(
            "SELECT id FROM v12_dictionary WHERE id IN (SELECT DISTINCT model FROM v12_dimensions WHERE model IS NOT NULL) AND lower(usage_value(value)) LIKE '%deepseek/%'",
        ))?;
        let ids = db(stmt.query_map([], |r| r.get::<_, i64>(0)))?;
        db(ids.collect::<rusqlite::Result<Vec<_>>>())?
    } else {
        Vec::new()
    };
    let deepseek_branch = if deepseek_models.is_empty() {
        String::new()
    } else {
        let list = deepseek_models
            .iter()
            .map(i64::to_string)
            .collect::<Vec<_>>()
            .join(",");
        format!(
            " UNION SELECT rid FROM (SELECT DISTINCT a.owner AS rid FROM v12_attempt_rows a WHERE a.owner>?1 AND a.shape IN (SELECT shape FROM v12_dimensions WHERE model IN ({list})) ORDER BY a.owner LIMIT 128)"
        )
    };
    let sql = format!(
        "SELECT cast(rid as text),rid FROM (SELECT rid FROM (SELECT DISTINCT a.owner AS rid FROM v12_attempt_rows a JOIN v12_measures m ON m.id=a.measure WHERE a.owner>?1 AND m.unpriced>0 ORDER BY a.owner LIMIT 128) UNION SELECT rid FROM (SELECT DISTINCT a.owner AS rid FROM v12_session_rows a JOIN v12_measures m ON m.id=a.measure WHERE a.owner>?1 AND m.unpriced>0 ORDER BY a.owner LIMIT 128){deepseek_branch}) ORDER BY rid LIMIT 128"
    );
    let mut stmt = db(tx.prepare(&sql))?;
    let rows = db(stmt.query_map([after], |r| r.get(1)))?;
    db(rows.collect())
}
/// The same of the rollups that keep the exact usage of their requests.
fn price_rollups(
    tx: &Connection,
    pricing: &Pricing,
    after: &str,
) -> Result<(Option<String>, bool)> {
    let rows = {
        let mut stmt = db(tx.prepare_cached(
            "SELECT id,body FROM daily WHERE id>?1 AND json_extract(body,'$.totals.unpriced')>0 ORDER BY id LIMIT 128",
        ))?;
        let rows = db(stmt.query_map([after], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
        }))?;
        db(rows.collect::<rusqlite::Result<Vec<_>>>())?
    };
    let mut changed = false;
    for (id, body) in &rows {
        let mut d: Daily = bodies::decode(tx, body)?;
        let mut updated = false;
        let client = d.example.client.clone();
        for a in &mut d.example.attempts {
            if a.price.is_none() && a.compacted_unpriced.is_none() {
                a.price = a.calculate_price(pricing, &client);
                updated |= a.price.is_some();
            }
        }
        if !updated {
            continue;
        }
        let known = d
            .example
            .attempts
            .iter()
            .filter_map(|a| a.price.as_ref().and_then(|p| decimal(&p.cost)))
            .fold(rust_decimal::Decimal::ZERO, |sum, cost| sum + cost);
        d.totals.cost = (known * rust_decimal::Decimal::from(d.totals.requests)).to_string();
        if d.example.cost().is_some() {
            d.totals.unpriced = 0;
        }
        query::project(tx, id, &d.example, d.totals.requests, &d.totals)?;
        let encoded = bodies::encode(tx, &d)?;
        bodies::retire(tx, body)?;
        db(tx.execute("UPDATE daily SET body=?2 WHERE id=?1", params![id, encoded]))?;
        changed = true;
    }
    Ok((rows.last().map(|(id, _)| id.clone()), changed))
}
