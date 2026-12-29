//! What the clients' own session files tell of their use. Each client's are
//! read by a `Source` of its own; what they share is the round through them:
//! the files and their cursors, the lines, the prices and the writing. The
//! merging of what lines repeat is adapted from CC Switch. The files are
//! read-only: only counters, hashed ids and cursors survive the reading.
use super::{model::*, pricing::Pricing};
use crate::storage::{self, Result};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::{BTreeMap, VecDeque},
    fs::File,
    io::{BufRead, BufReader, Seek, SeekFrom},
    path::{Path, PathBuf},
};

mod claude;
mod codex;
mod grok;
mod pi;

pub(super) use claude::EFFORTS;

const MAX_LINE: u64 = 256 * 1024 * 1024;
/// How much of a file one round reads; a rebuild reads all of it.
const MOST_AT_ONCE: u64 = 64 * 1024 * 1024;
/// How many records a rebuild stages at once.
const BATCH: usize = 2000;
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
    /// The cursors of Antigravity's files, where they are remembered.
    fn antigravity_cursors(&self) -> Option<&Mutex<super::antigravity::Cursors>> {
        None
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
/// How one client keeps its sessions, and what the lines of them tell.
trait Source {
    /// The files of the sessions kept in `home`.
    fn files(&self, home: &Path) -> Result<Vec<PathBuf>>;
    /// Whether a session may start from one in another file: every file is
    /// then looked at, and `locate`d, before the first is read.
    fn linked(&self) -> bool {
        false
    }
    /// Learns where the session of a file starts from.
    fn locate(&mut self, _path: &Path, _key: &str, _scan: &Scan) -> Result<()> {
        Ok(())
    }
    /// Takes up a file, to be read on from `c`.
    fn open(&mut self, _key: &str, _c: &mut Cursor) -> Result<()> {
        Ok(())
    }
    /// The requests that a line written at `at` tells of.
    fn read(&mut self, v: &Value, c: &mut Cursor, at: i64) -> Vec<Record>;
    /// Whether what its requests consumed can be priced.
    fn priced(&self) -> bool {
        true
    }
    /// Does what is left once every file has been read.
    fn finish(&mut self, _round: &mut Round) {}
}
pub fn sync(
    store: &mut impl Repository,
    pricing: &Pricing,
    settings: &Settings,
    client: &str,
    home: &Path,
    rebuild: bool,
) -> Result<Report> {
    let mut source: Box<dyn Source> = match client {
        "codex" => Box::<codex::Sessions>::default(),
        "grok" => Box::new(grok::Sessions),
        "pi" => Box::new(pi::Sessions::new(home, store.data_dir())),
        _ => Box::new(claude::Sessions),
    };
    let generation = store.generation(client)?;
    let next_generation = generation
        .checked_add(u64::from(rebuild))
        .ok_or_else(|| failure("会话重建代号超过安全范围"))?;
    let mut paths = source.files(home)?;
    paths.sort();
    let keys: Vec<String> = paths
        .iter()
        .map(|p| safe_id(&format!("{client}:{}", p.to_string_lossy())))
        .collect();
    let mut round = Round {
        store,
        pricing,
        settings,
        client,
        rebuild,
        generation,
        next_generation,
        memory: Memory::new(),
        kept: Memory::with_capacity(keys.len()),
        report: Report {
            total_files: paths.len() as u64,
            phase: "scanning".into(),
            ..Report::default()
        },
    };
    round.store.progress(&round.report);
    round.memory = round.store.take_memory();
    let mut looked = VecDeque::new();
    if source.linked() {
        for (path, key) in paths.iter().zip(&keys) {
            looked.push_back(round.locate(source.as_mut(), path, key)?);
        }
    }
    if rebuild {
        round.store.begin_rebuild(client)?;
    }
    for (path, key) in paths.iter().zip(&keys) {
        let scan = match looked.pop_front() {
            Some(scan) => scan,
            None => round.look(path, key)?,
        };
        round.file(source.as_mut(), path, key, scan)?;
    }
    round.finish(source.as_mut(), &keys)
}
/// One reading of all the files of a client's sessions.
struct Round<'a> {
    store: &'a mut dyn Repository,
    pricing: &'a Pricing,
    settings: &'a Settings,
    client: &'a str,
    rebuild: bool,
    /// The generation of the cursors that hold, and of those it leaves.
    generation: u64,
    next_generation: u64,
    /// What the last round kept of the files, and what this one does.
    memory: Memory,
    kept: Memory,
    report: Report,
}
impl Round<'_> {
    /// Looks at a file without opening it. Most are as they were left; where
    /// the last round knew as much, the cursor is not read either.
    fn look(&mut self, path: &Path, key: &str) -> Result<Scan> {
        if self.rebuild {
            return Ok(Scan::Read(None, Box::default()));
        }
        // One that cannot be looked at is read, which tells why.
        let st = std::fs::metadata(path).ok();
        let settled = |seen: &Seen| {
            seen.generation == self.generation && st.as_ref().is_some_and(|st| seen.untouched(st))
        };
        if let Some(seen) = self.memory.remove(key).filter(settled) {
            return Ok(Scan::Settled(seen));
        }
        let raw = self.store.cursor(key)?;
        let seen = raw
            .as_deref()
            .and_then(|raw| serde_json::from_str::<Seen>(raw).ok());
        if let Some(seen) = seen.filter(settled) {
            return Ok(Scan::Settled(seen));
        }
        let cursor = raw
            .as_deref()
            .and_then(|raw| serde_json::from_str::<Cursor>(raw).ok())
            .filter(|c| c.generation == self.generation);
        Ok(Scan::Read(raw, Box::new(cursor)))
    }
    /// Looks at a file and learns where its session starts from.
    fn locate(&mut self, source: &mut dyn Source, path: &Path, key: &str) -> Result<Scan> {
        let scan = self.look(path, key)?;
        match source.locate(path, key, &scan) {
            Ok(()) => Ok(scan),
            // A file that cannot be looked at now waits for a later round,
            // its cursor and those of the forks that start from it as they
            // are. A rebuild stops at it, and leaves what it would have
            // replaced.
            Err(error) if !self.rebuild => {
                self.report.failed(&error);
                Ok(Scan::Failed)
            }
            Err(error) => Err(error),
        }
    }
    fn file(&mut self, source: &mut dyn Source, path: &Path, key: &str, scan: Scan) -> Result<()> {
        let (raw, saved) = match scan {
            Scan::Read(raw, saved) => (raw, *saved),
            Scan::Failed => return Ok(()),
            // A file left as its cursor last read all of it is done with.
            Scan::Settled(seen) => {
                self.done(key, seen);
                self.progress();
                return Ok(());
            }
        };
        match self.read(source, path, key, saved) {
            Ok((rows, cursor, seen)) => {
                if self.rebuild {
                    for batch in rows.chunks(BATCH) {
                        self.store.stage_rebuild(self.client, batch, None)?;
                    }
                    self.store
                        .stage_rebuild(self.client, &[], Some((key, &cursor)))?;
                } else if !rows.is_empty() || raw.as_deref() != Some(cursor.as_str()) {
                    // What is wrong with this file's records alone holds up
                    // none of the others: it is read again the next time.
                    match self.store.write_batch(&rows, Some((key, &cursor))) {
                        Err(error) if !database_failed(&error) => {
                            self.report.failed(&error);
                            return Ok(());
                        }
                        written => written?,
                    }
                }
                self.done(key, seen);
                self.report.imported += rows.len() as u64;
            }
            Err(error) => {
                self.report.failed(&error);
                if self.rebuild {
                    return Err(failure("会话重建未完成，已保留原数据"));
                }
            }
        }
        self.progress();
        Ok(())
    }
    fn done(&mut self, key: &str, seen: Seen) {
        self.kept.insert(key.to_owned(), seen);
        self.report.files += 1;
    }
    fn progress(&mut self) {
        if self.report.files.is_multiple_of(16) {
            self.store.progress(&self.report);
        }
    }
    /// Reads a file on from where its cursor `saved` left it, or from its
    /// start where it is not the file it was. What it told of, and the
    /// cursor that leaves it there.
    fn read(
        &mut self,
        source: &mut dyn Source,
        path: &Path,
        key: &str,
        saved: Option<Cursor>,
    ) -> Result<(Vec<Record>, String, Seen)> {
        let mut file = File::open(path).map_err(storage::io_error)?;
        let file_meta = file.metadata().map_err(storage::io_error)?;
        let id = identity_meta(&file_meta);
        let mut c = saved.unwrap_or_default();
        let grown =
            c.identity == id && file_meta.len() >= c.offset && tail(&mut file, c.offset)? == c.tail;
        if !grown {
            c = Cursor::default();
        }
        c.identity = id;
        c.source = self.client.into();
        c.generation = self.next_generation;
        source.open(key, &mut c)?;
        file.seek(SeekFrom::Start(c.offset))
            .map_err(storage::io_error)?;
        let mut reader = BufReader::new(file);
        let mut rows = BTreeMap::new();
        let start = c.offset;
        let partial = self.lines(source, &mut reader, &mut c, &mut rows)?;
        if !grown || c.offset != start {
            c.tail = tail(reader.get_mut(), c.offset)?;
        }
        c.complete = !partial && c.offset == file_meta.len();
        c.modified = file_modified(&file_meta)
            .filter(|_| c.complete)
            .unwrap_or_default();
        Ok((
            rows.into_values().collect(),
            serde_json::to_string(&c).map_err(|_| failure("同步游标保存失败"))?,
            Seen::from(&c),
        ))
    }
    /// Reads the lines from `c` on, as many as one round takes. Whether it
    /// came to one that is still being written.
    fn lines(
        &mut self,
        source: &mut dyn Source,
        reader: &mut BufReader<File>,
        c: &mut Cursor,
        rows: &mut BTreeMap<String, Record>,
    ) -> Result<bool> {
        let start = c.offset;
        let mut partial = false;
        while self.rebuild || c.offset - start < MOST_AT_ONCE {
            let line_start = reader.stream_position().map_err(storage::io_error)?;
            let Some((value, newline)) = line(reader)? else {
                partial |= reader.stream_position().map_err(storage::io_error)? > line_start;
                break;
            };
            if newline {
                c.offset = reader.stream_position().map_err(storage::io_error)?;
            } else {
                partial = true;
            }
            let Some(v) = value else {
                if self.rebuild {
                    return Err(failure("会话重建遇到无效完整行，已保留原数据"));
                }
                self.report.skipped += 1;
                continue;
            };
            let Some(at) = timestamp(&v["timestamp"]) else {
                continue;
            };
            for r in source.read(&v, c, at) {
                self.add(rows, r, source.priced())?;
            }
            // A complete final JSON can be imported before the writer adds
            // its newline. Hold the byte cursor; stable IDs make replay safe.
            if !newline {
                break;
            }
        }
        Ok(partial)
    }
    /// Prices a request and puts it with the others of its file, where of two
    /// tellings of the same one that goes further stays.
    fn add(
        &mut self,
        rows: &mut BTreeMap<String, Record>,
        mut r: Record,
        priced: bool,
    ) -> Result<()> {
        for a in &mut r.attempts {
            a.cost_multiplier = self.settings.multiplier.clone();
            a.pricing_model = a.response_model.clone().or(a.requested_model.clone());
            a.pricing_basis = Some("estimated_import_snapshot".into());
            a.price = priced
                .then(|| {
                    self.pricing
                        .quote_at(
                            a.pricing_model.as_deref(),
                            &self.settings.multiplier,
                            a.started_at,
                        )
                        .calculate(&a.tokens, a.price_tier())
                })
                .flatten();
        }
        if self.rebuild && rows.len() >= BATCH {
            let batch: Vec<_> = std::mem::take(rows).into_values().collect();
            self.store.stage_rebuild(self.client, &batch, None)?;
            self.report.imported += batch.len() as u64;
        } else if rows.len() >= 100_000 {
            return Err(failure("单文件会话用量超过安全处理限制"));
        }
        rows.entry(r.id.clone())
            .and_modify(|old| {
                let output = |r: &Record| r.final_attempt().unwrap().tokens.output;
                if r.completed && !old.completed
                    || r.completed == old.completed && output(&r) >= output(old)
                {
                    *old = r.clone();
                }
            })
            .or_insert(r);
        Ok(())
    }
    fn finish(mut self, source: &mut dyn Source, keys: &[String]) -> Result<Report> {
        if self.rebuild {
            self.report.phase = "rebuilding".into();
            self.store.progress(&self.report);
            self.store.finish_rebuild(self.client)?;
        } else {
            self.store.keep_memory(std::mem::take(&mut self.kept));
            // Nothing reads the cursor of a file that is gone again. A source
            // whose folder is not there just now lists no file, and loses none.
            if !keys.is_empty() {
                if let Err(error) = self.store.forget_cursors(self.client, keys) {
                    self.report.failed(&error);
                }
            }
        }
        source.finish(&mut self);
        self.report.phase = "complete".into();
        self.report.completed_at = Some(now());
        Ok(self.report)
    }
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
