use crate::errors::code;
use crate::storage::{AppError, Result};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::str::FromStr;

use super::tool_use::ToolTally;
pub use super::tool_use::{Evidence, ToolUse};

fn one() -> String {
    "1".into()
}
pub use crate::storage::now_ms as now;
pub fn failure(message: &str) -> AppError {
    AppError::new(code::USAGE, message)
}
/// What a statement that failed comes to. A fault of the database as a whole,
/// busy or out of space, carries a code of its own: another try may do. What
/// is wrong with the values written, or with the row they met, is wrong every
/// time; a function of ours that fails on them is told as a plain SQL error.
pub(super) fn database(error: rusqlite::Error, message: &str) -> AppError {
    use rusqlite::ErrorCode::{ConstraintViolation, TooBig, TypeMismatch, Unknown};
    match error.sqlite_error_code() {
        None | Some(ConstraintViolation | TooBig | TypeMismatch | Unknown) => failure(message),
        Some(_) => AppError::new(code::STORE, message),
    }
}
/// Whether the database as a whole failed, not what was written alone.
pub(super) fn database_failed(error: &AppError) -> bool {
    error.code == code::STORE
}
/// How long a service is left alone where it did not say for how long.
const WAIT: i64 = 60_000;
/// The longest a service is left alone, whatever it said.
const LONGEST: i64 = 3_600_000;
/// Until when a service that answered 429 is left alone: for as long as it
/// asked, in seconds or as a date, a minute where it did not say, and no
/// longer than an hour.
pub(crate) fn limited_until(headers: &reqwest::header::HeaderMap) -> i64 {
    limited_until_with(headers, WAIT, Some(LONGEST))
}
pub(super) fn limited_until_with(
    headers: &reqwest::header::HeaderMap,
    default_ms: i64,
    max_ms: Option<i64>,
) -> i64 {
    let asked = now();
    let wait = headers
        .get(reqwest::header::RETRY_AFTER)
        .and_then(|value| value.to_str().ok())
        .map(str::trim)
        .and_then(|value| {
            value
                .parse::<i64>()
                .ok()
                .map(|seconds| seconds.saturating_mul(1000))
                .or_else(|| {
                    let at = httpdate::parse_http_date(value).ok()?;
                    let at = at.duration_since(std::time::UNIX_EPOCH).ok()?.as_millis();
                    Some(i64::try_from(at).ok()?.saturating_sub(asked))
                })
        })
        .unwrap_or(default_ms);
    let clamped = match max_ms {
        Some(limit) => wait.clamp(1000, limit),
        None => wait.max(1000),
    };
    asked.saturating_add(clamped)
}
pub(super) fn raw_file_identity(meta: &std::fs::Metadata) -> String {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        format!("{}:{}", meta.dev(), meta.ino())
    }
    #[cfg(not(unix))]
    {
        format!("{:?}", meta.created().ok())
    }
}
pub(super) fn file_modified(meta: &std::fs::Metadata) -> Option<String> {
    let modified = meta.modified().ok()?;
    let d = modified.duration_since(std::time::UNIX_EPOCH).ok()?;
    Some(format!("{}:{}", d.as_secs(), d.subsec_nanos()))
}
pub(super) fn file_settled(meta: &std::fs::Metadata) -> bool {
    meta.modified()
        .ok()
        .and_then(|m| std::time::SystemTime::now().duration_since(m).ok())
        .is_some_and(|age| age >= std::time::Duration::from_secs(2))
}
pub(super) fn tail_digest(file: &mut std::fs::File, offset: u64) -> Result<String> {
    use std::io::{Read, Seek, SeekFrom};
    let start = offset.saturating_sub(4096);
    file.seek(SeekFrom::Start(start))
        .map_err(crate::storage::io_error)?;
    let mut bytes = vec![0; (offset - start) as usize];
    file.read_exact(&mut bytes)
        .map_err(crate::storage::io_error)?;
    Ok(crate::storage::digest(&bytes))
}
pub fn decimal(value: &str) -> Option<Decimal> {
    Decimal::from_str(value)
        .ok()
        .filter(|v| *v >= Decimal::ZERO)
}
pub fn safe_id(value: &str) -> String {
    crate::storage::digest(value.as_bytes())
}
pub fn model_id(value: Option<&str>) -> Option<String> {
    value.and_then(crate::events::safe_model)
}

/// Fresh input excludes cache reads/writes. None means unreported, never zero.
#[derive(Clone, Default, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Tokens {
    #[serde(default)]
    pub inclusive_input: Option<u64>,
    pub input: Option<u64>,
    pub output: Option<u64>,
    /// Reported subset of output, never added to total consumption.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning: Option<u64>,
    pub cache_read: Option<u64>,
    pub cache_write: Option<u64>,
    pub cache_write_5m: Option<u64>,
    pub cache_write_1h: Option<u64>,
    pub image_input: Option<u64>,
    /// Reported subset of cache_read, separate from fresh image input.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image_cache_read: Option<u64>,
    pub image_output: Option<u64>,
    pub audio_input: Option<u64>,
    pub audio_output: Option<u64>,
}
impl Tokens {
    pub(crate) fn has_consumption(&self) -> bool {
        [
            self.inclusive_input,
            self.input,
            self.output,
            self.reasoning,
            self.cache_read,
            self.cache_write,
            self.cache_write_5m,
            self.cache_write_1h,
            self.image_input,
            self.image_cache_read,
            self.image_output,
            self.audio_input,
            self.audio_output,
        ]
        .into_iter()
        .flatten()
        .any(|value| value > 0)
    }
    pub fn total(&self) -> Option<u64> {
        [self.input, self.output, self.cache_read, self.cache_write]
            .into_iter()
            .flatten()
            .reduce(u64::saturating_add)
    }
    pub fn merge(&mut self, other: &Self) {
        macro_rules! merge { ($($f:ident),*) => {$(if other.$f.is_some() { self.$f=other.$f; })*}; }
        merge!(
            inclusive_input,
            input,
            output,
            reasoning,
            cache_read,
            cache_write,
            cache_write_5m,
            cache_write_1h,
            image_input,
            image_cache_read,
            image_output,
            audio_input,
            audio_output
        );
    }
    pub fn fill_missing(&mut self, other: &Self) -> Vec<String> {
        let mut fields = Vec::new();
        macro_rules! fill { ($($f:ident),*) => {$(if self.$f.is_none() && other.$f.is_some() { self.$f=other.$f; fields.push(stringify!($f).to_owned()); })*}; }
        fill!(
            inclusive_input,
            input,
            output,
            reasoning,
            cache_read,
            cache_write,
            cache_write_5m,
            cache_write_1h,
            image_input,
            image_cache_read,
            image_output,
            audio_input,
            audio_output
        );
        fields
    }
    pub fn cache_sample(&self) -> Option<(u64, u64)> {
        let read = self.cache_read?;
        let input = self.inclusive_input.or_else(|| {
            Some(
                self.input?
                    .saturating_add(read)
                    .saturating_add(self.cache_write?),
            )
        })?;
        (read <= input).then_some((read, input))
    }
    pub fn add(&mut self, other: &Self) {
        macro_rules! add { ($($f:ident),*) => {$(self.$f=match(self.$f,other.$f){(None,None)=>None,(a,b)=>Some(a.unwrap_or(0).saturating_add(b.unwrap_or(0)))};)*}; }
        add!(
            inclusive_input,
            input,
            output,
            reasoning,
            cache_read,
            cache_write,
            cache_write_5m,
            cache_write_1h,
            image_input,
            image_cache_read,
            image_output,
            audio_input,
            audio_output
        );
    }
    pub fn delta(&self, old: &Self) -> Self {
        let mut next = self.clone();
        macro_rules! delta { ($($f:ident),*) => {$(next.$f=self.$f.map(|v|v.saturating_sub(old.$f.unwrap_or(0)));)*}; }
        delta!(
            inclusive_input,
            input,
            output,
            reasoning,
            cache_read,
            cache_write,
            cache_write_5m,
            cache_write_1h,
            image_input,
            image_cache_read,
            image_output,
            audio_input,
            audio_output
        );
        next
    }
}
fn count(v: &Value, names: &[&str]) -> Option<u64> {
    names
        .iter()
        .find_map(|n| v.get(n)?.as_u64())
        .filter(|v| *v <= 1_000_000_000_000)
}

/// Adapted from CC Switch's OpenAI-inclusive / Anthropic-exclusive cache rules.
pub fn parse_tokens(usage: &Value, claude: bool) -> Tokens {
    parse_usage(usage, claude, None).0
}

fn parse_usage(
    usage: &Value,
    claude: bool,
    previous_raw: Option<u64>,
) -> (Tokens, bool, Vec<String>) {
    let details = usage
        .get("input_tokens_details")
        .or_else(|| usage.get("prompt_tokens_details"))
        .unwrap_or(&Value::Null);
    let cache = count(
        usage,
        &[
            "cache_read_input_tokens",
            "cached_input_tokens",
            "prompt_cache_hit_tokens",
            "cached_tokens",
        ],
    )
    .or_else(|| count(details, &["cached_tokens"]));
    let reported_write = count(
        usage,
        &["cache_creation_input_tokens", "cache_creation_tokens"],
    )
    .or_else(|| count(details, &["cache_write_tokens"]));
    let raw = count(usage, &["input_tokens", "prompt_tokens"]);
    let create = &usage["cache_creation"];
    let short = count(create, &["ephemeral_5m_input_tokens"]);
    let long = count(create, &["ephemeral_1h_input_tokens"]);
    let subtotal = short
        .or(long)
        .map(|_| short.unwrap_or(0) + long.unwrap_or(0));
    let write = reported_write.or(subtotal);
    let mut reasons = Vec::new();
    if reported_write
        .zip(subtotal)
        .is_some_and(|(total, parts)| total < parts)
    {
        reasons.push("cache_write_total_below_ttl_details".into());
    }
    if let (Some(hit), Some(miss), Some(prompt)) = (
        count(usage, &["prompt_cache_hit_tokens"]),
        count(usage, &["prompt_cache_miss_tokens"]),
        count(usage, &["prompt_tokens"]),
    ) {
        if hit.checked_add(miss) != Some(prompt) {
            reasons.push("prompt_cache_total_mismatch".into());
        }
    }
    let anthropic_cache = usage.get("cache_read_input_tokens").is_some()
        || usage.get("cache_creation_input_tokens").is_some()
        || usage.get("cache_creation").is_some();
    let exclusive = claude
        || (anthropic_cache
            && raw
                .or(previous_raw)
                .is_some_and(|n| n < cache.unwrap_or(0) + write.unwrap_or(0)));
    let output_details = usage
        .get("output_tokens_details")
        .or_else(|| usage.get("completion_tokens_details"))
        .unwrap_or(&Value::Null);
    let output = count(usage, &["output_tokens", "completion_tokens"]);
    let reasoning = count(usage, &["reasoning_tokens", "thinking_tokens"])
        .or_else(|| count(output_details, &["reasoning_tokens", "thinking_tokens"]));
    let image_cache_read = details
        .get("cached_tokens_details")
        .and_then(|cached| count(cached, &["image_tokens"]))
        .or_else(|| count(details, &["cached_image_tokens"]));
    if reasoning
        .zip(output)
        .is_some_and(|(reasoning, output)| reasoning > output)
    {
        reasons.push("reasoning_exceeds_output".into());
    }
    (
        Tokens {
            inclusive_input: (!exclusive).then_some(raw).flatten(),
            input: raw.map(|v| {
                if exclusive {
                    v
                } else {
                    v.saturating_sub(cache.unwrap_or(0))
                        .saturating_sub(write.unwrap_or(0))
                }
            }),
            output,
            reasoning,
            cache_read: cache,
            cache_write: write,
            cache_write_5m: short,
            cache_write_1h: long,
            image_input: count(details, &["image_tokens"]).map(|n| {
                if exclusive {
                    n
                } else {
                    n.saturating_sub(image_cache_read.unwrap_or(0))
                }
            }),
            image_cache_read,
            image_output: count(output_details, &["image_tokens"]),
            audio_input: count(details, &["audio_tokens"]),
            audio_output: count(output_details, &["audio_tokens"]),
        },
        exclusive,
        reasons,
    )
}

#[derive(Clone, Default, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Meter {
    pub tokens: Tokens,
    #[serde(skip)]
    pub inclusive_input: Option<u64>,
    #[serde(skip)]
    pub ended_early: bool,
    #[serde(skip)]
    pub(crate) anthropic: Option<bool>,
    pub response_id: Option<String>,
    pub model: Option<String>,
    pub service_tier: Option<String>,
    pub first_token_ms: Option<u64>,
    /// Non-empty text, reasoning or tool arguments were observed. Replay and
    /// ownership boundaries use this; the first-token metric starts earlier.
    #[serde(skip)]
    pub(crate) content_seen: bool,
    pub parse_incomplete: bool,
    pub compaction_kind: Option<String>,
    pub requested_speed: Option<String>,
    /// The reasoning effort the request is sent to the provider at.
    pub requested_effort: Option<String>,
    pub response_speed: Option<String>,
    pub raw_input_tokens: Option<u64>,
    pub input_basis: Option<String>,
    pub output_reported: Option<bool>,
    pub parse_reasons: Vec<String>,
    #[serde(skip)]
    pub(crate) reported_cache_write: Option<u64>,
    #[serde(skip)]
    pub(crate) thinking_seen: bool,
    /// Whether the response held what its provider charges a tool request
    /// for, where the gateway looked: `None` where it did not.
    #[serde(skip)]
    pub(crate) billable: Option<bool>,
    /// What the response counts of the tools its provider ran itself.
    #[serde(skip)]
    pub(crate) tools: ToolTally,
}

pub(crate) fn has_thinking_block(v: &Value) -> bool {
    let block_is_thinking = |b: &Value| {
        matches!(
            b.get("type").and_then(Value::as_str),
            Some("thinking" | "redacted_thinking")
        )
    };
    block_is_thinking(&v["content_block"])
        || matches!(
            v["delta"]["type"].as_str(),
            Some("thinking_delta" | "signature_delta")
        )
        || v["delta"]["thinking"]
            .as_str()
            .is_some_and(|s| !s.is_empty())
        || v["content"]
            .as_array()
            .is_some_and(|arr| arr.iter().any(block_is_thinking))
        || v["message"]["content"]
            .as_array()
            .is_some_and(|arr| arr.iter().any(block_is_thinking))
}

pub fn speed(value: &Value) -> Option<String> {
    value
        .as_str()
        .filter(|s| matches!(*s, "fast" | "standard"))
        .map(str::to_owned)
}
/// Only protocol envelopes can supply response identity; output/tool IDs cannot.
pub fn response_id(value: &Value) -> Option<&str> {
    let mut envelopes = vec![value];
    let mut cursor = 0;
    let mut found = None;
    while cursor < envelopes.len() && cursor < 16 {
        let node = envelopes[cursor];
        cursor += 1;
        let kind = node.get("type").and_then(Value::as_str).unwrap_or("");
        let object = node.get("object").and_then(Value::as_str).unwrap_or("");
        let explicit = node
            .get("response_id")
            .or_else(|| node.get("responseId"))
            .and_then(Value::as_str);
        let id = explicit.or_else(|| {
            (kind.is_empty()
                || kind == "message"
                || matches!(
                    object,
                    "response"
                        | "response.compaction"
                        | "chat.completion"
                        | "chat.completion.chunk"
                ))
            .then(|| node.get("id").and_then(Value::as_str))
            .flatten()
        });
        if let Some(id) =
            id.filter(|id| !id.is_empty() && id.len() <= 256 && !id.chars().any(char::is_control))
        {
            found = Some(id);
        }
        for key in ["response", "message", "data", "result"] {
            if let Some(inner) = node.get(key).filter(|v| v.is_object()) {
                envelopes.push(inner);
            }
        }
    }
    found
}
impl Meter {
    pub fn observe(&mut self, outer: &Value, elapsed: u64) {
        if let Some(id) = response_id(outer).map(safe_id) {
            if self.response_id.as_ref().is_some_and(|old| *old != id) {
                *self = Self {
                    anthropic: self.anthropic,
                    requested_speed: self.requested_speed.clone(),
                    requested_effort: self.requested_effort.clone(),
                    ..Self::default()
                };
            }
        }
        let event = outer["type"].as_str().unwrap_or("");
        let terminal = matches!(
            event,
            "response.completed" | "response.done" | "message_stop"
        );
        let mut envelopes = vec![outer];
        let mut cursor = 0;
        while cursor < envelopes.len() && cursor < 16 {
            let v = envelopes[cursor];
            cursor += 1;
            self.thinking_seen |= has_thinking_block(v);
            if event.starts_with("message_") || v["type"] == "message" {
                self.anthropic = Some(true);
            } else if event.starts_with("response.")
                || v["object"] == "response"
                || v["object"]
                    .as_str()
                    .is_some_and(|v| v.starts_with("chat.completion"))
                || v.get("choices").is_some()
            {
                self.anthropic = Some(false);
            }
            let claude = self.anthropic.unwrap_or_else(|| {
                v["usage"].get("prompt_tokens").is_none()
                    && (v["usage"].get("cache_creation_input_tokens").is_some()
                        || v["usage"].get("cache_read_input_tokens").is_some())
            });
            if let Some(u) = v.get("usage").filter(|u| u.is_object()).or_else(|| {
                matches!(
                    event,
                    "usage" | "usage.updated" | "response.usage" | "response.usage.updated"
                )
                .then_some(v)
            }) {
                let (mut parsed, exclusive, reasons) =
                    parse_usage(u, claude, self.raw_input_tokens);
                for reason in reasons {
                    if !self.parse_reasons.contains(&reason) {
                        self.parse_reasons.push(reason);
                    }
                }
                self.parse_incomplete |= !self.parse_reasons.is_empty();
                let raw = count(u, &["input_tokens", "prompt_tokens"]);
                let reported_write =
                    count(u, &["cache_creation_input_tokens", "cache_creation_tokens"])
                        .or_else(|| count(&u["input_tokens_details"], &["cache_write_tokens"]))
                        .or_else(|| count(&u["prompt_tokens_details"], &["cache_write_tokens"]));
                if reported_write.is_some_and(|n| n > 0) || self.reported_cache_write.is_none() {
                    self.reported_cache_write = reported_write;
                }
                let zero_input_placeholder =
                    raw == Some(0) && self.raw_input_tokens.is_some_and(|v| v > 0);
                if !zero_input_placeholder && raw.is_some() {
                    self.raw_input_tokens = raw;
                }
                // A later relay cache event can establish an exclusive input
                // basis. Keep that basis for the rest of this response.
                let exclusive = exclusive || self.input_basis.as_deref() == Some("exclusive");
                self.input_basis = Some(if exclusive { "exclusive" } else { "inclusive" }.into());
                self.inclusive_input = (!exclusive).then_some(self.raw_input_tokens).flatten();
                if exclusive {
                    parsed.inclusive_input = None;
                    self.tokens.inclusive_input = None;
                }
                if zero_input_placeholder {
                    parsed.input = None;
                    parsed.inclusive_input = None;
                }
                // All usage envelopes are cumulative within this response.
                // Preserve reported positives against subsequent placeholder zeroes.
                macro_rules! preserve { ($($field:ident),*) => {$(
                    if parsed.$field == Some(0) && self.tokens.$field.is_some_and(|v| v > 0) { parsed.$field = None; }
                )*}; }
                preserve!(
                    inclusive_input,
                    input,
                    output,
                    reasoning,
                    cache_read,
                    cache_write,
                    cache_write_5m,
                    cache_write_1h,
                    image_input,
                    image_cache_read,
                    image_output,
                    audio_input,
                    audio_output
                );
                if parsed.output.is_some() {
                    self.output_reported = Some(
                        self.output_reported == Some(true)
                            || event != "message_start"
                            || parsed.output != Some(0),
                    );
                }
                if let Some(speed) = speed(&u["speed"]) {
                    self.response_speed = Some(speed);
                }
                self.tokens.merge(&parsed);
                if self.thinking_seen && self.tokens.reasoning == Some(0) {
                    self.tokens.reasoning = None;
                }
                if self.tokens.cache_write_5m.is_some() || self.tokens.cache_write_1h.is_some() {
                    let parts = self
                        .tokens
                        .cache_write_5m
                        .unwrap_or(0)
                        .saturating_add(self.tokens.cache_write_1h.unwrap_or(0));
                    if self.reported_cache_write.is_some_and(|n| n < parts) {
                        self.parse_incomplete = true;
                        if !self
                            .parse_reasons
                            .iter()
                            .any(|r| r == "cache_write_total_below_ttl_details")
                        {
                            self.parse_reasons
                                .push("cache_write_total_below_ttl_details".into());
                        }
                    }
                    self.tokens.cache_write = self.reported_cache_write.or(Some(parts));
                }
                // Some providers report cache details after the inclusive input
                // counter. Normalize against that same counter after merging.
                if !exclusive {
                    if let Some(raw) = self.inclusive_input {
                        self.tokens.input = Some(
                            raw.saturating_sub(self.tokens.cache_read.unwrap_or(0))
                                .saturating_sub(self.tokens.cache_write.unwrap_or(0)),
                        );
                    }
                } else if self.raw_input_tokens.is_some() {
                    self.tokens.input = self.raw_input_tokens;
                }
            }
            if let Some(u) = v.get("usageMetadata").filter(|u| u.is_object()) {
                let input = count(u, &["promptTokenCount"]);
                let cache = count(u, &["cachedContentTokenCount"]);
                let answer = count(u, &["candidatesTokenCount"]);
                let thoughts = count(u, &["thoughtsTokenCount"]);
                let parsed = Tokens {
                    inclusive_input: input,
                    input: input.map(|n| n.saturating_sub(cache.unwrap_or(0))),
                    cache_read: cache,
                    output: answer.map(|n| n.saturating_add(thoughts.unwrap_or(0))),
                    reasoning: thoughts,
                    ..Default::default()
                };
                self.raw_input_tokens = input.or(self.raw_input_tokens);
                self.inclusive_input = input.or(self.inclusive_input);
                self.input_basis = Some("inclusive".into());
                self.output_reported = answer.map(|_| true).or(self.output_reported);
                self.tokens.merge(&parsed);
                if self.thinking_seen && self.tokens.reasoning == Some(0) {
                    self.tokens.reasoning = None;
                }
                if cache.zip(input).is_some_and(|(c, i)| c > i) {
                    self.parse_incomplete = true;
                }
            }
            if let Some(model) =
                model_id(v["model"].as_str().or_else(|| v["modelVersion"].as_str()))
            {
                self.model = Some(model);
            }
            if let Some(tier) = v["service_tier"].as_str().filter(|s| {
                matches!(
                    *s,
                    "default" | "flex" | "priority" | "standard" | "batch" | "ultrafast"
                )
            }) {
                self.service_tier = Some(tier.into());
            }
            self.tools.observe(v, cursor == 1);
            if v.get("output")
                .and_then(Value::as_array)
                .is_some_and(|items| {
                    items.iter().any(|i| {
                        matches!(
                            i["type"].as_str(),
                            Some("compaction" | "context_compaction")
                        )
                    })
                })
                || matches!(
                    v["item"]["type"].as_str(),
                    Some("compaction" | "context_compaction")
                )
            {
                self.compaction_kind = Some("server".into());
            }
            for key in ["response", "message", "data", "result"] {
                if let Some(inner) = v.get(key).filter(|v| v.is_object()) {
                    envelopes.push(inner);
                }
            }
        }
        if terminal && self.tokens.output.is_some() {
            self.output_reported = Some(true);
        }
        if self.thinking_seen && self.tokens.reasoning == Some(0) {
            self.tokens.reasoning = None;
        }
        if let Some(id) = response_id(outer) {
            self.response_id = Some(safe_id(id));
        }
        let nonempty = |v: &Value| v.as_str().is_some_and(|s| !s.is_empty());
        let generated = (outer
            .get("candidates")
            .and_then(Value::as_array)
            .is_some_and(|candidates| {
                candidates.iter().any(|c| {
                    c.pointer("/content/parts")
                        .and_then(Value::as_array)
                        .is_some_and(|parts| {
                            parts
                                .iter()
                                .any(|p| nonempty(&p["text"]) || p.get("functionCall").is_some())
                        })
                })
            })
            || match event {
                "response.output_text.delta"
                | "response.reasoning_text.delta"
                | "response.reasoning_summary_text.delta"
                | "response.function_call_arguments.delta" => nonempty(&outer["delta"]),
                "content_block_delta" => ["text", "thinking", "partial_json"]
                    .iter()
                    .any(|key| nonempty(&outer["delta"][key])),
                "error" | "response.failed" => false,
                _ => outer["choices"].as_array().is_some_and(|choices| {
                    choices.iter().any(|choice| {
                        let delta = &choice["delta"];
                        ["content", "reasoning_content", "reasoning"]
                            .iter()
                            .any(|key| nonempty(&delta[key]))
                            || nonempty(&delta["function_call"]["arguments"])
                            || delta["tool_calls"].as_array().is_some_and(|tools| {
                                tools
                                    .iter()
                                    .any(|tool| nonempty(&tool["function"]["arguments"]))
                            })
                    })
                }),
            })
            && outer.get("error").is_none_or(Value::is_null);
        if generated {
            self.content_seen = true;
        }
        // The model has started producing output once it opens a content block,
        // an output item or a tool call, even when omitted reasoning streams no
        // text. Envelopes, roles, heartbeats and errors still do not count.
        let started = generated
            || (outer.get("error").is_none_or(Value::is_null)
                && (matches!(
                    event,
                    "content_block_start"
                        | "response.output_item.added"
                        | "response.content_part.added"
                        | "response.reasoning_summary_part.added"
                ) || (event == "response.custom_tool_call_input.delta"
                    && nonempty(&outer["delta"]))
                    || (event == "content_block_delta"
                        && (nonempty(&outer["delta"]["signature"])
                            || outer["delta"]["citation"].is_object()))
                    || outer["choices"].as_array().is_some_and(|choices| {
                        choices.iter().any(|choice| {
                            let delta = &choice["delta"];
                            delta["reasoning_details"]
                                .as_array()
                                .is_some_and(|details| !details.is_empty())
                                || nonempty(&delta["function_call"]["name"])
                                || delta["tool_calls"].as_array().is_some_and(|tools| {
                                    tools.iter().any(|tool| {
                                        nonempty(&tool["id"]) || nonempty(&tool["function"]["name"])
                                    })
                                })
                        })
                    })));
        if started && self.first_token_ms.is_none() {
            self.first_token_ms = Some(elapsed);
        }
    }
    /// What the response counted of the tools its provider ran itself, read
    /// as far as it was: partial when it ended early or could not be read
    /// whole.
    pub fn tool_use(&self) -> ToolUse {
        self.tools
            .tool_use(self.parse_incomplete || self.ended_early)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PriceSnapshot {
    pub version: String,
    pub source: String,
    pub model: String,
    pub multiplier: String,
    pub rates: std::collections::BTreeMap<String, String>,
    pub cost: String,
    #[serde(default)]
    pub basis: Option<Value>,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Operation {
    #[default]
    Model,
    WebSearch,
    Compaction,
    /// A page a provider reads for the client through an endpoint of its own.
    WebFetch,
    /// Images a provider's image model makes or edits through an endpoint
    /// of its own, priced by that model's tokens.
    ImageGeneration,
    /// Text a provider's embedding model turns into vectors, priced by
    /// that model's tokens.
    Embedding,
    /// Text a provider reads out of a document or image, charged by the page.
    Ocr,
    /// Speech a provider writes down, charged by the length of the audio.
    Asr,
    /// Text a provider speaks, charged by the characters spoken.
    Tts,
    /// A document a provider parses into text, charged by the page.
    DocumentParse,
}
impl Operation {
    /// Every operation, in the order of the codes the usage database keeps
    /// them as.
    pub const ALL: [Self; 10] = [
        Self::Model,
        Self::Compaction,
        Self::WebSearch,
        Self::WebFetch,
        Self::ImageGeneration,
        Self::Embedding,
        Self::Ocr,
        Self::Asr,
        Self::Tts,
        Self::DocumentParse,
    ];
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Model => "model",
            Self::WebSearch => "web_search",
            Self::Compaction => "compaction",
            Self::WebFetch => "web_fetch",
            Self::ImageGeneration => "image_generation",
            Self::Embedding => "embedding",
            Self::Ocr => "ocr",
            Self::Asr => "asr",
            Self::Tts => "tts",
            Self::DocumentParse => "document_parse",
        }
    }
    /// The code the usage database keeps the operation as. A code, once
    /// given, is never given to another operation.
    pub fn code(self) -> i64 {
        match self {
            Self::Model => 0,
            Self::Compaction => 1,
            Self::WebSearch => 2,
            Self::WebFetch => 3,
            Self::ImageGeneration => 4,
            Self::Embedding => 5,
            Self::Ocr => 6,
            Self::Asr => 7,
            Self::Tts => 8,
            Self::DocumentParse => 9,
        }
    }
    pub fn from_code(code: i64) -> Option<Self> {
        Self::ALL.into_iter().find(|op| op.code() == code)
    }
    /// A request of a tool a provider runs beside its models: it names no
    /// model, uses no tokens and is charged by what it serves (a request, a
    /// page, a length of audio), not by a model's prices.
    pub fn tool(self) -> bool {
        matches!(
            self,
            Self::WebSearch
                | Self::WebFetch
                | Self::Ocr
                | Self::Asr
                | Self::Tts
                | Self::DocumentParse
        )
    }
    /// An SQL expression that names the operation of the code `code` holds,
    /// as `as_str` does. Where `compaction` is given, a request it flags is
    /// one of compaction unless its code names an operation of its own.
    pub(crate) fn sql_name(code: &str, compaction: Option<&str>) -> String {
        match compaction {
            None => {
                let arms: String = Self::ALL[1..]
                    .iter()
                    .map(|op| format!(" WHEN {} THEN '{}'", op.code(), op.as_str()))
                    .collect();
                format!("CASE {code}{arms} ELSE 'model' END")
            }
            Some(flag) => {
                let arms: String = Self::ALL[2..]
                    .iter()
                    .map(|op| format!(" WHEN {code}={} THEN '{}'", op.code(), op.as_str()))
                    .collect();
                format!(
                    "CASE{arms} WHEN {code}={} OR {flag}<>0 THEN 'compaction' ELSE 'model' END",
                    Self::Compaction.code()
                )
            }
        }
    }
    /// The names of the operations of tools, as an SQL list.
    pub(crate) fn sql_tools() -> String {
        Self::ALL
            .iter()
            .filter(|op| op.tool())
            .map(|op| format!("'{}'", op.as_str()))
            .collect::<Vec<_>>()
            .join(",")
    }
    /// What a request of this operation of `client`'s is charged by, where
    /// it is a tool's: DeepSeek lists its search and its fetch at 0.75
    /// dollars a thousand, and a Codex search is taken at a cent. DeepSeek
    /// charges a page it read (OCR) or parsed at 0.225 dollars a thousand,
    /// an hour of speech written down at 0.058 and ten thousand characters
    /// spoken at 0.225, the last two at their prices for a limited time.
    pub fn rate(self, client: &str) -> Option<ToolRate> {
        let rate = |version, unit, price, per| {
            Some(ToolRate {
                version,
                unit,
                price,
                per,
            })
        };
        match (client, self) {
            ("dsh", Self::WebSearch) => rate("web-search-v1", ToolUnit::Request, "0.00075", 1),
            ("dsh", Self::WebFetch) => rate("web-fetch-v1", ToolUnit::Request, "0.00075", 1),
            (_, Self::WebSearch) => rate("web-search-v1", ToolUnit::Request, "0.01", 1),
            ("dsh", Self::Ocr) => rate("ocr-v1", ToolUnit::Page, "0.225", 1000),
            ("dsh", Self::DocumentParse) => {
                rate("document-parse-v1", ToolUnit::Page, "0.225", 1000)
            }
            ("dsh", Self::Asr) => rate("asr-v1", ToolUnit::Second, "0.058", 3600),
            ("dsh", Self::Tts) => rate("tts-v1", ToolUnit::Character, "0.225", 10_000),
            _ => None,
        }
    }
    /// What one request of this operation costs in US dollars where `client`'s
    /// providers charge by the request.
    #[cfg(test)]
    pub fn request_rate(self, client: &str) -> Option<&'static str> {
        self.rate(client)
            .filter(|rate| rate.unit == ToolUnit::Request)
            .map(|rate| rate.price)
    }
    pub fn for_path(path: &str) -> Self {
        if matches!(
            path.trim_end_matches('/'),
            "/responses/compact" | "/v1/responses/compact"
        ) {
            Self::Compaction
        } else if matches!(
            path.trim_end_matches('/'),
            "/v1/alpha/search" | "/alpha/search"
        ) {
            Self::WebSearch
        } else {
            Self::Model
        }
    }
}
/// What a tool's request is counted in for its price.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToolUnit {
    /// The request itself, where it was served.
    Request,
    /// A page read, as the answer counts them (`page_count`).
    Page,
    /// A second of audio heard, any part of one a whole one (`duration_ms`).
    Second,
    /// A character asked to be spoken, a Chinese one twice.
    Character,
}
impl ToolUnit {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Request => "request",
            Self::Page => "page",
            Self::Second => "second",
            Self::Character => "character",
        }
    }
    /// The rate's name in a price snapshot: its price for `per` units.
    fn key(self, per: u32) -> String {
        match (self, per) {
            (Self::Request, _) => "cost_per_request".into(),
            (Self::Second, 3600) => "cost_per_hour".into(),
            (unit, per) => format!("cost_per_{per}_{}s", unit.as_str()),
        }
    }
}
/// How a tool's request is charged: `price` US dollars for every `per` of
/// its `unit`, under the price snapshot's `version`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ToolRate {
    pub version: &'static str,
    pub unit: ToolUnit,
    pub price: &'static str,
    pub per: u32,
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum EndCause {
    Completed,
    ApplicationError,
    UpstreamIncomplete,
    UpstreamRejected,
    ClientCancelled,
    ClientDisconnected,
    DownstreamWriteTimeout,
    DownstreamTransportError,
    GatewayStopped,
    UpstreamDisconnected,
    ConnectFailed,
    FirstByteTimeout,
    StreamTimeout,
    ParseIncomplete,
    Unsettled,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EndMetadata {
    pub cause: EndCause,
    pub terminal_received: bool,
    pub response_started: bool,
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum RoutingDecision {
    ThreadUnidentified,
    NewThread,
    ExistingThread,
    ModelDetourOwnerPreserved,
    CompactionWindowMismatch,
    CursorPinned,
    NoEligibleReceiver,
    ReceiverCapacityFull,
    BoundaryInFlight,
    CompactionWindowMissing,
    BoundaryNotObserved,
    BoundaryConsumed,
    CompactionHandoff,
    Auxiliary,
    OrdinaryQueue,
    FirstTurnUnconfirmed,
    NewThreadCapacityFull,
    NewThreadModelDenied,
    NewThreadModelCooling,
    NewThreadProviderUnavailable,
    NewThreadQueueWaiting,
    /// A provider set to take compactions served this one.
    CompactionTakeover,
    /// A provider set to take the client's side requests served this one.
    AuxiliaryTakeover,
    /// A provider set to take web searches served this one.
    WebSearchTakeover,
    /// A provider set to take the fetching of web pages served this one.
    WebFetchTakeover,
    #[serde(other)]
    Unknown,
}
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum RoutingInput {
    FirstTurn,
    History,
    ResponseCursor,
    Compaction,
    Warmup,
    MissingInput,
    UnknownStructure,
    #[default]
    #[serde(other)]
    MetadataUnavailable,
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum RoutingRestriction {
    ModelMismatch,
    ModelCooling,
    ProviderUnavailable,
    CapacityFull,
    QueueWaiting,
    #[serde(other)]
    Unknown,
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ThreadIdentity {
    Reliable,
    LegacySession,
    Missing,
    Conflict,
    #[serde(other)]
    Unknown,
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum BoundaryState {
    NotObserved,
    Fresh,
    Claimed,
    Consumed,
    Mismatch,
    #[serde(other)]
    Unknown,
}
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RoutingEvidence {
    pub input: RoutingInput,
    pub has_tool_declarations: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub restriction: Option<RoutingRestriction>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub identity: Option<ThreadIdentity>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub boundary: Option<BoundaryState>,
}
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct TransferMetadata {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub connection: Option<ConnectionEvidence>,
    pub received_at: Option<i64>,
    pub sent_at: i64,
    pub first_byte_at: Option<i64>,
    pub terminal_at: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub terminal_event: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub terminal_status: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub incomplete_reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub upstream_client_request_hash: Option<String>,
    pub ended_at: i64,
    pub upstream_bytes: u64,
    pub downstream_bytes: u64,
    pub terminal_handed_off: bool,
    pub upstream_eof: bool,
    pub upstream_end: Option<String>,
    pub ws_close_code: Option<u16>,
    pub downstream_error: Option<String>,
    pub timeout_phase: Option<String>,
    pub timeout_seconds: Option<u64>,
    pub last_progress_ms: Option<u64>,
    pub client_request_hash: Option<String>,
    pub response_hash: Option<String>,
}
/// Cumulative connection-level counters include HTTP framing and other requests.
/// A successful socket write is not proof that the peer application consumed bytes.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectionEvidence {
    pub id: String,
    pub request_sequence: u64,
    pub read_bytes: u64,
    pub socket_written_bytes: u64,
    pub events: Vec<TransportEvent>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TransportEvent {
    pub sequence: u64,
    pub at: i64,
    pub kind: String,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Attempt {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub requested_speed: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub response_speed: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw_input_tokens: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input_basis: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_reported: Option<bool>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub parse_reasons: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transfer: Option<TransferMetadata>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end: Option<EndMetadata>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread_hash: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub upstream_request_hash: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub routing_decision: Option<RoutingDecision>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub routing_evidence: Option<RoutingEvidence>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub routing_outcome: Option<crate::events::RoutingOutcome>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inclusive_input_tokens: Option<u64>,
    /// Whether the response to a tool request held what its provider charges
    /// for: the results of a search, the text of a fetched page. `None` where
    /// the request is charged whatever it holds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub billable: Option<bool>,
    /// What the response counted of the tools its provider ran itself, and
    /// what the provider says it cost, where it counted anything.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_use: Option<ToolUse>,
    /// The attempt went to an account of a subscription, which charges by
    /// the period and not the request: its cost is kept at nothing.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub subscription: bool,
    #[serde(default)]
    pub compaction_kind: Option<String>,
    #[serde(default)]
    pub usage_status: String,
    #[serde(default)]
    pub availability: std::collections::BTreeMap<String, String>,
    #[serde(default)]
    pub usage_sources: std::collections::BTreeMap<String, String>,
    #[serde(default)]
    pub pricing_basis: Option<String>,
    #[serde(default)]
    pub mapping_revision: Option<String>,
    #[serde(default = "one_attempt")]
    pub repeat_count: u64,
    #[serde(default)]
    pub compacted_unpriced: Option<u64>,
    #[serde(default)]
    pub operation: Operation,
    #[serde(default = "one")]
    pub cost_multiplier: String,
    pub id: String,
    pub provider: Option<String>,
    pub requested_model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub upstream_model: Option<String>,
    pub response_model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_display_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning_effort: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub api_provider: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub generation_ms: Option<u64>,
    /// A duration inferred where none was reported; it enters no total.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub estimated_duration_ms: Option<u64>,
    /// A first token inferred where none was measured; it enters no total.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub estimated_first_token_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error_code: Option<String>,
    pub pricing_model: Option<String>,
    pub response_id: Option<String>,
    pub status: Option<u16>,
    pub outcome: String,
    pub started_at: i64,
    pub duration_ms: u64,
    pub first_token_ms: Option<u64>,
    pub stream: bool,
    pub transport: String,
    pub tokens: Tokens,
    pub service_tier: Option<String>,
    pub price: Option<PriceSnapshot>,
}
fn one_attempt() -> u64 {
    1
}
impl Attempt {
    pub fn measured_duration_ms(&self) -> Option<u64> {
        let known = self.availability.get("duration").map_or_else(
            || {
                !self
                    .parse_reasons
                    .iter()
                    .any(|r| r == "attempt_time_unreported")
            },
            |s| s == "reported",
        );
        known.then_some(self.duration_ms)
    }
    pub fn measured_generation_ms(&self) -> Option<u64> {
        if self.transport == "local_api" {
            return self.generation_ms.filter(|n| *n > 50);
        }
        self.generation_ms
            .or_else(|| {
                self.measured_duration_ms()?
                    .checked_sub(self.first_token_ms?)
            })
            .filter(|n| *n > 0)
    }
    pub fn annotate_availability(&mut self, source: &str) {
        if self.tokens.inclusive_input.is_none() {
            self.tokens.inclusive_input = self.inclusive_input_tokens;
        }
        let missing = match self.usage_status.as_str() {
            "parse_incomplete" => "parse_incomplete",
            "ended_early" => "ended_early",
            "" => "historical_missing",
            _ => "upstream_unreported",
        };
        for (key, value) in [
            ("input", self.tokens.input),
            ("output", self.tokens.output),
            ("reasoning", self.tokens.reasoning),
            ("cache_read", self.tokens.cache_read),
            ("cache_write", self.tokens.cache_write),
        ] {
            let status = if self.usage_sources.contains_key(key) {
                "session_supplemented"
            } else if value.is_some() {
                "reported"
            } else {
                missing
            };
            self.availability.insert(key.into(), status.into());
        }
        self.availability.insert(
            "first_token".into(),
            if !matches!(source, "proxy" | "antigravity")
                || !self.stream
                || self.operation != Operation::Model
            {
                "not_applicable"
            } else if self.first_token_ms.is_some() {
                "reported"
            } else {
                missing
            }
            .into(),
        );
    }
    pub fn unpriced_count(&self) -> u64 {
        self.compacted_unpriced
            .unwrap_or(u64::from(self.price.is_none()))
    }
    pub fn same_dimensions(&self, other: &Self) -> bool {
        self.provider == other.provider
            && self.operation == other.operation
            && self.requested_model == other.requested_model
            && self.upstream_model == other.upstream_model
            && self.response_model == other.response_model
            && self.pricing_model == other.pricing_model
            && self.mapping_revision == other.mapping_revision
            && self.cost_multiplier == other.cost_multiplier
            && self.service_tier == other.service_tier
            && self.requested_speed == other.requested_speed
            && self.response_speed == other.response_speed
            && self.subscription == other.subscription
            && match (&self.price, &other.price) {
                (None, None) => true,
                (Some(a), Some(b)) => {
                    a.version == b.version
                        && a.source == b.source
                        && a.model == b.model
                        && a.multiplier == b.multiplier
                        && a.rates == b.rates
                        && a.basis == b.basis
                }
                _ => false,
            }
    }
    /// Bound retry metadata independently of the request lifetime. Preserve all
    /// reported consumption; mixed price/provider dimensions remain explicitly unknown.
    pub fn compact(&mut self, next: Self) {
        let same = self.same_dimensions(&next);
        let unpriced = self.unpriced_count().saturating_add(next.unpriced_count());
        let cost = self
            .price
            .as_ref()
            .and_then(|p| decimal(&p.cost))
            .unwrap_or_default()
            + next
                .price
                .as_ref()
                .and_then(|p| decimal(&p.cost))
                .unwrap_or_default();
        self.tokens.add(&next.tokens);
        match (&mut self.tool_use, &next.tool_use) {
            (Some(tool_use), Some(more)) => tool_use.add(more),
            (tool_use @ None, more) => tool_use.clone_from(more),
            _ => {}
        }
        self.subscription &= next.subscription;
        self.repeat_count = self.repeat_count.saturating_add(next.repeat_count);
        self.compacted_unpriced = Some(unpriced);
        self.duration_ms = self.duration_ms.saturating_add(next.duration_ms);
        if self.provider != next.provider {
            self.provider = None;
        }
        if self.pricing_model != next.pricing_model {
            self.pricing_model = None;
        }
        if self.response_model != next.response_model {
            self.response_model = None;
        }
        self.response_id = None;
        // A compressed history entry has no single transport ending or request ID.
        self.end = None;
        self.upstream_request_hash = None;
        if self.routing_outcome != next.routing_outcome {
            self.routing_outcome = Some(crate::events::RoutingOutcome::Unknown);
        }
        if same {
            if let Some(price) = &mut self.price {
                price.cost = cost.to_string();
            }
            return;
        }
        self.mapping_revision = None;
        self.pricing_basis = Some("compacted".into());
        self.price = if self.price.is_some() || next.price.is_some() {
            Some(PriceSnapshot {
                version: "retry-summary-v1".into(),
                source: "compacted".into(),
                model: self.pricing_model.clone().unwrap_or_default(),
                multiplier: "1".into(),
                rates: Default::default(),
                cost: cost.to_string(),
                basis: Some(
                    serde_json::json!({"attempts": self.repeat_count, "unpriced": unpriced}),
                ),
            })
        } else {
            None
        };
    }
}
impl Default for Attempt {
    fn default() -> Self {
        Self {
            requested_speed: None,
            response_speed: None,
            raw_input_tokens: None,
            input_basis: None,
            output_reported: None,
            parse_reasons: Vec::new(),
            transfer: None,
            end: None,
            thread_hash: None,
            upstream_request_hash: None,
            routing_decision: None,
            routing_evidence: None,
            routing_outcome: None,
            compaction_kind: None,
            usage_status: String::new(),
            availability: Default::default(),
            usage_sources: Default::default(),
            inclusive_input_tokens: None,
            billable: None,
            tool_use: None,
            subscription: false,
            pricing_basis: None,
            mapping_revision: None,
            repeat_count: 1,
            compacted_unpriced: None,
            operation: Operation::Model,
            cost_multiplier: one(),
            id: String::new(),
            provider: None,
            requested_model: None,
            upstream_model: None,
            response_model: None,
            model_display_name: None,
            reasoning_effort: None,
            api_provider: None,
            generation_ms: None,
            estimated_duration_ms: None,
            estimated_first_token_ms: None,
            error_code: None,
            pricing_model: None,
            response_id: None,
            status: None,
            outcome: String::new(),
            started_at: 0,
            duration_ms: 0,
            first_token_ms: None,
            stream: false,
            transport: String::new(),
            tokens: Tokens::default(),
            service_tier: None,
            price: None,
        }
    }
}
impl Attempt {
    pub fn price_tier(&self) -> Option<&str> {
        if self
            .response_speed
            .as_deref()
            .or(self.requested_speed.as_deref())
            == Some("fast")
        {
            Some("fast")
        } else {
            self.service_tier.as_deref()
        }
    }
    pub fn grouping_model(&self) -> Option<&str> {
        if self.operation.tool() {
            Some(self.operation.as_str())
        } else {
            self.pricing_model.as_deref()
        }
    }
    /// The price of a tool request of `client`'s, which is charged by what
    /// it served (`Operation::rate`) and only where it was served. A search
    /// or fetch whose response is known to hold nothing was served and
    /// costs nothing; a request that failed has no price, and neither has
    /// one whose answer did not count what it is charged by: the pages
    /// read, the length of the speech heard, the characters spoken. Its
    /// snapshot keeps what was counted, in what, and at what rate.
    pub fn request_price(&self, client: &str) -> Option<PriceSnapshot> {
        let rate = self.operation.rate(client)?;
        if !matches!(self.outcome.as_str(), "success" | "limited")
            || !self.status.is_some_and(|s| (200..300).contains(&s))
        {
            return None;
        }
        let multiplier = decimal(&self.cost_multiplier)?;
        let counted = self.tool_use.as_ref();
        let quantity = match rate.unit {
            ToolUnit::Request => u64::from(self.billable != Some(false)),
            ToolUnit::Page => u64::from(counted?.pages?),
            ToolUnit::Second => counted?.audio_ms?.div_ceil(1000),
            ToolUnit::Character => counted?.characters?,
        };
        let operation = self.operation.as_str();
        let key = rate.unit.key(rate.per);
        let price = decimal(rate.price)?;
        let mut cost = price * Decimal::from(quantity) * multiplier;
        if rate.per != 1 {
            // A rate for many units is a fraction of a cent for one: kept to
            // a millionth of a millionth of a dollar.
            cost = (cost / Decimal::from(rate.per)).round_dp(12);
        }
        let cost = cost.normalize().to_string();
        let mut basis = serde_json::json!({
            "operation": operation,
            "unit": rate.unit.as_str(),
            "quantity": quantity,
            key.clone(): rate.price,
        });
        if rate.unit != ToolUnit::Request {
            basis["per"] = rate.per.into();
        }
        if let (ToolUnit::Second, Some(ms)) = (rate.unit, counted.and_then(|t| t.audio_ms)) {
            basis["duration_ms"] = ms.into();
        }
        Some(PriceSnapshot {
            version: rate.version.into(),
            source: "endpoint".into(),
            model: operation.into(),
            multiplier: self.cost_multiplier.clone(),
            rates: std::collections::BTreeMap::from([(key, rate.price.into())]),
            cost,
            basis: Some(basis),
        })
    }
    /// The price of an attempt of a request of `client`'s as it is worked
    /// out now, for one that has none yet, by the rule it is charged by as
    /// it ends (`charge`).
    pub fn calculate_price(
        &self,
        pricing: &super::pricing::Pricing,
        client: &str,
    ) -> Option<PriceSnapshot> {
        if self.transport == "session_prompt" {
            return None;
        }
        let quote = (!self.operation.tool()).then(|| {
            pricing.quote_at(
                self.pricing_model.as_deref(),
                &self.cost_multiplier,
                self.started_at,
            )
        });
        self.charge(quote.as_ref(), client)
    }
}
/// Whether a request succeeded, as far as its source says: `None` where it
/// does not, which counts as neither a success nor an error. `status` and
/// `outcome` are those of the request's last attempt. The gateway saw the
/// answer itself; a request the client gave up, or one whose end nothing was
/// seen of, is not the provider's failure. The Antigravity sources and a
/// Claude session say which requests ended well and which did not, and
/// nothing of the rest; no other session file says how a request ended.
pub fn verdict(source: &str, status: Option<u16>, outcome: &str, completed: bool) -> Option<bool> {
    match source {
        "proxy" => match outcome {
            "cancelled" | "unknown" => None,
            "rejected" | "model_unavailable" | "failure" => Some(false),
            _ => status.map(|status| ((200..300).contains(&status) || status == 101) && completed),
        },
        // A pi session tells of every answer and every try that failed. A
        // request the user stopped is neither, and a failure pi tried again
        // counts as the try after it does.
        "pi" => match outcome {
            "completed" => Some(completed),
            "failed" => Some(false),
            _ => None,
        },
        "antigravity" | "claude" => match outcome {
            "success" => Some(completed),
            "failed" => Some(false),
            _ => None,
        },
        _ => None,
    }
}
#[derive(Clone, Default, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Record {
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub detail_archived: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failover_evidence: Option<crate::gateway::failover::Evidence>,
    pub id: String,
    pub client: String,
    /// The id of the handed-out gateway key the request came in with; absent
    /// for the client's own key and for whatever no gateway saw.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entry_key: Option<String>,
    pub source: String,
    pub started_at: i64,
    #[serde(default)]
    pub finished_at: Option<i64>,
    pub session_id: Option<String>,
    pub attempts: Vec<Attempt>,
    pub completed: bool,
    #[serde(default)]
    pub duplicate_of: Option<String>,
    #[serde(default)]
    pub deduplication: String,
    #[serde(default)]
    pub merged_sources: Vec<String>,
    /// The gateway's unmodified metadata when a matching local session supplies
    /// missing usage. Kept separately so rebuilding that source can undo the join.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gateway_reported: Option<Attempt>,
}
impl Record {
    /// Protocol completion and local finish are real observations; old records
    /// without either retain their original event time, never a guessed duration.
    pub fn event_time(&self) -> i64 {
        if self.source != "proxy" {
            return self.finished_at.unwrap_or(self.started_at);
        }
        self.final_attempt()
            .and_then(|a| a.transfer.as_ref())
            .and_then(|t| {
                t.terminal_at.filter(|v| *v >= self.started_at).or_else(|| {
                    (t.ended_at >= self.started_at && t.ended_at > 0).then_some(t.ended_at)
                })
            })
            .or(self.finished_at)
            .unwrap_or(self.started_at)
    }

    /// Only explicitly measured generations supply latency samples.
    pub fn measured_first_token_ms(&self) -> Option<u64> {
        let a = self.final_attempt()?;
        (matches!(self.source.as_str(), "proxy" | "antigravity")
            && a.stream
            && a.operation == Operation::Model)
            .then_some(a.first_token_ms)
            .flatten()
    }

    pub fn known_success(&self) -> Option<bool> {
        let a = self.final_attempt()?;
        verdict(&self.source, a.status, &a.outcome, self.completed)
    }
    pub fn gateway_only(&mut self) {
        if let (Some(original), Some(last)) =
            (self.gateway_reported.take(), self.attempts.last_mut())
        {
            *last = original;
        }
    }

    pub fn final_attempt(&self) -> Option<&Attempt> {
        self.attempts.last()
    }
    pub fn tokens(&self) -> Tokens {
        let mut t = Tokens::default();
        for a in &self.attempts {
            t.add(&a.tokens)
        }
        t
    }
    pub fn cost(&self) -> Option<Decimal> {
        if self.attempts.is_empty() || self.attempts.iter().any(|a| a.unpriced_count() > 0) {
            return None;
        }
        self.attempts.iter().try_fold(Decimal::ZERO, |sum, a| {
            sum.checked_add(decimal(&a.price.as_ref()?.cost)?)
        })
    }
    pub fn signature(&self) -> Option<String> {
        self.signature_with_cache_read(self.final_attempt()?.tokens.cache_read)
    }
    /// Lookup aliases only: the stored signature and raw usage retain unknown
    /// versus reported zero. A nonzero cache count never acquires an alias.
    pub(super) fn correlation_signatures(&self) -> [Option<String>; 2] {
        let alternate = self
            .final_attempt()
            .and_then(|a| match a.tokens.cache_read {
                None => self.signature_with_cache_read(Some(0)),
                Some(0) => self.signature_with_cache_read(None),
                Some(_) => None,
            });
        [self.signature(), alternate]
    }
    fn signature_with_cache_read(&self, cache_read: Option<u64>) -> Option<String> {
        let a = self.final_attempt()?;
        if a.operation.tool() || a.tokens.total().is_none_or(|n| n == 0) {
            return None;
        }
        let model = a
            .response_model
            .as_ref()
            .or(a.requested_model.as_ref())
            .or(a.pricing_model.as_ref())?;
        let input = a.tokens.input?;
        let output = a.tokens.output?;
        // A line of pi's of a request through a node for another client is
        // told as that client's gateway record of it is.
        let client = super::pi_links::target(self).unwrap_or(&self.client);
        Some(correlation_key(
            client,
            model,
            input,
            output,
            cache_read,
            a.tokens.cache_write,
        ))
    }
}

/// The figures a request's records are told one by where no answer's id
/// tells them, as `client`'s gateway would record it. The receipt left of an
/// archived record keeps them by this same rule (`storage_v12::register`).
pub(super) fn correlation_key(
    client: &str,
    model: &str,
    input: u64,
    output: u64,
    cache_read: Option<u64>,
    cache_write: Option<u64>,
) -> String {
    // Codex sessions do not report cache writes; retain that uncertainty in
    // the record, but do not turn it into a different correlation key.
    let write = if client == "codex" { None } else { cache_write };
    safe_id(&format!(
        "{client}:{model}:{input}:{output}:{cache_read:?}:{write:?}"
    ))
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Settings {
    pub log_columns: std::collections::BTreeMap<String, bool>,
    pub log_number_mode: String,
    pub recording: bool,
    pub auto_sync: bool,
    pub refresh_seconds: u32,
    pub multiplier: String,
    pub pricing_model: String,
    /// The hosts whose providers the curves page lists each by itself, in
    /// place of the row that takes them as one. The curves are answered the
    /// same whatever is here: the page chooses by it what to show.
    pub curve_split: std::collections::BTreeSet<String>,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            log_columns: Default::default(),
            log_number_mode: "compact".into(),
            recording: true,
            auto_sync: true,
            refresh_seconds: 30,
            multiplier: "1".into(),
            pricing_model: "response".into(),
            curve_split: Default::default(),
        }
    }
}
impl Settings {
    pub fn validate(&self) -> Result<()> {
        if ![0, 5, 10, 30, 60].contains(&self.refresh_seconds)
            || !matches!(self.log_number_mode.as_str(), "compact" | "exact")
            || self.log_columns.keys().any(|key| {
                !matches!(
                    key.as_str(),
                    "provider"
                        | "model"
                        | "input"
                        | "output"
                        | "cacheRead"
                        | "cacheWrite"
                        | "reasoning"
                        | "hitRate"
                        | "cost"
                        | "firstToken"
                        | "duration"
                        | "speed"
                        | "status"
                )
            })
            || !matches!(self.pricing_model.as_str(), "request" | "response")
            || decimal(&self.multiplier).is_none_or(|v| v > Decimal::from(10000))
            || self.curve_split.len() > 64
            // A host's name is no longer than 253 and has no space in it.
            || self.curve_split.iter().any(|host| {
                !(1..=253).contains(&host.len()) || host.contains(char::is_whitespace)
            })
        {
            return Err(failure("用量设置无效"));
        }
        Ok(())
    }
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Filter {
    pub source: Option<String>,
    pub start: Option<i64>,
    pub end: Option<i64>,
    pub client: Option<String>,
    pub provider: Option<String>,
    pub model: Option<String>,
    pub session_id: Option<String>,
    pub status: Option<String>,
    pub page: u32,
    pub sort: Option<String>,
    pub operation: Option<String>,
    /// The id of a handed-out gateway key, or `OWN_ENTRY_KEY` for everything
    /// that came in with none.
    pub entry_key: Option<String>,
}
/// Stands for the client's own key wherever a key's id is asked for or
/// answered; the ids of the handed-out ones are UUIDs.
pub const OWN_ENTRY_KEY: &str = "default";
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Totals {
    pub requests: u64,
    #[serde(default)]
    pub attempts: u64,
    pub success: u64,
    pub status_known: u64,
    pub sessions: u64,
    pub tokens: Tokens,
    pub cost: String,
    pub unpriced: u64,
    pub duration_ms: u64,
    pub measured_outputs: u64,
    pub generation_ms: u64,
    #[serde(default)]
    pub first_token_sum_ms: u64,
    #[serde(default)]
    pub first_token_samples: u64,
    #[serde(default)]
    pub cache_read_eligible: u64,
    #[serde(default)]
    pub cache_input_eligible: u64,
}
impl Totals {
    pub fn add_record(&mut self, r: &Record) {
        self.requests += 1;
        self.attempts += r.attempts.iter().map(|a| a.repeat_count).sum::<u64>();
        self.tokens.add(&r.tokens());
        for attempt in &r.attempts {
            if let Some((read, input)) = attempt.tokens.cache_sample() {
                self.cache_read_eligible = self.cache_read_eligible.saturating_add(read);
                self.cache_input_eligible = self.cache_input_eligible.saturating_add(input);
            }
        }
        let known = r
            .attempts
            .iter()
            .filter_map(|a| a.price.as_ref().and_then(|p| decimal(&p.cost)))
            .fold(Decimal::ZERO, |sum, cost| sum + cost);
        self.cost = (decimal(&self.cost).unwrap_or_default() + known).to_string();
        if r.cost().is_none() {
            self.unpriced += 1;
        }
        if let Some(a) = r.final_attempt() {
            self.duration_ms += a.measured_duration_ms().unwrap_or(0);
            if let Some(first) = r.measured_first_token_ms() {
                self.first_token_sum_ms = self.first_token_sum_ms.saturating_add(first);
                self.first_token_samples += 1;
            }
            if let Some(success) = r.known_success() {
                self.status_known += 1;
                if success {
                    self.success += 1;
                }
            }
            if r.source != "proxy" {
                self.sessions += 1;
            }
            if let (Some(generation), Some(out)) = (a.measured_generation_ms(), a.tokens.output) {
                if generation > 0 {
                    self.generation_ms += generation;
                    self.measured_outputs += out;
                }
            }
        }
    }
    pub fn add(&mut self, o: &Self) {
        self.requests += o.requests;
        self.attempts += o.attempts;
        self.success += o.success;
        self.status_known += o.status_known;
        self.sessions += o.sessions;
        self.tokens.add(&o.tokens);
        self.cost = (decimal(&self.cost).unwrap_or_default()
            + decimal(&o.cost).unwrap_or_default())
        .to_string();
        self.unpriced += o.unpriced;
        self.duration_ms += o.duration_ms;
        self.measured_outputs += o.measured_outputs;
        self.generation_ms += o.generation_ms;
        self.first_token_sum_ms = self.first_token_sum_ms.saturating_add(o.first_token_sum_ms);
        self.first_token_samples += o.first_token_samples;
        self.cache_read_eligible = self
            .cache_read_eligible
            .saturating_add(o.cache_read_eligible);
        self.cache_input_eligible = self
            .cache_input_eligible
            .saturating_add(o.cache_input_eligible);
    }
}

pub(crate) fn json_decimal(value: &serde_json::Value) -> Option<rust_decimal::Decimal> {
    let text = match value {
        serde_json::Value::Number(n) => std::borrow::Cow::Owned(n.to_string()),
        serde_json::Value::String(s) => std::borrow::Cow::Borrowed(s.trim()),
        _ => return None,
    };
    rust_decimal::Decimal::from_str_exact(&text)
        .or_else(|_| rust_decimal::Decimal::from_scientific(&text))
        .ok()
}

pub(crate) fn decimal_from_f64(value: f64) -> Option<rust_decimal::Decimal> {
    if !value.is_finite() {
        return None;
    }
    let text = value.to_string();
    rust_decimal::Decimal::from_str_exact(&text)
        .or_else(|_| rust_decimal::Decimal::from_scientific(&text))
        .ok()
}

pub(crate) fn ratio_percent(
    remaining: rust_decimal::Decimal,
    limit: rust_decimal::Decimal,
) -> Option<rust_decimal::Decimal> {
    use rust_decimal::Decimal;
    if limit <= Decimal::ZERO {
        return None;
    }
    if remaining <= Decimal::ZERO {
        return Some(Decimal::ZERO);
    }
    if remaining >= limit {
        return Some(Decimal::ONE_HUNDRED);
    }
    let raw = match remaining.checked_mul(Decimal::ONE_HUNDRED) {
        Some(num) => num.checked_div(limit)?,
        None => remaining
            .checked_div(limit)?
            .checked_mul(Decimal::ONE_HUNDRED)?,
    };
    // Preserve strict interior (0, 100) even when Decimal rounding at the 28th
    // digit would collapse a near-boundary fraction to 0 or 100.
    let bounded = if raw <= Decimal::ZERO {
        Decimal::new(1, 2)
    } else if raw >= Decimal::ONE_HUNDRED {
        Decimal::new(9999, 2)
    } else {
        raw
    };
    Some(bounded.normalize())
}

#[cfg(test)]
#[path = "verdict_tests.rs"]
mod verdict_tests;
