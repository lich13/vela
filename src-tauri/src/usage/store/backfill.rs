//! Prices given later: to what was kept without one, and to history anew by
//! the prices of now.
use super::super::{
    bodies, model::*, pricing::Pricing, query, reprice::Scope, reprice::Tally, storage_v12,
};
use super::archive::Daily;
use super::{db, Store};
use crate::storage::Result;
use rusqlite::{params, Connection, OptionalExtension};
use std::collections::BTreeSet;

/// How many records one transaction prices, and how long a write of another
/// has to wait for it at most.
pub(in crate::usage) const BATCH: usize = 128;
/// Set once every record an account of a subscription served, which older
/// versions kept a price of nothing for, has been priced as any other is.
const SUBSCRIPTIONS: &str = "subscription_price_backfill";

/// What history is priced by, and which of it.
#[derive(Clone, Copy)]
pub(in crate::usage) struct Job<'a> {
    pub(in crate::usage) pricing: &'a Pricing,
    /// `Settings::pricing_model`.
    pub(in crate::usage) preference: &'a str,
    /// Which history is priced anew. None prices what has no price, and what
    /// has one only for having been served by a subscription.
    pub(in crate::usage) scope: Option<&'a Scope>,
}
/// Whether the price of `a` is the nothing older versions kept for what an
/// account of a subscription served.
fn free(a: &Attempt) -> bool {
    a.price.as_ref().is_some_and(|p| p.source == "subscription")
}
impl Job<'_> {
    fn asks_for(&self, a: &Attempt) -> bool {
        match self.scope {
            Some(scope) => !scope.unpriced || a.price.is_none(),
            None => a.price.is_none() || free(a),
        }
    }
    /// `a` priced by the prices of now, where that is another price than the
    /// one it has. One nothing prices any longer keeps what it has, unless
    /// that was no price or the user wants none.
    fn anew(&self, a: &Attempt, client: &str) -> Option<Attempt> {
        // Several attempts summed up: neither their tokens nor their price
        // are one request's.
        if a.compacted_unpriced.is_some() {
            return None;
        }
        let mut new = a.clone();
        let declined = new.price_again(self.pricing, client, self.preference);
        if let Some(models) = self.scope.and_then(|scope| scope.models.as_ref()) {
            let named = |a: &Attempt| {
                a.price
                    .as_ref()
                    .is_some_and(|p| models.iter().any(|m| *m == p.model))
            };
            let filed = a.grouping_model().unwrap_or(UNKNOWN_MODEL);
            if !models.iter().any(|m| m == filed) && !named(a) && !named(&new) {
                return None;
            }
        }
        let cost = |a: &Attempt| a.price.as_ref().and_then(|p| decimal(&p.cost));
        let other = match (&a.price, &new.price) {
            (None, None) => false,
            (Some(_), None) => declined || free(a),
            _ => cost(a) != cost(&new) || free(a),
        };
        other.then_some(new)
    }
    /// Prices what the job asks for of `r`, and tells whether any of it has
    /// another price now.
    fn price(&self, r: &mut Record) -> bool {
        let client = r.client.clone();
        let last = r.attempts.len().saturating_sub(1);
        let mut changed = false;
        for (i, a) in r.attempts.iter_mut().enumerate() {
            if !self.asks_for(a) {
                continue;
            }
            // Where a session told what the gateway's record lacked, the
            // price is the one of that record alone if it has any, as
            // `dedup::supplement` has it.
            if let Some(own) = r.gateway_reported.as_mut().filter(|_| i == last) {
                if let Some(new) = self.anew(own, &client) {
                    *own = new;
                    changed = true;
                }
                if own.price.is_some() {
                    if a.price.as_ref().map(|p| &p.cost) != own.price.as_ref().map(|p| &p.cost) {
                        a.price = own.price.clone();
                        a.cost_multiplier = own.cost_multiplier.clone();
                        a.pricing_basis = own.pricing_basis.clone();
                        a.mapping_revision = own.mapping_revision.clone();
                        changed = true;
                    }
                    continue;
                }
            }
            if let Some(new) = self.anew(a, &client) {
                *a = new;
                changed = true;
            }
        }
        changed
    }
    /// The shapes with a model of the scope's, or with one it goes by. More
    /// than those are no harm: `anew` looks at each attempt.
    fn shapes(&self, c: &Connection, models: &[String]) -> Result<Vec<i64>> {
        let asked: BTreeSet<&str> = models.iter().map(String::as_str).collect();
        let mut told = std::collections::HashMap::new();
        let mut leads = |name: &str| {
            *told.entry(name.to_owned()).or_insert_with(|| {
                self.pricing
                    .goes_by(name)
                    .iter()
                    .any(|name| asked.contains(name.as_str()))
            })
        };
        shapes(c, |shape| {
            let filed = shape["pricingModel"].as_str();
            (filed.is_none() && asked.contains(UNKNOWN_MODEL))
                || filed
                    .into_iter()
                    .chain(shape["price"]["model"].as_str())
                    .chain(
                        ["upstreamModel", "requestedModel", "responseModel"]
                            .iter()
                            .filter_map(|key| shape[*key].as_str()),
                    )
                    .any(&mut leads)
        })
    }
    /// The records there may be something to price of.
    fn records(&self, c: &Connection, linked: Option<String>) -> Result<Vec<i64>> {
        let Some(scope) = self.scope else {
            let free = if subscriptions_done(c)? {
                Vec::new()
            } else {
                shapes(c, |shape| shape["price"]["source"] == "subscription")?
            };
            return rids(
                c,
                &format!(
                    "SELECT rid FROM v12_rows WHERE source<>3 AND rid IN ({} UNION {}) ORDER BY rid",
                    owners("m.unpriced>0"),
                    owners("a.shape IN (SELECT value FROM json_each(?1))"),
                ),
                &[json(&free)],
            );
        };
        let (condition, mut args) = query::conditions(&scope.filter(linked), "r", false);
        let mut sql = format!(
            "SELECT r.rid FROM {} r WHERE r.source_code<>3 AND {condition}",
            query::RECORD_ROWS
        );
        if scope.unpriced {
            sql += &format!(" AND r.rid IN ({})", owners("m.unpriced>0"));
        }
        if let Some(models) = &scope.models {
            sql += &format!(
                " AND r.rid IN ({})",
                owners(&format!(
                    "a.shape IN (SELECT value FROM json_each(?{}))",
                    args.len() + 1
                ))
            );
            args.push(json(&self.shapes(c, models)?));
        }
        rids(c, &format!("{sql} ORDER BY r.rid"), &args)
    }
    /// Those of `rids` that are still kept, with whether each counts, priced
    /// by the job: the ones that have another price now, summed up in `tally`.
    fn priced(&self, c: &Connection, rids: &[i64], tally: &mut Tally) -> Result<Vec<Record>> {
        let kept: Vec<(i64, bool)> = {
            let mut stmt = db(c.prepare_cached(
                "SELECT rid,effective=1 FROM v12_rows WHERE rid IN (SELECT value FROM json_each(?1)) ORDER BY rid",
            ))?;
            let rows = db(stmt.query_map([json(rids)], |r| Ok((r.get(0)?, r.get(1)?))))?;
            db(rows.collect::<rusqlite::Result<_>>())?
        };
        let ids: Vec<i64> = kept.iter().map(|(rid, _)| *rid).collect();
        let mut changed = Vec::new();
        for (mut r, (_, counts)) in storage_v12::load_records_batch(c, &ids)?
            .into_iter()
            .zip(kept)
        {
            let before = r.attempts.clone();
            if self.price(&mut r) {
                if counts {
                    tally.add(&before, &r.attempts);
                }
                changed.push(r);
            }
        }
        Ok(changed)
    }
}
fn json(ids: &[i64]) -> rusqlite::types::Value {
    rusqlite::types::Value::Text(serde_json::to_string(ids).unwrap_or_default())
}
/// The owners of the attempts `a`, whose measures are `m`, that `wanted`
/// says so of, whichever table keeps them.
fn owners(wanted: &str) -> String {
    ["v12_attempt_rows", "v12_session_rows"]
        .map(|table| {
            format!("SELECT a.owner FROM {table} a JOIN v12_measures m ON m.id=a.measure WHERE {wanted}")
        })
        .join(" UNION ")
}
fn rids(c: &Connection, sql: &str, args: &[rusqlite::types::Value]) -> Result<Vec<i64>> {
    let mut stmt = db(c.prepare(sql))?;
    let rows = db(stmt.query_map(rusqlite::params_from_iter(args), |r| r.get(0)))?;
    db(rows.collect())
}
/// The shapes of attempts `wanted` tells by what they hold.
fn shapes(c: &Connection, mut wanted: impl FnMut(&serde_json::Value) -> bool) -> Result<Vec<i64>> {
    let mut stmt = db(c.prepare(
        "SELECT d.shape,v.value FROM v12_dimensions d JOIN v12_dictionary v ON v.id=d.shape",
    ))?;
    let mut rows = db(stmt.query([]))?;
    let mut found = Vec::new();
    while let Some(row) = db(rows.next())? {
        let value: Vec<u8> = db(row.get(1))?;
        let shape =
            storage_v12::shared_value(&value).ok_or_else(|| failure("用量共享元数据损坏"))?;
        if wanted(&shape) {
            found.push(db(row.get(0))?);
        }
    }
    Ok(found)
}
fn subscriptions_done(c: &Connection) -> Result<bool> {
    db(c.query_row(
        "SELECT 1 FROM metadata WHERE key=?1",
        [SUBSCRIPTIONS],
        |_| Ok(()),
    )
    .optional())
    .map(|done| done.is_some())
}
impl Store {
    /// The records `price_records` has to be called with, a few at a time.
    pub(in crate::usage) fn records_to_price(&self, job: &Job<'_>) -> Result<Vec<i64>> {
        let pi = job
            .scope
            .is_some_and(|scope| scope.client.as_deref() == Some("pi"));
        job.records(&self.connection, pi.then(|| self.links().json()))
    }
    /// What `price_records` would make of `rids`.
    pub(in crate::usage) fn try_prices(
        &self,
        job: &Job<'_>,
        rids: &[i64],
        tally: &mut Tally,
    ) -> Result<()> {
        job.priced(&self.connection, rids, tally).map(|_| ())
    }
    /// Prices `rids` in one transaction.
    pub(in crate::usage) fn price_records(&mut self, job: &Job<'_>, rids: &[i64]) -> Result<()> {
        let tx = db(self.connection.transaction())?;
        let changed = job.priced(&tx, rids, &mut Tally::default())?;
        for r in &changed {
            storage_v12::update(&tx, r)?;
        }
        if !changed.is_empty() {
            // An old record kept its details for want of a price.
            storage_v12::cold_restart(&tx)?;
            query::changed(&tx)?;
        }
        db(tx.commit())
    }
    /// Every record is priced now that was served by a subscription.
    pub(in crate::usage) fn subscriptions_priced(&self) -> Result<()> {
        db(self.connection.execute(
            "INSERT OR IGNORE INTO metadata VALUES(?1,'1')",
            [SUBSCRIPTIONS],
        ))
        .map(|_| ())
    }
    /// Prices the next rollups after the one `after` that keep the exact usage
    /// of their requests and have no price. Tells the last it looked at, none
    /// once all are through.
    pub(in crate::usage) fn price_rollups(
        &mut self,
        job: &Job<'_>,
        after: &str,
    ) -> Result<Option<String>> {
        let tx = db(self.connection.transaction())?;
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
            let mut d: Daily = bodies::decode(&tx, body)?;
            if !job.price(&mut d.example) {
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
            query::project(&tx, id, &d.example, d.totals.requests, &d.totals)?;
            let encoded = bodies::encode(&tx, &d)?;
            bodies::retire(&tx, body)?;
            db(tx.execute("UPDATE daily SET body=?2 WHERE id=?1", params![id, encoded]))?;
            changed = true;
        }
        if changed {
            query::changed(&tx)?;
        }
        db(tx.commit())?;
        Ok(rows.last().map(|(id, _)| id.clone()))
    }
    /// How many requests of the job's scope are kept only as a day's sum.
    pub(in crate::usage) fn summed_up(&self, job: &Job<'_>) -> Result<u64> {
        let Some(scope) = job.scope else {
            return Ok(0);
        };
        let linked = (scope.client.as_deref() == Some("pi")).then(|| self.links().json());
        let (cte, args) = query::selection(&scope.filter(linked));
        let sql = format!(
            "{cte} SELECT coalesce(model,'{UNKNOWN_MODEL}'),coalesce(sum(requests),0) FROM m WHERE kind=1{} GROUP BY 1",
            if scope.unpriced {
                format!(" AND {}", query::unpriced("m", "m.model"))
            } else {
                String::new()
            }
        );
        let mut stmt = db(self.connection.prepare(&sql))?;
        let rows = db(stmt.query_map(rusqlite::params_from_iter(args), |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, u64>(1)?))
        }))?;
        let mut sum = 0;
        for row in rows {
            let (model, requests) = db(row)?;
            let asked = scope.models.as_ref().is_none_or(|models| {
                job.pricing
                    .goes_by(&model)
                    .iter()
                    .any(|name| models.contains(name))
            });
            sum += if asked { requests } else { 0 };
        }
        Ok(sum)
    }
}
