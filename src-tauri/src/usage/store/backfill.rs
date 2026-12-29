//! Prices given later to what was kept without one.
use super::super::{bodies, builtin_pricing, model::*, pricing::Pricing, query, storage_v12};
use super::archive::Daily;
use super::{db, Store};
use crate::storage::Result;
use rusqlite::{params, OptionalExtension};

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
        let mut deepseek_done = false;
        let rows = if cursor.daily {
            let mut stmt = db(tx.prepare_cached(
                "SELECT id,body FROM daily WHERE id>?1 AND json_extract(body,'$.totals.unpriced')>0 ORDER BY id LIMIT 128",
            ))?;
            let rows = db(stmt.query_map([&cursor.after], |r| {
                Ok((r.get::<_, String>(0)?, Some(r.get::<_, String>(1)?), None))
            }))?;
            db(rows.collect::<rusqlite::Result<Vec<_>>>())?
        } else {
            let after_rid: i64 = cursor.after.parse().unwrap_or(0);
            deepseek_done = db(tx
                .query_row(
                    "SELECT value=?1 FROM metadata WHERE key='deepseek_builtin_backfill_version'",
                    [builtin_pricing::VERSION],
                    |r| r.get::<_, bool>(0),
                )
                .optional())?
            .unwrap_or(false);
            let deepseek_models: Vec<i64> = if deepseek_done {
                Vec::new()
            } else {
                let mut stmt = db(tx.prepare_cached(
                    "SELECT id FROM v12_dictionary WHERE id IN (SELECT DISTINCT model FROM v12_dimensions WHERE model IS NOT NULL) AND lower(usage_value(value)) LIKE '%deepseek/%'",
                ))?;
                let ids = db(stmt.query_map([], |r| r.get::<_, i64>(0)))?;
                db(ids.collect::<rusqlite::Result<Vec<_>>>())?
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
            let rows = db(stmt.query_map([after_rid], |r| {
                Ok((r.get::<_, String>(0)?, None, Some(r.get::<_, i64>(1)?)))
            }))?;
            db(rows.collect::<rusqlite::Result<Vec<_>>>())?
        };
        let mut changed = false;
        for (id, body, rid) in &rows {
            if !cursor.daily {
                let mut r: Record = storage_v12::load_record(&tx, rid.unwrap())?;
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
                    storage_v12::update(&tx, &r)?;
                    changed = true;
                }
            } else {
                let old_body = body.as_deref().unwrap();
                let mut d: Daily = bodies::decode(&tx, old_body)?;
                let mut updated = false;
                let client = d.example.client.clone();
                for a in &mut d.example.attempts {
                    if a.price.is_none() && a.compacted_unpriced.is_none() {
                        a.price = a.calculate_price(pricing, &client);
                        updated |= a.price.is_some();
                    }
                }
                if updated {
                    let known = d
                        .example
                        .attempts
                        .iter()
                        .filter_map(|a| a.price.as_ref().and_then(|p| decimal(&p.cost)))
                        .fold(rust_decimal::Decimal::ZERO, |sum, cost| sum + cost);
                    d.totals.cost =
                        (known * rust_decimal::Decimal::from(d.totals.requests)).to_string();
                    if d.example.cost().is_some() {
                        d.totals.unpriced = 0;
                    }
                    query::project(&tx, id, &d.example, d.totals.requests, &d.totals)?;
                    let encoded = bodies::encode(&tx, &d)?;
                    bodies::retire(&tx, old_body)?;
                    db(tx.execute("UPDATE daily SET body=?2 WHERE id=?1", params![id, encoded]))?;
                    changed = true;
                }
            }
        }
        if changed {
            if !cursor.daily {
                // An old record kept its details for want of a price.
                storage_v12::cold_restart(&tx)?;
            }
            query::changed(&tx)?;
        }
        if rows.is_empty() && !cursor.daily && !deepseek_done {
            db(tx.execute(
                "INSERT OR REPLACE INTO metadata VALUES('deepseek_builtin_backfill_version',?1)",
                [builtin_pricing::VERSION],
            ))?;
        }
        db(tx.commit())?;
        let done = rows.is_empty() && cursor.daily;
        if let Some((last, _, _)) = rows.last() {
            cursor.after = last.clone();
        } else {
            cursor.after.clear();
            cursor.daily = true;
        }
        Ok(!done)
    }
}
