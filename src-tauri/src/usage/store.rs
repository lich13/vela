use super::{model::*, pi_links::Links, query, storage_v12};
use crate::storage::{self, Result};
use parking_lot::Mutex;
use rusqlite::{params, Connection, OptionalExtension};
use std::{cell::Cell, collections::BTreeMap, path::Path, sync::Arc};

mod archive;
mod backfill;
mod quota;
mod read;
mod rebuild;
mod write;

pub(super) use archive::rejudge_daily;
pub(super) use backfill::{Job, BATCH};
pub use read::{Dashboard, Group, Page};
use rebuild::cursors_of;
pub(super) use write::claude_failure_through_gateway;

const DAY: i64 = 86_400_000;

pub(super) fn db<T>(r: rusqlite::Result<T>) -> Result<T> {
    r.map_err(|error| database(error, "用量数据库操作失败"))
}
pub struct Store {
    pub(super) connection: Connection,
    shared: Shared,
    maintenance_deferred: Cell<Option<&'static str>>,
}
/// What every connection of an instance shares: the prices its questions go
/// by, and the answers to the latest of them.
#[derive(Clone, Default)]
pub struct Shared {
    prices: Option<super::pricing::Pricing>,
    dashboards: Recent<Dashboard>,
    trends: Recent<super::trend::Trend>,
    /// How many requests a filter lists, what they cost and how many of them
    /// have no price.
    lists: Recent<(u64, String, u64)>,
    source_counts: SourceCounts,
}
impl Shared {
    pub fn new(prices: Option<super::pricing::Pricing>) -> Self {
        Self {
            prices,
            ..Self::default()
        }
    }
}
type SourceCounts = Arc<Mutex<(Option<u64>, BTreeMap<String, (u64, u64, i64)>)>>;
/// The latest few answers, the last asked for first.
#[derive(Clone)]
struct Recent<T>(Arc<Mutex<Vec<(String, T)>>>);
impl<T> Default for Recent<T> {
    fn default() -> Self {
        Self(Default::default())
    }
}
impl<T: Clone> Recent<T> {
    /// A page asks a chart, a table and what came before for each filter it
    /// is shown by; a window or two go back and forth between a few.
    const KEPT: usize = 8;
    fn get(&self, key: String, answer: impl FnOnce() -> Result<T>) -> Result<T> {
        let mut kept = self.0.lock();
        if let Some(at) = kept.iter().position(|(k, _)| *k == key) {
            kept[..=at].rotate_right(1);
            return Ok(kept[0].1.clone());
        }
        drop(kept);
        let value = answer()?;
        let mut kept = self.0.lock();
        kept.truncate(Self::KEPT - 1);
        kept.insert(0, (key, value.clone()));
        Ok(value)
    }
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
fn in_transaction(
    connection: &mut Connection,
    f: impl FnOnce(&Connection) -> Result<()>,
) -> Result<()> {
    let tx = db(connection.transaction())?;
    f(&tx)?;
    db(tx.commit())
}
/// Brings a database of an earlier `version` to this one, a step at a time.
fn upgrade(connection: &mut Connection, version: i64) -> Result<()> {
    if version < 13 || !storage_v12::ready(connection)? {
        return Err(failure("用量数据库版本过旧或未就绪，已保留原文件"));
    }
    if version == 13 {
        in_transaction(connection, storage_v12::upgrade_v13)?;
    }
    if !storage_v12::has_entry_columns(connection)? {
        in_transaction(connection, storage_v12::add_entry_columns)?;
    }
    // Version 13 goes on from where version 14 stood.
    if version < 15 {
        in_transaction(connection, storage_v12::upgrade_v14)?;
    }
    if version < 16 {
        in_transaction(connection, storage_v12::upgrade_v15)?;
    }
    if version < 17 {
        in_transaction(connection, storage_v12::upgrade_v16)?;
    }
    if !storage_v12::claude_timing_current(connection)? {
        in_transaction(connection, storage_v12::reread_claude_timing)?;
    }
    if !storage_v12::pi_sessions_current(connection)? {
        in_transaction(connection, storage_v12::reread_pi_sessions)?;
    }
    storage_v12::ensure_indexes(connection)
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
        if version == 0 {
            db(connection.execute_batch("PRAGMA journal_mode=WAL; PRAGMA synchronous=NORMAL;"))?;
            in_transaction(&mut connection, |tx| {
                common_schema(tx)?;
                storage_v12::initialize(tx)
            })?;
        } else {
            upgrade(&mut connection, version)?;
        }
        protect_sidecars(dir)?;
        Ok(Self::over(connection))
    }
    fn over(connection: Connection) -> Self {
        Self {
            connection,
            shared: Default::default(),
            maintenance_deferred: Cell::default(),
        }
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
        Ok(Self::over(connection))
    }
    pub(super) fn needs_reclaim(&self) -> Result<bool> {
        if self.maintenance_deferred.get().is_some() {
            return Ok(true);
        }
        Ok(self.marked("storage_repack")?
            || self.prune_due()?
            || storage_v12::dead_diagnostics_pending(&self.connection)?
            || super::maintenance::needs_checkpoint_or_vacuum(&self.connection))
    }
    fn marked(&self, key: &str) -> Result<bool> {
        db(self.connection.query_row(
            "SELECT EXISTS(SELECT 1 FROM metadata WHERE key=?1)",
            [key],
            |row| row.get(0),
        ))
    }
    /// Whether what nothing refers to any more is looked for this time. That
    /// goes through every table, so it is done once a day at most, or at once
    /// where the disk is short of room. An earlier version marked the price
    /// bases apart.
    fn prune_due(&self) -> Result<bool> {
        Ok(
            (self.marked("storage_dirty")? || self.marked("price_bases_dirty")?)
                && (storage_v12::rested(&self.connection, "storage_pruned", DAY)?
                    || !storage_v12::has_room(&self.connection)?),
        )
    }
    pub fn reclaim_space(&self) -> Result<()> {
        // Pruning and VACUUM wait for every conversion: what they free only
        // becomes unreferenced once the last batch is in.
        let pending: bool = storage_v12::packing_pending(&self.connection)?
            || storage_v12::reshape_pending(&self.connection)?
            || self.merging_pending()?;
        let repack = self.marked("storage_repack")?;
        let prune = repack || self.prune_due()?;
        let dead_diag = storage_v12::dead_diagnostics_pending(&self.connection)?;
        let result =
            super::maintenance::reclaim(&self.connection, !pending, repack, prune, dead_diag)?;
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
            if prune {
                db(self.connection.execute(
                    "DELETE FROM metadata WHERE key IN ('storage_dirty','price_bases_dirty')",
                    [],
                ))?;
                db(self.connection.execute(
                    "INSERT OR REPLACE INTO metadata VALUES('storage_pruned',?1)",
                    [now().to_string()],
                ))?;
            }
        }
        Ok(())
    }
    pub fn maintenance_status(&self) -> Option<String> {
        if let Some(reason) = self.maintenance_deferred.get() {
            return Some(reason.into());
        }
        let marked = |key| self.marked(key).unwrap_or(false);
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
    pub fn sharing(mut self, shared: Shared) -> Result<Self> {
        query::ask_prices(&self.connection, shared.prices.clone())?;
        self.shared = shared;
        Ok(self)
    }
    pub fn snapshot<T>(&self, f: impl FnOnce(&Self) -> Result<T>) -> Result<T> {
        db(self.connection.execute_batch("BEGIN DEFERRED;"))?;
        let result = f(self);
        let end = db(self.connection.execute_batch("ROLLBACK;"));
        result.and_then(|value| end.map(|()| value))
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
}

#[cfg(test)]
#[path = "query_plan_tests.rs"]
mod query_plan_tests;

#[cfg(test)]
mod test_support {
    use super::super::pricing::Pricing;
    use super::archive::Buckets;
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
            let job = Job {
                pricing: &prices,
                preference: "response",
                scope: None,
            };
            for rids in self.records_to_price(&job)?.chunks(BATCH) {
                self.price_records(&job, rids)?;
            }
            self.subscriptions_priced()?;
            let mut after = String::new();
            while let Some(last) = self.price_rollups(&job, &after)? {
                after = last;
            }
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
