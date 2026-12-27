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
#[path = "grok_sessions.rs"]
mod grok;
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
/// Codex session starts from: all that is read of most cursors in a round.
#[derive(Default, Deserialize)]
#[serde(default)]
struct Seen {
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
impl Seen {
    fn read(raw: &str, generation: u64) -> Option<Self> {
        serde_json::from_str::<Self>(raw)
            .ok()
            .filter(|seen| seen.generation == generation)
    }
    fn untouched(&self, st: &std::fs::Metadata) -> bool {
        untouched(
            st,
            self.complete,
            &self.identity,
            self.offset,
            &self.modified,
        )
    }
}
/// Whether a file is as a cursor that read all of it left it, and long
/// enough ago to be done with.
fn untouched(
    st: &std::fs::Metadata,
    complete: bool,
    identity: &str,
    offset: u64,
    modified: &str,
) -> bool {
    let now = file_modified(st).unwrap_or_default();
    complete
        && !now.is_empty()
        && identity_meta(st) == identity
        && st.len() == offset
        && modified == now
        && file_settled(st)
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
fn meta(path: &Path) -> Result<(Option<String>, Option<String>, Option<i64>)> {
    let mut reader = BufReader::new(File::open(path).map_err(storage::io_error)?);
    for _ in 0..16 {
        let Some((value, _)) = line(&mut reader)? else {
            break;
        };
        let Some(v) = value else {
            continue;
        };
        if v["type"] == "session_meta" {
            let p = &v["payload"];
            return Ok((
                p["id"].as_str().map(safe_id),
                p["forked_from_id"]
                    .as_str()
                    .or_else(|| {
                        p["source"]["subagent"]["thread_spawn"]["parent_thread_id"].as_str()
                    })
                    .map(safe_id),
                timestamp(&v["timestamp"]).or_else(|| timestamp(&p["timestamp"])),
            ));
        }
    }
    Ok((None, None, None))
}
fn signature(info: &Value) -> String {
    safe_id(&format!(
        "{}:{}",
        counter_value(&info["total_token_usage"]),
        counter_value(&info["last_token_usage"])
    ))
}
fn counter_value(v: &Value) -> Value {
    serde_json::json!({"input":v["input_tokens"].as_u64(),"cache":v["cached_input_tokens"].as_u64().or(v["cache_read_input_tokens"].as_u64()),"output":v["output_tokens"].as_u64()})
}
fn raw(v: &Value) -> Tokens {
    Tokens {
        inclusive_input: v["input_tokens"].as_u64(),
        input: v["input_tokens"].as_u64(),
        output: v["output_tokens"].as_u64(),
        reasoning: v["reasoning_output_tokens"]
            .as_u64()
            .or(v["reasoning_tokens"].as_u64()),
        cache_read: v["cached_input_tokens"]
            .as_u64()
            .or(v["cache_read_input_tokens"].as_u64()),
        ..Tokens::default()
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
fn parent_prefix(path: &Path, cutoff: i64) -> Result<Vec<String>> {
    let mut reader = BufReader::new(File::open(path).map_err(storage::io_error)?);
    let mut signatures = Vec::new();
    while let Some((value, _)) = line(&mut reader)? {
        let Some(v) = value else {
            continue;
        };
        if v["type"] == "event_msg"
            && v["payload"]["type"] == "token_count"
            && timestamp(&v["timestamp"]).is_some_and(|t| t <= cutoff)
        {
            let next = signature(&v["payload"]["info"]);
            if signatures.last() != Some(&next) {
                signatures.push(next);
            }
        }
    }
    Ok(signatures)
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
    fn cursors(&self, ids: &[String]) -> Result<std::collections::HashMap<String, String>> {
        let mut out = std::collections::HashMap::with_capacity(ids.len());
        for id in ids {
            if let Some(raw) = self.cursor(id)? {
                out.insert(id.clone(), raw);
            }
        }
        Ok(out)
    }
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
/// What the first look at a Codex file leaves for the reading of it.
enum Scan {
    /// It is as its cursor left it, and done with.
    Settled,
    /// It could not be looked at, and waits for a later round.
    Failed,
    /// It is read on from its cursor: its key, the cursor as kept and read,
    /// and what the file was like.
    Read(Box<(String, Option<String>, Option<Cursor>, std::fs::Metadata)>),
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
    let mut metadata = BTreeMap::new();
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
    let mut prefetched = if rebuild {
        std::collections::HashMap::new()
    } else {
        store.cursors(&keys)?
    };
    if client == "codex" {
        for (p, key) in paths.iter().zip(keys.iter()) {
            let key = key.clone();
            let saved_raw = prefetched.remove(&key);
            let seen = saved_raw
                .as_deref()
                .and_then(|raw| Seen::read(raw, generation));
            let looked = (|| -> Result<_> {
                let st = std::fs::metadata(p).map_err(storage::io_error)?;
                if let Some(s) = seen
                    .as_ref()
                    .filter(|s| !rebuild && s.meta_loaded && s.untouched(&st))
                {
                    return Ok((st, None, (s.session.clone(), s.parent.clone(), s.fork_at)));
                }
                let saved = saved_raw
                    .as_deref()
                    .and_then(|s| serde_json::from_str::<Cursor>(s).ok())
                    .filter(|c| c.generation == generation);
                let mut file = File::open(p).map_err(storage::io_error)?;
                let id = identity(&file)?;
                let size = file.metadata().map_err(storage::io_error)?.len();
                let stable = saved
                    .as_ref()
                    .filter(|c| c.meta_loaded && c.identity == id && size >= c.offset)
                    .map(|c| tail(&mut file, c.offset).map(|v| v == c.tail))
                    .transpose()?
                    .unwrap_or(false);
                let value = if let Some(c) = saved.as_ref().filter(|_| stable) {
                    (c.session.clone(), c.parent.clone(), c.fork_at)
                } else {
                    meta(p)?
                };
                Ok((st, Some(saved), value))
            })();
            // A file that cannot be looked at now waits for a later round, its
            // cursor and those of the forks that start from it as they are. A
            // rebuild stops at it, and leaves what it would have replaced.
            let (st, saved, value) = match looked {
                Ok(looked) => looked,
                Err(error) if !rebuild => {
                    report.failed(&error);
                    scans.push_back(Scan::Failed);
                    continue;
                }
                Err(error) => return Err(error),
            };
            if let Some(id) = &value.0 {
                parents.insert(id.clone(), p.clone());
            }
            metadata.insert(key.clone(), value);
            scans.push_back(match saved {
                None => Scan::Settled,
                Some(saved) => Scan::Read(Box::new((key, saved_raw, saved, st))),
            });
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
        // A file left as its cursor last read all of it is done with.
        let scan = match scans.pop_front() {
            Some(Scan::Failed) => continue,
            Some(Scan::Settled) => None,
            Some(Scan::Read(read)) if rebuild => Some((read.0, None, None)),
            Some(Scan::Read(read)) => {
                let (key, raw, cursor, meta) = *read;
                cursor
                    .as_ref()
                    .is_none_or(|c| {
                        !untouched(&meta, c.complete, &c.identity, c.offset, &c.modified)
                    })
                    .then_some((key, raw, cursor))
            }
            None if rebuild => Some((key, None, None)),
            None => {
                let raw = prefetched.remove(&key);
                // Most files are, and of their cursors only what tells so is
                // read.
                let done = std::fs::metadata(&path)
                    .ok()
                    .zip(raw.as_deref().and_then(|raw| Seen::read(raw, generation)))
                    .is_some_and(|(st, seen)| seen.untouched(&st));
                (!done).then(|| {
                    let cursor = raw
                        .as_deref()
                        .and_then(|s| serde_json::from_str::<Cursor>(s).ok())
                        .filter(|c| c.generation == generation);
                    (key, raw, cursor)
                })
            }
        };
        let Some((key, saved_raw, saved)) = scan else {
            report.files += 1;
            if report.files.is_multiple_of(16) {
                store.progress(&report);
            }
            continue;
        };
        let result = (|| -> Result<(Vec<Record>, String)> {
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
                let (session, parent, at) = metadata.get(&key).cloned().unwrap_or_default();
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
            ))
        })();
        match result {
            Ok((rows, cursor)) => {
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
fn codex(v: &Value, c: &mut Cursor, at: i64, prefix: &[String]) -> Option<Record> {
    let p = &v["payload"];
    let typ = v["type"].as_str()?;
    if typ == "turn_context" {
        c.model = model_id(p["model"].as_str().or(p["info"]["model"].as_str())).or(c.model.take());
        c.boundary = Some(at);
        return None;
    }
    if typ == "response_item" {
        if p["role"].as_str() == Some("user") {
            c.boundary = Some(at);
        }
        return None;
    }
    if typ == "token_usage_record" {
        c.usage_end = Some(at);
        return None;
    }
    if typ != "event_msg" {
        return None;
    }
    if matches!(p["type"].as_str(), Some("task_started" | "turn_aborted")) {
        c.boundary = Some(at);
        c.usage_end = None;
        c.signature = None;
        c.lanes.clear();
        return None;
    }
    if p["type"] != "token_count" {
        return None;
    }
    let info = p.get("info")?.as_object()?;
    let total = info.get("total_token_usage").filter(|v| has_counters(v));
    let last = info.get("last_token_usage").filter(|v| has_counters(v));
    if total.is_none() && last.is_none() {
        return None;
    }
    c.model = model_id(
        info.get("model")
            .or(info.get("model_name"))
            .and_then(Value::as_str)
            .or(p["model"].as_str()),
    )
    .or(c.model.take());
    let sig = signature(&p["info"]);
    let lane = safe_id(
        p["rate_limits"]["limit_id"]
            .as_str()
            .filter(|s| !s.is_empty())
            .unwrap_or(""),
    );
    let duplicate =
        total.is_some() && (c.signature.as_ref() == Some(&sig) || c.lanes.get(&lane) == Some(&sig));
    c.signature = Some(sig.clone());
    if total.is_some() {
        c.lanes.insert(lane, sig.clone());
        if c.lanes.len() > 32 {
            c.lanes.clear();
        }
    }
    if duplicate {
        return None;
    }
    let next_total = total.map(raw);
    // Cumulative counters restart after compaction/session resets. A decrease
    // starts a fresh epoch instead of keeping a high-water mark forever.
    let reset = next_total.as_ref().is_some_and(|n| {
        [(n.input, c.total.input), (n.output, c.total.output)]
            .iter()
            .any(|(a, b)| matches!((a,b),(Some(a),Some(b)) if a < b))
    });
    let new_boundary = c
        .boundary
        .zip(c.last_usage_at)
        .is_some_and(|(boundary, used)| boundary > used);
    if reset && last.is_none() && !new_boundary {
        // A regressing snapshot without a new turn/compaction boundary is late
        // telemetry, not evidence that another request consumed the full total.
        return None;
    }
    c.last_usage_at = Some(at);
    let mut tokens = last.map(raw).unwrap_or_else(|| {
        let n = next_total.as_ref().unwrap();
        if reset {
            n.clone()
        } else {
            n.delta(&c.total)
        }
    });
    if let Some(t) = next_total {
        c.total = t;
    }
    if c.replay {
        if let Some(relative) = prefix
            .get(c.replay_index..)
            .and_then(|tail| tail.iter().position(|s| s == &sig))
        {
            c.replay_index += relative + 1;
            return None;
        }
        c.replay = false;
    }
    tokens.cache_read = tokens.cache_read.map(|n| n.min(tokens.input.unwrap_or(n)));
    tokens.input = tokens
        .input
        .map(|n| n.saturating_sub(tokens.cache_read.unwrap_or(0)));
    if tokens.total().unwrap_or(0) == 0 {
        return None;
    }
    let session = c.session.clone()?;
    let id = safe_id(&format!("codex:{session}:{at}:{sig}"));
    let end = c.usage_end.take().filter(|t| *t <= at).unwrap_or(at);
    let start = c.boundary.replace(at);
    let mut record = base(
        "codex",
        id,
        Some(session),
        c.model.clone(),
        tokens,
        SessionTiming {
            at: end,
            start,
            complete: true,
        },
    );
    record.attempts[0].response_id = p["response_id"]
        .as_str()
        .or(p["info"]["response_id"].as_str())
        .map(safe_id);
    Some(record)
}
/// The efforts a Claude Code session line may name, weakest first.
pub(super) const EFFORTS: [&str; 8] = [
    "none", "minimal", "low", "medium", "high", "xhigh", "max", "ultra",
];
fn claude(v: &Value, c: &mut Cursor, at: i64) -> Option<Record> {
    if c.session.is_none() {
        c.session = v["sessionId"].as_str().map(safe_id);
    }
    if v["type"] == "api-request" {
        // Claude Code says when it sent each request; the lines of the answer
        // name the request. The line is no part of the conversation's chain.
        if let Some(id) = v["id"].as_str() {
            c.requests.insert(safe_id(id), at);
            if c.requests.len() > 128 {
                if let Some(key) = c
                    .requests
                    .iter()
                    .min_by_key(|(_, time)| **time)
                    .map(|(k, _)| k.clone())
                {
                    c.requests.remove(&key);
                }
            }
        }
        return None;
    }
    let parent = v["parentUuid"].as_str().map(safe_id);
    if let Some(id) = v["uuid"].as_str() {
        // An attachment is written when it is ready, which may be after the
        // answer to the turn it belongs to, so it stands at the time of the
        // line it is attached to.
        let time = (v["type"] == "attachment")
            .then(|| parent.as_ref().and_then(|id| c.chain.get(id)))
            .flatten()
            .map_or(at, |(_, time)| *time);
        c.chain.insert(safe_id(id), (parent.clone(), time));
        while c.chain.len() > 128 {
            let key = c
                .chain
                .iter()
                .min_by_key(|(_, (_, time))| time)
                .map(|(k, _)| k.clone())?;
            c.chain.remove(&key);
            c.chain_models.remove(&key);
        }
    }
    if v["type"] != "assistant" {
        return None;
    }
    if v["isApiErrorMessage"] == true {
        return claude_error(v, c, parent, at);
    }
    let m = &v["message"];
    // A line Claude Code made up itself, with no request behind it, names
    // `<synthetic>`; any other answer names the model it came from.
    if let Some(model) = model_id(m["model"].as_str().filter(|name| *name != "<synthetic>")) {
        let line = v["uuid"].as_str().map(safe_id);
        if let Some(line) = line.filter(|line| c.chain.contains_key(line)) {
            c.chain_models.insert(line, model.clone());
        }
        c.model = Some(model);
    }
    let mid = safe_id(m["id"].as_str()?);
    let u = m.get("usage")?;
    let mut tokens = parse_tokens(u, true);
    let prior_entry = c.message_usage.get(&mid).cloned();
    let (prior_thinking, prior_reasoning, prior_hash) = prior_entry
        .as_deref()
        .and_then(|entry| {
            let (t_flag, rest) = entry.split_once(':')?;
            let (pos_r, hash) = rest.split_once(':')?;
            Some((
                t_flag == "1",
                pos_r.parse::<u64>().ok().filter(|n| *n > 0),
                hash,
            ))
        })
        .unwrap_or((false, None, prior_entry.as_deref().unwrap_or("")));
    let thinking = prior_thinking || has_thinking_block(m);
    if tokens.reasoning.is_none_or(|n| n == 0) {
        if let Some(pos) = prior_reasoning {
            tokens.reasoning = Some(pos);
        } else if thinking {
            tokens.reasoning = None;
        }
    }
    if tokens.total().unwrap_or(0) == 0 {
        if thinking != prior_thinking {
            c.message_usage.insert(
                mid,
                format!(
                    "{}:{}:{prior_hash}",
                    u8::from(thinking),
                    prior_reasoning.unwrap_or(0)
                ),
            );
        }
        return None;
    }
    let complete = m.get("stop_reason").is_some_and(|v| !v.is_null());
    let prior = c.messages.get(&mid).cloned();
    let span = c.spans.get(&mid).copied();
    let usage_hash = storage::digest(serde_json::to_string(&tokens).ok()?.as_bytes());
    // Claude Code writes a line for each block of a message, each with the
    // usage of all of it and how it ended: a later one says only that the
    // message went on until then.
    let longer = span.is_none_or(|(end, _)| at > end);
    if prior.as_ref().is_some_and(|(_, output, done)| {
        *done && !complete
            || *output > tokens.output
            || *done == complete && prior_hash == usage_hash && !longer
    }) {
        return None;
    }
    let end = span.map_or(at, |(end, _)| end.max(at));
    // A message began when its request was sent, or with no such line when
    // the line it answers was written; a request sent again after that line
    // counts from then, so the later of the two. Neither can be after the
    // message ended, and once known the beginning stays.
    let start = prior.map(|(start, _, _)| start).or_else(|| {
        let sent = v["requestRef"]
            .as_str()
            .and_then(|id| c.requests.get(&safe_id(id)).copied());
        let answered = parent.and_then(|id| c.chain.get(&id).map(|(_, at)| *at));
        [sent, answered]
            .into_iter()
            .flatten()
            .filter(|time| *time <= end)
            .max()
    });
    let mut r = base(
        "claude",
        safe_id(&format!("claude:{mid}")),
        c.session.clone(),
        model_id(m["model"].as_str()),
        tokens,
        SessionTiming {
            at: end,
            start,
            complete,
        },
    );
    let a = &mut r.attempts[0];
    // The line of an answer's first block says when the block was written
    // and how long it took, so when it began: the first token had come by
    // then. A block of text says no such thing, and nothing is made of a
    // time that is not within the message.
    let mut first = span.and_then(|(_, first)| first);
    if v["apiBlockIndex"].as_u64() == Some(0) {
        let took = v["thinkingDurationMs"]
            .as_u64()
            .or_else(|| v["toolInputStreamMs"].as_u64());
        let estimate = start.zip(took).and_then(|(start, took)| {
            u64::try_from(at.checked_sub(start)?)
                .ok()?
                .checked_sub(took)
        });
        if let Some(estimate) = estimate.filter(|n| *n > 0 && *n <= a.duration_ms) {
            first = Some(estimate);
        }
    }
    a.estimated_first_token_ms = first.filter(|n| *n <= a.duration_ms);
    a.reasoning_effort = v["effort"]
        .as_str()
        .map(str::to_ascii_lowercase)
        .filter(|effort| EFFORTS.contains(&effort.as_str()));
    if complete {
        // A message with a stop reason ended, which the file says of no other.
        a.outcome = "success".into();
    }
    c.message_usage.insert(
        mid.clone(),
        format!(
            "{}:{}:{usage_hash}",
            u8::from(thinking),
            a.tokens.reasoning.filter(|n| *n > 0).unwrap_or(0)
        ),
    );
    c.messages.insert(
        mid.clone(),
        (start.unwrap_or(at), a.tokens.output, complete),
    );
    c.spans.insert(mid.clone(), (end, first));
    if c.messages.len() > 128 {
        if let Some(key) = c
            .messages
            .iter()
            .min_by_key(|(_, v)| v.0)
            .map(|(k, _)| k.clone())
        {
            c.messages.remove(&key);
            c.message_usage.remove(&key);
            c.spans.remove(&key);
        }
    }
    a.response_id = Some(mid);
    Some(r)
}
/// A code such as `rate_limit`: a word or a few in small letters, and
/// nothing that could be text of its own, the name of a host or a key.
fn code(v: &Value) -> Option<String> {
    v.as_str()
        .filter(|s| {
            !s.is_empty() && s.len() <= 32 && s.bytes().all(|b| b.is_ascii_lowercase() || b == b'_')
        })
        .map(str::to_owned)
}
/// An API error Claude Code wrote down in place of an answer: a request that
/// failed. Its id is the digest of the session and the line together. The
/// line names no model, so the request is taken to have asked for the one
/// the answer before it came from; no model answered it. A file with no
/// answer before the line leaves the model unknown.
fn claude_error(v: &Value, c: &Cursor, parent: Option<String>, at: i64) -> Option<Record> {
    let id = safe_id(&format!(
        "claude:error:{}:{}",
        v["sessionId"].as_str()?,
        v["uuid"].as_str()?
    ));
    let start = parent
        .as_ref()
        .and_then(|id| c.chain.get(id).map(|(_, at)| *at));
    let mut r = base(
        "claude",
        id,
        c.session.clone(),
        None,
        Tokens::default(),
        SessionTiming {
            at,
            start,
            complete: false,
        },
    );
    let a = &mut r.attempts[0];
    a.requested_model = answered_before(c, parent).or_else(|| c.model.clone());
    a.outcome = "failed".into();
    a.status = v["apiErrorStatus"]
        .as_u64()
        .and_then(|status| u16::try_from(status).ok())
        .filter(|status| (100..600).contains(status));
    a.error_code = code(&v["error"]);
    // A request turned away with a status that consumed nothing is what the
    // gateway calls an unbilled rejection: the zeros Claude Code writes of
    // its usage are what it consumed, priced as any usage is, at nothing.
    // Of a failure with no status nothing is known.
    if a.status.is_some_and(|status| status >= 400) {
        let usage = &v["message"]["usage"];
        let tokens = has_counters(usage).then(|| parse_tokens(usage, true));
        if let Some(tokens) = tokens.filter(|tokens| !tokens.has_consumption()) {
            a.tokens = tokens;
        }
    }
    Some(r)
}
/// The model of the answer nearest before the line `parent` names in its
/// conversation, as far back as the chain kept of the file goes.
fn answered_before(c: &Cursor, mut parent: Option<String>) -> Option<String> {
    for _ in 0..c.chain.len() {
        let line = parent?;
        if let Some(model) = c.chain_models.get(&line) {
            return Some(model.clone());
        }
        parent = c.chain.get(&line)?.0.clone();
    }
    None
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
