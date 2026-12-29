//! The day rollups older records are summed up into, and their merging.
use super::super::{bodies, model::*, query, storage_v12};
use super::{db, Store, DAY};
use crate::storage::Result;
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

/// The rollup of the requests of a day that are alike in everything kept in
/// `example`, counters included: `totals` over all of them.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Daily {
    #[serde(default)]
    pub(super) scope: Option<String>,
    pub(super) client: String,
    pub(super) provider: Option<String>,
    pub(super) model: Option<String>,
    pub(super) source: String,
    pub(super) status: Option<u16>,
    /// The gateway key its requests came in with, where SQL can read it;
    /// absent for the client's own, as in every rollup written before.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) entry_key: Option<String>,
    pub(super) totals: Totals,
    pub(super) example: Record,
}
/// What one request alone holds: who it was, when it ran and what was observed
/// on its way. A bucket's example keeps none of it.
const REQUEST_ONLY: [&str; 8] = [
    "id",
    "sessionId",
    "startedAt",
    "finishedAt",
    "duplicateOf",
    "gatewayReported",
    "failoverEvidence",
    "detailArchived",
];
/// The same of an attempt, and what it consumed: the sums carry the counts.
const ATTEMPT_ONLY: [&str; 20] = [
    "id",
    "responseId",
    "startedAt",
    "end",
    "transfer",
    "threadHash",
    "upstreamRequestHash",
    "routingDecision",
    "routingEvidence",
    "availability",
    "tokens",
    "rawInputTokens",
    "inclusiveInputTokens",
    "repeatCount",
    "compactedUnpriced",
    "durationMs",
    "firstTokenMs",
    "generationMs",
    "estimatedDurationMs",
    "estimatedFirstTokenMs",
];
/// A day's priced requests that differ only in what they consumed share one
/// rollup. It is stored as a `Daily` is, without `totals`: its example is
/// reduced to what those requests have in common, and `sums` holds what the
/// rollup projects for each attempt, where "example × count" stood.
struct Bucket {
    day: i64,
    body: Value,
    sums: Vec<query::Sum>,
}
/// The buckets one transaction adds to; each is written once.
#[derive(Default)]
pub(super) struct Buckets(BTreeMap<String, Bucket>);
impl Buckets {
    /// Adds a rollup as a `Daily` holds it, of one request or of identical
    /// ones, and what it projects.
    fn add(
        &mut self,
        c: &Connection,
        day: i64,
        mut body: Value,
        sums: Vec<query::Sum>,
    ) -> Result<()> {
        let invalid = || failure("用量记录无效");
        let fields = body.as_object_mut().ok_or_else(invalid)?;
        fields.remove("totals");
        let example = fields
            .get_mut("example")
            .and_then(Value::as_object_mut)
            .ok_or_else(invalid)?;
        for key in REQUEST_ONLY {
            example.remove(key);
        }
        let attempts = example.get_mut("attempts").and_then(Value::as_array_mut);
        for attempt in attempts.into_iter().flatten() {
            let Some(attempt) = attempt.as_object_mut() else {
                continue;
            };
            for key in ATTEMPT_ONLY {
                attempt.remove(key);
            }
            if let Some(price) = attempt.get_mut("price").and_then(Value::as_object_mut) {
                price.remove("cost");
            }
        }
        // Only the prices that are left keep their rules.
        bodies::detach_bases(c, &mut body)?;
        // Who served each attempt is summed apart, so it parts buckets too.
        let served: Vec<_> = sums.iter().map(|s| (&s.provider, &s.model)).collect();
        let key = safe_id(
            &serde_json::to_string(&(day, &body, served)).map_err(|_| failure("汇总失败"))?,
        );
        let bucket = self.0.entry(key).or_insert_with(|| Bucket {
            day,
            body,
            sums: sums
                .iter()
                .map(|sum| query::Sum {
                    provider: sum.provider.clone(),
                    model: sum.model.clone(),
                    totals: Totals::default(),
                })
                .collect(),
        });
        for (sum, more) in bucket.sums.iter_mut().zip(&sums) {
            sum.totals.add(&more.totals);
        }
        Ok(())
    }
    /// Writes each bucket once, on top of what it already held.
    pub(super) fn save(self, c: &Connection) -> Result<()> {
        for (key, bucket) in self.0 {
            let Bucket {
                day,
                mut body,
                mut sums,
            } = bucket;
            let old: Option<String> = db(c
                .query_row("SELECT body FROM daily WHERE id=?1", [&key], |row| {
                    row.get(0)
                })
                .optional())?;
            if let Some(old) = old {
                let held = held_sums(bodies::unpack(c, &old)?)?;
                for (sum, held) in sums.iter_mut().zip(&held) {
                    sum.totals.add(&held.totals);
                }
                // The payload this one replaces goes with it.
                bodies::retire(c, &old)?;
            }
            body["sums"] = kept_sums(&sums)?;
            db(c.execute("INSERT INTO daily(id,day,body) VALUES(?1,?2,?3) ON CONFLICT(id) DO UPDATE SET body=excluded.body",params![key,day,bodies::encode(c, &body)?]))?;
            query::write(c, &key, &sums)?;
        }
        Ok(())
    }
}
/// A bucket keeps each cost as a number. Its payload then changes in numbers
/// alone, and shares one stored shape with every bucket of its dimensions.
fn kept_sums(sums: &[query::Sum]) -> Result<Value> {
    let mut kept = serde_json::to_value(sums).map_err(|_| failure("汇总失败"))?;
    for sum in kept.as_array_mut().into_iter().flatten() {
        let cost = &mut sum["totals"]["cost"];
        let number = cost.as_str().and_then(|s| serde_json::from_str(s).ok());
        *cost = Value::Number(number.ok_or_else(|| failure("汇总失败"))?);
    }
    Ok(kept)
}
fn held_sums(mut body: Value) -> Result<Vec<query::Sum>> {
    let mut held = body["sums"].take();
    for sum in held.as_array_mut().into_iter().flatten() {
        let cost = &mut sum["totals"]["cost"];
        if let Some(number) = cost.as_number() {
            *cost = Value::String(number.to_string());
        }
    }
    serde_json::from_value(held).map_err(|_| failure("用量记录无效"))
}
/// Counts the successes and the known outcomes of every daily rollup again,
/// by what `verdict` says of its requests. Those are alike in their source,
/// in how their last attempt ended and in whether they completed, all of it
/// part of what tells one rollup from another, so the example decides for
/// each of them.
///
/// Only the two counts change, in the row a rollup projects for its last
/// attempt and where the rollup holds them itself. What a rollup projects is
/// what every summary reads, also where its example would give something
/// else, so no row is worked out from the example again: its id, its
/// requests, its cost and what an earlier attempt adds stay as they are. A
/// count that is so already is not written.
pub(in crate::usage) fn rejudge_daily(c: &Connection) -> Result<()> {
    let mut rollups = {
        let mut statement = db(c.prepare("SELECT id,body FROM daily"))?;
        let rows = db(statement.query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        }))?;
        db(rows.collect::<rusqlite::Result<Vec<_>>>())?
    };
    // Payloads are packed in blocks in the order they were written. Read in
    // that order, a block is unpacked once.
    rollups.sort_by_cached_key(|(_, body)| {
        serde_json::from_str::<Value>(body)
            .ok()
            .and_then(|stored| stored["_usageArchive"].as_i64())
    });
    let mut projected = db(c.prepare(
        "UPDATE usage_daily_metrics SET success=?3*requests,status_known=?4*requests WHERE kind=1 AND owner=?1 AND ordinal=?2 AND (success<>?3*requests OR status_known<>?4*requests)",
    ))?;
    for (id, body) in rollups {
        let mut payload = bodies::unpack(c, &body)?;
        let example = &payload["example"];
        let Some(attempts) = example["attempts"].as_array().filter(|a| !a.is_empty()) else {
            continue;
        };
        let last = attempts.len() - 1;
        let judged = verdict(
            example["source"].as_str().unwrap_or_default(),
            attempts[last]["status"]
                .as_u64()
                .and_then(|status| u16::try_from(status).ok()),
            attempts[last]["outcome"].as_str().unwrap_or_default(),
            example["completed"].as_bool().unwrap_or(false),
        );
        // Every request of the rollup is a success, and known, or none is.
        let (success, known) = (u64::from(judged == Some(true)), u64::from(judged.is_some()));
        db(projected.execute(params![id, last as i64, success, known]))?;
        // A shared rollup holds what it projects for each attempt, and is not
        // a record to be read as one; any other holds its totals.
        let held = if payload.get("sums").is_some() {
            payload
                .get_mut("sums")
                .and_then(|sums| sums.get_mut(last))
                .and_then(|sum| sum.get_mut("totals"))
        } else {
            payload.get_mut("totals")
        };
        let Some(held) = held.and_then(Value::as_object_mut) else {
            continue;
        };
        let requests = held.get("requests").and_then(Value::as_u64).unwrap_or(0);
        let counts = [
            ("success", success * requests),
            ("statusKnown", known * requests),
        ];
        if counts
            .iter()
            .all(|(field, count)| held.get(*field).and_then(Value::as_u64) == Some(*count))
        {
            continue;
        }
        for (field, count) in counts {
            held.insert(field.into(), count.into());
        }
        // The payload this one replaces goes with it.
        bodies::retire(c, &body)?;
        db(c.execute(
            "UPDATE daily SET body=?2 WHERE id=?1",
            params![id, bodies::encode(c, &payload)?],
        ))?;
    }
    Ok(())
}
impl Store {
    pub(in crate::usage) fn archive_details_step(&mut self, at: i64) -> Result<bool> {
        let links = self.links().json();
        storage_v12::cold_batch(&mut self.connection, at, &links)
    }
    /// Sums up some of the records from before `cutoff`, a day's beginning, and
    /// tells whether there were any. Once none is left, `daily_through` keeps
    /// that day and nothing is looked for again until the next, or until a
    /// record from before it is saved.
    pub(in crate::usage) fn archive_daily_step(&mut self, cutoff: i64) -> Result<bool> {
        let done: bool = db(self.connection.query_row(
            "SELECT EXISTS(SELECT 1 FROM metadata WHERE key='daily_through' AND cast(value AS INTEGER)>=?1)",
            [cutoff],
            |r| r.get(0),
        ))?;
        if done {
            return Ok(false);
        }
        let links = self.links().json();
        let tx = db(self.connection.transaction())?;
        let ids = {
            // A request pi made through a node for another client stays, as
            // pi's own do.
            let mut statement = db(tx.prepare(
                "SELECT usage_text(key) FROM v12_rows WHERE time<?1 AND client NOT IN (usage_label('claude'),usage_label('antigravity'),usage_label('pi')) AND (entry IS NULL OR entry NOT IN (SELECT usage_key(value) FROM json_each(?2))) ORDER BY time,key LIMIT 128",
            ))?;
            let rows = db(statement.query_map(params![cutoff, links], |r| r.get::<_, String>(0)))?;
            db(rows.collect::<rusqlite::Result<Vec<_>>>())?
        };
        if ids.is_empty() {
            db(tx.execute(
                "INSERT OR REPLACE INTO metadata VALUES('daily_through',?1)",
                [cutoff.to_string()],
            ))?;
            db(tx.commit())?;
            return Ok(false);
        }
        let mut buckets = Buckets::default();
        Self::archive_into(&tx, &ids, Some(&mut buckets))?;
        buckets.save(&tx)?;
        db(tx.commit())?;
        Ok(true)
    }
    pub(in crate::usage) fn finish_compact(&mut self, cutoff: i64) -> Result<()> {
        // It only moves on, and one that stays where it is is not written.
        db(self.connection.execute("INSERT INTO metadata(key,value) VALUES('detail_since',?1) ON CONFLICT(key) DO UPDATE SET value=excluded.value WHERE cast(excluded.value AS INTEGER)>cast(metadata.value AS INTEGER)",[cutoff.to_string()]))
        .map(|_| ())
    }
    #[cfg(test)]
    pub fn compact(&mut self, at: i64) -> Result<()> {
        while self.archive_details_step(at)? {}
        let cutoff = query::bucket(at - 30 * DAY, DAY);
        while self.archive_daily_step(cutoff)? {}
        self.finish_compact(cutoff)
    }
    fn stage_archive_ids(tx: &Connection, ids: &[String]) -> Result<()> {
        db(tx.execute_batch(
            "CREATE TEMP TABLE IF NOT EXISTS archive_ids(id TEXT PRIMARY KEY,rid INTEGER); DELETE FROM archive_ids;",
        ))?;
        let mut selected = db(tx.prepare_cached(
            "INSERT OR IGNORE INTO archive_ids SELECT usage_text(key),rid FROM v12_rows WHERE usage_hint(key)=usage_hint(usage_key(?1)) AND key=usage_key(?1)",
        ))?;
        for id in ids {
            db(selected.execute([id]))?;
        }
        Ok(())
    }
    /// The exact set is selected while holding the writer lock. Each transaction
    /// accounts and deletes the same bounded set; no global age-based deletion.
    /// A request priced in full goes to `buckets`, which the caller saves in
    /// the same transaction; any other keeps a rollup of its exact usage, as
    /// every request did before the shared rollups and does without `buckets`.
    pub(super) fn archive_into(
        tx: &rusqlite::Transaction<'_>,
        ids: &[String],
        mut buckets: Option<&mut Buckets>,
    ) -> Result<()> {
        Self::stage_archive_ids(tx, ids)?;
        let scopes = [None, Some("proxy"), Some("sessions"), Some("grok_sessions")];
        let eligible: Vec<_> = scopes
            .iter()
            .map(|scope| {
                let eligible = query::eligible(
                    &Filter {
                        source: scope.map(str::to_owned),
                        ..Filter::default()
                    },
                    "r",
                    false,
                );
                // CASE keeps eligibility's correlated checks short-circuited,
                // as they were when each scope had its own WHERE clause.
                format!("CASE WHEN {eligible} THEN 1 ELSE 0 END")
            })
            .collect();
        let table = "(SELECT rid,usage_text(key) id,source source_code,time,effective,duplicate,archived_duplicate FROM v12_rows)";
        let mut statement = db(tx.prepare(&format!(
            "SELECT rid,{} FROM {table} r WHERE r.rid IN (SELECT rid FROM archive_ids)",
            eligible.join(",")
        )))?;
        let mut rows = db(statement.query([]))?;
        while let Some(row) = db(rows.next())? {
            let selected = (0..scopes.len())
                .map(|i| db(row.get::<_, bool>(1 + i)))
                .collect::<Result<Vec<_>>>()?;
            if !selected.iter().any(|selected| *selected) {
                continue;
            }
            let record: Record = storage_v12::load_record(tx, db(row.get(0))?)?;
            for (scope, selected) in scopes.into_iter().zip(selected) {
                if !selected {
                    continue;
                }
                let mut r = record.clone();
                if scope == Some("proxy") {
                    r.gateway_only();
                }
                let scope = scope.map(str::to_owned);
                let day = query::bucket(r.event_time(), DAY);
                let Some(a) = r.final_attempt() else {
                    continue;
                };
                let provider = a.provider.clone();
                let model = a.grouping_model().map(str::to_owned);
                let status = a.status;
                let mut t = Totals::default();
                t.add_record(&r);
                if let Some(buckets) = buckets.as_deref_mut().filter(|_| t.unpriced == 0) {
                    // Priced in full, so nothing is left to work out from its
                    // exact usage: it shares a bucket and adds to the sums.
                    let sums = query::rows(&r, 1, &t);
                    let rollup = Daily {
                        scope: Some(scope.unwrap_or_else(|| "all".into())),
                        client: r.client.clone(),
                        provider,
                        model,
                        source: r.source.clone(),
                        status,
                        entry_key: r.entry_key.clone(),
                        totals: t,
                        example: r,
                    };
                    let body = serde_json::to_value(rollup).map_err(|_| failure("汇总失败"))?;
                    buckets.add(tx, day, body, sums)?;
                    continue;
                }
                r.id.clear();
                r.session_id = None;
                r.started_at = day;
                // A per-request finish must not split otherwise identical daily buckets.
                r.finished_at = None;
                r.duplicate_of = None;
                r.gateway_reported = None;
                for a in &mut r.attempts {
                    a.id.clear();
                    a.response_id = None;
                    a.end = None;
                    a.transfer = None;
                    a.thread_hash = None;
                    a.upstream_request_hash = None;
                    a.routing_decision = None;
                    a.started_at = day;
                    a.duration_ms = 0;
                    a.first_token_ms = None;
                    // Per-request availability is not a billing dimension. Its
                    // first-token marker must not split otherwise identical days.
                    a.availability.clear();
                }
                // Exact token/tier/price dimensions are retained for safe future backfill.
                let key = safe_id(
                    &serde_json::to_string(&(&scope, &r)).map_err(|_| failure("汇总失败"))?,
                );
                let old: Option<String> = db(tx
                    .query_row("SELECT body FROM daily WHERE id=?1", [&key], |row| {
                        row.get(0)
                    })
                    .optional())?;
                let mut d = if let Some(body) = &old {
                    bodies::decode::<Daily>(tx, body)?
                } else {
                    Daily {
                        scope: Some(scope.unwrap_or_else(|| "all".into())),
                        client: r.client.clone(),
                        provider,
                        model,
                        source: r.source.clone(),
                        status,
                        entry_key: r.entry_key.clone(),
                        totals: Totals::default(),
                        example: r,
                    }
                };
                d.totals.add(&t);
                let encoded = bodies::encode(tx, &d)?;
                if let Some(body) = &old {
                    bodies::retire(tx, body)?;
                }
                db(tx.execute("INSERT INTO daily(id,day,body) VALUES(?1,?2,?3) ON CONFLICT(id) DO UPDATE SET body=excluded.body",params![key,day,encoded]))?;
                query::project(tx, &key, &d.example, d.totals.requests, &d.totals)?;
            }
        }
        drop(rows);
        drop(statement);
        storage_v12::archive_selected(tx)?;
        query::changed(tx)
    }
    pub(super) fn merging_pending(&self) -> Result<bool> {
        db(self.connection.query_row(
            "SELECT NOT EXISTS(SELECT 1 FROM metadata WHERE key='storage_daily')",
            [],
            |row| row.get(0),
        ))
    }
    /// Rollups written when each stood for priced requests identical in usage
    /// join the shared ones, day after day. Each call reads at most `limit`
    /// stored rollups in one transaction and answers whether it read any. What
    /// a rollup projected is added to its bucket as it is, so no summary
    /// changes.
    pub(in crate::usage) fn merge_daily_batch(&mut self, limit: usize) -> Result<bool> {
        if !self.merging_pending()? {
            return Ok(false);
        }
        let tx = db(self.connection.transaction())?;
        // Where the last batch stopped: a day, and a rollup of that day.
        let position: Option<String> = db(tx
            .query_row(
                "SELECT value FROM metadata WHERE key='storage_daily_after'",
                [],
                |row| row.get(0),
            )
            .optional())?;
        let (mut day, mut after) = position
            .as_deref()
            .and_then(|position| position.split_once(':'))
            .and_then(|(day, id)| Some((day.parse().ok()?, id.to_owned())))
            .unwrap_or((i64::MIN, String::new()));
        let mut exact = Vec::new();
        let mut read = 0;
        let finished = loop {
            if read == limit {
                break false;
            }
            let rows = {
                let mut statement = db(tx.prepare_cached(
                    "SELECT id,body FROM daily WHERE day=?1 AND id>?2 ORDER BY id LIMIT ?3",
                ))?;
                let rows = db(statement
                    .query_map(params![day, after, (limit - read) as i64], |row| {
                        Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
                    }))?;
                db(rows.collect::<rusqlite::Result<Vec<_>>>())?
            };
            if rows.is_empty() {
                let next: Option<i64> = db(tx.query_row(
                    "SELECT min(day) FROM daily WHERE day>?1",
                    [day],
                    |row| row.get(0),
                ))?;
                let Some(next) = next else {
                    break true;
                };
                day = next;
                after.clear();
                continue;
            }
            for (id, body) in rows {
                read += 1;
                after.clone_from(&id);
                let stored: Value =
                    serde_json::from_str(&body).map_err(|_| failure("用量元数据无效"))?;
                if stored.get("merged").is_none()
                    && stored.pointer("/totals/unpriced").and_then(Value::as_u64) == Some(0)
                {
                    exact.push((stored["_usageArchive"].as_i64(), day, id, body));
                }
            }
        };
        // Payloads are packed in blocks in the order they were written, which
        // is not that of their rollups. Read in that order, a block is
        // unpacked once.
        exact.sort_by_key(|(payload, ..)| *payload);
        let mut buckets = Buckets::default();
        for (_, day, id, body) in exact {
            let sums = query::projected(&tx, &id)?;
            let payload = bodies::unpack(&tx, &body)?;
            let attempts = payload
                .pointer("/example/attempts")
                .and_then(Value::as_array)
                .map_or(0, Vec::len);
            // Its rows are summed as they are, so they must be what a bucket
            // holds: one for each attempt, none lacking a price. A rollup
            // that projects anything else stays as it is.
            if sums.is_empty()
                || sums.len() != attempts
                || sums.iter().any(|sum| sum.totals.unpriced > 0)
            {
                continue;
            }
            buckets.add(&tx, day, payload, sums)?;
            db(
                db(tx.prepare_cached("DELETE FROM usage_daily_metrics WHERE kind=1 AND owner=?1"))?
                    .execute([&id]),
            )?;
            db(db(tx.prepare_cached("DELETE FROM daily WHERE id=?1"))?.execute([&id]))?;
            bodies::retire(&tx, &body)?;
        }
        if !buckets.0.is_empty() {
            // What the merged rollups leave unused is freed with the next
            // reclaim, which waits for the last batch.
            db(tx.execute(
                "INSERT OR REPLACE INTO metadata VALUES('storage_repack','1')",
                [],
            ))?;
        }
        buckets.save(&tx)?;
        if finished {
            db(tx.execute_batch(
                "DELETE FROM metadata WHERE key='storage_daily_after';
                 INSERT OR REPLACE INTO metadata VALUES('storage_daily','ready');",
            ))?;
        } else {
            db(tx.execute(
                "INSERT OR REPLACE INTO metadata VALUES('storage_daily_after',?1)",
                [format!("{day}:{after}")],
            ))?;
        }
        db(tx.commit())?;
        Ok(read > 0)
    }
    #[cfg(feature = "desktop")]
    pub(in crate::usage) fn clean_exported_bill_batch(
        &mut self,
        rows: &[(String, String)],
        request: &super::super::billing::Request,
    ) -> Result<(u64, u64)> {
        let tx = db(self.connection.transaction())?;
        let mut verified_ids = Vec::with_capacity(rows.len());
        let mut retained = 0u64;
        for (id, expected_digest) in rows {
            let Some(r) = storage_v12::record(&tx, id)? else {
                retained += 1;
                continue;
            };
            if !request.contains(&r)
                || !super::super::billing::finished(&r)
                || crate::storage::digest(super::super::billing::encoded(&r)?.as_bytes())
                    != *expected_digest
            {
                retained += 1;
                continue;
            }
            verified_ids.push(id.clone());
        }
        if !verified_ids.is_empty() {
            Self::stage_archive_ids(&tx, &verified_ids)?;
            storage_v12::archive_selected(&tx)?;
            query::changed(&tx)?;
        }
        db(tx.commit())?;
        Ok((verified_ids.len() as u64, retained))
    }
    #[cfg(feature = "desktop")]
    pub(in crate::usage) fn clean_exported_bill_daily(
        &mut self,
        request: &super::super::billing::Request,
    ) -> Result<()> {
        let tx = db(self.connection.transaction())?;
        let window_end = request.end.saturating_add(1_000);
        let mut daily_deleted = 0usize;
        for client in &request.clients {
            let bodies_to_retire = {
                let mut stmt = db(tx.prepare_cached(
                    "SELECT body FROM daily WHERE day>=?1 AND day<=?2 AND usage_day_end(day)<=?2 AND json_extract(body,'$.client')=?3",
                ))?;
                let rows = db(
                    stmt.query_map(params![request.start, window_end, client], |r| {
                        r.get::<_, String>(0)
                    }),
                )?;
                db(rows.collect::<rusqlite::Result<Vec<_>>>())?
            };
            db(tx.execute(
                "DELETE FROM usage_daily_metrics WHERE kind=1 AND owner IN (SELECT id FROM daily WHERE day>=?1 AND day<=?2 AND usage_day_end(day)<=?2 AND json_extract(body,'$.client')=?3)",
                params![request.start, window_end, client],
            ))?;
            daily_deleted += db(tx.execute(
                "DELETE FROM daily WHERE day>=?1 AND day<=?2 AND usage_day_end(day)<=?2 AND json_extract(body,'$.client')=?3",
                params![request.start, window_end, client],
            ))?;
            for body in &bodies_to_retire {
                bodies::retire(&tx, body)?;
            }
        }
        if daily_deleted > 0 {
            query::changed(&tx)?;
        }
        db(tx.commit())?;
        Ok(())
    }
}
