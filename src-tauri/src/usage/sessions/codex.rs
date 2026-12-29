//! What a Codex session file tells of its use: counters that run on through
//! the file, and through the session it was forked from.
use super::{
    base, files, has_counters, identity, line, tail, timestamp, Cursor, Scan, SessionTiming, Source,
};
use crate::{
    storage::{self, Result},
    usage::model::*,
};
use serde_json::Value;
use std::{
    collections::BTreeMap,
    fs::File,
    io::BufReader,
    path::{Path, PathBuf},
};

#[derive(Default)]
pub(super) struct Sessions {
    /// The file of each session, by the session's id.
    parents: BTreeMap<String, PathBuf>,
    /// Where the session of each file starts from, by the file's key.
    origins: BTreeMap<String, Origin>,
    /// The counters each session a fork starts from stood at, up to the fork.
    prefixes: BTreeMap<(String, i64), Vec<String>>,
    /// Those of the session the file being read was forked from.
    prefix: Vec<String>,
}
impl Source for Sessions {
    fn files(&self, home: &Path) -> Result<Vec<PathBuf>> {
        kept(home)
    }
    fn linked(&self) -> bool {
        true
    }
    fn locate(&mut self, path: &Path, key: &str, scan: &Scan) -> Result<()> {
        let start = match scan {
            Scan::Settled(seen) if seen.meta_loaded => {
                (seen.session.clone(), seen.parent.clone(), seen.fork_at)
            }
            Scan::Read(_, saved) => origin(path, saved.as_ref().as_ref())?,
            _ => origin(path, None)?,
        };
        if let Some(id) = &start.0 {
            self.parents.insert(id.clone(), path.to_owned());
        }
        self.origins.insert(key.to_owned(), start);
        Ok(())
    }
    fn open(&mut self, key: &str, c: &mut Cursor) -> Result<()> {
        if c.offset == 0 {
            c.meta_loaded = true;
            (c.session, c.parent, c.fork_at) = self.origins.get(key).cloned().unwrap_or_default();
            c.replay = c.parent.is_some();
        }
        self.prefix.clear();
        if !c.replay {
            return Ok(());
        }
        let (Some(parent), Some(at)) = (&c.parent, c.fork_at) else {
            return Err(failure("分叉会话缺少可靠时间"));
        };
        let fork = (parent.clone(), at);
        if !self.prefixes.contains_key(&fork) {
            let path = self
                .parents
                .get(parent)
                .ok_or_else(|| failure("分叉父会话暂不可用"))?;
            self.prefixes.insert(fork.clone(), parent_prefix(path, at)?);
        }
        self.prefix.clone_from(&self.prefixes[&fork]);
        Ok(())
    }
    fn read(&mut self, v: &Value, c: &mut Cursor, at: i64) -> Vec<Record> {
        parse(v, c, at, &self.prefix).into_iter().collect()
    }
}
/// The session files in `home`, those put away among them.
pub(super) fn kept(home: &Path) -> Result<Vec<PathBuf>> {
    let mut out = Vec::new();
    files(&home.join("sessions"), 0, &mut out)?;
    files(&home.join("archived_sessions"), 0, &mut out)?;
    Ok(out)
}
/// A Codex session's id, the session it was forked from, and when.
type Origin = (Option<String>, Option<String>, Option<i64>);
/// Where the session of a Codex file starts from: as its cursor has it where
/// the file only grew, or else as the file begins.
fn origin(path: &Path, saved: Option<&Cursor>) -> Result<Origin> {
    let mut file = File::open(path).map_err(storage::io_error)?;
    let id = identity(&file)?;
    let size = file.metadata().map_err(storage::io_error)?.len();
    if let Some(c) = saved.filter(|c| c.meta_loaded && c.identity == id && size >= c.offset) {
        if tail(&mut file, c.offset)? == c.tail {
            return Ok((c.session.clone(), c.parent.clone(), c.fork_at));
        }
    }
    meta(path)
}
fn meta(path: &Path) -> Result<Origin> {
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
fn parse(v: &Value, c: &mut Cursor, at: i64, prefix: &[String]) -> Option<Record> {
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
