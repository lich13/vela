use super::{
    bodies, dedup,
    model::*,
    pi_links::Links,
    pricing::{Pricing, Quote},
    query, storage_v12,
};
use crate::storage::{self, Result};
use parking_lot::Mutex;
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{cell::Cell, collections::BTreeMap, path::Path, sync::Arc};
const DAY: i64 = 86_400_000;
#[derive(Default)]
pub(super) struct BackfillCursor {
    after: String,
    daily: bool,
}

pub(super) fn db<T>(r: rusqlite::Result<T>) -> Result<T> {
    r.map_err(|error| database(error, "用量数据库操作失败"))
}
pub struct Store {
    pub(super) connection: Connection,
    overview_cache: OverviewCache,
    source_counts_cache: SourceCountsCache,
    maintenance_deferred: Cell<Option<&'static str>>,
}
pub type OverviewCache = Arc<Mutex<Option<(String, Dashboard)>>>;
pub type SourceCountsCache = Arc<Mutex<(Option<u64>, BTreeMap<String, (u64, u64, i64)>)>>;
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Page {
    pub rows: Vec<Record>,
    pub total: u64,
    pub page: u32,
    pub detail_since: i64,
}
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Group {
    pub id: String,
    pub totals: Totals,
}
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Dashboard {
    pub totals: Totals,
    pub providers: Vec<Group>,
    pub models: Vec<Group>,
    /// By gateway key, `OWN_ENTRY_KEY` for the client's own. Unlike the other
    /// groups these are of every key, whichever one the filter names.
    pub entry_keys: Vec<Group>,
    pub detail_since: i64,
    pub sources: BTreeMap<String, u64>,
}
/// The rollup of the requests of a day that are alike in everything kept in
/// `example`, counters included: `totals` over all of them.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Daily {
    #[serde(default)]
    scope: Option<String>,
    client: String,
    provider: Option<String>,
    model: Option<String>,
    source: String,
    status: Option<u16>,
    /// The gateway key its requests came in with, where SQL can read it;
    /// absent for the client's own, as in every rollup written before.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    entry_key: Option<String>,
    totals: Totals,
    example: Record,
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
struct Buckets(BTreeMap<String, Bucket>);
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
    fn save(self, c: &Connection) -> Result<()> {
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
pub(super) fn rejudge_daily(c: &Connection) -> Result<()> {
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
/// A cursor's body is compressed (`usage_compress`); the identifiers of a
/// receipt are keys (`usage_key`), as those of a stored record are, the
/// gateway key its request came in with among them.
pub(super) fn common_schema(c: &Connection) -> Result<()> {
    db(c.execute_batch(
        "CREATE TABLE IF NOT EXISTS cursors(id TEXT PRIMARY KEY,body BLOB NOT NULL);
         CREATE TABLE IF NOT EXISTS daily(id TEXT PRIMARY KEY,day INTEGER NOT NULL,body TEXT NOT NULL);
         CREATE TABLE IF NOT EXISTS metadata(key TEXT PRIMARY KEY,value TEXT NOT NULL);
         CREATE TABLE IF NOT EXISTS price_bases(hash TEXT PRIMARY KEY,body TEXT NOT NULL);
         CREATE TABLE IF NOT EXISTS receipts(id BLOB PRIMARY KEY,client TEXT NOT NULL,source TEXT NOT NULL,time INTEGER NOT NULL,provider BLOB,response BLOB,signature BLOB,ended INTEGER NOT NULL,effective INTEGER NOT NULL,operation TEXT NOT NULL DEFAULT 'model',entry BLOB);
         CREATE INDEX IF NOT EXISTS receipt_response ON receipts(client,response);
         CREATE INDEX IF NOT EXISTS receipt_signature ON receipts(client,signature,ended);
         CREATE INDEX IF NOT EXISTS daily_time ON daily(day);",
    ))
}

fn protect_sidecars(dir: &Path) -> Result<()> {
    for suffix in ["-wal", "-shm"] {
        let file = dir.join(format!("usage.sqlite{suffix}"));
        if file.exists() {
            storage::protect(&file, false)?;
        }
    }
    Ok(())
}

impl Store {
    pub fn open(dir: &Path) -> Result<Self> {
        storage::private_dir(dir)?;
        let path = dir.join("usage.sqlite");
        if std::fs::symlink_metadata(&path).is_ok_and(|m| m.file_type().is_symlink()) {
            return Err(failure("用量数据库路径无效"));
        }
        let mut connection = db(Connection::open(&path))?;
        storage::protect(&path, false)?;
        db(connection.busy_timeout(std::time::Duration::from_secs(3)))?;
        super::maintenance::configure(&connection)?;
        query::register(&connection)?;
        let version: i64 = db(connection.query_row("PRAGMA user_version", [], |row| row.get(0)))?;
        if version > 17 {
            return Err(failure("用量数据库来自更高版本，已保留原文件"));
        }
        if version != 0 {
            if version < 13 || !storage_v12::ready(&connection)? {
                return Err(failure("用量数据库版本过旧或未就绪，已保留原文件"));
            }
            if version == 13 {
                let tx = db(connection.transaction())?;
                storage_v12::upgrade_v13(&tx)?;
                db(tx.commit())?;
            }
            if !storage_v12::has_entry_columns(&connection)? {
                let tx = db(connection.transaction())?;
                storage_v12::add_entry_columns(&tx)?;
                db(tx.commit())?;
            }
            // Version 13 goes on from where version 14 stood.
            if version < 15 {
                let tx = db(connection.transaction())?;
                storage_v12::upgrade_v14(&tx)?;
                db(tx.commit())?;
            }
            if version < 16 {
                let tx = db(connection.transaction())?;
                storage_v12::upgrade_v15(&tx)?;
                db(tx.commit())?;
            }
            if version < 17 {
                let tx = db(connection.transaction())?;
                storage_v12::upgrade_v16(&tx)?;
                db(tx.commit())?;
            }
            if !storage_v12::claude_timing_current(&connection)? {
                let tx = db(connection.transaction())?;
                storage_v12::reread_claude_timing(&tx)?;
                db(tx.commit())?;
            }
            if !storage_v12::pi_sessions_current(&connection)? {
                let tx = db(connection.transaction())?;
                storage_v12::reread_pi_sessions(&tx)?;
                db(tx.commit())?;
            }
            storage_v12::ensure_indexes(&connection)?;
            protect_sidecars(dir)?;
            return Ok(Self {
                connection,
                overview_cache: Default::default(),
                source_counts_cache: Default::default(),
                maintenance_deferred: Cell::default(),
            });
        }
        db(connection.execute_batch("PRAGMA journal_mode=WAL; PRAGMA synchronous=NORMAL;"))?;
        let tx = db(connection.transaction())?;
        common_schema(&tx)?;
        storage_v12::initialize(&tx)?;
        db(tx.commit())?;
        protect_sidecars(dir)?;
        Ok(Self {
            connection,
            overview_cache: Default::default(),
            source_counts_cache: Default::default(),
            maintenance_deferred: Cell::default(),
        })
    }
    pub fn reader(dir: &Path) -> Result<Self> {
        let connection = db(Connection::open_with_flags(
            dir.join("usage.sqlite"),
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
        ))?;
        #[cfg(feature = "desktop")]
        const READER_PRAGMAS: &str =
            "PRAGMA query_only=ON; PRAGMA temp_store=MEMORY; PRAGMA cache_size=-4000;";
        #[cfg(not(feature = "desktop"))]
        const READER_PRAGMAS: &str =
            "PRAGMA query_only=ON; PRAGMA temp_store=MEMORY; PRAGMA cache_size=-2000;";
        db(connection.execute_batch(READER_PRAGMAS))?;
        query::register(&connection)?;
        db(connection.busy_timeout(std::time::Duration::from_secs(3)))?;
        Ok(Self {
            connection,
            overview_cache: Default::default(),
            source_counts_cache: Default::default(),
            maintenance_deferred: Cell::default(),
        })
    }
    pub(super) fn needs_reclaim(&self) -> Result<bool> {
        if self.maintenance_deferred.get().is_some() {
            return Ok(true);
        }
        let marked: bool = db(self.connection.query_row(
            "SELECT EXISTS(SELECT 1 FROM metadata WHERE key IN ('storage_repack','storage_dirty','price_bases_dirty'))",
            [],
            |row| row.get(0),
        ))?;
        if marked || storage_v12::dead_diagnostics_pending(&self.connection)? {
            return Ok(true);
        }
        Ok(super::maintenance::needs_checkpoint_or_vacuum(
            &self.connection,
        ))
    }
    pub fn reclaim_space(&self) -> Result<()> {
        // Pruning and VACUUM wait for every conversion: what they free only
        // becomes unreferenced once the last batch is in.
        let pending: bool = storage_v12::packing_pending(&self.connection)?
            || storage_v12::reshape_pending(&self.connection)?
            || self.merging_pending()?;
        let repack: bool = db(self.connection.query_row(
            "SELECT EXISTS(SELECT 1 FROM metadata WHERE key='storage_repack')",
            [],
            |row| row.get(0),
        ))?;
        let dirty: bool = db(self.connection.query_row(
            "SELECT EXISTS(SELECT 1 FROM metadata WHERE key='storage_dirty')",
            [],
            |row| row.get(0),
        ))?;
        let dead_diag = storage_v12::dead_diagnostics_pending(&self.connection)?;
        let result =
            super::maintenance::reclaim(&self.connection, !pending, repack, dirty, dead_diag)?;
        self.maintenance_deferred.set(match result {
            super::maintenance::Reclaim::Deferred(reason) => Some(reason),
            super::maintenance::Reclaim::CheckpointPending => {
                Some("用量记录已整理，空间回收等待查询结束")
            }
            _ => None,
        });
        if matches!(
            result,
            super::maintenance::Reclaim::Ready | super::maintenance::Reclaim::CheckpointPending
        ) && !pending
        {
            if repack {
                db(self
                    .connection
                    .execute("DELETE FROM metadata WHERE key='storage_repack'", []))?;
            }
            if dirty {
                db(self
                    .connection
                    .execute("DELETE FROM metadata WHERE key='storage_dirty'", []))?;
            }
        }
        Ok(())
    }
    pub fn maintenance_status(&self) -> Option<String> {
        if let Some(reason) = self.maintenance_deferred.get() {
            return Some(reason.into());
        }
        let marked = |key: &str| {
            self.connection
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM metadata WHERE key=?1)",
                    [key],
                    |r| r.get::<_, bool>(0),
                )
                .unwrap_or(false)
        };
        if marked("storage_repack") {
            Some("用量存储正在回收空间".into())
        } else if marked("price_bases_kept") {
            Some("部分用量汇总或记录无法读取，价格快照暂不清理".into())
        } else {
            None
        }
    }
    /// Restartable storage-only conversion. Prices and associations remain exact;
    /// identical gateway/source metric projections share the same stored rows.
    /// Each call does one bounded batch and answers whether more may remain.
    pub fn compact_storage_batch(&mut self) -> Result<bool> {
        // Saving records again leaves new diagnostics to pack, so it goes first.
        if storage_v12::reshape_batch(&self.connection, 2000)? {
            return Ok(true);
        }
        // Merging rollups touches no record, so it need not come before or
        // after that. It deletes most payloads and writes a few new ones, so
        // packing follows it and packs only what is left.
        if self.merge_daily_batch(500)? {
            return Ok(true);
        }
        storage_v12::compact_diagnostics(&self.connection)
    }
    fn merging_pending(&self) -> Result<bool> {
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
    pub(super) fn merge_daily_batch(&mut self, limit: usize) -> Result<bool> {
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
            db(tx.execute_batch(
                "INSERT OR REPLACE INTO metadata VALUES('storage_repack','1');
                 INSERT OR REPLACE INTO metadata VALUES('price_bases_dirty','1');",
            ))?;
        }
        buckets.save(&tx)?;
        if finished {
            db(tx.execute_batch(
                "DELETE FROM metadata WHERE key='storage_daily_after';
                 INSERT OR REPLACE INTO metadata VALUES('storage_daily','ready');
                 INSERT OR REPLACE INTO metadata VALUES('price_bases_dirty','1');",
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
    pub fn with_caches(
        mut self,
        overview: OverviewCache,
        source_counts: SourceCountsCache,
    ) -> Self {
        self.overview_cache = overview;
        self.source_counts_cache = source_counts;
        self
    }
    pub fn reader_with_caches(
        dir: &Path,
        overview: OverviewCache,
        source_counts: SourceCountsCache,
    ) -> Result<Self> {
        Ok(Self::reader(dir)?.with_caches(overview, source_counts))
    }
    pub fn snapshot<T>(&self, f: impl FnOnce(&Self) -> Result<T>) -> Result<T> {
        db(self.connection.execute_batch("BEGIN DEFERRED;"))?;
        let result = f(self);
        let end = db(self.connection.execute_batch("ROLLBACK;"));
        result.and_then(|value| end.map(|()| value))
    }
    pub fn source_counts(&self, source: &str) -> Result<(u64, u64, i64)> {
        let ver = query::version(&self.connection)?;
        {
            let cache = self.source_counts_cache.lock();
            if cache.0 == Some(ver) {
                if let Some(&counts) = cache.1.get(source) {
                    return Ok(counts);
                }
            }
        }
        let (merged, pending) = db(self.connection.query_row(
            "SELECT count(*) FILTER (WHERE effective=0),count(*) FILTER (WHERE effective=2) FROM v12_rows WHERE source=usage_label(?1) AND effective IN (0,2)",
            [source],
            |r| Ok((r.get(0)?, r.get(1)?)),
        ))?;
        let historical = db(self.connection.query_row(
            "SELECT coalesce((SELECT cast(value as integer) FROM metadata WHERE key=?1),0)",
            [format!("historical_{source}")],
            |r| r.get(0),
        ))?;
        let counts = (merged, pending, historical);
        let mut cache = self.source_counts_cache.lock();
        if cache.0 != Some(ver) {
            cache.0 = Some(ver);
            cache.1.clear();
        }
        cache.1.insert(source.to_owned(), counts);
        Ok(counts)
    }
    /// The keys pi was issued to reach other clients' providers with.
    pub(super) fn links(&self) -> Links {
        Links::load(self.data_dir())
    }
    pub fn data_dir(&self) -> Option<&Path> {
        let dir = self.connection.path().and_then(|p| Path::new(p).parent())?;
        if dir.file_name().and_then(|n| n.to_str()) == Some("usage")
            && !dir.join("antigravity-accounts.json").exists()
        {
            dir.parent().or(Some(dir))
        } else {
            Some(dir)
        }
    }
    /// The cursor `id`. One too damaged to be read is none: its file is read
    /// from the start, and leaves it whole again.
    pub fn cursor(&self, id: &str) -> Result<Option<String>> {
        let mut statement = db(self
            .connection
            .prepare_cached("SELECT body FROM cursors WHERE id=?1"))?;
        let mut rows = db(statement.query([id]))?;
        let Some(row) = db(rows.next())? else {
            return Ok(None);
        };
        Ok(db(row.get_ref(0))?
            .as_blob()
            .ok()
            .and_then(storage_v12::expand))
    }
    pub fn cursors(&self, ids: &[String]) -> Result<std::collections::HashMap<String, String>> {
        if ids.is_empty() {
            return Ok(std::collections::HashMap::new());
        }
        let _snapshot = self.read_snapshot()?;
        let mut out = std::collections::HashMap::with_capacity(ids.len());
        for chunk in ids.chunks(500) {
            let placeholders = std::iter::repeat_n("?", chunk.len())
                .collect::<Vec<_>>()
                .join(",");
            let mut stmt = db(self.connection.prepare(&format!(
                "SELECT id,body FROM cursors WHERE id IN ({placeholders})"
            )))?;
            let mut rows = db(stmt.query(rusqlite::params_from_iter(chunk.iter())))?;
            while let Some(row) = db(rows.next())? {
                let id: String = db(row.get(0))?;
                let raw = db(row.get_ref(1))?.as_blob().ok();
                if let Some(text) = raw.and_then(storage_v12::expand) {
                    out.insert(id, text);
                }
            }
        }
        Ok(out)
    }
    /// Drops the cursors of `source`'s files that are gone: its own that are
    /// not among `found`, the files of this round. Antigravity's say of no
    /// source, and stay. Whose a cursor is is told only by opening it, so the
    /// files are listed in `metadata`, and the cursors are gone through only
    /// when the files are not those of the last time.
    pub fn forget_cursors(&mut self, source: &str, found: &[String]) -> Result<()> {
        let mark = format!("cursor_files_{source}");
        let files = storage::digest(found.concat().as_bytes());
        let tx = db(self.connection.transaction())?;
        if db(tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM metadata WHERE key=?1 AND value=?2)",
            params![mark, files],
            |r| r.get::<_, bool>(0),
        ))? {
            return Ok(());
        }
        let found = serde_json::to_string(found).map_err(|_| failure("同步游标保存失败"))?;
        for id in cursors_of(&tx, source, &found)? {
            db(tx.execute("DELETE FROM cursors WHERE id=?1", [id]))?;
        }
        db(tx.execute(
            "INSERT OR REPLACE INTO metadata VALUES(?1,?2)",
            params![mark, files],
        ))?;
        db(tx.commit())
    }
    pub fn source_generation(&self, source: &str) -> Result<u64> {
        db(self.connection.query_row(
            "SELECT coalesce((SELECT cast(value AS INTEGER) FROM metadata WHERE key=?1),0)",
            [format!("source_generation_{source}")],
            |row| row.get(0),
        ))
    }
    pub fn write_batch(&mut self, records: &[Record], cursor: Option<(&str, &str)>) -> Result<()> {
        self.write_batch_with_superseded(records, &[], cursor)
    }
    /// Writes the records, and tells the places of those that cannot be: one
    /// with something wrong of its own holds up none of the others. A fault
    /// of the database as a whole is an error and says nothing of any of them.
    pub fn write_each(&mut self, records: &[Record]) -> Result<Vec<usize>> {
        match self.write_batch(records, None) {
            Ok(()) => return Ok(Vec::new()),
            Err(error) if database_failed(&error) => return Err(error),
            Err(_) => {}
        }
        let mut refused = Vec::new();
        for (place, record) in records.iter().enumerate() {
            match self.write_batch(std::slice::from_ref(record), None) {
                Ok(()) => {}
                Err(error) if database_failed(&error) => return Err(error),
                Err(_) => refused.push(place),
            }
        }
        Ok(refused)
    }
    pub fn write_batch_with_superseded(
        &mut self,
        records: &[Record],
        superseded_ids: &[String],
        cursor: Option<(&str, &str)>,
    ) -> Result<()> {
        if records.is_empty() && superseded_ids.is_empty() {
            match cursor {
                None => return Ok(()),
                Some((id, body)) if self.cursor(id)?.as_deref() == Some(body) => return Ok(()),
                _ => {}
            }
        }
        // Whatever is written may meet a record of the gateway's of a
        // request pi made through a node for another client, already kept:
        // a line of that client's own sessions is not one with it, so the
        // keys are wanted in every write, not only in one that holds such a
        // record or a line of pi's.
        let links = if records.is_empty() {
            Links::default()
        } else {
            self.links()
        };
        let tx = db(self.connection.transaction())?;
        let mut changed = false;
        let mut failures = Vec::new();
        for r in records {
            if claude_failure(r) {
                failures.push(r);
            } else {
                changed |= insert(&tx, &links, r)?;
            }
        }
        changed |= insert_claude_failures(&tx, &links, failures)?;
        changed |= Self::remove_superseded_in_tx(&tx, superseded_ids)?;
        if let Some((id, body)) = cursor {
            db(tx.execute("INSERT INTO cursors(id,body) VALUES(?1,usage_compress(?2)) ON CONFLICT(id) DO UPDATE SET body=excluded.body WHERE cursors.body<>excluded.body",params![id,body]))?;
        }
        if changed {
            query::changed(&tx)?;
        }
        db(tx.commit())
    }
    pub fn detail(&self, id: &str) -> Result<Record> {
        let _snapshot = self.read_snapshot()?;
        storage_v12::record(&self.connection, id)?.ok_or_else(|| failure("用量记录不存在"))
    }
    fn read_snapshot(&self) -> Result<Option<rusqlite::Transaction<'_>>> {
        self.connection
            .is_autocommit()
            .then(|| db(self.connection.unchecked_transaction()))
            .transpose()
    }
    pub fn logs(&self, f: &Filter) -> Result<Page> {
        let _snapshot = self.read_snapshot()?;
        let (condition, args) = query::conditions(f, "r", true);
        // Ambiguous records remain inspectable, but are excluded from aggregates.
        let eligible = query::eligible(f, "r", true);
        let where_sql = format!("{eligible} AND {condition}");
        let requested_page = f.page.max(1);
        let offset = u64::from(requested_page - 1) * 20;
        let query_page = |offset: u64| -> Result<(Vec<i64>, Option<u64>)> {
            let mut stmt = db(self.connection.prepare(&format!(
                "SELECT r.rid,COUNT(*) OVER () FROM {} r WHERE {where_sql} ORDER BY time DESC,local_sequence DESC,id DESC LIMIT 20 OFFSET {offset}",
                query::RECORD_ROWS
            )))?;
            let mut rows = db(stmt.query(rusqlite::params_from_iter(args.iter())))?;
            let mut rids = Vec::new();
            let mut total = None;
            while let Some(row) = db(rows.next())? {
                rids.push(db(row.get(0))?);
                if total.is_none() {
                    total = Some(db(row.get(1))?);
                }
            }
            Ok((rids, total))
        };
        let (mut rids, counted) = query_page(offset)?;
        let (total, page) = match counted {
            Some(total) => (total, requested_page),
            None if offset == 0 => (0, 1),
            None => {
                let total: u64 = db(self.connection.query_row(
                    &format!(
                        "SELECT count(*) FROM {} r WHERE {where_sql}",
                        query::RECORD_ROWS
                    ),
                    rusqlite::params_from_iter(args.iter()),
                    |r| r.get(0),
                ))?;
                let clamped = (total.div_ceil(20) as u32).max(1);
                if total > 0 {
                    (rids, _) = query_page(u64::from(clamped - 1) * 20)?;
                }
                (total, clamped)
            }
        };
        let mut records = storage_v12::load_records_batch(&self.connection, &rids)?;
        if f.source.as_deref() == Some("proxy") {
            for r in &mut records {
                r.gateway_only();
            }
        }
        Ok(Page {
            rows: records,
            total,
            page,
            detail_since: self.detail_since()?,
        })
    }
    pub(crate) fn recent_gateway_requests(
        &self,
        client: &str,
        at: i64,
    ) -> Result<BTreeMap<String, u64>> {
        // Verify the logical `records` view is intact before running the indexed base-table scan.
        let mut guard = db(self
            .connection
            .prepare_cached("SELECT 1 FROM records LIMIT 0"))?;
        db(guard.query_row([], |_| Ok(())).optional())?;
        // A logical gateway record counts once, regardless of retry attempts or
        // correlated client-session records. The existing time index bounds this read.
        let mut stmt = db(self.connection.prepare_cached(
            "SELECT usage_value(p.value),count(*) FROM v12_records r LEFT JOIN v12_attempt_rows a ON a.owner=r.rid AND a.ordinal=r.last LEFT JOIN v12_dimensions dim ON dim.shape=a.shape JOIN v12_dictionary p ON p.id=dim.provider WHERE r.client=usage_label(?1) AND r.source=0 AND r.effective=1 AND r.time>?2 AND r.time<=?3 GROUP BY dim.provider",
        ))?;
        let rows = db(stmt.query_map(params![client, at - 3_600_000, at], |row| {
            Ok((row.get(0)?, row.get(1)?))
        }))?;
        db(rows.collect())
    }
    pub fn dashboard(&self, f: &Filter) -> Result<Dashboard> {
        let _snapshot = self.read_snapshot()?;
        let key = query::overview_key(&self.connection, f)?;
        if let Some((saved, view)) = self.overview_cache.lock().as_ref() {
            if saved == &key {
                return Ok(view.clone());
            }
        }
        let view = query::dashboard(&self.connection, f, self.detail_since()?)?;
        *self.overview_cache.lock() = Some((key, view.clone()));
        Ok(view)
    }
    /// The curves of `f`, given what the journal says failed in its range
    /// and which host each provider is on.
    pub fn curves(
        &self,
        f: &Filter,
        failures_since: i64,
        failures: &[crate::events::UpstreamFailure],
        hosts: &BTreeMap<String, String>,
        now: i64,
    ) -> Result<super::curves::Curves> {
        let _snapshot = self.read_snapshot()?;
        super::curves::read(
            &self.connection,
            f,
            failures_since,
            failures,
            hosts,
            self.detail_since()?,
            now,
            self.data_dir(),
        )
    }
    /// Whether the periods differed from the saved ones and were written.
    #[cfg(test)]
    pub(super) fn save_antigravity_quota(
        &mut self,
        id: &str,
        periods: &super::antigravity::quota::Periods,
    ) -> Result<bool> {
        self.save_antigravity_quota_at(id, periods, None)
    }
    pub(super) fn save_antigravity_quota_at(
        &mut self,
        id: &str,
        periods: &super::antigravity::quota::Periods,
        refreshed_at: Option<i64>,
    ) -> Result<bool> {
        let key = format!("antigravity_quota:{id}");
        let body = serde_json::to_string(periods).map_err(|_| failure("当前周期无法保存"))?;
        let tx = db(self.connection.transaction())?;
        let current: Option<String> = db(tx
            .query_row("SELECT value FROM metadata WHERE key=?1", [&key], |r| {
                r.get(0)
            })
            .optional())?;
        let changed = current.as_deref() != Some(&body);
        if !changed && refreshed_at.is_none() {
            return Ok(false);
        }
        if changed {
            db(tx.execute(
                "INSERT INTO metadata(key,value) VALUES(?1,?2) ON CONFLICT(key) DO UPDATE SET value=excluded.value",
                params![key, body],
            ))?;
        }
        if let Some(at) = refreshed_at {
            let refresh_key = format!("antigravity_quota_refreshed:{id}");
            db(tx.execute(
                "INSERT INTO metadata(key,value) VALUES(?1,?2) ON CONFLICT(key) DO UPDATE SET value=excluded.value WHERE metadata.value<>excluded.value",
                params![refresh_key, at.to_string()],
            ))?;
        }
        db(tx.commit())?;
        Ok(changed)
    }
    /// What is kept under `key` beside the records, none where nothing is.
    pub(super) fn metadata_value(&self, key: &str) -> Result<Option<String>> {
        db(self
            .connection
            .query_row("SELECT value FROM metadata WHERE key=?1", [key], |r| {
                r.get(0)
            })
            .optional())
    }
    /// Keeps `value` under `key`. Whether it differed from what was kept:
    /// one that did not is not written again.
    pub(super) fn save_metadata_value(&mut self, key: &str, value: &str) -> Result<bool> {
        let written = db(self.connection.execute(
            "INSERT INTO metadata(key,value) VALUES(?1,?2) ON CONFLICT(key) DO UPDATE SET value=excluded.value WHERE metadata.value<>excluded.value",
            params![key, value],
        ))?;
        Ok(written > 0)
    }
    /// Keeps what a provider of pi's said last of its allowance being used
    /// up, unless what is kept is no older.
    pub(super) fn save_pi_allowance(&mut self, told: &super::pi_sessions::Exhausted) -> Result<()> {
        let key = format!("pi_allowance:{}", told.provider);
        let kept = self
            .metadata_value(&key)?
            .and_then(|kept| serde_json::from_str::<Value>(&kept).ok());
        if kept.is_some_and(|kept| kept["at"].as_i64().is_some_and(|at| at >= told.at)) {
            return Ok(());
        }
        let body = serde_json::json!({"at": told.at, "resetsAt": told.resets_at});
        self.save_metadata_value(&key, &body.to_string())?;
        Ok(())
    }
    /// What a provider of pi's said last of its allowance being used up:
    /// when, and when it said the allowance comes back.
    pub(super) fn pi_allowance(&self, provider: &str) -> Result<Option<(i64, Option<i64>)>> {
        let kept = self
            .metadata_value(&format!("pi_allowance:{provider}"))?
            .and_then(|kept| serde_json::from_str::<Value>(&kept).ok());
        Ok(kept.and_then(|kept| Some((kept["at"].as_i64()?, kept["resetsAt"].as_i64()))))
    }
    /// The quota periods saved for the account, none where it was never read.
    fn antigravity_quota(&self, id: &str) -> Result<super::antigravity::quota::Periods> {
        let raw: Option<String> = db(self
            .connection
            .query_row(
                "SELECT value FROM metadata WHERE key=?1",
                [format!("antigravity_quota:{id}")],
                |r| r.get(0),
            )
            .optional())?;
        Ok(raw
            .map(|s| serde_json::from_str(&s).map_err(|_| failure("已保存的账号周期无法读取")))
            .transpose()?
            .unwrap_or_default())
    }
    fn antigravity_quota_refreshed(&self, id: &str) -> Result<Option<i64>> {
        let raw: Option<String> = db(self
            .connection
            .query_row(
                "SELECT value FROM metadata WHERE key=?1",
                [format!("antigravity_quota_refreshed:{id}")],
                |r| r.get(0),
            )
            .optional())?;
        Ok(raw.and_then(|s| s.parse::<i64>().ok()).filter(|&at| at > 0))
    }
    /// The saved accounts in their order, each with the saved periods that
    /// are running at `now_ms` and when its quota was last refreshed.
    pub(super) fn antigravity_quotas(
        &self,
        now_ms: i64,
    ) -> Result<
        Vec<(
            super::antigravity::quota::Account,
            super::antigravity::quota::Periods,
            Option<i64>,
        )>,
    > {
        let _snapshot = self.read_snapshot()?;
        let Some(data) = self.data_dir() else {
            return Ok(Vec::new());
        };
        crate::antigravity::auth::usage_accounts(data)?
            .into_iter()
            .map(|account| {
                let mut periods = self.antigravity_quota(&account.id)?;
                periods.retain(|_, period| period.current(now_ms));
                let refreshed_at = self.antigravity_quota_refreshed(&account.id)?;
                Ok((account, periods, refreshed_at))
            })
            .collect()
    }
    pub(super) fn antigravity_models(&self) -> Result<Option<String>> {
        db(self
            .connection
            .query_row(
                "SELECT value FROM metadata WHERE key='antigravity_models'",
                [],
                |r| r.get(0),
            )
            .optional())
    }
    pub(super) fn save_antigravity_models(&mut self, models: &str) -> Result<()> {
        db(self.connection.execute("INSERT INTO metadata(key,value) VALUES('antigravity_models',?1) ON CONFLICT(key) DO UPDATE SET value=excluded.value", [models]))?;
        Ok(())
    }
    /// Mends, once, what versions before the second way of reading Claude
    /// Code sessions kept of an API error whose file is gone by now: a
    /// request turned away with a status, kept with no model and no usage.
    /// It asked for the model of the latest request before it in its session
    /// that names one, and consumed what Claude Code writes of such a
    /// request, zeros, priced as any usage is. One with no such request
    /// stays as it is, as does all that is archived. Run once the files that
    /// are left have been read again: they tell of their own errors, which
    /// are then no longer without usage. Whether anything changed.
    pub(super) fn repair_claude_errors(&mut self, pricing: &Pricing) -> Result<bool> {
        let tx = db(self.connection.transaction())?;
        let pending = db(tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM metadata WHERE key='claude_error_repair')",
            [],
            |row| row.get::<_, bool>(0),
        ))?;
        if !pending {
            return Ok(false);
        }
        let rids = {
            let mut stmt = db(tx.prepare(
                "SELECT DISTINCT a.owner,r.time FROM v12_all_attempts a JOIN v12_rows r ON r.rid=a.owner WHERE r.source=usage_label('claude') AND a.model IS NULL AND a.status BETWEEN 400 AND 599 AND a.input IS NULL AND a.output IS NULL ORDER BY r.time,a.owner",
            ))?;
            let rows = db(stmt.query_map([], |row| row.get::<_, i64>(0)))?;
            db(rows.collect::<rusqlite::Result<Vec<_>>>())?
        };
        let mut changed = false;
        for rid in rids {
            let mut r = storage_v12::load_record(&tx, rid)?;
            let (client, source) = (r.client.clone(), r.source.clone());
            let target = client == "claude"
                && source == "claude"
                && !r.detail_archived
                && r.attempts.len() == 1
                && r.attempts.iter().all(|a| {
                    a.transport == "session"
                        && a.outcome == "failed"
                        && a.status.is_some_and(|status| (400..600).contains(&status))
                        && a.requested_model.is_none()
                        && a.response_model.is_none()
                        && a.tokens == Tokens::default()
                });
            if !target {
                continue;
            }
            let Some(model) = Self::claude_model_before(&tx, rid)? else {
                continue;
            };
            let a = &mut r.attempts[0];
            a.requested_model = Some(model.clone());
            a.pricing_model = Some(model);
            a.tokens = parse_tokens(
                &serde_json::json!({"input_tokens": 0, "output_tokens": 0,
                    "cache_creation_input_tokens": 0, "cache_read_input_tokens": 0}),
                true,
            );
            a.price = a.calculate_price(pricing, &client);
            a.annotate_availability(&source);
            storage_v12::update(&tx, &r)?;
            changed = true;
        }
        db(tx.execute("DELETE FROM metadata WHERE key='claude_error_repair'", []))?;
        if changed {
            db(tx.execute_batch(
                "INSERT OR REPLACE INTO metadata VALUES('storage_dirty','1');
                 INSERT OR REPLACE INTO metadata VALUES('price_bases_dirty','1');",
            ))?;
            query::changed(&tx)?;
        }
        db(tx.commit())?;
        Ok(changed)
    }
    /// The model the latest request of a Claude Code session before the
    /// record `rid` asked for, or with none named the one that answered it.
    fn claude_model_before(c: &Connection, rid: i64) -> Result<Option<String>> {
        let mut stmt = db(c.prepare(
            "SELECT p.rid FROM v12_rows t JOIN v12_rows p ON p.session=t.session AND p.source=t.source WHERE t.rid=?1 AND (p.time<t.time OR p.time=t.time AND p.rid<t.rid) ORDER BY p.time DESC,p.rid DESC",
        ))?;
        let mut rows = db(stmt.query([rid]))?;
        while let Some(row) = db(rows.next())? {
            let before = storage_v12::load_record(c, db(row.get::<_, i64>(0))?)?;
            let model = before.final_attempt().and_then(|a| {
                a.requested_model
                    .clone()
                    .or_else(|| a.response_model.clone())
            });
            if model.is_some() {
                return Ok(model);
            }
        }
        Ok(None)
    }
    pub fn antigravity_stats(
        &self,
        f: &Filter,
        now_ms: i64,
    ) -> Result<super::antigravity::AntigravityUsageStats> {
        self.client_stats("antigravity", f, now_ms)
    }
    pub fn claude_stats(
        &self,
        f: &Filter,
        now_ms: i64,
    ) -> Result<super::antigravity::AntigravityUsageStats> {
        self.client_stats("claude", f, now_ms)
    }
    /// pi's figures: by the provider each request went to, and by the
    /// account of it then signed in where Vela keeps pi's accounts.
    pub fn pi_stats(
        &self,
        f: &Filter,
        now_ms: i64,
    ) -> Result<super::antigravity::AntigravityUsageStats> {
        let f = &Filter {
            client: Some("pi".into()),
            ..f.clone()
        };
        let _snapshot = self.read_snapshot()?;
        let vault = self
            .data_dir()
            .map(super::pi_sessions::Vault::load)
            .unwrap_or_default();
        let mut agg = super::antigravity::UsageStatsAggregator::new(f, now_ms);
        let mut labels = BTreeMap::new();
        storage_v12::scan_client_attempts(
            &self.connection,
            "pi",
            f.start.unwrap_or(0),
            f.end.unwrap_or(now_ms),
            f.operation.as_deref(),
            |mut row| {
                labels.extend(vault.group(&mut row));
                agg.ingest(row);
                Ok(())
            },
        )?;
        // pi's requests through a node for another client are that
        // client's, each in a group of the node's.
        let links = self.links();
        for client in links.clients() {
            let node = super::pi_links::node_of(client);
            storage_v12::scan_client_attempts_with(
                &self.connection,
                client,
                Some(&links.json_of(client)),
                f.start.unwrap_or(0),
                f.end.unwrap_or(now_ms),
                f.operation.as_deref(),
                |mut row| {
                    row.api_provider = node.map(str::to_owned);
                    labels.extend(vault.group(&mut row));
                    agg.ingest(row);
                    Ok(())
                },
            )?;
        }
        let mut stats = agg.finish();
        for group in &mut stats.providers {
            group.label = labels.get(&group.id).cloned();
        }
        Ok(stats)
    }
    fn client_stats(
        &self,
        client: &str,
        f: &Filter,
        now_ms: i64,
    ) -> Result<super::antigravity::AntigravityUsageStats> {
        let f = &Filter {
            client: Some(client.into()),
            ..f.clone()
        };
        let _snapshot = self.read_snapshot()?;
        let mut agg = super::antigravity::UsageStatsAggregator::new(f, now_ms);
        let data = (client == "antigravity").then(|| self.data_dir()).flatten();
        if let Some(data) = data {
            agg.timeline = crate::antigravity::auth::provider_timeline(data, None);
        }
        let accounts = data
            .map(crate::antigravity::auth::usage_accounts)
            .transpose()?
            .unwrap_or_default();
        let mut min_time = f.start.unwrap_or(0);
        let mut max_time = f.end.unwrap_or(now_ms);
        for (order, account) in accounts.into_iter().enumerate() {
            let periods = self.antigravity_quota(&account.id)?;
            let id = account.id.clone();
            let acc = super::antigravity::quota::AccountAccumulator::new(account, periods, now_ms);
            if let Some(start) = acc.earliest() {
                min_time = min_time.min(start);
                max_time = max_time.max(now_ms);
            }
            agg.accounts.insert(id, (order, acc));
        }
        storage_v12::scan_client_attempts(
            &self.connection,
            client,
            min_time,
            max_time,
            f.operation.as_deref(),
            |row| {
                agg.ingest(row);
                Ok(())
            },
        )?;
        Ok(agg.finish())
    }
    /// How fast the clients are spending at `now_ms`. `sessions` is when the
    /// reading of each client's sessions that last came to an end began.
    pub fn speed(
        &self,
        now_ms: i64,
        sessions: &BTreeMap<String, i64>,
    ) -> Result<super::speed::Speed> {
        let _snapshot = self.read_snapshot()?;
        super::speed::read(&self.connection, self.data_dir(), now_ms, sessions)
    }
    pub fn detail_since(&self) -> Result<i64> {
        let value: Option<String> = db(self
            .connection
            .query_row(
                "SELECT value FROM metadata WHERE key='detail_since'",
                [],
                |r| r.get(0),
            )
            .optional())?;
        Ok(value.and_then(|s| s.parse().ok()).unwrap_or(0))
    }
    pub(super) fn archive_details_step(&mut self, at: i64) -> Result<storage_v12::ColdStep> {
        let links = self.links().json();
        storage_v12::cold_batch(&mut self.connection, at, &links)
    }
    pub(super) fn archive_daily_step(&mut self, cutoff: i64) -> Result<bool> {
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
            return Ok(false);
        }
        let mut buckets = Buckets::default();
        Self::archive_into(&tx, &ids, Some(&mut buckets))?;
        buckets.save(&tx)?;
        db(tx.commit())?;
        Ok(true)
    }
    pub(super) fn finish_compact(&mut self, cutoff: i64, archived: bool) -> Result<()> {
        let conversions_pending = self.merging_pending()?
            || storage_v12::packing_pending(&self.connection)?
            || storage_v12::reshape_pending(&self.connection)?;
        let tx = db(self.connection.transaction())?;
        // It only moves on, and one that stays where it is is not written.
        db(tx.execute("INSERT INTO metadata(key,value) VALUES('detail_since',?1) ON CONFLICT(key) DO UPDATE SET value=excluded.value WHERE cast(excluded.value AS INTEGER)>cast(metadata.value AS INTEGER)",[cutoff.to_string()]))?;
        let dirty: bool = db(tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM metadata WHERE key='price_bases_dirty')",
            [],
            |r| r.get(0),
        ))?;
        if !conversions_pending && (archived || dirty) {
            bodies::prune_orphan_price_bases(&tx)?;
            if dirty {
                db(tx.execute("DELETE FROM metadata WHERE key='price_bases_dirty'", []))?;
            }
        }
        db(tx.commit())
    }
    #[cfg(test)]
    pub fn compact(&mut self, at: i64) -> Result<()> {
        let mut archived = false;
        loop {
            let step = self.archive_details_step(at)?;
            archived |= step.updated;
            if !step.more {
                break;
            }
        }
        let cutoff = query::bucket(at - 30 * DAY, DAY);
        while self.archive_daily_step(cutoff)? {
            archived = true;
        }
        self.finish_compact(cutoff, archived)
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
    fn archive_into(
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
    #[cfg(feature = "desktop")]
    pub(super) fn clean_exported_bill_batch(
        &mut self,
        rows: &[(String, String)],
        request: &super::billing::Request,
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
                || !super::billing::finished(&r)
                || storage::digest(super::billing::encoded(&r)?.as_bytes()) != *expected_digest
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
    pub(super) fn clean_exported_bill_daily(
        &mut self,
        request: &super::billing::Request,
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
            db(tx.execute_batch(
                "INSERT OR REPLACE INTO metadata VALUES('price_bases_dirty','1');
                 INSERT OR REPLACE INTO metadata VALUES('storage_dirty','1');",
            ))?;
            query::changed(&tx)?;
        }
        db(tx.commit())?;
        Ok(())
    }
    pub(super) fn backfill_batch(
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
                    [super::builtin_pricing::VERSION],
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
                            && super::builtin_pricing::canonical(&p.model)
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
            if cursor.daily {
                db(tx.execute(
                    "INSERT OR REPLACE INTO metadata VALUES('price_bases_dirty','1')",
                    [],
                ))?;
            } else {
                db(tx.execute_batch(
                    "INSERT OR REPLACE INTO metadata VALUES('storage_dirty','1');
                     INSERT OR REPLACE INTO metadata VALUES('price_bases_dirty','1');",
                ))?;
                // An old record kept its details for want of a price.
                storage_v12::cold_restart(&tx)?;
            }
            query::changed(&tx)?;
        }
        if rows.is_empty() && !cursor.daily && !deepseek_done {
            db(tx.execute(
                "INSERT OR REPLACE INTO metadata VALUES('deepseek_builtin_backfill_version',?1)",
                [super::builtin_pricing::VERSION],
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
    /// How many records the gateway kept under the handed-out key
    /// `entry_key` of a request that tells nothing of what it asked for
    /// (`unmodeled`). They are removed as well unless `dry_run`.
    pub fn forget_unmodeled(&mut self, entry_key: &str, dry_run: bool) -> Result<u64> {
        let tx = db(self.connection.transaction())?;
        let mut found = 0;
        for rids in storage_v12::keyed_gateway_rows(&tx, entry_key)?.chunks(256) {
            for r in storage_v12::load_records_batch(&tx, rids)? {
                if r.entry_key.as_deref() != Some(entry_key) || !unmodeled(&r) {
                    continue;
                }
                found += 1;
                if !dry_run {
                    storage_v12::remove_record(&tx, &r.id)?;
                }
            }
        }
        if found > 0 && !dry_run {
            query::changed(&tx)?;
        }
        db(tx.commit())?;
        Ok(found)
    }
    fn remove_superseded_in_tx(tx: &Connection, ids: &[String]) -> Result<bool> {
        if ids.is_empty() {
            return Ok(false);
        }
        let mut changed = false;
        let mut verified_sessions = std::collections::BTreeSet::new();
        for raw_id in ids {
            let id = raw_id.trim();
            if id.len() != 64 || !id.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
                return Err(failure("待清理的历史记录标识越界或格式无效"));
            }
            let Some(existing) = storage_v12::record(tx, id)? else {
                continue;
            };
            if existing.source != "antigravity"
                || existing.attempts.is_empty()
                || !existing
                    .attempts
                    .iter()
                    .all(|a| a.transport == "history_file")
            {
                return Err(failure("拒绝删除非 Antigravity 历史文件来源的用量记录"));
            }
            let Some(session_id) = existing.session_id.as_deref() else {
                return Err(failure("待清理的历史记录缺少会话标识"));
            };
            if !verified_sessions.contains(session_id) {
                if !storage_v12::has_local_api_for_session(tx, session_id)? {
                    return Err(failure("未找到替代的本地接口用量记录，拒绝删除历史记录"));
                }
                verified_sessions.insert(session_id.to_owned());
            }
            storage_v12::remove_record(tx, id)?;
            changed = true;
        }
        Ok(changed)
    }
    pub fn begin_rebuild(&mut self, source: &str) -> Result<()> {
        if !matches!(source, "codex" | "claude" | "grok" | "pi") {
            return Err(failure("只可重建会话来源"));
        }
        let tx = db(self.connection.transaction())?;
        db(tx.execute_batch("CREATE TABLE IF NOT EXISTS source_stage(source TEXT NOT NULL,id TEXT NOT NULL,body BLOB NOT NULL,PRIMARY KEY(source,id)) WITHOUT ROWID; CREATE TABLE IF NOT EXISTS source_stage_cursors(source TEXT NOT NULL,id TEXT NOT NULL,body TEXT NOT NULL,PRIMARY KEY(source,id)) WITHOUT ROWID;"))?;
        db(tx.execute("DELETE FROM source_stage WHERE source=?1", [source]))?;
        db(tx.execute("DELETE FROM source_stage_cursors WHERE source=?1", [source]))?;
        db(tx.commit())
    }
    pub fn stage_rebuild(
        &mut self,
        source: &str,
        records: &[Record],
        cursor: Option<(&str, &str)>,
    ) -> Result<()> {
        let tx = db(self.connection.transaction())?;
        for r in records {
            if r.source != source {
                return Err(failure("重建来源不一致"));
            }
            let mut r = preserve_existing(&tx, r)?;
            let staged: Option<Vec<u8>> = db(tx
                .query_row(
                    "SELECT body FROM source_stage WHERE source=?1 AND id=?2",
                    params![source, r.id],
                    |row| row.get(0),
                )
                .optional())?;
            if let Some(bytes) = staged {
                r = preserve_record(&r, Some(storage_v12::decode_stage(&bytes)?))?;
            }
            db(tx.execute("INSERT INTO source_stage VALUES(?1,?2,?3) ON CONFLICT(source,id) DO UPDATE SET body=excluded.body", params![source,r.id,storage_v12::encode_stage(&r)?]))?;
        }
        if let Some((id, body)) = cursor {
            db(tx.execute("INSERT INTO source_stage_cursors VALUES(?1,?2,?3) ON CONFLICT(source,id) DO UPDATE SET body=excluded.body",params![source,id,body]))?;
        }
        db(tx.commit())
    }
    pub fn finish_rebuild(&mut self, source: &str) -> Result<()> {
        let links = self.links();
        let tx = db(self.connection.transaction())?;
        let archived: bool = db(tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM receipts WHERE source=?1)",
            [source],
            |r| r.get(0),
        ))?;
        let cutoff:i64=db(tx.query_row("SELECT coalesce((SELECT cast(value AS INTEGER) FROM metadata WHERE key='detail_since'),0)",[],|r|r.get(0)))?;
        for rid in untold(&tx, source)? {
            // One too damaged to be read goes without a look at what it was
            // one with.
            let gone = storage_v12::load_record(&tx, rid).ok();
            storage_v12::remove_row(&tx, rid)?;
            if let Some(gone) = gone {
                dedup::reconcile(&tx, &links, &gone)?;
            }
        }
        // What stood for a request of the source's does so again, and what
        // is read again is old from the start.
        storage_v12::cold_restart(&tx)?;
        let mut after = String::new();
        let mut failures = Vec::new();
        loop {
            let rows = {
                let mut s=db(tx.prepare("SELECT id,body FROM source_stage WHERE source=?1 AND id>?2 ORDER BY id LIMIT 256"))?;
                let it = db(s.query_map(params![source, after], |r| {
                    Ok((r.get::<_, String>(0)?, r.get::<_, Vec<u8>>(1)?))
                }))?;
                db(it.collect::<rusqlite::Result<Vec<_>>>())?
            };
            if rows.is_empty() {
                break;
            }
            for (_, body) in &rows {
                let r = storage_v12::decode_stage(body)?;
                // Claude's and pi's details stay until a bill is cleaned up.
                if matches!(source, "claude" | "pi") || !archived || r.started_at >= cutoff {
                    if claude_failure(&r) {
                        failures.push(r);
                    } else {
                        insert(&tx, &links, &r)?;
                    }
                }
            }
            after = rows.last().unwrap().0.clone();
        }
        insert_claude_failures(&tx, &links, failures.iter().collect())?;
        // Older cursors have no source tag. The generation invalidates those
        // safely if a missing file returns, without touching another source.
        for id in cursors_of(&tx, source, "[]")? {
            db(tx.execute("DELETE FROM cursors WHERE id=?1", [id]))?;
        }
        db(tx.execute("INSERT INTO cursors SELECT id,usage_compress(body) FROM source_stage_cursors WHERE source=?1 ON CONFLICT(id) DO UPDATE SET body=excluded.body",[source]))?;
        db(tx.execute("INSERT INTO metadata VALUES(?1,'1') ON CONFLICT(key) DO UPDATE SET value=cast(value AS INTEGER)+1",[format!("source_generation_{source}")]))?;
        db(tx.execute("DELETE FROM source_stage WHERE source=?1", [source]))?;
        db(tx.execute("DELETE FROM source_stage_cursors WHERE source=?1", [source]))?;
        db(tx.execute(
            "INSERT OR REPLACE INTO metadata VALUES(?1,?2)",
            params![
                format!("historical_{source}"),
                if archived { cutoff } else { 0 }
            ],
        ))?;
        query::changed(&tx)?;
        db(tx.commit())
    }
}
/// What a cursor says of itself: its source, and the session of its file.
#[derive(Default, Deserialize)]
#[serde(default)]
struct Owner {
    source: String,
    session: Option<String>,
    pi: PiOwner,
}
#[derive(Default, Deserialize)]
#[serde(default)]
struct PiOwner {
    session: Option<String>,
}
/// The cursors of `source`'s that are not among `found`, a list of ids as
/// JSON. Whose a cursor is is told only by opening it, and one that cannot
/// be read is not known to be the source's.
fn cursors_of(c: &Connection, source: &str, found: &str) -> Result<Vec<String>> {
    let mut statement = db(
        c.prepare("SELECT id,body FROM cursors WHERE id NOT IN (SELECT value FROM json_each(?1))")
    )?;
    let mut rows = db(statement.query([found]))?;
    let mut ids = Vec::new();
    while let Some(row) = db(rows.next())? {
        let owner = db(row.get_ref(1))?
            .as_blob()
            .ok()
            .and_then(storage_v12::expand)
            .and_then(|text| serde_json::from_str::<Owner>(&text).ok());
        if owner.is_some_and(|owner| owner.source == source) {
            ids.push(db(row.get(0))?);
        }
    }
    Ok(ids)
}
/// The rows of `source` that its files no longer tell of: those of a session
/// whose file a rebuild has read, that the reading did not give again. A
/// session is known to have been read by the cursor its file was left with.
/// Its rows alone may name another: what a fork of a pi session copied stays
/// with the session that made the request, whose file may be gone.
fn untold(c: &Connection, source: &str) -> Result<Vec<i64>> {
    let mut read = std::collections::BTreeSet::new();
    {
        let mut statement = db(c.prepare("SELECT body FROM source_stage_cursors WHERE source=?1"))?;
        let mut rows = db(statement.query([source]))?;
        while let Some(row) = db(rows.next())? {
            let body: String = db(row.get(0))?;
            let owner = serde_json::from_str::<Owner>(&body).unwrap_or_default();
            read.extend(owner.session.or(owner.pi.session));
        }
    }
    let read = serde_json::to_string(&read).map_err(|_| failure("会话重建失败"))?;
    let mut statement = db(c.prepare(
        "SELECT rid FROM v12_rows WHERE source=usage_label(?1) AND session IN (SELECT usage_key(value) FROM json_each(?2)) AND usage_text(key) NOT IN (SELECT id FROM source_stage WHERE source=?1)",
    ))?;
    let rows = db(statement.query_map(params![source, read], |row| row.get(0)))?;
    db(rows.collect())
}
/// A record the gateway kept of a request that tells nothing of what it asked
/// for: one attempt over HTTP, answered whole and well, that named no model
/// and no response and counted no tokens. A question of what a key has left
/// was kept so before the gateway knew one for what it is
/// (`gateway::routing::balance_query`), and so is whatever else is asked for
/// without a model.
fn unmodeled(r: &Record) -> bool {
    let [a] = r.attempts.as_slice() else {
        return false;
    };
    r.source == "proxy"
        && r.completed
        && r.gateway_reported.is_none()
        && a.repeat_count == 1
        && a.transport == "http"
        && !a.stream
        && a.operation == Operation::Model
        && a.requested_model.is_none()
        && a.upstream_model.is_none()
        && a.response_model.is_none()
        && a.pricing_model.is_none()
        && a.model_display_name.is_none()
        && a.response_id.is_none()
        && a.tokens == Tokens::default()
        && a.raw_input_tokens.is_none()
        && a.inclusive_input_tokens.is_none()
        && a.status.is_some_and(|status| (200..300).contains(&status))
        && a.outcome == "success"
}
/// An API error Claude Code wrote into a session file in place of an answer.
fn claude_failure(r: &Record) -> bool {
    r.source == "claude" && r.final_attempt().is_some_and(|a| a.outcome == "failed")
}
/// Whether the request went through the gateway that Claude Code wrote the
/// API error `id` of, at `at`, in a session file of `client`. The way it went
/// is that of the request before it: the last one its session made in the
/// six hours before, which went through the gateway where its row is one of
/// a gateway record's; and with no such request, through the gateway where
/// the gateway recorded a failure of the client in the minute before. What
/// came after says nothing, a failure being what routes are changed for.
pub(super) fn claude_failure_through_gateway(
    c: &rusqlite::Connection,
    id: &str,
    session: Option<&str>,
    client: &str,
    at: i64,
) -> Result<bool> {
    let before = match session {
        Some(session) => storage_v12::claude_route(c, id, session, at)?,
        None => None,
    };
    match before {
        Some(through_gateway) => Ok(through_gateway),
        None => storage_v12::gateway_failed_before(c, client, at),
    }
}
/// Claude Code writes an API error down whichever way the request went, and
/// of one that went through the gateway the gateway keeps its own record:
/// see `claude_failure_through_gateway` for how the way it went is told. So
/// these are written once everything else of the same write is, each after
/// those that happened before it, and one that went through the gateway is
/// not written, nor left where an earlier reading wrote it.
fn insert_claude_failures(
    tx: &rusqlite::Transaction<'_>,
    links: &Links,
    mut failures: Vec<&Record>,
) -> Result<bool> {
    failures.sort_by_key(|r| (r.event_time(), &r.id));
    let mut changed = false;
    for r in failures {
        let at = r.event_time();
        let through_gateway =
            claude_failure_through_gateway(tx, &r.id, r.session_id.as_deref(), &r.client, at)?;
        if !through_gateway {
            changed |= insert(tx, links, r)?;
        } else if storage_v12::owner(tx, &r.id)?.is_some() {
            storage_v12::remove_record(tx, &r.id)?;
            changed = true;
        }
    }
    Ok(changed)
}
fn insert(tx: &rusqlite::Transaction<'_>, links: &Links, incoming: &Record) -> Result<bool> {
    if db(tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM receipts WHERE id=usage_key(?1))",
        [&incoming.id],
        |row| row.get::<_, bool>(0),
    ))? {
        return Ok(false);
    }
    let previous = storage_v12::record(tx, &incoming.id)?;
    let r = preserve_record(incoming, previous.clone())?;
    let mut r = r;
    if r.source != "antigravity" {
        r.finished_at = Some(r.event_time());
    }
    if r.source == "antigravity"
        && previous
            .as_ref()
            .is_some_and(|old| serde_json::to_value(old).ok() == serde_json::to_value(&r).ok())
    {
        return Ok(false);
    }
    let mut prepared = dedup::prepare_session(tx, links, &mut r)?;
    let r = &r;
    db(tx.execute("INSERT INTO metadata(key,value) VALUES('record_sequence','1') ON CONFLICT(key) DO UPDATE SET value=cast(value as integer)+1", []))?;
    let sequence: i64 = db(tx.query_row(
        "SELECT cast(value AS INTEGER) FROM metadata WHERE key='record_sequence'",
        [],
        |r| r.get(0),
    ))?;
    storage_v12::save(tx, r, 1, sequence)?;
    if let Some(old) = previous {
        if old.signature() != r.signature() {
            dedup::reconcile(tx, links, &old)?;
            prepared = None;
        }
    }
    dedup::reconcile_with(tx, links, r, prepared)?;
    Ok(true)
}

fn preserve_existing(tx: &rusqlite::Transaction<'_>, incoming: &Record) -> Result<Record> {
    let existing = storage_v12::record(tx, &incoming.id)?;
    preserve_record(incoming, existing)
}
/// Whether the conversation database of a CLI session told anything of this
/// attempt's step: the line of the session file tells none of these.
fn told_by_conversation(a: &Attempt) -> bool {
    a.response_id.is_some()
        || a.first_token_ms.is_some()
        || a.tokens.reasoning.is_some()
        || a.tokens.cache_write.is_some()
}
pub(super) fn preserve_record(incoming: &Record, existing: Option<Record>) -> Result<Record> {
    let mut r = incoming.clone();
    if let Some(old) = existing {
        if r.source == "antigravity"
            && old.attempts.iter().any(|a| a.transport == "local_api")
            && r.attempts.iter().all(|a| a.transport == "history_file")
        {
            // Transcript summaries do not replace the API's individual retries.
            return Ok(old);
        }
        if r.source != "proxy" {
            // Every line taken from a CLI session file is final, so a smaller
            // count there is a correction: a row that held the second run of a
            // rewound step returns to its first.
            let finished = r.attempts.iter().all(|a| a.transport == "cli_file");
            if (r.source != "antigravity" && old.completed && !r.completed)
                || (!finished
                    && old.final_attempt().and_then(|a| a.tokens.output)
                        > r.final_attempt().and_then(|a| a.tokens.output))
            {
                return Ok(old);
            }
            r.started_at = r.started_at.min(old.started_at);
            if r.source == "pi" && old.session_id.is_some() {
                // A fork of a pi session copies the entries before it: what
                // they tell of stays with the session that made the request.
                r.session_id = old.session_id.clone();
            }
            for (index, a) in r.attempts.iter_mut().enumerate() {
                let previous = if r.source == "antigravity" {
                    old.attempts.iter().find(|b| b.id == a.id)
                } else {
                    old.attempts.get(index)
                };
                let Some(b) = previous else {
                    continue;
                };
                // A line of a CLI session file read again once its
                // conversation database is gone is still the line it was:
                // what the database told of its step stays, and the line
                // says only how the step ended. Of a line that names no
                // model the database may have told the model and no more.
                if a.transport == "cli_file"
                    && b.transport == "cli_file"
                    && !told_by_conversation(a)
                    && (told_by_conversation(b)
                        || (a.response_model.is_none() && b.response_model.is_some()))
                    && (a.tokens.input, a.tokens.output, a.tokens.cache_read)
                        == (b.tokens.input, b.tokens.output, b.tokens.cache_read)
                {
                    let ended = (std::mem::take(&mut a.outcome), a.error_code.take());
                    *a = b.clone();
                    (a.outcome, a.error_code) = ended;
                    continue;
                }
                if r.source == "antigravity" && a.provider.is_none() && b.provider.is_some() {
                    a.provider = b.provider.clone();
                }
                a.cost_multiplier = b.cost_multiplier.clone();
                if let Some(price) = &b.price {
                    a.price = if a.tokens == b.tokens {
                        Some(price.clone())
                    } else if price.basis.is_some() {
                        // Late session fragments keep the original unit prices,
                        // version and multiplier, even after automatic updates.
                        Quote {
                            model: price.model.clone(),
                            data: price.basis.clone(),
                            version: price.version.clone(),
                            source: price.source.clone(),
                            multiplier: price.multiplier.clone(),
                        }
                        .calculate(&a.tokens, a.price_tier())
                    } else {
                        Some(price.clone())
                    };
                    a.pricing_model = b.pricing_model.clone();
                    a.pricing_basis = b.pricing_basis.clone();
                    a.mapping_revision = b.mapping_revision.clone();
                }
            }
        }
    }
    for attempt in &mut r.attempts {
        attempt.annotate_availability(&r.source);
    }
    Ok(r)
}

#[cfg(test)]
#[path = "query_plan_tests.rs"]
mod query_plan_tests;

#[cfg(test)]
mod test_support {
    use super::*;
    impl Store {
        pub(in crate::usage) fn archive_batch(&mut self, ids: &[String]) -> Result<()> {
            let tx = db(self.connection.transaction())?;
            let mut buckets = Buckets::default();
            Self::archive_into(&tx, ids, Some(&mut buckets))?;
            buckets.save(&tx)?;
            db(tx.commit())
        }
        /// Archives as versions before the shared rollups did: each request
        /// into the rollup of its exact usage.
        pub(in crate::usage) fn archive_batch_exact(&mut self, ids: &[String]) -> Result<()> {
            let tx = db(self.connection.transaction())?;
            Self::archive_into(&tx, ids, None)?;
            db(tx.commit())
        }
        pub fn backfill(&mut self, pricing: &Pricing) -> Result<()> {
            let prices = pricing.frozen();
            let mut cursor = BackfillCursor::default();
            while self.backfill_batch(&prices, &mut cursor)? {}
            Ok(())
        }
        pub fn rebuild(
            &mut self,
            source: &str,
            records: &[Record],
            cursors: &[(String, String)],
        ) -> Result<()> {
            self.begin_rebuild(source)?;
            for batch in records.chunks(2000) {
                self.stage_rebuild(source, batch, None)?;
            }
            for (id, body) in cursors {
                self.stage_rebuild(source, &[], Some((id, body)))?;
            }
            self.finish_rebuild(source)
        }
        /// Rebuilds `source` from the file of `session` alone, which tells of
        /// no request.
        pub fn rebuild_empty(&mut self, source: &str, session: &str) -> Result<()> {
            let cursor = serde_json::json!({"session": session}).to_string();
            self.rebuild(source, &[], &[("fixture-cursor-empty".into(), cursor)])
        }
    }
}
