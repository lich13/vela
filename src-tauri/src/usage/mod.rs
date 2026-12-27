pub(crate) mod antigravity;
// Only the desktop app has somewhere to save a bill.
#[cfg(feature = "desktop")]
mod billing;
mod bodies;
mod body_wire;
mod builtin_pricing;
mod calculator;
mod claude_cycles;
mod claude_local;
pub(crate) mod claude_quota;
#[cfg(test)]
mod claude_stats_tests;
pub(crate) mod codex_quota;
pub mod commands;
mod curves;
#[cfg(test)]
mod daily_merge_tests;
#[cfg(test)]
mod decimal_v13_tests;
mod dedup;
#[cfg(test)]
mod disconnect_tests;
#[cfg(test)]
mod event_time_tests;
#[cfg(test)]
mod first_token_tests;
#[cfg(test)]
mod forget_tests;
pub(crate) mod grok_quota;
#[cfg(test)]
mod grok_usage_tests;
mod maintenance;
#[cfg(test)]
mod metered_tools_tests;
pub mod model;
#[cfg(test)]
mod operations_v17_tests;
pub(crate) mod pi_links;
pub(crate) mod pi_quota;
pub(crate) mod pi_sessions;
pub mod pricing;
#[cfg(test)]
mod pricing_mapping_tests;
mod query;
#[cfg(test)]
mod quota_fixture;
#[cfg(test)]
mod response_pricing_tests;
#[cfg(test)]
mod routing_outcome_tests;
mod sessions;
#[cfg(test)]
mod source_dedup_tests;
pub(crate) mod speed;
mod storage_v12;
#[cfg(test)]
mod storage_v12_tests;
mod store;
#[cfg(test)]
mod token_dimensions_tests;
mod tool_fees;
mod tool_use;
#[cfg(test)]
mod usage_recovery_tests;
#[cfg(test)]
mod web_fetch_tests;
use crate::errors::code;
use crate::storage::{self, Result};
use model::*;
use parking_lot::{Mutex, RwLock};
use pricing::{Pricing, Quote};
use serde::Serialize;
use std::{
    path::{Path, PathBuf},
    sync::{mpsc, Arc},
    time::Instant,
};
use tokio::sync::broadcast;

const MAX_READERS: usize = if cfg!(feature = "desktop") { 2 } else { 1 };

#[derive(Clone)]
pub struct Service(Arc<Inner>);
struct Inner {
    claude_quota: claude_quota::Service,
    /// What the direct sessions were last counted to have used within the
    /// periods of a Claude account.
    claude_usage: claude_local::Memo,
    store: Mutex<Option<store::Store>>,
    readers: Mutex<Vec<store::Store>>,
    overview_cache: store::OverviewCache,
    source_counts_cache: store::SourceCountsCache,
    pub prices: Option<Pricing>,
    settings: RwLock<Settings>,
    path: PathBuf,
    data_dir: PathBuf,
    directory: PathBuf,
    writer: mpsc::SyncSender<Option<Record>>,
    dropped_records: std::sync::atomic::AtomicU64,
    has_pending: std::sync::atomic::AtomicBool,
    repairs_active: std::sync::atomic::AtomicBool,
    spool_lock: Mutex<()>,
    price_hint: tokio::sync::Notify,
    backfilling: std::sync::atomic::AtomicU8,
    backfill_lock: Mutex<()>,
    backfill_error: Mutex<Option<String>>,
    error: Mutex<Option<String>>,
    settings_error: Mutex<Option<String>>,
    write_error: Mutex<Option<String>>,
    repair_error: Mutex<Option<String>>,
    pending_error: Mutex<Option<String>>,
    syncing: Mutex<bool>,
    report: Mutex<std::collections::BTreeMap<String, sessions::Report>>,
    /// When the reading of each client's sessions that last came to an end
    /// began: all that had ended by then has been read.
    sessions_read: Mutex<std::collections::BTreeMap<String, i64>>,
    events: broadcast::Sender<()>,
    antigravity_quota: OneAtATime<Result<QuotaRound>>,
    /// Told whenever an Antigravity account's quota is saved or refreshed (`true` when periods changed).
    antigravity_quota_events: broadcast::Sender<bool>,
}
/// What asking every saved Antigravity account for its quota came to.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct QuotaRound {
    /// Some account's saved periods are no longer what they were.
    pub changed: bool,
    /// The signed-in account, where it is one of the saved ones.
    pub current: Option<String>,
    /// Why each account that could not be read could not, by its ID.
    pub failed: std::collections::BTreeMap<String, String>,
}
/// One period of an account's quota as the tray menu shows it: what the
/// period is called, its remaining percentage and its observed bounds.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Remaining {
    pub label: String,
    pub percent: f64,
    pub remaining: rust_decimal::Decimal,
    pub window: Option<(i64, i64)>,
}
/// One question at a time. Whoever arrives while it is being asked waits and
/// takes its answer instead of asking again.
struct OneAtATime<T> {
    answered: std::sync::atomic::AtomicU64,
    last: tokio::sync::Mutex<Option<T>>,
}
impl<T> Default for OneAtATime<T> {
    fn default() -> Self {
        Self {
            answered: Default::default(),
            last: Default::default(),
        }
    }
}
impl<T: Clone> OneAtATime<T> {
    async fn ask<F: std::future::Future<Output = T>>(&self, ask: impl FnOnce() -> F) -> T {
        use std::sync::atomic::Ordering;
        let arrived = self.answered.load(Ordering::Acquire);
        let mut last = self.last.lock().await;
        if self.answered.load(Ordering::Acquire) != arrived {
            if let Some(answer) = last.as_ref() {
                return answer.clone();
            }
        }
        let answer = ask().await;
        *last = Some(answer.clone());
        self.answered.fetch_add(1, Ordering::AcqRel);
        answer
    }
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct State {
    pub settings: Settings,
    pub syncing: bool,
    pub reports: std::collections::BTreeMap<String, sessions::Report>,
    pub error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub maintenance: Option<String>,
}
/// Held while sessions are read or a bill is exported, one at a time. However
/// that comes to an end, the next can begin.
struct Syncing<'a>(&'a Mutex<bool>);
impl Drop for Syncing<'_> {
    fn drop(&mut self) {
        *self.0.lock() = false;
    }
}
impl Inner {
    fn begin_sync(&self) -> Option<Syncing<'_>> {
        let was = std::mem::replace(&mut *self.syncing.lock(), true);
        (!was).then(|| Syncing(&self.syncing))
    }
    /// Leaves a record on the disk for the writer to try again. One that can
    /// be left nowhere is lost, and counted.
    fn persist_or_count(&self, record: &Record, extension: &str) {
        if let Err(error) = self.spool(record, extension) {
            *self.pending_error.lock() = Some(error.message);
            self.dropped_records
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
    }
    /// Files a record as `json`, to be written later, or as `bad`: one that
    /// cannot be written, kept for a look at it and never tried again.
    fn spool(&self, record: &Record, extension: &str) -> Result<()> {
        let _guard = self.spool_lock.lock();
        if record.id.is_empty()
            || record.id.len() > 64
            || !record
                .id
                .bytes()
                .all(|b| b.is_ascii_hexdigit() || b == b'-')
        {
            return Err(failure("用量待写记录标识无效"));
        }
        let dir = self.directory.join("pending");
        std::fs::create_dir_all(&dir).map_err(|_| failure("用量待写目录不可用"))?;
        storage::protect(&dir, true)?;
        let bytes = serde_json::to_vec(record).map_err(|_| failure("用量待写记录无效"))?;
        if bytes.len() > 2 * 1024 * 1024 {
            return Err(failure("用量元数据超过待写上限"));
        }
        let mut size = 0u64;
        let mut count = 0;
        for entry in std::fs::read_dir(&dir).map_err(|_| failure("用量待写目录不可读"))? {
            let entry = entry.map_err(|_| failure("用量待写目录无法完整读取"))?;
            size = size.saturating_add(
                entry
                    .metadata()
                    .map_err(|_| failure("用量待写记录不可读"))?
                    .len(),
            );
            count += 1;
        }
        let path = dir.join(format!("{}.{extension}", record.id));
        if !path.exists()
            && (count >= 4096 || size.saturating_add(bytes.len() as u64) > 32 * 1024 * 1024)
        {
            return Err(failure("用量待写缓冲已满，请恢复数据库写入后重试同步"));
        }
        storage::atomic_write(&path, &bytes, None)?;
        self.has_pending
            .store(true, std::sync::atomic::Ordering::Release);
        drop(_guard);
        let _ = self.writer.try_send(None);
        Ok(())
    }
    fn pending_records(&self, limit: usize) -> Vec<(PathBuf, Record)> {
        let _guard = self.spool_lock.lock();
        *self.pending_error.lock() = None;
        let entries = match std::fs::read_dir(self.directory.join("pending")) {
            Ok(entries) => entries,
            Err(error) => {
                if error.kind() == std::io::ErrorKind::NotFound {
                    self.has_pending
                        .store(false, std::sync::atomic::Ordering::Release);
                } else {
                    *self.pending_error.lock() = Some("用量待写目录无法读取".into());
                }
                return vec![];
            }
        };
        let mut records = Vec::new();
        let mut aside = false;
        for entry in entries {
            if records.len() >= limit {
                break;
            }
            let loaded = (|| -> Result<Option<(PathBuf, Record)>> {
                let entry = entry.map_err(|_| failure("用量待写目录无法完整读取"))?;
                let path = entry.path();
                let extension = path.extension().and_then(|v| v.to_str());
                if extension != Some("json") {
                    aside |= extension == Some("bad");
                    return Ok(None);
                }
                if !entry
                    .file_type()
                    .map_err(|_| failure("用量待写记录不可读"))?
                    .is_file()
                {
                    return Err(failure("用量待写记录类型无效，已保留现场"));
                }
                let bytes = storage::read_bounded(&path, 2 * 1024 * 1024)?
                    .ok_or_else(|| failure("用量待写记录已被外部移除"))?;
                let Ok(record) = serde_json::from_slice(&bytes) else {
                    set_aside(&path)?;
                    aside = true;
                    return Ok(None);
                };
                Ok(Some((path, record)))
            })();
            match loaded {
                Ok(Some(record)) => records.push(record),
                Ok(None) => {}
                Err(_) => {
                    *self.pending_error.lock() = Some("用量待写记录无法读取，已保留现场".into())
                }
            }
        }
        if records.is_empty() && self.pending_error.lock().is_none() {
            self.has_pending
                .store(false, std::sync::atomic::Ordering::Release);
            let _ = std::fs::remove_dir(self.directory.join("pending"));
        }
        if aside {
            self.pending_error.lock().get_or_insert_with(|| {
                "有用量记录无法写入，已保留在 usage/pending 的 .bad 文件中，其余记录不受影响".into()
            });
        }
        records
    }
}
/// Leaves a pending file that cannot be written where it is, under a name the
/// writer does not try.
fn set_aside(path: &Path) -> Result<()> {
    std::fs::rename(path, path.with_extension("bad"))
        .map_err(|_| failure("用量待写记录无法移开，已保留现场"))
}
fn load_settings(path: &Path) -> (Settings, Option<String>) {
    let bytes = match storage::read_optional(path) {
        Ok(Some(bytes)) => bytes,
        Ok(None) => return (Settings::default(), None),
        Err(_) => {
            return (
                Settings::default(),
                Some("用量设置无法读取，原文件已保留".into()),
            )
        }
    };
    if let Ok(settings) = serde_json::from_slice::<Settings>(&bytes) {
        if settings.validate().is_ok() {
            return (settings, None);
        }
    }
    let message = if storage::preserve_corrupt(path, &bytes).is_ok() {
        "用量设置损坏，原文件和私有备份已保留，暂用默认设置"
    } else {
        "用量设置损坏，原文件已保留但备份失败，暂用默认设置"
    };
    (Settings::default(), Some(message.into()))
}
impl Service {
    pub fn new(data: &Path) -> Self {
        let dir = data.join("usage");
        let opened = store::Store::open(&dir);
        let write_error = opened.as_ref().err().map(|e| e.message.clone());
        let mut error = None;
        let prices = Pricing::new(&dir);
        if let Err(e) = &prices {
            error = Some(e.message.clone());
        }
        let path = dir.join("settings.json");
        let (settings, settings_error) = load_settings(&path);
        let (writer, receiver) = mpsc::sync_channel::<Option<Record>>(256);
        let (events, _) = broadcast::channel(32);
        let (antigravity_quota_events, _) = broadcast::channel(8);
        let _ = std::fs::remove_dir(dir.join("pending"));
        let initial_pending = dir.join("pending").exists();
        let overview_cache: store::OverviewCache = Default::default();
        let source_counts_cache: store::SourceCountsCache = Default::default();
        let inner = Arc::new(Inner {
            claude_quota: claude_quota::Service::default(),
            claude_usage: Default::default(),
            store: Mutex::new(
                opened
                    .ok()
                    .map(|db| db.with_caches(overview_cache.clone(), source_counts_cache.clone())),
            ),
            readers: Mutex::new(Vec::with_capacity(MAX_READERS)),
            overview_cache,
            source_counts_cache,
            prices: prices.ok(),
            settings: RwLock::new(settings),
            path,
            data_dir: data.to_path_buf(),
            directory: dir,
            writer,
            dropped_records: std::sync::atomic::AtomicU64::new(0),
            has_pending: std::sync::atomic::AtomicBool::new(initial_pending),
            repairs_active: std::sync::atomic::AtomicBool::new(true),
            spool_lock: Mutex::new(()),
            price_hint: tokio::sync::Notify::new(),
            backfilling: std::sync::atomic::AtomicU8::new(0),
            backfill_lock: Mutex::new(()),
            backfill_error: Mutex::new(None),
            error: Mutex::new(error),
            settings_error: Mutex::new(settings_error),
            write_error: Mutex::new(write_error),
            repair_error: Mutex::new(None),
            pending_error: Mutex::new(None),
            syncing: Mutex::new(false),
            report: Mutex::new(Default::default()),
            sessions_read: Mutex::new(Default::default()),
            events,
            antigravity_quota: Default::default(),
            antigravity_quota_events,
        });
        let weak = Arc::downgrade(&inner);
        std::thread::spawn(move || {
            use std::sync::atomic::Ordering;
            loop {
                let needs_poll = match weak.upgrade() {
                    Some(inner) => {
                        inner.repairs_active.load(Ordering::Acquire)
                            || inner.has_pending.load(Ordering::Acquire)
                    }
                    None => break,
                };
                let first = if needs_poll {
                    match receiver.recv_timeout(std::time::Duration::from_secs(1)) {
                        Ok(item) => item,
                        Err(mpsc::RecvTimeoutError::Timeout) => None,
                        Err(mpsc::RecvTimeoutError::Disconnected) => break,
                    }
                } else {
                    match receiver.recv() {
                        Ok(item) => item,
                        Err(_) => break,
                    }
                };
                let Some(inner) = weak.upgrade() else {
                    break;
                };
                let mut batch: Vec<Record> = first.into_iter().collect();
                // Reserve half a batch for persisted retries so a continuous
                // stream of new requests cannot starve the disk spool.
                batch.extend(receiver.try_iter().take(63).flatten());
                let fresh = batch.len();
                let pending = if inner.has_pending.load(Ordering::Acquire) {
                    let old_pending_error = inner.pending_error.lock().clone();
                    let loaded = inner.pending_records(128usize.saturating_sub(batch.len()));
                    if old_pending_error != *inner.pending_error.lock() {
                        let _ = inner.events.send(());
                    }
                    batch.extend(loaded.iter().map(|(_, r)| r.clone()));
                    loaded
                } else {
                    Vec::new()
                };
                if inner.repairs_active.load(Ordering::Acquire) {
                    // One bounded storage compaction batch per writer iteration until complete.
                    let repair = inner
                        .store
                        .lock()
                        .as_mut()
                        .map(|store| store.compact_storage_batch());
                    if matches!(repair, Some(Ok(false))) {
                        inner.repairs_active.store(false, Ordering::Release);
                    }
                    let repair_failed = repair
                        .as_ref()
                        .and_then(|v| v.as_ref().err())
                        .map(|e| e.message.clone());
                    let repair_changed = *inner.repair_error.lock() != repair_failed;
                    *inner.repair_error.lock() = repair_failed;
                    if repair_changed || matches!(repair, Some(Ok(true))) {
                        let _ = inner.events.send(());
                    }
                }
                if batch.is_empty() {
                    continue;
                }
                let result = (|| {
                    let mut store = inner.store.lock();
                    if store.is_none() {
                        *store = Some(store::Store::open(&inner.directory)?.with_caches(
                            inner.overview_cache.clone(),
                            inner.source_counts_cache.clone(),
                        ));
                        inner.repairs_active.store(true, Ordering::Release);
                    }
                    let refused = store
                        .as_mut()
                        .ok_or_else(|| failure("用量数据库不可用"))?
                        .write_each(&batch)?;
                    *inner.write_error.lock() = None;
                    let _ = inner.events.send(());
                    Ok::<_, storage::AppError>(refused)
                })();
                match result {
                    Ok(refused) => {
                        for place in refused.iter().filter(|place| **place < fresh) {
                            inner.persist_or_count(&batch[*place], "bad");
                        }
                        // The next look at the directory finds what is left,
                        // or that nothing is.
                        let _guard = inner.spool_lock.lock();
                        for (place, (path, _)) in pending.iter().enumerate() {
                            if refused.contains(&(fresh + place)) {
                                let _ = set_aside(path);
                            } else {
                                let _ = std::fs::remove_file(path);
                            }
                        }
                    }
                    Err(e) => {
                        *inner.write_error.lock() = Some(e.message);
                        // The rest are on the disk already.
                        for record in &batch[..fresh] {
                            inner.persist_or_count(record, "json");
                        }
                        let _ = inner.events.send(());
                        std::thread::sleep(std::time::Duration::from_secs(1));
                    }
                }
            }
        });
        Self(inner)
    }
    pub fn backfill_prices(&self) -> Result<()> {
        let _guard = self.0.backfill_lock.lock();
        let result = (|| -> Result<()> {
            let prices = self.prices()?.frozen();
            let mut cursor = store::BackfillCursor::default();
            while self.query(|store| store.backfill_batch(&prices, &mut cursor))? {
                std::thread::yield_now();
            }
            Ok(())
        })();
        *self.0.backfill_error.lock() = result.as_ref().err().map(|error| error.message.clone());
        let _ = self.0.events.send(());
        result
    }
    pub fn schedule_price_backfill(&self) {
        use std::sync::atomic::Ordering;
        if self.0.backfilling.swap(2, Ordering::AcqRel) != 0 {
            return;
        }
        let service = self.clone();
        std::thread::spawn(move || loop {
            service.0.backfilling.store(1, Ordering::Release);
            let _ = service.backfill_prices();
            if service
                .0
                .backfilling
                .compare_exchange(1, 0, Ordering::AcqRel, Ordering::Acquire)
                .is_ok()
            {
                break;
            }
        });
    }
    pub async fn wait_price_hint(&self) {
        self.0.price_hint.notified().await;
    }
    pub fn subscribe(&self) -> broadcast::Receiver<()> {
        self.0.events.subscribe()
    }
    /// The quota of the saved Claude account `account`, or of the one
    /// Claude Code in `home` is signed in to where none is named, with what
    /// Vela keeps and counts itself: the periods last read where they cannot
    /// be read anew, what this machine's direct sessions used within each
    /// period, the months of the subscription and the saved accounts. Only
    /// the signed-in account is asked of Claude.
    pub(crate) async fn claude_quota(
        &self,
        home: PathBuf,
        refresh: bool,
        account: Option<String>,
    ) -> claude_quota::View {
        claude_local::answer(
            self,
            account,
            home.clone(),
            self.0.claude_quota.signed_in(home.clone(), refresh),
            self.0.claude_quota.get(home, refresh),
        )
        .await
    }
    /// Drops the Claude quota held in memory: Claude Code's login is no
    /// longer the one it was read with.
    pub(crate) async fn forget_claude_quota(&self) {
        self.0.claude_quota.forget().await;
        self.0.claude_usage.forget();
    }
    /// Hears of every Antigravity quota save or refresh (`true` when periods changed).
    pub(crate) fn subscribe_antigravity_quota(&self) -> broadcast::Receiver<bool> {
        self.0.antigravity_quota_events.subscribe()
    }
    pub fn settings(&self) -> Settings {
        self.0.settings.read().clone()
    }
    pub fn state(&self) -> State {
        let dropped = self
            .0
            .dropped_records
            .load(std::sync::atomic::Ordering::Relaxed);
        State {
            settings: self.settings(),
            maintenance: self.0.store.try_lock().and_then(|store| store.as_ref().and_then(store::Store::maintenance_status)),
            syncing: *self.0.syncing.lock(),
            reports: self.0.report.lock().clone(),
            error: (dropped != 0).then(|| format!("{dropped} 条用量因写入拥塞未保存；请检查磁盘与数据库，并同步本机会话补齐可恢复记录"))
                .or_else(|| self
                .0
                .write_error
                .lock()
                .clone())
                .or_else(|| self.0.pending_error.lock().clone())
                .or_else(|| self.0.repair_error.lock().clone())
                .or_else(|| self.0.backfill_error.lock().clone())
                .or_else(|| self.0.settings_error.lock().clone())
                .or_else(|| self.0.error.lock().clone()),
        }
    }
    pub fn configure(&self, settings: Settings) -> Result<State> {
        settings.validate()?;
        storage::atomic_write(
            &self.0.path,
            &serde_json::to_vec_pretty(&settings).map_err(|_| failure("设置无法保存"))?,
            None,
        )?;
        *self.0.settings.write() = settings;
        *self.0.settings_error.lock() = None;
        let _ = self.0.events.send(());
        Ok(self.state())
    }
    pub fn prices(&self) -> Result<&Pricing> {
        self.0
            .prices
            .as_ref()
            .ok_or_else(|| failure("价格库不可用"))
    }
    pub fn query<T>(&self, f: impl FnOnce(&mut store::Store) -> Result<T>) -> Result<T> {
        let mut guard = self.0.store.lock();
        let store = guard
            .as_mut()
            .ok_or_else(|| storage::AppError::new(code::STORE, "用量数据库不可用"))?;
        f(store)
    }
    /// Queries never hold the writer mutex. WAL provides a consistent snapshot
    /// while session parsing and short write batches continue independently.
    pub fn read<T>(&self, f: impl FnOnce(&store::Store) -> Result<T>) -> Result<T> {
        let reader = match self.0.readers.lock().pop() {
            Some(reader) => reader,
            None => store::Store::reader_with_caches(
                &self.0.directory,
                self.0.overview_cache.clone(),
                self.0.source_counts_cache.clone(),
            )?,
        };
        let result = reader.snapshot(|db| f(db));
        if result.is_ok() && reader.connection.is_autocommit() {
            let mut pool = self.0.readers.lock();
            if pool.len() < MAX_READERS {
                pool.push(reader);
            }
        }
        result
    }
    /// Asks for the quota of every saved Antigravity account. Each account
    /// is saved, and told of, as soon as it has answered.
    pub(crate) async fn refresh_antigravity_quota(&self) -> Result<QuotaRound> {
        self.0
            .antigravity_quota
            .ask(|| async {
                let settled = antigravity::quota::observe_all(&self.0.data_dir, |asked| {
                    let saved = asked
                        .answer
                        .and_then(|periods| self.save_antigravity_quota(&asked.id, &periods, true));
                    (asked.id, asked.current, saved)
                })
                .await?;
                let mut round = QuotaRound::default();
                for (id, current, saved) in settled {
                    if current {
                        round.current = Some(id.clone());
                    }
                    match saved {
                        Ok(changed) => round.changed |= changed,
                        Err(error) => {
                            round.failed.insert(id, error.message);
                        }
                    }
                }
                Ok(round)
            })
            .await
    }
    /// Saves the quota periods read for an Antigravity account, optionally records
    /// an explicit refresh timestamp, and notifies listeners.
    fn save_antigravity_quota(
        &self,
        id: &str,
        periods: &antigravity::quota::Periods,
        record_refresh: bool,
    ) -> Result<bool> {
        let refreshed_at = record_refresh.then(now);
        let changed = self.query(|db| db.save_antigravity_quota_at(id, periods, refreshed_at))?;
        if changed || record_refresh {
            let _ = self.0.antigravity_quota_events.send(changed);
        }
        Ok(changed)
    }
    /// The saved accounts in their order, each with the quota periods last
    /// read for it that are still running and when it was last refreshed.
    pub(crate) fn antigravity_quotas(
        &self,
    ) -> Result<
        Vec<(
            antigravity::quota::Account,
            antigravity::quota::Periods,
            Option<i64>,
        )>,
    > {
        self.read(|db| db.antigravity_quotas(now()))
    }
    pub(crate) fn recent_gateway_requests(
        &self,
        client: &str,
        at: i64,
    ) -> Result<std::collections::BTreeMap<String, u64>> {
        self.read(|store| store.recent_gateway_requests(client, at))
    }
    /// How fast the clients are spending right now.
    pub(crate) fn speed(&self) -> Result<speed::Speed> {
        // Taken first: what it promises has been written by then.
        let sessions = self.0.sessions_read.lock().clone();
        self.read(|store| store.speed(now(), &sessions))
    }
    pub fn maintain(&self) -> Result<()> {
        let at = now();
        let cutoff = query::bucket(at - 30 * 86_400_000, 86_400_000);
        let result = (|| -> Result<()> {
            let mut progressed = false;
            let mut archived = false;
            loop {
                let step = self.query(|store| store.archive_details_step(at))?;
                // A record looked at and left as it is frees nothing.
                progressed |= step.updated || step.packed;
                archived |= step.updated;
                if !step.more {
                    break;
                }
                std::thread::yield_now();
            }
            while self.query(|store| store.archive_daily_step(cutoff))? {
                progressed = true;
                archived = true;
                std::thread::yield_now();
            }
            let needs_reclaim = progressed || self.query(|store| store.needs_reclaim())?;
            if !needs_reclaim {
                return self.query(|store| store.finish_compact(cutoff, archived));
            }
            self.0.readers.lock().clear();
            self.query(|store| {
                store.finish_compact(cutoff, archived)?;
                store.reclaim_space()
            })
        })();
        if let Err(error) = &result {
            *self.0.error.lock() = Some(error.message.clone());
            let _ = self.0.events.send(());
        }
        result
    }
    pub fn sync_roots(
        &self,
        roots: Vec<(String, Result<PathBuf>)>,
        rebuild: Option<&str>,
    ) -> Result<State> {
        let Some(syncing) = self.0.begin_sync() else {
            return Ok(self.state());
        };
        {
            let mut reports = self.0.report.lock();
            for (client, _) in &roots {
                if rebuild.is_none_or(|s| s == client) {
                    reports.insert(
                        client.clone(),
                        sessions::Report {
                            phase: "syncing".into(),
                            ..sessions::Report::default()
                        },
                    );
                }
            }
        }
        let _ = self.0.events.send(());
        let result = (|| {
            let pricing = self.prices()?;
            let settings = self.settings();
            let mut first_error = None;
            for (client, root) in roots {
                if rebuild.is_some_and(|s| s != client) {
                    continue;
                }
                let began = now();
                let outcome = (|| {
                    let root = root?;
                    let reader = match self.0.readers.lock().pop() {
                        Some(reader) => reader,
                        None => store::Store::reader_with_caches(
                            &self.0.directory,
                            self.0.overview_cache.clone(),
                            self.0.source_counts_cache.clone(),
                        )?,
                    };
                    let repair = rebuild.is_some();
                    let mut sink = SessionStore {
                        service: self.clone(),
                        reader,
                        client: client.clone(),
                    };
                    let mut report = if client == "antigravity" {
                        antigravity::sync(&mut sink, pricing, &settings, &root, repair)?
                    } else {
                        sessions::sync(&mut sink, pricing, &settings, &client, &root, repair)?
                    };
                    let (merged, pending, historical) = sink.reader.source_counts(&client)?;
                    if sink.reader.connection.is_autocommit() {
                        let mut pool = self.0.readers.lock();
                        if pool.len() < MAX_READERS {
                            pool.push(sink.reader);
                        }
                    }
                    report.merged = merged;
                    report.pending = pending;
                    report.historical_before = historical;
                    Ok::<_, crate::storage::AppError>(report)
                })();
                match outcome {
                    Ok(report) => {
                        self.0.sessions_read.lock().insert(client.clone(), began);
                        self.0.report.lock().insert(client.clone(), report);
                    }
                    Err(error) => {
                        let mut reports = self.0.report.lock();
                        let report = reports.entry(client.clone()).or_default();
                        report.phase = "failed".into();
                        report.completed_at = None;
                        report.failed(&error);
                        first_error.get_or_insert(error);
                    }
                }
            }
            first_error.map_or(Ok(()), Err)
        })();
        if result.is_err() {
            for report in self.0.report.lock().values_mut() {
                if report.phase == "syncing" {
                    report.phase = "failed".into();
                    report.errors += 1;
                }
            }
        }
        drop(syncing);
        *self.0.error.lock() = result
            .as_ref()
            .err()
            .map(|e: &crate::storage::AppError| e.message.clone());
        let _ = self.0.events.send(());
        result.map(|_| self.state())
    }
    pub async fn refresh_prices_background(&self) -> Result<bool> {
        let prices = self.prices()?;
        let before = prices.content_version();
        prices
            .sync_only(false, pricing::SOURCE_URL, pricing::HASH_URL)
            .await?;
        if before == prices.content_version() {
            return Ok(false);
        }
        let s = self.clone();
        tokio::task::spawn_blocking(move || s.backfill_prices())
            .await
            .map_err(|_| failure("价格补算中断"))??;
        let _ = self.0.events.send(());
        Ok(true)
    }
    pub async fn update_prices(&self, force: bool) -> Result<pricing::View> {
        let before = self.prices()?.content_version();
        let view = self.prices()?.update(force).await?;
        if !force && before == self.prices()?.content_version() {
            return Ok(view);
        }
        let s = self.clone();
        tokio::task::spawn_blocking(move || s.backfill_prices())
            .await
            .map_err(|_| failure("价格补算中断"))??;
        let _ = self.0.events.send(());
        Ok(view)
    }
    /// `entry_key` is the id of the handed-out gateway key the request came
    /// in with, and `None` for the client's own.
    pub fn begin_operation(
        &self,
        client: &str,
        model: Option<&str>,
        operation: Operation,
        entry_key: Option<&str>,
    ) -> Trace {
        Trace(Arc::new(TraceInner {
            service: self.clone(),
            client: client.into(),
            entry_key: entry_key.map(str::to_owned),
            requested: model_id(model),
            operation,
            id: uuid::Uuid::new_v4().to_string(),
            at: now(),
            attempts: Mutex::new(Vec::new()),
            failover: Mutex::new(None),
            recording: self.settings().recording,
        }))
    }
}
struct SessionStore {
    service: Service,
    reader: store::Store,
    client: String,
}
/// An attempt a newer price list could still price. Grok prompt totals span
/// several calls and are never priced, so they do not ask for one.
fn awaits_price(attempts: &[Attempt]) -> bool {
    attempts
        .iter()
        .any(|a| a.price.is_none() && a.tokens.total().is_some() && a.transport != "session_prompt")
}
impl SessionStore {
    fn hint_unpriced(&self, rows: &[Record]) {
        if rows.iter().any(|r| awaits_price(&r.attempts)) {
            self.service.0.price_hint.notify_one();
        }
    }
}
impl sessions::Repository for SessionStore {
    fn save_antigravity_quota(
        &mut self,
        id: &str,
        periods: &antigravity::quota::Periods,
    ) -> Result<()> {
        self.service
            .save_antigravity_quota(id, periods, false)
            .map(|_| ())
    }
    fn antigravity_models(&self) -> Result<Option<String>> {
        self.reader.antigravity_models()
    }
    fn save_antigravity_models(&mut self, models: &str) -> Result<()> {
        self.service.query(|db| db.save_antigravity_models(models))
    }
    fn data_dir(&self) -> Option<&Path> {
        Some(&self.service.0.data_dir)
    }
    fn save_pi_allowance(&mut self, told: &pi_sessions::Exhausted) -> Result<()> {
        self.service.query(|db| db.save_pi_allowance(told))
    }
    fn repair_claude_errors(&mut self, pricing: &Pricing) -> Result<()> {
        self.service
            .query(|db| db.repair_claude_errors(pricing))
            .map(|_| ())
    }
    fn cursor(&self, id: &str) -> Result<Option<String>> {
        self.reader.cursor(id)
    }
    fn cursors(&self, ids: &[String]) -> Result<std::collections::HashMap<String, String>> {
        self.reader.cursors(ids)
    }
    fn generation(&self, source: &str) -> Result<u64> {
        self.reader.source_generation(source)
    }
    fn write_batch(&mut self, rows: &[Record], cursor: Option<(&str, &str)>) -> Result<()> {
        self.hint_unpriced(rows);
        self.service.query(|db| db.write_batch(rows, cursor))
    }
    fn write_batch_with_superseded(
        &mut self,
        rows: &[Record],
        superseded_ids: &[String],
        cursor: Option<(&str, &str)>,
    ) -> Result<()> {
        self.hint_unpriced(rows);
        self.service
            .query(|db| db.write_batch_with_superseded(rows, superseded_ids, cursor))
    }
    fn begin_rebuild(&mut self, source: &str) -> Result<()> {
        self.service.query(|db| db.begin_rebuild(source))
    }
    fn stage_rebuild(
        &mut self,
        source: &str,
        rows: &[Record],
        cursor: Option<(&str, &str)>,
    ) -> Result<()> {
        self.hint_unpriced(rows);
        self.service
            .query(|db| db.stage_rebuild(source, rows, cursor))
    }
    fn finish_rebuild(&mut self, source: &str) -> Result<()> {
        self.service.query(|db| db.finish_rebuild(source))
    }
    fn forget_cursors(&mut self, source: &str, found: &[String]) -> Result<()> {
        self.service.query(|db| db.forget_cursors(source, found))
    }
    fn progress(&mut self, report: &sessions::Report) {
        self.service
            .0
            .report
            .lock()
            .insert(self.client.clone(), report.clone());
        let _ = self.service.0.events.send(());
    }
}
/// A trace lives until the downstream body / WS generation releases its final
/// attempt. Drop never rejects forwarding; a full writer queue uses a bounded
/// private metadata spool, and cancellation is recorded only once.
#[derive(Clone)]
pub struct Trace(Arc<TraceInner>);
struct TraceInner {
    service: Service,
    client: String,
    entry_key: Option<String>,
    requested: Option<String>,
    operation: Operation,
    id: String,
    at: i64,
    attempts: Mutex<Vec<Attempt>>,
    failover: Mutex<Option<crate::gateway::failover::Evidence>>,
    recording: bool,
}
impl Drop for TraceInner {
    fn drop(&mut self) {
        if !self.recording {
            return;
        }
        let attempts = self.attempts.get_mut();
        if attempts.is_empty() {
            return;
        }
        let completed = attempts
            .last()
            .is_some_and(|a| matches!(a.outcome.as_str(), "success" | "limited"));
        if awaits_price(attempts) {
            self.service.0.price_hint.notify_one();
        }
        let record = Record {
            id: self.id.clone(),
            failover_evidence: self.failover.get_mut().take(),
            client: self.client.clone(),
            entry_key: self.entry_key.take(),
            source: "proxy".into(),
            started_at: self.at,
            attempts: std::mem::take(attempts),
            completed,
            ..Record::default()
        };
        if let Err(error) = self.service.0.writer.try_send(Some(record)) {
            let record = match error {
                mpsc::TrySendError::Full(r) | mpsc::TrySendError::Disconnected(r) => {
                    r.expect("Some(record)")
                }
            };
            // The writer is inside a long transaction: spool the record to disk,
            // where the same writer picks it up afterwards.
            self.service.0.persist_or_count(&record, "json");
            let _ = self.service.0.events.send(());
        }
    }
}
pub struct AttemptTrace {
    omit_unbilled_rejection: bool,
    trace: Trace,
    attempt: Attempt,
    started: Instant,
    prices: Option<Pricing>,
    settings: Settings,
    quote: Option<Quote>,
    done: bool,
    routing: Option<RoutingCompletion>,
}
/// Keeps the single logical record alive until an ownership save has settled.
/// Only routing metadata may change after the attempt's normal accounting point.
#[derive(Clone)]
pub(crate) struct RoutingCompletion(Arc<RoutingCompletionInner>);
struct RoutingCompletionInner {
    trace: Trace,
    id: String,
    state: Mutex<RoutingCompletionState>,
}
#[derive(Default)]
struct RoutingCompletionState {
    outcome: Option<crate::events::RoutingOutcome>,
    generation: u64,
}
impl RoutingCompletion {
    pub(crate) fn id(&self) -> &str {
        &self.0.id
    }
    pub(crate) fn begin_save(&self) -> u64 {
        let mut state = self.0.state.lock();
        state.generation = state.generation.saturating_add(1);
        state.generation
    }
    pub(crate) fn saved(&self, generation: u64, outcome: crate::events::RoutingOutcome) {
        let mut state = self.0.state.lock();
        if generation == state.generation || outcome == crate::events::RoutingOutcome::SaveFailed {
            self.update(&mut state, outcome);
        }
    }
    pub(crate) fn outcome(&self, outcome: crate::events::RoutingOutcome) {
        self.update(&mut self.0.state.lock(), outcome);
    }
    pub(crate) fn finish(&self, outcome: crate::events::RoutingOutcome) {
        let mut state = self.0.state.lock();
        if state.outcome.is_none() && state.generation == 0 {
            self.update(&mut state, outcome);
        }
    }
    fn update(&self, state: &mut RoutingCompletionState, outcome: crate::events::RoutingOutcome) {
        // A later success cannot hide a failed ownership write.
        if state.outcome == Some(crate::events::RoutingOutcome::SaveFailed) {
            return;
        }
        state.outcome = Some(outcome);
        let mut attempts = self.0.trace.0.attempts.lock();
        if let Some(attempt) = attempts.iter_mut().find(|a| a.id == self.0.id) {
            // A bounded retry summary no longer describes one routing action.
            attempt.routing_outcome = Some(if attempt.repeat_count == 1 {
                outcome
            } else {
                crate::events::RoutingOutcome::Unknown
            });
        }
    }
}
impl Trace {
    pub fn failover(&self, evidence: crate::gateway::failover::Evidence) {
        *self.0.failover.lock() = Some(evidence);
    }
    pub fn attempt(&self, provider: &str, stream: bool, transport: &str) -> AttemptTrace {
        let settings = self.0.service.settings();
        let prices = self.0.service.0.prices.as_ref().map(Pricing::frozen);
        let started_at = now();
        let quote = prices.as_ref().map(|p| {
            p.quote_at(
                self.0.requested.as_deref(),
                &settings.multiplier,
                started_at,
            )
        });
        AttemptTrace {
            omit_unbilled_rejection: false,
            trace: self.clone(),
            attempt: Attempt {
                id: uuid::Uuid::new_v4().to_string(),
                provider: Some(provider.into()),
                requested_model: self.0.requested.clone(),
                started_at,
                stream,
                transport: transport.into(),
                cost_multiplier: settings.multiplier.clone(),
                operation: self.0.operation,
                compaction_kind: (self.0.operation == Operation::Compaction)
                    .then(|| "request".into()),
                ..Attempt::default()
            },
            started: Instant::now(),
            prices,
            settings,
            quote,
            done: false,
            routing: None,
        }
    }
}
impl AttemptTrace {
    pub(crate) fn omit_unbilled_rejections(&mut self) {
        self.omit_unbilled_rejection = true;
    }
    pub fn upstream_model(&mut self, model: Option<String>) {
        self.attempt.upstream_model = model_id(model.as_deref());
    }
    /// The attempt goes to an account of a subscription: it is recorded, and
    /// its cost kept at nothing.
    pub fn subscription(&mut self, subscription: bool) {
        self.attempt.subscription = subscription;
    }
    pub(crate) fn routing_completion(&mut self) -> RoutingCompletion {
        self.routing
            .get_or_insert_with(|| {
                RoutingCompletion(Arc::new(RoutingCompletionInner {
                    trace: self.trace.clone(),
                    id: self.attempt.id.clone(),
                    state: Mutex::default(),
                }))
            })
            .clone()
    }
    pub fn id(&self) -> &str {
        &self.attempt.id
    }
    pub fn transfer(&mut self, value: model::TransferMetadata) {
        self.attempt.transfer = Some(value);
    }
    pub fn end(&mut self, end: EndMetadata) {
        self.attempt.end = Some(end);
    }
    pub fn context(&mut self, thread: Option<String>, decision: Option<RoutingDecision>) {
        self.attempt.thread_hash =
            thread.filter(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()));
        self.attempt.routing_decision = decision;
    }
    pub fn routing_evidence(&mut self, mut evidence: model::RoutingEvidence) {
        use model::{RoutingDecision as D, RoutingRestriction as R};
        evidence.restriction = match self.attempt.routing_decision {
            Some(D::NewThreadModelDenied | D::ModelDetourOwnerPreserved) => Some(R::ModelMismatch),
            Some(D::NewThreadModelCooling) => Some(R::ModelCooling),
            Some(D::NewThreadProviderUnavailable) => Some(R::ProviderUnavailable),
            Some(D::NewThreadCapacityFull | D::ReceiverCapacityFull) => Some(R::CapacityFull),
            Some(D::NewThreadQueueWaiting) => Some(R::QueueWaiting),
            _ => None,
        };
        self.attempt.routing_evidence = Some(evidence);
    }
    pub fn upstream_request(&mut self, headers: &hyper::HeaderMap) {
        self.attempt.upstream_request_hash = ["x-request-id", "request-id", "openai-request-id"]
            .iter()
            .find_map(|key| headers.get(*key).and_then(|v| v.to_str().ok()))
            .filter(|v| !v.is_empty() && v.len() <= 512)
            .map(|v| storage::digest(v.as_bytes()));
    }
    pub fn anthropic(&self) -> Option<bool> {
        match self.trace.0.client.as_str() {
            "claude" => Some(true),
            "grok" | "dsh" | "pi" => None,
            _ => Some(false),
        }
    }
    pub fn update(&mut self, m: &Meter, status: Option<u16>, outcome: Option<&str>) {
        // The tokens DeepSeek's OCR reports are for reference alone: it is
        // charged by the page, and they are no use of a model of the client's.
        if self.attempt.operation != Operation::Ocr {
            self.attempt.tokens.merge(&m.tokens);
        }
        match self.attempt.operation {
            // An image endpoint puts out images alone: what it says it put
            // out is image tokens, where it does not say which were.
            Operation::ImageGeneration if m.tokens.image_output.is_none() => {
                self.attempt.tokens.image_output = self.attempt.tokens.output;
            }
            // An embedding puts out vectors, which no token counts.
            Operation::Embedding
                if self.attempt.tokens.output.is_none() && self.attempt.tokens.input.is_some() =>
            {
                self.attempt.tokens.output = Some(0);
            }
            _ => {}
        }
        self.attempt.requested_speed = m.requested_speed.clone();
        // A request that named no effort leaves the attempt's as it is.
        if m.requested_effort.is_some() {
            self.attempt.reasoning_effort = m.requested_effort.clone();
        }
        self.attempt.response_speed = m.response_speed.clone();
        self.attempt.raw_input_tokens = m.raw_input_tokens;
        self.attempt.input_basis = m.input_basis.clone();
        self.attempt.output_reported = m.output_reported;
        self.attempt.parse_reasons = m.parse_reasons.clone();
        if m.billable.is_some() {
            self.attempt.billable = m.billable;
        }
        let tool_use = m.tool_use();
        self.attempt.tool_use = (!tool_use.is_empty()).then_some(tool_use);
        if m.inclusive_input.is_some() {
            self.attempt.inclusive_input_tokens = m.inclusive_input;
        }
        if self.attempt.compaction_kind.is_none() {
            self.attempt.compaction_kind = m.compaction_kind.clone();
        }
        self.attempt.usage_status = if m.parse_incomplete {
            "parse_incomplete"
        } else if m.ended_early && self.attempt.tokens.total().is_none() {
            "ended_early"
        } else if self.attempt.tokens.input.is_some() && self.attempt.tokens.output.is_some() {
            "reported"
        } else if self.attempt.tokens.total().is_some() {
            "partial"
        } else {
            "upstream_unreported"
        }
        .into();
        if m.response_id.is_some() {
            self.attempt.response_id = m.response_id.clone();
        }
        if m.model.is_some() {
            self.attempt.response_model = m.model.clone();
        }
        if m.service_tier.is_some() {
            self.attempt.service_tier = m.service_tier.clone();
        }
        if self.attempt.first_token_ms.is_none()
            && self.attempt.stream
            && self.attempt.operation == Operation::Model
        {
            self.attempt.first_token_ms = m.first_token_ms;
        }
        self.attempt.status = status.or(self.attempt.status);
        if !self.done {
            if let Some(outcome) = outcome {
                self.attempt.outcome = outcome.into();
                self.attempt.duration_ms = self.started.elapsed().as_millis() as u64;
                self.done = true;
            }
        }
    }
    fn price(&mut self) {
        let (model, basis, mapping) = self
            .prices
            .as_ref()
            .map(|p| {
                p.resolve(
                    &self.trace.0.client,
                    self.attempt.provider.as_deref(),
                    self.attempt
                        .upstream_model
                        .as_deref()
                        .or(self.attempt.requested_model.as_deref()),
                    self.attempt.response_model.as_deref(),
                    &self.settings.pricing_model,
                )
            })
            .unwrap_or_else(|| {
                let requested = self.settings.pricing_model == "request"
                    && (self.attempt.upstream_model.is_some()
                        || self.attempt.requested_model.is_some());
                let (model, basis) = if requested {
                    (
                        self.attempt
                            .upstream_model
                            .clone()
                            .or_else(|| self.attempt.requested_model.clone()),
                        "request",
                    )
                } else if self.attempt.response_model.is_some() {
                    (self.attempt.response_model.clone(), "response")
                } else {
                    (
                        self.attempt
                            .upstream_model
                            .clone()
                            .or_else(|| self.attempt.requested_model.clone()),
                        "request_fallback",
                    )
                };
                (model, basis.into(), None)
            });
        self.attempt.pricing_model = model;
        self.attempt.pricing_basis = Some(basis);
        self.attempt.mapping_revision = mapping;
        if !self.attempt.operation.tool()
            && self
                .quote
                .as_ref()
                .is_none_or(|q| Some(&q.model) != self.attempt.pricing_model.as_ref())
        {
            self.quote = self.prices.as_ref().map(|p| {
                p.quote_at(
                    self.attempt.pricing_model.as_deref(),
                    &self.settings.multiplier,
                    self.attempt.started_at,
                )
            });
        }
        self.attempt.price = self
            .attempt
            .charge(self.quote.as_ref(), &self.trace.0.client);
    }
}
impl Drop for AttemptTrace {
    fn drop(&mut self) {
        if !self.done {
            self.attempt.outcome = "unknown".into();
            self.attempt.end.get_or_insert(EndMetadata {
                cause: EndCause::Unsettled,
                terminal_received: false,
                response_started: self.attempt.status.is_some(),
            });
            if self.attempt.tokens.total().is_none()
                && self.attempt.usage_status != "parse_incomplete"
            {
                self.attempt.usage_status = "ended_early".into();
            }
        }
        if self.omit_unbilled_rejection
            && !matches!(self.attempt.outcome.as_str(), "success" | "limited")
            && self.attempt.end.as_ref().is_some_and(|end| {
                matches!(
                    end.cause,
                    EndCause::UpstreamRejected
                        | EndCause::ApplicationError
                        | EndCause::FirstByteTimeout
                        | EndCause::StreamTimeout
                )
            })
            && !self.attempt.tokens.has_consumption()
        {
            return;
        }
        self.attempt.duration_ms = self.started.elapsed().as_millis() as u64;
        self.price();
        self.attempt.annotate_availability("proxy");
        // Use the same lock order as save receipts. A receipt may arrive on
        // either side of this insertion without losing its outcome.
        let routing = self.routing.as_ref().map(|r| r.0.state.lock());
        if let Some(routing) = &routing {
            self.attempt.routing_outcome = routing.outcome;
        }
        let mut attempts = self.trace.0.attempts.lock();
        if self.trace.0.client != "claude" && attempts.len() >= 128 {
            let pair = (1..attempts.len())
                .find_map(|j| {
                    (0..j)
                        .find(|&i| attempts[i].same_dimensions(&attempts[j]))
                        .map(|i| (i, j))
                })
                .unwrap_or((0, 1));
            let next = attempts.remove(pair.1);
            attempts[pair.0].compact(next);
        }
        attempts.push(self.attempt.clone());
    }
}

#[cfg(test)]
mod pricing_tests;
#[cfg(test)]
mod tests;

#[cfg(test)]
mod metering_tests;
#[cfg(test)]
mod settings_tests;

#[cfg(test)]
mod test_support {
    use super::*;
    impl Service {
        pub fn begin(&self, client: &str, model: Option<&str>) -> Trace {
            self.begin_operation(client, model, Operation::Model, None)
        }
    }

    /// An empty store and price table in a temporary directory of their own.
    pub fn fixture() -> (tempfile::TempDir, store::Store, Pricing) {
        let dir = tempfile::tempdir().unwrap();
        let store = store::Store::open(dir.path()).unwrap();
        let pricing = Pricing::new(dir.path()).unwrap();
        (dir, store, pricing)
    }

    /// A filter on the time from `start` to `end` and on nothing else.
    pub fn between(start: i64, end: i64) -> Filter {
        Filter {
            start: Some(start),
            end: Some(end),
            ..Filter::default()
        }
    }

    /// `hour` o'clock of the local day `day_offset` days after the one holding `at`.
    pub fn local_boundary(at: i64, day_offset: i64, hour: u32) -> i64 {
        use chrono::TimeZone;
        let local = chrono::Local.timestamp_millis_opt(at).single().unwrap();
        let date = local.date_naive() + chrono::Duration::days(day_offset);
        chrono::Local
            .from_local_datetime(&date.and_hms_opt(hour, 0, 0).unwrap())
            .earliest()
            .unwrap()
            .timestamp_millis()
    }

    /// `cost` for `fixture-model` at an input rate of 0.00001 and multiplier 1.
    pub fn price(version: &str, cost: &str) -> PriceSnapshot {
        PriceSnapshot {
            version: version.into(),
            source: "fixture-catalog".into(),
            model: "fixture-model".into(),
            multiplier: "1".into(),
            rates: std::collections::BTreeMap::from([("input".into(), "0.00001".into())]),
            cost: cost.into(),
            basis: Some(serde_json::json!({"input_cost_per_token":"0.00001"})),
        }
    }

    /// A successful attempt on `fixture-model`, sent through the gateway when
    /// `source` is "proxy" and read from a session file otherwise.
    pub fn attempt(id: &str, source: &str, at: i64, tokens: Tokens) -> Attempt {
        let proxy = source == "proxy";
        Attempt {
            id: format!("{id}-attempt"),
            provider: proxy.then(|| "fixture-provider".into()),
            requested_model: Some("fixture-model".into()),
            response_model: Some("fixture-model".into()),
            pricing_model: Some("fixture-model".into()),
            response_id: Some(safe_id(id)),
            status: proxy.then_some(200),
            outcome: "success".into(),
            started_at: at,
            duration_ms: 100,
            stream: proxy,
            transport: if proxy { "http" } else { "session" }.into(),
            tokens,
            ..Attempt::default()
        }
    }

    /// A completed Codex request of `attempts`.
    pub fn record(id: &str, source: &str, at: i64, attempts: Vec<Attempt>) -> Record {
        Record {
            id: id.into(),
            client: "codex".into(),
            source: source.into(),
            started_at: at,
            completed: true,
            attempts,
            ..Record::default()
        }
    }

    /// A gateway request of `client` that did `operation` at `at` and took a
    /// second, with nothing counted.
    pub fn request(id: &str, client: &str, operation: Operation, at: i64) -> Record {
        Record {
            id: safe_id(id),
            client: client.into(),
            source: "proxy".into(),
            started_at: at,
            finished_at: Some(at + 1000),
            completed: true,
            attempts: vec![Attempt {
                id: safe_id(&format!("{id}-attempt")),
                provider: Some("fixture-provider".into()),
                started_at: at,
                duration_ms: 1000,
                status: Some(200),
                outcome: "success".into(),
                operation,
                ..Default::default()
            }],
            ..Default::default()
        }
    }

    /// What `trace` keeps of `attempt` once it is dropped.
    pub fn finish_attempt(trace: &Trace, attempt: AttemptTrace) -> Attempt {
        let id = attempt.attempt.id.clone();
        drop(attempt);
        trace
            .0
            .attempts
            .lock()
            .iter()
            .find(|attempt| attempt.id == id)
            .cloned()
            .expect("dropped attempt was not retained on its trace")
    }

    /// The schema version of the usage database in `dir`.
    pub fn version(dir: &Path) -> i64 {
        rusqlite::Connection::open(dir.join("usage.sqlite"))
            .unwrap()
            .query_row("PRAGMA user_version", [], |row| row.get(0))
            .unwrap()
    }

    /// How many requests a filter on `operation` counts.
    pub fn counted(store: &store::Store, operation: &str) -> u64 {
        store
            .dashboard(&Filter {
                operation: Some(operation.into()),
                ..Filter::default()
            })
            .unwrap()
            .totals
            .requests
    }

    /// The ids of the requests a filter on `operation` lists, in its order.
    pub fn listed(store: &store::Store, operation: &str) -> Vec<String> {
        store
            .logs(&Filter {
                operation: Some(operation.into()),
                ..Filter::default()
            })
            .unwrap()
            .rows
            .into_iter()
            .map(|row| row.id)
            .collect()
    }
}
