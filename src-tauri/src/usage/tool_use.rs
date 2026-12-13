//! What a response counts of the tools its provider ran itself, read in the
//! same pass as its tokens. Only counts are taken: no query, page or result
//! is kept, and the ids of calls only as digests, to count each once.
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::HashSet,
    hash::{Hash, Hasher},
};

/// The most calls or queries told apart in one response; past it the
/// count is no longer known to be whole.
const DISTINCT: usize = 4096;

/// Whether the counts of a response are all it held.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Evidence {
    #[default]
    Complete,
    /// The response was cut short, could not be read whole or held more
    /// than was counted: the counts may fall short.
    Partial,
}
impl Evidence {
    fn complete(&self) -> bool {
        *self == Self::Complete
    }
}

fn zero(n: &u32) -> bool {
    *n == 0
}

/// The tools a provider ran itself for one response, as the response counts
/// them: requests of each tool, what they fetched, and what the provider
/// says they cost.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ToolUse {
    /// Web searches: Anthropic's `web_search_requests`, OpenAI's
    /// `tool_usage.web_search.num_requests` or else its search calls, xAI's
    /// `web_search_calls`.
    #[serde(skip_serializing_if = "zero")]
    pub web_search: u32,
    /// Searches of X: xAI's `x_search_calls` or else its X search calls.
    #[serde(skip_serializing_if = "zero")]
    pub x_search: u32,
    /// X posts and users the searches fetched, which xAI charges by.
    #[serde(skip_serializing_if = "zero")]
    pub x_posts: u32,
    #[serde(skip_serializing_if = "zero")]
    pub x_users: u32,
    /// Pages fetched: Anthropic's `web_fetch_requests`.
    #[serde(skip_serializing_if = "zero")]
    pub web_fetch: u32,
    /// Code runs: Anthropic's `code_execution_requests`, xAI's
    /// `code_interpreter_calls`.
    #[serde(skip_serializing_if = "zero")]
    pub code_execution: u32,
    /// Server-side tool calls the provider counted without saying which:
    /// xAI's `num_server_side_tools_used`.
    #[serde(skip_serializing_if = "zero")]
    pub server_tools: u32,
    /// Distinct queries Gemini grounded the answer with
    /// (`groundingMetadata.webSearchQueries`).
    #[serde(skip_serializing_if = "zero")]
    pub grounding_queries: u32,
    /// Prompt tokens of Gemini's tool results (`toolUsePromptTokenCount`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool_prompt_tokens: Option<u64>,
    /// What the provider says the response cost, in US dollars: xAI's
    /// `cost_in_usd_ticks` over 10^10.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub upstream_cost_usd: Option<Decimal>,
    /// Pages DeepSeek's OCR read (`page_count`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pages: Option<u32>,
    /// Milliseconds of audio DeepSeek's ASR heard (`duration_ms`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub audio_ms: Option<u64>,
    /// Characters DeepSeek's TTS was asked to speak, a Chinese one counted
    /// twice, as the request's text was read.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub characters: Option<u64>,
    #[serde(skip_serializing_if = "Evidence::complete")]
    pub evidence: Evidence,
}
impl ToolUse {
    /// The provider searched the web for the response.
    pub fn searched_web(&self) -> bool {
        self.web_search > 0 || self.grounding_queries > 0
    }
    /// The provider searched X for the response.
    pub fn searched_x(&self) -> bool {
        self.x_search > 0 || self.x_posts > 0 || self.x_users > 0
    }
    /// Nothing was counted.
    pub fn is_empty(&self) -> bool {
        Self {
            evidence: Evidence::Complete,
            ..self.clone()
        } == Self::default()
    }
    /// Adds what another response of the same kind counted, as when
    /// attempts are summarized together.
    pub fn add(&mut self, other: &Self) {
        fn sum<T: std::ops::Add<Output = T> + Copy>(a: Option<T>, b: Option<T>) -> Option<T> {
            match (a, b) {
                (Some(a), Some(b)) => Some(a + b),
                (a, b) => a.or(b),
            }
        }
        self.web_search = self.web_search.saturating_add(other.web_search);
        self.x_search = self.x_search.saturating_add(other.x_search);
        self.x_posts = self.x_posts.saturating_add(other.x_posts);
        self.x_users = self.x_users.saturating_add(other.x_users);
        self.web_fetch = self.web_fetch.saturating_add(other.web_fetch);
        self.code_execution = self.code_execution.saturating_add(other.code_execution);
        self.server_tools = self.server_tools.saturating_add(other.server_tools);
        self.grounding_queries = self
            .grounding_queries
            .saturating_add(other.grounding_queries);
        self.tool_prompt_tokens = sum(self.tool_prompt_tokens, other.tool_prompt_tokens);
        self.upstream_cost_usd = sum(self.upstream_cost_usd, other.upstream_cost_usd);
        self.pages = sum(self.pages, other.pages);
        self.audio_ms = sum(self.audio_ms, other.audio_ms);
        self.characters = sum(self.characters, other.characters);
        if other.evidence == Evidence::Partial {
            self.evidence = Evidence::Partial;
        }
    }
}

/// Counts as a response reports them. Within one response each only grows,
/// so the highest seen is the total, and a later placeholder zero does not
/// undo it.
#[derive(Clone, Debug, Default)]
struct Reported {
    web_search: Option<u32>,
    x_search: Option<u32>,
    x_posts: Option<u32>,
    x_users: Option<u32>,
    web_fetch: Option<u32>,
    code_execution: Option<u32>,
    server_tools: Option<u32>,
    tool_prompt_tokens: Option<u64>,
    cost_ticks: Option<u64>,
    pages: Option<u32>,
    audio_ms: Option<u64>,
    characters: Option<u64>,
}

/// The tool use of one response as it is read, envelope by envelope.
#[derive(Clone, Debug, Default)]
pub struct ToolTally {
    reported: Reported,
    /// Digests of the ids of web search calls among the response's items.
    web_calls: HashSet<u64>,
    /// Digests of the ids of X search calls among them.
    x_calls: HashSet<u64>,
    /// Digests of Gemini's grounding queries, across every chunk.
    queries: HashSet<u64>,
    /// More was read than could be told apart, or the body was cut short.
    pub(crate) partial: bool,
}

fn digest(text: &str) -> u64 {
    // The default hasher's keys are fixed, so a digest is the same each time.
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    text.hash(&mut hasher);
    hasher.finish()
}
fn count(value: &Value, key: &str) -> Option<u32> {
    value
        .get(key)
        .and_then(Value::as_u64)
        .map(|n| u32::try_from(n).unwrap_or(u32::MAX))
}
fn high<T: Ord + Copy>(slot: &mut Option<T>, value: Option<T>) {
    if value.is_some() {
        *slot = (*slot).max(value);
    }
}

impl ToolTally {
    /// The request asked for `characters` of speech.
    pub fn spoke(&mut self, characters: u64) {
        self.reported.characters = Some(characters);
    }
    /// Reads one envelope of a response: the response itself, or an object
    /// it wraps (`response`, `message`, `data`, `result`). `outer` is the
    /// event or body as a whole.
    pub fn observe(&mut self, v: &Value, outer: bool) {
        let r = &mut self.reported;
        if let Some(usage) = v.get("usage").filter(|u| u.is_object()) {
            // Anthropic counts the server tools it ran in `server_tool_use`.
            let server = &usage["server_tool_use"];
            high(&mut r.web_search, count(server, "web_search_requests"));
            high(&mut r.web_fetch, count(server, "web_fetch_requests"));
            high(
                &mut r.code_execution,
                count(server, "code_execution_requests"),
            );
            // xAI counts each of its tools, and what the response cost.
            let details = &usage["server_side_tool_usage_details"];
            high(&mut r.web_search, count(details, "web_search_calls"));
            high(&mut r.x_search, count(details, "x_search_calls"));
            high(&mut r.x_posts, count(details, "x_posts_fetched"));
            high(&mut r.x_users, count(details, "x_users_fetched"));
            high(
                &mut r.code_execution,
                count(details, "code_interpreter_calls"),
            );
            high(
                &mut r.server_tools,
                count(usage, "num_server_side_tools_used"),
            );
            high(
                &mut r.cost_ticks,
                usage.get("cost_in_usd_ticks").and_then(Value::as_u64),
            );
        }
        // OpenAI counts the searches it charges for beside the usage.
        high(
            &mut r.web_search,
            count(&v["tool_usage"]["web_search"], "num_requests"),
        );
        if let Some(usage) = v.get("usageMetadata").filter(|u| u.is_object()) {
            high(
                &mut r.tool_prompt_tokens,
                usage.get("toolUsePromptTokenCount").and_then(Value::as_u64),
            );
        }
        if outer {
            // DeepSeek's OCR and ASR answer with what they read or heard.
            high(&mut r.pages, count(v, "page_count"));
            high(
                &mut r.audio_ms,
                v.get("duration_ms").and_then(Value::as_u64),
            );
        }
        for query in v["candidates"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|c| c["groundingMetadata"]["webSearchQueries"].as_array())
            .flatten()
            .filter_map(Value::as_str)
        {
            Self::insert(&mut self.queries, &mut self.partial, query);
        }
        let items = v["output"].as_array().into_iter().flatten();
        for item in items.chain(Some(&v["item"]).filter(|i| i.is_object())) {
            self.call(item);
        }
    }
    fn insert(set: &mut HashSet<u64>, partial: &mut bool, text: &str) {
        if set.len() < DISTINCT {
            set.insert(digest(text));
        } else if !set.contains(&digest(text)) {
            *partial = true;
        }
    }
    /// An item of a response that is a search the provider ran: OpenAI's
    /// and xAI's `web_search_call` that searched (not one that opened or
    /// read a page), xAI's `x_search_call`, and its custom tool calls whose
    /// id starts `xs_`, which are searches of X. Each is counted once, by
    /// its id, however many events repeat it.
    fn call(&mut self, item: &Value) {
        let call_id = item["call_id"].as_str().unwrap_or("");
        let Some(id) = item["id"]
            .as_str()
            .filter(|id| !id.is_empty())
            .or(Some(call_id).filter(|id| !id.is_empty()))
        else {
            return;
        };
        let set = match item["type"].as_str() {
            Some("web_search_call") if item["action"]["type"] == "search" => &mut self.web_calls,
            Some("x_search_call") => &mut self.x_calls,
            Some("custom_tool_call") if call_id.starts_with("xs_") => &mut self.x_calls,
            _ => return,
        };
        Self::insert(set, &mut self.partial, id);
    }
    /// What was counted. `partial` says the response was not read whole.
    pub fn tool_use(&self, partial: bool) -> ToolUse {
        let r = &self.reported;
        let distinct = |set: &HashSet<u64>| u32::try_from(set.len()).unwrap_or(u32::MAX);
        ToolUse {
            web_search: r.web_search.unwrap_or_else(|| distinct(&self.web_calls)),
            x_search: r.x_search.unwrap_or_else(|| distinct(&self.x_calls)),
            x_posts: r.x_posts.unwrap_or(0),
            x_users: r.x_users.unwrap_or(0),
            web_fetch: r.web_fetch.unwrap_or(0),
            code_execution: r.code_execution.unwrap_or(0),
            server_tools: r.server_tools.unwrap_or(0),
            grounding_queries: distinct(&self.queries),
            tool_prompt_tokens: r.tool_prompt_tokens,
            upstream_cost_usd: r
                .cost_ticks
                .map(|ticks| Decimal::from_i128_with_scale(i128::from(ticks), 10).normalize()),
            pages: r.pages,
            audio_ms: r.audio_ms,
            characters: r.characters,
            evidence: if partial || self.partial {
                Evidence::Partial
            } else {
                Evidence::Complete
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn counts_are_kept_as_short_camel_case_json_and_read_back() {
        let tool_use = ToolUse {
            web_search: 2,
            x_posts: 7,
            upstream_cost_usd: Some(Decimal::new(1583, 5)),
            evidence: Evidence::Partial,
            ..ToolUse::default()
        };
        let value = serde_json::to_value(&tool_use).unwrap();
        assert_eq!(
            value,
            json!({"webSearch": 2, "xPosts": 7, "upstreamCostUsd": "0.01583", "evidence": "partial"})
        );
        assert_eq!(serde_json::from_value::<ToolUse>(value).unwrap(), tool_use);
        assert_eq!(serde_json::to_value(ToolUse::default()).unwrap(), json!({}));
        assert!(ToolUse::default().is_empty());
        assert!(ToolUse {
            evidence: Evidence::Partial,
            ..ToolUse::default()
        }
        .is_empty());
        assert!(!tool_use.is_empty());
    }

    #[test]
    fn search_evidence_and_sums() {
        let web = ToolUse {
            grounding_queries: 1,
            ..ToolUse::default()
        };
        assert!(web.searched_web() && !web.searched_x());
        let x = ToolUse {
            x_users: 1,
            upstream_cost_usd: Some(Decimal::new(1, 2)),
            tool_prompt_tokens: Some(5),
            ..ToolUse::default()
        };
        assert!(x.searched_x() && !x.searched_web());
        let mut sum = x.clone();
        sum.add(&ToolUse {
            x_users: 2,
            upstream_cost_usd: Some(Decimal::new(2, 2)),
            evidence: Evidence::Partial,
            ..ToolUse::default()
        });
        assert_eq!(sum.x_users, 3);
        assert_eq!(sum.upstream_cost_usd, Some(Decimal::new(3, 2)));
        assert_eq!(sum.tool_prompt_tokens, Some(5));
        assert_eq!(sum.evidence, Evidence::Partial);
    }

    #[test]
    fn calls_are_counted_once_by_id_and_only_searches_count() {
        let mut tally = ToolTally::default();
        let search = json!({"type": "web_search_call", "id": "ws_1", "action": {"type": "search"}});
        let open =
            json!({"type": "web_search_call", "id": "ws_2", "action": {"type": "open_page"}});
        let added = json!({"type": "web_search_call", "id": "ws_3", "status": "in_progress"});
        tally.observe(
            &json!({"type": "response.output_item.added", "item": added}),
            true,
        );
        tally.observe(
            &json!({"type": "response.output_item.done", "item": search}),
            true,
        );
        tally.observe(&json!({"output": [search, open]}), false);
        tally.observe(
            &json!({"item": {"type": "custom_tool_call", "call_id": "xs_1", "name": "x_keyword_search"}}),
            true,
        );
        tally.observe(
            &json!({"item": {"type": "custom_tool_call", "call_id": "call_1", "name": "lookup"}}),
            true,
        );
        let counted = tally.tool_use(false);
        assert_eq!(counted.web_search, 1);
        assert_eq!(counted.x_search, 1);
        assert_eq!(counted.evidence, Evidence::Complete);
        assert_eq!(tally.tool_use(true).evidence, Evidence::Partial);
    }
}
