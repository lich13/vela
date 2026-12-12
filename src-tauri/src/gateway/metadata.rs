//! Incremental JSON projection. Large content strings are consumed, never retained.
//! This is an observer, not a replacement for the bytes sent to either peer.
use serde_json::{Map, Number, Value};
use sha2::{Digest, Sha256};

const DEPTH: usize = 32;
const FIELD: usize = 2048;
const ITEMS: usize = 64;
const METADATA_BUDGET: usize = 1024 * 1024;

// Hash decoded JSON string bytes incrementally; never retain an opaque window.
#[derive(Default)]
struct StringDigest {
    hash: Sha256,
    escape: Vec<u8>,
    high: Option<u16>,
    invalid: bool,
}
impl StringDigest {
    fn push(&mut self, b: u8) {
        if self.invalid {
            return;
        }
        if self.escape.is_empty() {
            if b == b'\\' {
                self.escape.push(b);
            } else if self.high.is_some() {
                self.invalid = true;
            } else {
                self.hash.update([b]);
            }
            return;
        }
        self.escape.push(b);
        if self.escape.len() == 2 && b != b'u' {
            let decoded = match b {
                b'"' => b'"',
                b'\\' => b'\\',
                b'/' => b'/',
                b'b' => 8,
                b'f' => 12,
                b'n' => 10,
                b'r' => 13,
                b't' => 9,
                _ => {
                    self.invalid = true;
                    return;
                }
            };
            if self.high.is_some() {
                self.invalid = true;
            } else {
                self.hash.update([decoded]);
            }
            self.escape.clear();
        } else if self.escape.len() == 6 {
            let unit = std::str::from_utf8(&self.escape[2..])
                .ok()
                .and_then(|v| u16::from_str_radix(v, 16).ok());
            self.escape.clear();
            let Some(unit) = unit else {
                self.invalid = true;
                return;
            };
            let code = if let Some(high) = self.high.take() {
                if !(0xdc00..=0xdfff).contains(&unit) {
                    self.invalid = true;
                    return;
                }
                0x10000 + (((high as u32 - 0xd800) << 10) | (unit as u32 - 0xdc00))
            } else if (0xd800..=0xdbff).contains(&unit) {
                self.high = Some(unit);
                return;
            } else {
                unit as u32
            };
            if let Some(ch) = char::from_u32(code) {
                self.hash.update(ch.encode_utf8(&mut [0; 4]).as_bytes());
            } else {
                self.invalid = true;
            }
        }
    }
    fn finish(self) -> Option<String> {
        (!self.invalid && self.escape.is_empty() && self.high.is_none())
            .then(|| format!("{:x}", self.hash.finalize()))
    }
}
fn metadata_size(value: &Value) -> usize {
    match value {
        Value::Object(map) => map
            .iter()
            .map(|(k, v)| 64 + k.len() + metadata_size(v))
            .sum(),
        Value::Array(items) => items.iter().map(|v| 64 + metadata_size(v)).sum(),
        Value::String(s) => s.len(),
        _ => 0,
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum KeyRole {
    #[default]
    Other,
    Retained,
    EncryptedContent,
    Input,
    Output,
    Messages,
    Tools,
    ModelUsage,
    ContentLike,
    /// How a request asks for its tools to be used: kept whole, as it is small
    /// and says nothing of the conversation.
    Verbatim,
    /// A Gemini tool, which a declaration names by its key rather than a
    /// `type`: the key is kept, what it configures is not.
    ToolKey,
}

impl KeyRole {
    fn of(key: &str) -> Self {
        match key {
            "encrypted_content" => Self::EncryptedContent,
            "input" => Self::Input,
            "output" => Self::Output,
            "messages" => Self::Messages,
            "tools" => Self::Tools,
            "modelUsage" => Self::ModelUsage,
            "tool_choice" | "toolConfig" | "tool_config" => Self::Verbatim,
            "content" | "text" | "thinking" | "partial_json" | "reasoning_content"
            | "reasoning" | "arguments" | "delta" | "conversation" | "conversation_id" => {
                Self::ContentLike
            }
            _ if retained(key) => Self::Retained,
            _ => Self::Other,
        }
    }
    fn is_retained(self) -> bool {
        self != Self::Other
    }
    fn is_content_or_id(self) -> bool {
        matches!(self, Self::ContentLike | Self::Input)
    }
}

/// The keys a Gemini tool declaration names its tool by, in either case the
/// API accepts.
pub(super) fn gemini_tool(key: &str) -> bool {
    matches!(
        key,
        "googleSearch"
            | "google_search"
            | "googleSearchRetrieval"
            | "google_search_retrieval"
            | "urlContext"
            | "url_context"
            | "codeExecution"
            | "code_execution"
            | "googleMaps"
            | "google_maps"
            | "functionDeclarations"
            | "function_declarations"
    )
}

/// A call of a tool its provider runs itself, among the items of a response,
/// as what counts it: its type and ids, and the kind of action it took.
fn server_tool_call(item: &Value) -> Option<Value> {
    let kind = item.get("type").and_then(Value::as_str)?;
    if !matches!(
        kind,
        "web_search_call"
            | "x_search_call"
            | "custom_tool_call"
            | "code_interpreter_call"
            | "image_generation_call"
    ) {
        return None;
    }
    let mut call = Map::new();
    call.insert("type".into(), Value::String(kind.into()));
    for key in ["id", "call_id", "status"] {
        if let Some(value) = item.get(key).filter(|v| v.is_string()) {
            call.insert(key.into(), value.clone());
        }
    }
    if let Some(action) = item.pointer("/action/type").filter(|v| v.is_string()) {
        call.insert("action".into(), serde_json::json!({ "type": action }));
    }
    Some(Value::Object(call))
}

enum Container {
    Object(Map<String, Value>),
    Array(Vec<Value>),
}
struct Frame {
    value: Container,
    key: Option<String>,
    key_role: KeyRole,
    state: u8,
    role: KeyRole,
    keep: bool,
    /// A list whose length is a count the gateway takes: Gemini's grounding
    /// queries. Dropping an item of it truncates what was read.
    counted: bool,
}
enum Lex {
    None,
    String {
        escaped: bool,
        large: bool,
        digest: Option<StringDigest>,
        nonempty: bool,
    },
    Atom,
}
pub struct Projector {
    stack: Vec<Frame>,
    lex: Lex,
    str_buf: Vec<u8>,
    atom_buf: Vec<u8>,
    root: Option<Value>,
    failed: bool,
    retained_bytes: usize,
    /// Something kept was dropped for want of room at some point in what
    /// this projector read: a count taken from it may fall short.
    truncated: bool,
}
impl Default for Projector {
    fn default() -> Self {
        Self {
            stack: vec![],
            lex: Lex::None,
            str_buf: Vec::new(),
            atom_buf: Vec::new(),
            root: None,
            failed: false,
            retained_bytes: 0,
            truncated: false,
        }
    }
}
fn retained(key: &str) -> bool {
    matches!(
        key,
        "params"
            | "update"
            | "_meta"
            | "sessionUpdate"
            | "prompt_id"
            | "elapsed_ms"
            | "modelId"
            | "inputTokens"
            | "outputTokens"
            | "cachedReadTokens"
            | "cacheReadInputTokens"
            | "cacheCreationTokens"
            | "cacheCreationInputTokens"
            | "modelCalls"
            | "apiDurationMs"
            | "modelUsage"
            | "retry_after"
            | "retry_after_seconds"
            | "details"
            | "error_code"
            | "@type"
            | "violations"
            | "quotaId"
            | "quotaMetric"
            | "quotaValue"
            | "quotaDimensions"
            | "retryDelay"
            | "resets_in_seconds"
            | "resets_at"
            | "reset_at"
            | "reset_at_unix"
            | "response"
            | "message"
            | "detail"
            | "errorKey"
            | "errorMessage"
            | "data"
            | "result"
            | "usageMetadata"
            | "promptTokenCount"
            | "cachedContentTokenCount"
            | "candidatesTokenCount"
            | "thoughtsTokenCount"
            | "totalTokenCount"
            | "toolUsePromptTokenCount"
            | "functionCall"
            | "parts"
            | "candidates"
            | "finishReason"
            | "promptFeedback"
            | "blockReason"
            | "modelVersion"
            | "responseId"
            | "usage"
            | "id"
            | "response_id"
            | "object"
            | "model"
            | "type"
            | "status"
            | "success"
            | "service_tier"
            | "speed"
            | "stop_reason"
            | "finish_reason"
            | "error"
            | "code"
            | "param"
            | "incomplete_details"
            | "reason"
            | "input_tokens"
            | "prompt_tokens"
            | "output_tokens"
            | "completion_tokens"
            | "cache_read_input_tokens"
            | "cached_input_tokens"
            | "cache_creation_input_tokens"
            | "cache_creation_tokens"
            | "cache_creation"
            | "ephemeral_5m_input_tokens"
            | "ephemeral_1h_input_tokens"
            | "input_tokens_details"
            | "prompt_tokens_details"
            | "output_tokens_details"
            | "completion_tokens_details"
            | "cached_tokens"
            | "prompt_cache_hit_tokens"
            | "prompt_cache_miss_tokens"
            | "cache_write_tokens"
            | "reasoning_tokens"
            | "thinking_tokens"
            | "image_tokens"
            | "audio_tokens"
            | "choices"
            | "delta"
            | "content"
            | "content_block"
            | "text"
            | "thinking"
            | "partial_json"
            | "reasoning_content"
            | "reasoning"
            | "function_call"
            | "function"
            | "tool_calls"
            | "arguments"
            | "input"
            | "output"
            | "results"
            | "web_pages"
            | "item"
            | "encrypted_content"
            | "previous_response_id"
            | "conversation"
            | "conversation_id"
            | "stream"
            | "generate"
            | "stream_id"
            | "payload"
            | "info"
            | "timestamp"
            | "sessionId"
            | "parentUuid"
            | "uuid"
            | "forked_from_id"
            | "source"
            | "subagent"
            | "thread_spawn"
            | "parent_thread_id"
            | "role"
            | "model_name"
            | "total_token_usage"
            | "last_token_usage"
            | "rate_limits"
            | "limit_id"
            | "tools"
            | "messages"
            // What a Claude Code session file says of an API error it wrote
            // down in place of an answer.
            | "isApiErrorMessage"
            | "apiErrorStatus"
            // When a Claude Code session file says a request was sent, which
            // block of its answer a line holds and how long that block took.
            | "requestRef"
            | "apiBlockIndex"
            | "thinkingDurationMs"
            | "toolInputStreamMs"
            // What a pi session file says of the request an entry tells of:
            // the branch it is on, the provider and protocol it went to, how
            // it ended and the cache it read and wrote.
            | "parentId"
            | "provider"
            | "api"
            | "responseModel"
            | "stopReason"
            | "cacheRead"
            | "cacheWrite"
            | "cacheWrite1h"
            // The effort a request asks for, as each protocol names it.
            | "effort"
            | "reasoning_effort"
            | "output_config"
            | "generationConfig"
            | "thinkingConfig"
            | "thinkingLevel"
            // What a pi session file says of how a request went: the effort
            // its provider was asked with, how long it took, the images it
            // made, the error it ended in, and the entries that leave a
            // failure out of what is asked when pi tries it again.
            | "providerThinkingLevel"
            | "durationMs"
            | "imageOutput"
            | "diagnostics"
            | "targetId"
            | "replacement"
            // What a response says of the tools its provider ran itself:
            // Anthropic's server tool requests, OpenAI's tool usage and the
            // action of each search call, xAI's server-side tool counts and
            // cost, Gemini's grounding queries and DeepSeek's pages and audio.
            | "server_tool_use"
            | "web_search_requests"
            | "web_fetch_requests"
            | "code_execution_requests"
            | "tool_usage"
            | "web_search"
            | "num_requests"
            | "action"
            | "call_id"
            | "server_side_tool_usage_details"
            | "web_search_calls"
            | "x_search_calls"
            | "x_posts_fetched"
            | "x_users_fetched"
            | "code_interpreter_calls"
            | "num_server_side_tools_used"
            | "cost_in_usd_ticks"
            | "groundingMetadata"
            | "webSearchQueries"
            | "page_count"
            | "duration_ms"
    )
}
impl Projector {
    fn target(&self) -> (KeyRole, bool) {
        self.stack
            .last()
            .map(|f| {
                let role = if matches!(f.value, Container::Object(_)) {
                    f.key_role
                } else {
                    f.role
                };
                (
                    role,
                    f.keep
                        && match &f.value {
                            Container::Array(items) => {
                                matches!(
                                    f.role,
                                    KeyRole::Input | KeyRole::Output | KeyRole::Messages
                                ) || items.len() < ITEMS
                            }
                            Container::Object(map) => {
                                map.len() < ITEMS
                                    && (role.is_retained() || f.role == KeyRole::ModelUsage)
                                    && role != KeyRole::ToolKey
                            }
                        },
                )
            })
            .unwrap_or_default()
    }
    /// The role of `key` in the object being read: what a key means can
    /// depend on where it is.
    fn key_role(&self, key: &str) -> KeyRole {
        match self.stack.last().map(|f| f.role) {
            Some(KeyRole::Verbatim) => KeyRole::Verbatim,
            Some(KeyRole::Tools) if gemini_tool(key) => KeyRole::ToolKey,
            _ => KeyRole::of(key),
        }
    }
    /// Whether something kept was dropped for want of room in what this
    /// projector has read so far.
    pub fn truncated(&self) -> bool {
        self.truncated
    }
    fn value_allowed(&self) -> bool {
        self.stack
            .last()
            .map_or(self.root.is_none(), |f| match f.value {
                Container::Object(_) => f.state == 2,
                Container::Array(_) => f.state == 0 || f.state == 4,
            })
    }
    fn accept(&mut self, value: Value) {
        let Some(frame) = self.stack.last_mut() else {
            if self.root.is_some() {
                self.failed = true;
            } else {
                self.root = Some(value);
            }
            return;
        };
        match &mut frame.value {
            Container::Object(map) => {
                if frame.state != 2 {
                    self.failed = true;
                    return;
                }
                let key_role = frame.key_role;
                frame.key_role = KeyRole::Other;
                if let Some(key) = frame.key.take() {
                    let wanted =
                        frame.keep && (key_role.is_retained() || frame.role == KeyRole::ModelUsage);
                    if wanted && map.len() >= ITEMS {
                        self.truncated = true;
                    } else if wanted {
                        if map.contains_key(&key) {
                            self.failed = true;
                            return;
                        }
                        self.retained_bytes = self
                            .retained_bytes
                            .saturating_add(64 + key.len() + value.as_str().map_or(0, str::len));
                        if self.retained_bytes > METADATA_BUDGET {
                            self.failed = true;
                            return;
                        }
                        map.insert(key, value);
                    }
                    frame.state = 3;
                } else {
                    self.failed = true;
                }
            }
            Container::Array(items) => {
                if frame.state != 0 && frame.state != 4 {
                    self.failed = true;
                    return;
                }
                frame.state = 3;
                // Scan every input item, retaining only distinct structural evidence.
                // History length and ciphertext size must not hide a compaction boundary.
                let compact = value.get("type").and_then(Value::as_str).is_some_and(|t| {
                    matches!(
                        t,
                        "compaction" | "context_compaction" | "compaction_trigger"
                    )
                });
                let before = metadata_size(&value);
                let value = if frame.role == KeyRole::Input && !compact {
                    let kind = match value.get("type") {
                        None => "message",
                        Some(Value::String(kind))
                            if matches!(
                                kind.as_str(),
                                "message"
                                    | "input_message"
                                    | "additional_tools"
                                    | "function_call"
                                    | "function_call_output"
                                    | "reasoning"
                                    | "tool_result"
                            ) =>
                        {
                            kind
                        }
                        _ => "unknown",
                    };
                    let role = match value.get("role").and_then(Value::as_str) {
                        Some("user") => "user",
                        Some("system") => "system",
                        Some("developer") => "developer",
                        Some("assistant") => "assistant",
                        _ => "unknown",
                    };
                    serde_json::json!({"type":kind,"role":role})
                } else if frame.role == KeyRole::Messages {
                    // A Messages or Chat conversation is told from its first
                    // turn by who spoke, so a message is kept as its role
                    // alone. Chat's system may speak as the developer.
                    let role = match value.get("role").and_then(Value::as_str) {
                        Some("user") => "user",
                        Some("system") => "system",
                        Some("developer") => "developer",
                        Some("assistant") => "assistant",
                        _ => "unknown",
                    };
                    serde_json::json!({"role":role})
                } else {
                    value
                };
                if matches!(
                    frame.role,
                    KeyRole::Input | KeyRole::Output | KeyRole::Messages
                ) {
                    self.retained_bytes = self.retained_bytes.saturating_sub(before);
                    if !frame.keep {
                        return;
                    }
                    if frame.role == KeyRole::Output && !compact && items.len() >= ITEMS - 1 {
                        // Past the limit only the provider's own tool calls
                        // are kept, as what counts them: a long answer must
                        // not hide what it was charged for.
                        if let Some(call) = server_tool_call(&value) {
                            self.retained_bytes =
                                self.retained_bytes.saturating_add(metadata_size(&call));
                            items.push(call);
                            if self.retained_bytes > METADATA_BUDGET {
                                self.failed = true;
                            }
                        }
                        return;
                    }
                    if compact {
                        // Only the latest window is eligible, but a trigger is separate evidence.
                        let kind = value.get("type").cloned();
                        items.retain(|item| {
                            let keep = item.get("type") != kind.as_ref();
                            if !keep {
                                self.retained_bytes =
                                    self.retained_bytes.saturating_sub(metadata_size(item));
                            }
                            keep
                        });
                    } else if frame.role != KeyRole::Output && items.contains(&value) {
                        return;
                    }
                    if items.len() >= ITEMS {
                        // Unknown structures cannot establish a new thread. Keep the
                        // reserved tail free for a later genuine compaction marker.
                        let removed = items.remove(0);
                        self.retained_bytes =
                            self.retained_bytes.saturating_sub(metadata_size(&removed));
                        if !items
                            .iter()
                            .any(|v| v.get("type").and_then(Value::as_str) == Some("unknown"))
                        {
                            items.insert(0, serde_json::json!({"type":"unknown"}));
                        }
                        if items.len() >= ITEMS {
                            items.remove(1);
                        }
                    }
                    self.retained_bytes = self.retained_bytes.saturating_add(metadata_size(&value));
                    items.push(value);
                } else if frame.role == KeyRole::Tools {
                    // What a request may call tells what it is for, however
                    // many tools it declares: a declaration is kept as its
                    // type alone, and each type once. A Gemini declaration
                    // has no type: each tool it names by its key is one.
                    if frame.keep {
                        if !value.is_string() {
                            self.retained_bytes = self.retained_bytes.saturating_sub(before);
                        }
                        let kinds: Vec<&str> = match value.get("type") {
                            Some(kind) => vec![kind.as_str().unwrap_or("unknown")],
                            None => {
                                let named: Vec<&str> = value
                                    .as_object()
                                    .map(|map| {
                                        map.keys()
                                            .map(String::as_str)
                                            .filter(|key| gemini_tool(key))
                                            .collect()
                                    })
                                    .unwrap_or_default();
                                if named.is_empty() {
                                    vec!["unknown"]
                                } else {
                                    named
                                }
                            }
                        };
                        for kind in kinds {
                            let kind = serde_json::json!({ "type": kind });
                            if items.len() < ITEMS && !items.contains(&kind) {
                                self.retained_bytes = self
                                    .retained_bytes
                                    .saturating_add(64 + metadata_size(&kind));
                                items.push(kind);
                            }
                        }
                    }
                } else if frame.keep && items.len() < ITEMS {
                    self.retained_bytes = self
                        .retained_bytes
                        .saturating_add(64 + value.as_str().map_or(0, str::len));
                    items.push(value);
                } else if frame.keep && frame.counted {
                    self.truncated = true;
                }
                if self.retained_bytes > METADATA_BUDGET {
                    self.failed = true;
                }
            }
        }
    }
    fn string(&mut self, large: bool, digest: Option<StringDigest>, nonempty: bool) {
        if self.stack.last().is_some_and(|f| {
            (f.state == 0 || f.state == 4) && matches!(f.value, Container::Object(_))
        }) {
            let (key, key_role) = if large {
                (String::new(), KeyRole::Other)
            } else if self.str_buf.len() >= 2
                && !self.str_buf[1..self.str_buf.len() - 1].contains(&b'\\')
            {
                match std::str::from_utf8(&self.str_buf[1..self.str_buf.len() - 1]) {
                    Ok(plain) => {
                        let role = self.key_role(plain);
                        let frame = self.stack.last().unwrap();
                        let keep_key =
                            frame.keep && (role.is_retained() || frame.role == KeyRole::ModelUsage);
                        (
                            if keep_key {
                                plain.to_owned()
                            } else {
                                String::new()
                            },
                            role,
                        )
                    }
                    Err(_) => (String::new(), KeyRole::Other),
                }
            } else {
                let decoded = serde_json::from_slice::<String>(&self.str_buf).unwrap_or_default();
                let role = self.key_role(&decoded);
                (decoded, role)
            };
            let frame = self.stack.last_mut().unwrap();
            frame.key = Some(key);
            frame.key_role = key_role;
            frame.state = 1;
            return;
        }
        if !self.value_allowed() {
            self.failed = true;
            return;
        }
        let (role, _) = self.target();
        let v = if role == KeyRole::EncryptedContent {
            // The opaque blob is only compared within the current routing boundary.
            if !large {
                serde_json::from_slice::<String>(&self.str_buf)
                    .ok()
                    .map(|text| {
                        Value::String(format!(
                            "sha256:{}",
                            crate::storage::digest(text.as_bytes())
                        ))
                    })
                    .unwrap_or(Value::Null)
            } else if let Some(digest) = digest {
                digest
                    .finish()
                    .map(|hash| Value::String(format!("sha256:{hash}")))
                    .unwrap_or(Value::Null)
            } else {
                Value::Null
            }
        } else if role.is_content_or_id() {
            Value::String(if nonempty { "x" } else { "" }.into())
        } else if large {
            Value::Null
        } else {
            serde_json::from_slice(&self.str_buf).unwrap_or(Value::Null)
        };
        self.accept(v);
    }
    pub fn feed(&mut self, bytes: &[u8]) {
        let mut idx = 0;
        while idx < bytes.len() {
            if self.failed {
                return;
            }
            let lex = std::mem::replace(&mut self.lex, Lex::None);
            match lex {
                Lex::String {
                    mut escaped,
                    mut large,
                    mut digest,
                    mut nonempty,
                } => {
                    if !escaped {
                        let rest = &bytes[idx..];
                        let plain_len = rest
                            .iter()
                            .position(|&c| c < 0x20 || c == b'"' || c == b'\\')
                            .unwrap_or(rest.len());
                        if plain_len > 0 {
                            let plain = &rest[..plain_len];
                            if let Some(d) = &mut digest {
                                if !d.invalid {
                                    if d.escape.is_empty() && d.high.is_none() {
                                        d.hash.update(plain);
                                    } else {
                                        for &c in plain {
                                            d.push(c);
                                        }
                                    }
                                }
                            }
                            nonempty = true;
                            if !large {
                                if self.str_buf.len() + plain.len() <= FIELD {
                                    self.str_buf.extend_from_slice(plain);
                                } else {
                                    large = true;
                                }
                            }
                            idx += plain_len;
                            if idx >= bytes.len() {
                                self.lex = Lex::String {
                                    escaped: false,
                                    large,
                                    digest,
                                    nonempty,
                                };
                                break;
                            }
                        }
                    }
                    let b = bytes[idx];
                    idx += 1;
                    if b < 0x20 {
                        self.failed = true;
                        return;
                    }
                    if b == b'"' && !escaped {
                        if !large {
                            self.str_buf.push(b);
                        }
                        self.string(large, digest, nonempty);
                        continue;
                    }
                    if let Some(d) = &mut digest {
                        d.push(b);
                    }
                    nonempty = true;
                    if !large {
                        if self.str_buf.len() < FIELD {
                            self.str_buf.push(b);
                        } else {
                            large = true;
                        }
                    }
                    escaped = b == b'\\' && !escaped;
                    self.lex = Lex::String {
                        escaped,
                        large,
                        digest,
                        nonempty,
                    };
                    continue;
                }
                Lex::Atom => {
                    let b = bytes[idx];
                    if !b.is_ascii_whitespace() && !matches!(b, b',' | b']' | b'}') {
                        if self.atom_buf.len() >= 64 {
                            self.failed = true;
                            return;
                        }
                        self.atom_buf.push(b);
                        self.lex = Lex::Atom;
                        idx += 1;
                        continue;
                    }
                    self.finish_atom();
                    if self.failed {
                        return;
                    }
                }
                Lex::None => {}
            }
            let b = bytes[idx];
            idx += 1;
            match b {
                b'{' | b'[' => {
                    if !self.value_allowed() {
                        self.failed = true;
                        return;
                    }
                    if self.stack.len() >= DEPTH {
                        self.failed = true;
                        return;
                    }
                    let (role, keep) = self.target();
                    let counted = b == b'['
                        && self
                            .stack
                            .last()
                            .is_some_and(|f| f.key.as_deref() == Some("webSearchQueries"));
                    self.stack.push(Frame {
                        value: if b == b'{' {
                            Container::Object(Map::new())
                        } else {
                            Container::Array(vec![])
                        },
                        key: None,
                        key_role: KeyRole::Other,
                        state: 0,
                        role,
                        keep: self.stack.is_empty() || keep,
                        counted,
                    });
                }
                b'}' | b']' => {
                    if let Some(f) = self.stack.pop() {
                        if f.state != 0 && f.state != 3 {
                            self.failed = true;
                            return;
                        }
                        let value = match f.value {
                            Container::Object(v) if b == b'}' => Value::Object(v),
                            Container::Array(v) if b == b']' => Value::Array(v),
                            _ => {
                                self.failed = true;
                                return;
                            }
                        };
                        self.accept(value);
                    } else {
                        self.failed = true;
                    }
                }
                b'"' => {
                    self.str_buf.clear();
                    self.str_buf.push(b'"');
                    self.lex = Lex::String {
                        escaped: false,
                        large: false,
                        digest: (self.target().0 == KeyRole::EncryptedContent)
                            .then(StringDigest::default),
                        nonempty: false,
                    };
                }
                b':' => match self.stack.last_mut() {
                    Some(f) if matches!(f.value, Container::Object(_)) && f.state == 1 => {
                        f.state = 2
                    }
                    _ => self.failed = true,
                },
                b',' => match self.stack.last_mut() {
                    Some(f) if f.state == 3 => f.state = 4,
                    _ => self.failed = true,
                },
                b if b.is_ascii_whitespace() => {}
                b => {
                    self.atom_buf.clear();
                    self.atom_buf.push(b);
                    self.lex = Lex::Atom;
                }
            }
        }
    }
    fn finish_atom(&mut self) {
        if !self.value_allowed() {
            self.failed = true;
            return;
        }
        let value = match self.atom_buf.as_slice() {
            b"true" => Value::Bool(true),
            b"false" => Value::Bool(false),
            b"null" => Value::Null,
            bytes => match std::str::from_utf8(bytes)
                .ok()
                .and_then(|s| s.parse::<Number>().ok())
            {
                Some(v) => Value::Number(v),
                None => {
                    self.failed = true;
                    return;
                }
            },
        };
        self.accept(value);
    }
    pub fn take_value(&mut self) -> Option<Value> {
        match std::mem::replace(&mut self.lex, Lex::None) {
            Lex::Atom => self.finish_atom(),
            Lex::String { .. } => self.failed = true,
            Lex::None => {}
        }
        let out = if self.failed || !self.stack.is_empty() {
            None
        } else {
            self.root.take()
        };
        self.stack.clear();
        self.str_buf.clear();
        self.atom_buf.clear();
        self.root = None;
        self.failed = false;
        self.retained_bytes = 0;
        out
    }
    pub fn finish(mut self) -> Option<Value> {
        self.take_value()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trailing_unterminated_string_is_not_a_complete_metadata_record() {
        let mut parser = Projector::default();
        parser.feed(br#"{"usage":{"input_tokens":3}} "unfinished"#);
        assert!(parser.finish().is_none());
    }

    #[test]
    fn nested_metadata_has_a_total_retention_budget() {
        let leaf = serde_json::json!({"code": "x".repeat(1800)});
        let wide = serde_json::json!({"data": vec![leaf; ITEMS]});
        let value = serde_json::json!({"data": vec![wide; ITEMS]});
        let bytes = serde_json::to_vec(&value).unwrap();
        let mut parser = Projector::default();
        for part in bytes.chunks(4096) {
            parser.feed(part);
        }
        assert!(parser.finish().is_none());
    }
}
