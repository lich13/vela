//! Codex high-water/replay and Claude message-ID merging, adapted from CC Switch.
//! Source files are read-only. Only counters, hashed IDs and cursors survive parsing.
use super::{model::*, pricing::Pricing};
use crate::storage::{self, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::BTreeMap,
    fs::File,
    io::{BufRead, BufReader, Seek, SeekFrom},
    path::{Path, PathBuf},
};

mod claude;
mod codex;
mod grok;

use claude::claude;
pub(super) use claude::EFFORTS;
use codex::{codex, origin, parent_prefix};

const MAX_LINE: u64 = 256 * 1024 * 1024;
#[derive(Default, Clone, Serialize, Deserialize)]
#[serde(default)]
struct Cursor {
    source: String,
    generation: u64,
    offset: u64,
    identity: String,
    tail: String,
    session: Option<String>,
    parent: Option<String>,
    fork_at: Option<i64>,
    /// The model of the latest turn of a Codex session, or of the latest
    /// answer in a Claude Code session file.
    model: Option<String>,
    total: Tokens,
    signature: Option<String>,
    lanes: BTreeMap<String, String>,
    replay: bool,
    boundary: Option<i64>,
    usage_end: Option<i64>,
    last_usage_at: Option<i64>,
    chain: BTreeMap<String, (Option<String>, i64)>,
    /// The model each answer in `chain` came from, by the id of its line.
    chain_models: BTreeMap<String, String>,
    messages: BTreeMap<String, (i64, Option<u64>, bool)>,
    message_usage: BTreeMap<String, String>,
    /// When each request of a Claude Code session was sent, by its id.
    requests: BTreeMap<String, i64>,
    /// Until when each Claude message is known to have gone on, and the
    /// first token estimated for it.
    spans: BTreeMap<String, (i64, Option<u64>)>,
    replay_index: usize,
    meta_loaded: bool,
    modified: String,
    complete: bool,
    #[serde(skip_serializing_if = "super::pi_sessions::State::is_empty")]
    pi: super::pi_sessions::State,
}
/// What of a cursor tells whether its file is as it left it, and where a
/// Codex session starts from. It is kept in memory from round to round, so
/// that of a file left as it was the cursor is not read again.
#[derive(Default, Deserialize)]
#[serde(default)]
pub struct Seen {
    generation: u64,
    offset: u64,
    identity: String,
    modified: String,
    complete: bool,
    meta_loaded: bool,
    session: Option<String>,
    parent: Option<String>,
    fork_at: Option<i64>,
}
/// What is kept of the files of a client, by the ids of their cursors.
pub type Memory = std::collections::HashMap<String, Seen>;
impl From<&Cursor> for Seen {
    fn from(c: &Cursor) -> Self {
        Self {
            generation: c.generation,
            offset: c.offset,
            identity: c.identity.clone(),
            modified: c.modified.clone(),
            complete: c.complete,
            meta_loaded: c.meta_loaded,
            session: c.session.clone(),
            parent: c.parent.clone(),
            fork_at: c.fork_at,
        }
    }
}
impl Seen {
    /// Whether the file is as a cursor that read all of it left it, and long
    /// enough ago to be done with.
    fn untouched(&self, st: &std::fs::Metadata) -> bool {
        let now = file_modified(st).unwrap_or_default();
        self.complete
            && !now.is_empty()
            && identity_meta(st) == self.identity
            && st.len() == self.offset
            && self.modified == now
            && file_settled(st)
    }
}
#[derive(Default, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Report {
    pub files: u64,
    pub total_files: u64,
    pub merged: u64,
    pub pending: u64,
    pub historical_before: i64,
    pub phase: String,
    pub imported: u64,
    pub skipped: u64,
    pub errors: u64,
    /// Why the first item of this run could not be synced.
    pub last_error: Option<String>,
    pub completed_at: Option<i64>,
}
impl Report {
    pub(super) fn failed(&mut self, error: &storage::AppError) {
        self.errors += 1;
        self.last_error.get_or_insert_with(|| error.message.clone());
    }
}
fn timestamp(v: &Value) -> Option<i64> {
    v.as_str()
        .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
        .map(|d| d.timestamp_millis())
        .or_else(|| v.as_i64())
}
fn identity_meta(m: &std::fs::Metadata) -> String {
    safe_id(&raw_file_identity(m))
}
fn identity(file: &File) -> Result<String> {
    let m = file.metadata().map_err(storage::io_error)?;
    Ok(identity_meta(&m))
}
fn tail(file: &mut File, offset: u64) -> Result<String> {
    tail_digest(file, offset)
}
fn files(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) -> Result<()> {
    if !dir.exists() {
        return Ok(());
    }
    if depth > 8 || out.len() > 30000 {
        return Err(failure("会话文件数量超过单次同步限制"));
    }
    if std::fs::symlink_metadata(dir)
        .map_err(storage::io_error)?
        .file_type()
        .is_symlink()
    {
        return Ok(());
    }
    for e in std::fs::read_dir(dir).map_err(storage::io_error)? {
        let e = e.map_err(storage::io_error)?;
        let kind = e.file_type().map_err(storage::io_error)?;
        if kind.is_symlink() {
            continue;
        }
        if kind.is_dir() {
            files(&e.path(), depth + 1, out)?;
        } else if kind.is_file() && e.path().extension().is_some_and(|s| s == "jsonl") {
            out.push(e.path());
        }
    }
    Ok(())
}
fn line(reader: &mut BufReader<File>) -> Result<Option<(Option<Value>, bool)>> {
    let mut projector = crate::gateway::metadata::Projector::default();
    let mut length = 0u64;
    let mut newline = false;
    loop {
        let buffer = reader.fill_buf().map_err(storage::io_error)?;
        if buffer.is_empty() {
            break;
        }
        let end = buffer.iter().position(|b| *b == b'\n');
        let consumed = end.map(|n| n + 1).unwrap_or(buffer.len());
        length = length.saturating_add(consumed as u64);
        if length > MAX_LINE {
            return Err(failure("会话单行超过解析限制，已保留同步位置"));
        }
        projector.feed(&buffer[..consumed]);
        reader.consume(consumed);
        if end.is_some() {
            newline = true;
            break;
        }
    }
    if length == 0 {
        return Ok(None);
    }
    match projector.finish() {
        Some(value) => Ok(Some((Some(value), newline))),
        None if !newline => Ok(None), // A partially appended line is retried next scan.
        None => Ok(Some((None, true))),
    }
}
fn has_counters(v: &Value) -> bool {
    v.is_object()
        && [
            "input_tokens",
            "cached_input_tokens",
            "cache_read_input_tokens",
            "output_tokens",
        ]
        .iter()
        .any(|key| v[*key].as_u64().is_some())
}
pub trait Repository {
    fn save_antigravity_quota(
        &mut self,
        _id: &str,
        _periods: &super::antigravity::quota::Periods,
    ) -> Result<()> {
        Ok(())
    }
    /// The model list learned from the Antigravity app, as saved.
    fn antigravity_models(&self) -> Result<Option<String>> {
        Ok(None)
    }
    fn save_antigravity_models(&mut self, _models: &str) -> Result<()> {
        Ok(())
    }
    fn data_dir(&self) -> Option<&Path> {
        None
    }
    /// Keeps what a provider of pi's said last of its allowance being used up.
    fn save_pi_allowance(&mut self, _told: &super::pi_sessions::Exhausted) -> Result<()> {
        Ok(())
    }
    /// Mends, once, what an earlier version kept of the API errors of
    /// Claude Code sessions whose files are gone.
    fn repair_claude_errors(&mut self, _pricing: &Pricing) -> Result<()> {
        Ok(())
    }
    fn cursor(&self, id: &str) -> Result<Option<String>>;
    /// Hands over what the last round kept of the files. A round that does
    /// not come to its end keeps nothing, and the next reads the cursors.
    fn take_memory(&mut self) -> Memory {
        Memory::new()
    }
    fn keep_memory(&mut self, _memory: Memory) {}
    fn generation(&self, source: &str) -> Result<u64>;
    fn write_batch(&mut self, rows: &[Record], cursor: Option<(&str, &str)>) -> Result<()>;
    fn write_batch_with_superseded(
        &mut self,
        rows: &[Record],
        superseded_ids: &[String],
        cursor: Option<(&str, &str)>,
    ) -> Result<()>;
    fn begin_rebuild(&mut self, source: &str) -> Result<()>;
    fn stage_rebuild(
        &mut self,
        source: &str,
        rows: &[Record],
        cursor: Option<(&str, &str)>,
    ) -> Result<()>;
    fn finish_rebuild(&mut self, source: &str) -> Result<()>;
    /// Drops the cursors of `source`'s files that are gone: those of its not
    /// among `found`, the files of this round.
    fn forget_cursors(&mut self, source: &str, found: &[String]) -> Result<()>;
    fn progress(&mut self, _report: &Report) {}
}
/// What a look at a file leaves for the reading of it.
enum Scan {
    /// It is as its cursor left it, and done with.
    Settled(Seen),
    /// It could not be looked at, and waits for a later round.
    Failed,
    /// It is read on from its cursor, here as kept and as read.
    Read(Option<String>, Box<Option<Cursor>>),
}
/// Looks at a file without opening it. Most are as they were left; where the
/// last round knew as much, the cursor is not read either.
fn look(
    store: &impl Repository,
    memory: &mut Memory,
    generation: u64,
    path: &Path,
    key: &str,
) -> Result<Scan> {
    // One that cannot be looked at is read, which tells why.
    let st = std::fs::metadata(path).ok();
    let settled = |seen: &Seen| {
        seen.generation == generation && st.as_ref().is_some_and(|st| seen.untouched(st))
    };
    if let Some(seen) = memory.remove(key).filter(settled) {
        return Ok(Scan::Settled(seen));
    }
    let raw = store.cursor(key)?;
    let seen = raw
        .as_deref()
        .and_then(|raw| serde_json::from_str::<Seen>(raw).ok());
    if let Some(seen) = seen.filter(settled) {
        return Ok(Scan::Settled(seen));
    }
    let cursor = raw
        .as_deref()
        .and_then(|raw| serde_json::from_str::<Cursor>(raw).ok())
        .filter(|c| c.generation == generation);
    Ok(Scan::Read(raw, Box::new(cursor)))
}
pub fn sync(
    store: &mut impl Repository,
    pricing: &Pricing,
    settings: &Settings,
    client: &str,
    home: &Path,
    rebuild: bool,
) -> Result<Report> {
    let generation = store.generation(client)?;
    let next_generation = generation
        .checked_add(u64::from(rebuild))
        .ok_or_else(|| failure("会话重建代号超过安全范围"))?;
    let mut paths = Vec::new();
    if client == "codex" || client == "grok" {
        files(&home.join("sessions"), 0, &mut paths)?;
        files(&home.join("archived_sessions"), 0, &mut paths)?;
    } else if client == "pi" {
        paths = super::pi_sessions::paths(home, std::env::var_os("PI_CODING_AGENT_SESSION_DIR"))?;
    } else {
        files(&home.join("projects"), 0, &mut paths)?;
    }
    if client == "grok" {
        paths.retain(|p| p.file_name().is_some_and(|n| n == "updates.jsonl"));
    }
    paths.sort();
    let mut parents = BTreeMap::new();
    let mut origins = BTreeMap::new();
    let mut scans = std::collections::VecDeque::new();
    let mut report = Report {
        total_files: paths.len() as u64,
        phase: "scanning".into(),
        ..Report::default()
    };
    store.progress(&report);
    let keys: Vec<String> = paths
        .iter()
        .map(|p| safe_id(&format!("{client}:{}", p.to_string_lossy())))
        .collect();
    let mut memory = store.take_memory();
    let mut kept = Memory::with_capacity(keys.len());
    if client == "codex" {
        for (path, key) in paths.iter().zip(&keys) {
            let scan = if rebuild {
                Scan::Read(None, Box::default())
            } else {
                look(store, &mut memory, generation, path, key)?
            };
            let start = match &scan {
                Scan::Settled(seen) if seen.meta_loaded => {
                    Ok((seen.session.clone(), seen.parent.clone(), seen.fork_at))
                }
                Scan::Read(_, saved) => origin(path, saved.as_ref().as_ref()),
                _ => origin(path, None),
            };
            match start {
                Ok(start) => {
                    if let Some(id) = &start.0 {
                        parents.insert(id.clone(), path.clone());
                    }
                    origins.insert(key.clone(), start);
                    scans.push_back(scan);
                }
                // A file that cannot be looked at now waits for a later round,
                // its cursor and those of the forks that start from it as they
                // are. A rebuild stops at it, and leaves what it would have
                // replaced.
                Err(error) if !rebuild => {
                    report.failed(&error);
                    scans.push_back(Scan::Failed);
                }
                Err(error) => return Err(error),
            }
        }
    }
    let mut prefixes = BTreeMap::new();
    let routes = if client == "pi" {
        super::pi_sessions::Routes::load(home, store.data_dir())
    } else {
        Default::default()
    };
    if rebuild {
        store.begin_rebuild(client)?;
    }
    // What pi's providers said of their allowances, the latest of each.
    let mut exhausted = Vec::new();
    for (path, key) in paths.into_iter().zip(keys.iter().cloned()) {
        let scan = match scans.pop_front() {
            Some(scan) => scan,
            None if rebuild => Scan::Read(None, Box::default()),
            None => look(store, &mut memory, generation, &path, &key)?,
        };
        let (saved_raw, saved) = match scan {
            Scan::Read(raw, saved) => (raw, *saved),
            Scan::Failed => continue,
            // A file left as its cursor last read all of it is done with.
            Scan::Settled(seen) => {
                kept.insert(key, seen);
                report.files += 1;
                if report.files.is_multiple_of(16) {
                    store.progress(&report);
                }
                continue;
            }
        };
        let result = (|| -> Result<(Vec<Record>, String, Seen)> {
            let mut file = File::open(&path).map_err(storage::io_error)?;
            let file_meta = file.metadata().map_err(storage::io_error)?;
            let file_len = file_meta.len();
            let modified = file_modified(&file_meta).unwrap_or_default();
            let id = identity_meta(&file_meta);
            let mut c = saved.unwrap_or_default();
            let mut verified_tail = None;
            let valid_prefix = c.identity == id && file_len >= c.offset && {
                let digest = tail(&mut file, c.offset)?;
                let ok = digest == c.tail;
                if ok {
                    verified_tail = Some(digest);
                }
                ok
            };
            if !valid_prefix {
                c = Cursor::default();
                verified_tail = None;
            }
            c.identity = id;
            c.source = client.into();
            c.generation = next_generation;
            let mut prefix = Vec::new();
            if client == "codex" && c.offset == 0 {
                let (session, parent, at) = origins.get(&key).cloned().unwrap_or_default();
                c.meta_loaded = true;
                c.session = session;
                c.parent = parent;
                c.fork_at = at;
                c.replay = c.parent.is_some();
            }
            if c.replay {
                if let (Some(parent), Some(at)) = (&c.parent, c.fork_at) {
                    let parent_key = (parent.clone(), at);
                    if !prefixes.contains_key(&parent_key) {
                        let value = parent_prefix(
                            parents
                                .get(parent)
                                .ok_or_else(|| failure("分叉父会话暂不可用"))?,
                            at,
                        )?;
                        prefixes.insert(parent_key.clone(), value);
                    }
                    prefix = prefixes[&parent_key].clone();
                } else {
                    return Err(failure("分叉会话缺少可靠时间"));
                }
            }
            file.seek(SeekFrom::Start(c.offset))
                .map_err(storage::io_error)?;
            let mut reader = BufReader::new(file);
            let mut rows = BTreeMap::<String, Record>::new();
            let batch_start = c.offset;
            let mut partial_tail = false;
            while rebuild || c.offset - batch_start < 64 * 1024 * 1024 {
                let line_start = reader.stream_position().map_err(storage::io_error)?;
                let Some((value, newline)) = line(&mut reader)? else {
                    let current_pos = reader.stream_position().map_err(storage::io_error)?;
                    if current_pos > line_start {
                        partial_tail = true;
                    }
                    break;
                };
                let complete_tail = !newline;
                if complete_tail {
                    partial_tail = true;
                } else {
                    c.offset = reader.stream_position().map_err(storage::io_error)?;
                }
                let Some(v) = value else {
                    if rebuild {
                        return Err(failure("会话重建遇到无效完整行，已保留原数据"));
                    }
                    report.skipped += 1;
                    continue;
                };
                let Some(at) = timestamp(&v["timestamp"]) else {
                    continue;
                };
                let records: Vec<Record> = if client == "codex" {
                    codex(&v, &mut c, at, &prefix).into_iter().collect()
                } else if client == "grok" {
                    grok::parse(&v, &mut c, at).into_iter().collect()
                } else if client == "pi" {
                    let records = super::pi_sessions::parse(&v, &mut c.pi, at, &routes);
                    exhausted.append(&mut c.pi.exhausted);
                    records
                } else {
                    claude(&v, &mut c, at).into_iter().collect()
                };
                for mut r in records {
                    for a in &mut r.attempts {
                        a.cost_multiplier = settings.multiplier.clone();
                        a.pricing_model = a.response_model.clone().or(a.requested_model.clone());
                        a.pricing_basis = Some("estimated_import_snapshot".into());
                        a.price = (client != "grok")
                            .then(|| {
                                pricing
                                    .quote_at(
                                        a.pricing_model.as_deref(),
                                        &settings.multiplier,
                                        a.started_at,
                                    )
                                    .calculate(&a.tokens, a.price_tier())
                            })
                            .flatten();
                    }
                    if rebuild && rows.len() >= 2000 {
                        let batch: Vec<_> = std::mem::take(&mut rows).into_values().collect();
                        store.stage_rebuild(client, &batch, None)?;
                        report.imported += batch.len() as u64;
                    } else if rows.len() >= 100_000 {
                        return Err(failure("单文件会话用量超过安全处理限制"));
                    }
                    rows.entry(r.id.clone())
                        .and_modify(|old| {
                            let a = old.final_attempt().unwrap();
                            let b = r.final_attempt().unwrap();
                            if r.completed && !old.completed
                                || r.completed == old.completed
                                    && b.tokens.output >= a.tokens.output
                            {
                                *old = r.clone();
                            }
                        })
                        .or_insert(r);
                }
                // A complete final JSON can be imported before the writer adds
                // its newline. Hold the byte cursor; stable IDs make replay safe.
                if complete_tail {
                    break;
                }
            }
            c.tail = match verified_tail.filter(|_| c.offset == batch_start) {
                Some(digest) => digest,
                None => tail(reader.get_mut(), c.offset)?,
            };
            c.complete = !partial_tail && c.offset == file_len;
            c.modified = if c.complete { modified } else { String::new() };
            Ok((
                rows.into_values().collect(),
                serde_json::to_string(&c).map_err(|_| failure("同步游标保存失败"))?,
                Seen::from(&c),
            ))
        })();
        match result {
            Ok((rows, cursor, seen)) => {
                if rebuild {
                    for batch in rows.chunks(2000) {
                        store.stage_rebuild(client, batch, None)?;
                    }
                    store.stage_rebuild(client, &[], Some((&key, &cursor)))?;
                } else if !rows.is_empty() || saved_raw.as_deref() != Some(cursor.as_str()) {
                    // What is wrong with this file's records alone holds up
                    // none of the others: it is read again the next time.
                    match store.write_batch(&rows, Some((&key, &cursor))) {
                        Err(error) if !database_failed(&error) => {
                            report.failed(&error);
                            continue;
                        }
                        written => written?,
                    }
                }
                kept.insert(key, seen);
                report.files += 1;
                report.imported += rows.len() as u64;
            }
            Err(error) => {
                report.failed(&error);
                if rebuild {
                    return Err(failure("会话重建未完成，已保留原数据"));
                }
            }
        }
        if report.files.is_multiple_of(16) {
            store.progress(&report);
        }
    }
    if rebuild {
        report.phase = "rebuilding".into();
        store.progress(&report);
        store.finish_rebuild(client)?;
    } else {
        store.keep_memory(kept);
        // Nothing reads the cursor of a file that is gone again. A source
        // whose folder is not there just now lists no file, and loses none.
        if !keys.is_empty() {
            if let Err(error) = store.forget_cursors(client, &keys) {
                report.failed(&error);
            }
        }
        if client == "claude" {
            // Every file that is left has been read by now, and tells of its
            // errors itself; what is left of those whose files are gone is
            // mended from the rest of their sessions.
            if let Err(error) = store.repair_claude_errors(pricing) {
                report.failed(&error);
            }
        }
    }
    let mut latest = BTreeMap::<&str, &super::pi_sessions::Exhausted>::new();
    for told in &exhausted {
        let kept = latest.entry(&told.provider).or_insert(told);
        if told.at > kept.at {
            *kept = told;
        }
    }
    for told in latest.into_values() {
        // Told again by the next read of the file that tells it.
        if let Err(error) = store.save_pi_allowance(told) {
            report.failed(&error);
        }
    }
    report.phase = "complete".into();
    report.completed_at = Some(now());
    Ok(report)
}
struct SessionTiming {
    at: i64,
    start: Option<i64>,
    complete: bool,
}
fn base(
    client: &str,
    id: String,
    session: Option<String>,
    model: Option<String>,
    tokens: Tokens,
    timing: SessionTiming,
) -> Record {
    let SessionTiming {
        at,
        start,
        complete,
    } = timing;
    let duration = start
        .filter(|s| *s <= at && at - *s < 86_400_000)
        .map(|s| (at - s) as u64)
        .unwrap_or(0);
    Record {
        id: id.clone(),
        client: client.into(),
        source: client.into(),
        started_at: start.unwrap_or(at),
        finished_at: Some(at),
        session_id: session,
        completed: complete,
        attempts: vec![Attempt {
            id,
            response_model: model.clone(),
            requested_model: model,
            tokens,
            started_at: start.unwrap_or(at),
            duration_ms: duration,
            outcome: if complete { "completed" } else { "reported" }.into(),
            transport: "session".into(),
            ..Attempt::default()
        }],
        ..Record::default()
    }
}

#[cfg(test)]
#[path = "claude_failure_tests.rs"]
mod claude_failure_tests;

#[cfg(test)]
#[path = "claude_timing_tests.rs"]
mod claude_timing_tests;

#[cfg(test)]
mod test_support {
    use super::*;
    use crate::usage::store::Store;
    impl Repository for Store {
        fn save_antigravity_quota(
            &mut self,
            id: &str,
            periods: &super::super::antigravity::quota::Periods,
        ) -> Result<()> {
            Store::save_antigravity_quota(self, id, periods).map(|_| ())
        }
        fn antigravity_models(&self) -> Result<Option<String>> {
            Store::antigravity_models(self)
        }
        fn save_antigravity_models(&mut self, models: &str) -> Result<()> {
            Store::save_antigravity_models(self, models)
        }
        fn data_dir(&self) -> Option<&Path> {
            self.data_dir()
        }
        fn save_pi_allowance(&mut self, told: &super::super::pi_sessions::Exhausted) -> Result<()> {
            Store::save_pi_allowance(self, told)
        }
        fn repair_claude_errors(&mut self, pricing: &Pricing) -> Result<()> {
            Store::repair_claude_errors(self, pricing).map(|_| ())
        }
        fn cursor(&self, id: &str) -> Result<Option<String>> {
            Store::cursor(self, id)
        }
        fn generation(&self, source: &str) -> Result<u64> {
            Store::source_generation(self, source)
        }
        fn write_batch(&mut self, rows: &[Record], cursor: Option<(&str, &str)>) -> Result<()> {
            Store::write_batch(self, rows, cursor)
        }
        fn write_batch_with_superseded(
            &mut self,
            rows: &[Record],
            superseded_ids: &[String],
            cursor: Option<(&str, &str)>,
        ) -> Result<()> {
            Store::write_batch_with_superseded(self, rows, superseded_ids, cursor)
        }
        fn begin_rebuild(&mut self, source: &str) -> Result<()> {
            Store::begin_rebuild(self, source)
        }
        fn stage_rebuild(
            &mut self,
            source: &str,
            rows: &[Record],
            cursor: Option<(&str, &str)>,
        ) -> Result<()> {
            Store::stage_rebuild(self, source, rows, cursor)
        }
        fn finish_rebuild(&mut self, source: &str) -> Result<()> {
            Store::finish_rebuild(self, source)
        }
        fn forget_cursors(&mut self, source: &str, found: &[String]) -> Result<()> {
            Store::forget_cursors(self, source, found)
        }
    }
}
