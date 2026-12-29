//! What a Claude Code session file tells of its use: every line of an answer
//! repeats its usage, and an API error stands where an answer would.
use super::{base, files, has_counters, Cursor, Round, SessionTiming, Source};
use crate::{
    storage::{self, Result},
    usage::model::*,
};
use serde_json::Value;
use std::path::{Path, PathBuf};

pub(super) struct Sessions;
impl Source for Sessions {
    fn files(&self, home: &Path) -> Result<Vec<PathBuf>> {
        let mut out = Vec::new();
        files(&home.join("projects"), 0, &mut out)?;
        Ok(out)
    }
    fn read(&mut self, v: &Value, c: &mut Cursor, at: i64) -> Vec<Record> {
        parse(v, c, at).into_iter().collect()
    }
    fn finish(&mut self, round: &mut Round) {
        // Every file that is left has been read by now, and tells of its
        // errors itself; what is left of those whose files are gone is
        // mended from the rest of their sessions.
        if !round.rebuild {
            if let Err(error) = round.store.repair_claude_errors(round.pricing) {
                round.report.failed(&error);
            }
        }
    }
}

/// The efforts a Claude Code session line may name, weakest first.
pub(in crate::usage) const EFFORTS: [&str; 8] = [
    "none", "minimal", "low", "medium", "high", "xhigh", "max", "ultra",
];
fn parse(v: &Value, c: &mut Cursor, at: i64) -> Option<Record> {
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
        return error(v, c, parent, at);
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
/// An API error Claude Code wrote down in place of an answer: a request that
/// failed. Its id is the digest of the session and the line together. The
/// line names no model, so the request is taken to have asked for the one
/// the answer before it came from; no model answered it. A file with no
/// answer before the line leaves the model unknown.
fn error(v: &Value, c: &Cursor, parent: Option<String>, at: i64) -> Option<Record> {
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
/// A code such as `rate_limit`: a word or a few in small letters, and
/// nothing that could be text of its own, the name of a host or a key.
fn code(v: &Value) -> Option<String> {
    v.as_str()
        .filter(|s| {
            !s.is_empty() && s.len() <= 32 && s.bytes().all(|b| b.is_ascii_lowercase() || b == b'_')
        })
        .map(str::to_owned)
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
