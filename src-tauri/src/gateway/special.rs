//! What a request asks of its provider beyond a model: a special endpoint of
//! the client's (Codex's search, DeepSeek Harness's web tools) or a search
//! the provider must run itself; how a provider answers that it has no such
//! endpoint; and whether a response shows the search was run at all.
use super::{
    ability::Needs,
    declared::{DeclaredTools, HostedTool, ToolChoice},
    model::{Ability, Delegated},
    replay::RequestHints,
};
use crate::usage::model::{Evidence, Operation};
use serde_json::Value;

/// The hosted tools that search the web, in each protocol's words.
const WEB: [HostedTool; 3] = [
    HostedTool::WebSearch,
    HostedTool::GoogleSearch,
    HostedTool::DeepseekWebSearch,
];
/// Every hosted search, of the web or of X.
const SEARCHES: [HostedTool; 4] = [
    HostedTool::WebSearch,
    HostedTool::XSearch,
    HostedTool::GoogleSearch,
    HostedTool::DeepseekWebSearch,
];

/// The request is a call of Codex's own search endpoint: one counted as a
/// search that is no tool of DeepSeek Harness's.
pub(super) fn alpha(tool: Option<Delegated>, operation: Operation) -> bool {
    tool.is_none() && operation == Operation::WebSearch
}

/// The request declares nothing but hosted searches, to be used.
fn searches_alone(tools: &DeclaredTools) -> bool {
    tools.choice != ToolChoice::None && tools.only(&SEARCHES)
}

/// The request must have the web searched: it names a web search to be
/// called, or declares only searches, a web search among them.
pub(super) fn forced_web(tools: &DeclaredTools) -> bool {
    WEB.iter().any(|tool| tools.forces(*tool))
        || (searches_alone(tools) && WEB.iter().any(|tool| tools.has(*tool)))
}

/// What a request needs of its provider beyond a model. A call of Codex's
/// search needs the endpoint, one of DeepSeek Harness's tools the tool; a
/// request that must have the web searched needs a provider that runs the
/// search, and one that declares X's search, used or not, one that has it.
/// A search a model may use as it sees fit asks nothing: a conversation that
/// declares one goes wherever it would.
pub(super) fn needs(
    tool: Option<Delegated>,
    operation: Operation,
    hints: Option<&RequestHints>,
) -> Needs {
    let mut needs = Needs::of_tool(tool);
    if alpha(tool, operation) {
        needs = needs.with(Ability::AlphaSearch);
    }
    if let Some(tools) = hints.map(|hints| &hints.tools) {
        if forced_web(tools) {
            needs = needs.with(Ability::HostedSearch);
        }
        if tools.has(HostedTool::XSearch) {
            needs = needs.with(Ability::XSearch);
        }
    }
    needs
}

/// What a response must show to have served a request that asked for a
/// search: Codex's search endpoint its answer, a hosted search that it ran.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Expected {
    /// Codex's search endpoint: an `output` or `results`, empty or not.
    Alpha,
    /// A hosted search of the web, of X, or of either where both are
    /// declared and neither is named.
    Hosted { web: bool, x: bool },
}
impl Expected {
    /// The abilities a provider is taken not to have when its answer shows
    /// none of what was expected.
    pub(super) fn abilities(self) -> Needs {
        match self {
            Self::Alpha => Needs::of(&[Ability::AlphaSearch]),
            Self::Hosted { web, x } => {
                let mut needs = Needs::NONE;
                if web {
                    needs = needs.with(Ability::HostedSearch);
                }
                if x {
                    needs = needs.with(Ability::XSearch);
                }
                needs
            }
        }
    }
}

/// What a response must show of a request that cannot be served without a
/// search: a call of Codex's search endpoint, a request that names a search
/// to be called, or one that declares nothing but searches. A request a
/// model may answer without searching is judged by nothing.
pub(super) fn expected(
    tool: Option<Delegated>,
    operation: Operation,
    hints: Option<&RequestHints>,
) -> Option<Expected> {
    if alpha(tool, operation) {
        return Some(Expected::Alpha);
    }
    let tools = &hints?.tools;
    let x_named = tools.forces(HostedTool::XSearch);
    let web_named = WEB.iter().any(|tool| tools.forces(*tool));
    let (web, x) = if web_named || x_named {
        (web_named, x_named)
    } else if searches_alone(tools) {
        (
            WEB.iter().any(|tool| tools.has(*tool)),
            tools.has(HostedTool::XSearch),
        )
    } else {
        (false, false)
    };
    (web || x).then_some(Expected::Hosted { web, x })
}

/// What a successful response shows of the search it was expected to run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Verdict {
    /// It ran it, or answered as the endpoint does: an empty answer is one.
    Served,
    /// It shows none: the provider took the request and did not search.
    Skipped,
    /// It was not read whole, and tells nothing either way.
    Unknown,
}

/// Judges a successful response of `protocol` against what was `expected`.
pub(super) fn verdict(expected: Expected, protocol: &super::protocol::Protocol) -> Verdict {
    let observation = &protocol.observation;
    match expected {
        Expected::Alpha => {
            if observation.incomplete || observation.truncated {
                Verdict::Unknown
            } else if observation.output_field || observation.search_results.is_some() {
                Verdict::Served
            } else {
                Verdict::Skipped
            }
        }
        Expected::Hosted { web, x } => {
            let used = protocol.tool_use();
            if used.evidence == Evidence::Partial {
                Verdict::Unknown
            } else if (web && used.searched_web()) || (x && used.searched_x()) {
                Verdict::Served
            } else {
                Verdict::Skipped
            }
        }
    }
}

/// The tool models of DeepSeek's applications, which a relay that has no
/// channel for them names as models it lacks.
const TOOL_MODELS: [&str; 5] = [
    "deepseek-search",
    "deepseek-fetch",
    "deepseek-ocr",
    "deepseek-asr",
    "deepseek-tts",
];

/// Whether a provider answered a request for a special endpoint or hosted
/// tool that it has no such thing, rather than that the request was wrong:
/// a 404, 405 or 501 that is no JSON (a router's own page); a relay naming
/// a tool model it has no channel for; Sub2API's answer to Codex's search
/// outside OpenAI groups, and to DeepSeek's tools on another platform.
/// `body` is the whole answer, decoded.
pub(super) fn unsupported(status: u16, body: &[u8]) -> bool {
    let Ok(value) = serde_json::from_slice::<Value>(body) else {
        return matches!(status, 404 | 405 | 501);
    };
    let error = value.get("error").filter(|error| error.is_object());
    let text = |key: &str| {
        error
            .and_then(|error| error.get(key))
            .or_else(|| value.get(key))
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_ascii_lowercase()
    };
    let message = text("message");
    (text("code") == "model_not_found" && TOOL_MODELS.iter().any(|m| message.contains(m)))
        || message.contains("only available for openai and composite groups")
        || (text("type") == "not_found_error" && message.contains("tools api"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn hints(body: Value) -> RequestHints {
        let mut projector = super::super::metadata::Projector::default();
        projector.feed(body.to_string().as_bytes());
        RequestHints::from_value(projector.finish().unwrap(), true).unwrap()
    }
    fn of(body: Value) -> (Needs, Option<Expected>) {
        let hints = hints(body);
        (
            needs(None, Operation::Model, Some(&hints)),
            expected(None, Operation::Model, Some(&hints)),
        )
    }
    const WEB_ONLY: Expected = Expected::Hosted {
        web: true,
        x: false,
    };

    #[test]
    fn a_search_that_must_run_needs_a_provider_that_runs_it() {
        let hosted = Needs::of(&[Ability::HostedSearch]);
        // pi-web-access's OpenAI search: a required web search.
        assert_eq!(
            of(json!({
                "model": "gpt-fixture", "stream": true, "tool_choice": "required",
                "tools": [{"type": "web_search"}],
                "include": ["web_search_call.action.sources"],
                "input": [{"role": "user", "content": [{"type": "input_text", "text": "fixture"}]}]
            })),
            (hosted, Some(WEB_ONLY))
        );
        // Claude Code's search: the dated tool alone.
        assert_eq!(
            of(json!({
                "model": "claude-fixture", "max_tokens": 32,
                "tools": [{"type": "web_search_20250305", "name": "web_search", "max_uses": 8}],
                "messages": [{"role": "user", "content": "fixture"}]
            })),
            (hosted, Some(WEB_ONLY))
        );
        // Gemini's grounding alone, as pi-web-access and Antigravity send it.
        assert_eq!(
            of(json!({
                "contents": [{"role": "user", "parts": [{"text": "fixture"}]}],
                "tools": [{"google_search": {}}]
            })),
            (hosted, Some(WEB_ONLY))
        );
        // A search named among functions must run all the same.
        assert_eq!(
            of(json!({
                "model": "fixture", "tool_choice": {"type": "web_search"},
                "tools": [{"type": "function", "name": "fixture"}, {"type": "web_search"}]
            })),
            (hosted, Some(WEB_ONLY))
        );
        assert_eq!(
            of(json!({
                "model": "deepseek-fixture",
                "tool_choice": {"type": "function", "function": {"name": "deepseek_web_search"}},
                "tools": [{"type": "deepseek_web_search"}, {"type": "function", "function": {"name": "fixture"}}]
            }))
            .0,
            hosted
        );
    }

    #[test]
    fn a_search_a_model_may_skip_needs_nothing_but_x_needs_x() {
        // A conversation's own tools, a web search among them, to use or not.
        for body in [
            json!({"model": "fixture", "tools": [{"type": "function", "name": "fixture"}, {"type": "web_search"}]}),
            json!({"model": "fixture", "tool_choice": "auto", "tools": [{"type": "function", "name": "f"}, {"type": "web_search_20250305"}]}),
            json!({"model": "fixture", "tool_choice": "none", "tools": [{"type": "web_search"}]}),
            json!({"model": "fixture", "tool_choice": "required", "tools": [{"type": "function", "name": "f"}, {"type": "web_search"}]}),
            json!({"model": "fixture", "input": "fixture"}),
        ] {
            assert_eq!(of(body.clone()), (Needs::NONE, None), "{body}");
        }
        // X's search, declared at all, needs a provider that has it; it is
        // expected to run only where it is named or alone with searches.
        let x = Needs::of(&[Ability::XSearch]);
        assert_eq!(
            of(json!({"model": "grok-fixture", "tools": [{"type": "function", "name": "f"}, {"type": "web_search"}, {"type": "x_search"}]})),
            (x, None)
        );
        assert_eq!(
            of(json!({"model": "grok-fixture", "tools": [{"type": "web_search"}, {"type": "x_search"}]})),
            (
                x.with(Ability::HostedSearch),
                Some(Expected::Hosted { web: true, x: true })
            )
        );
        assert_eq!(
            of(json!({"model": "grok-fixture", "tool_choice": {"type": "x_search"}, "tools": [{"type": "function", "name": "f"}, {"type": "x_search"}]})),
            (x, Some(Expected::Hosted { web: false, x: true }))
        );
        assert_eq!(
            Expected::Hosted { web: true, x: true }.abilities(),
            x.with(Ability::HostedSearch)
        );
    }

    #[test]
    fn codex_search_and_dsh_tools_need_their_endpoints() {
        assert_eq!(
            needs(None, Operation::WebSearch, None),
            Needs::of(&[Ability::AlphaSearch])
        );
        assert_eq!(
            expected(None, Operation::WebSearch, None),
            Some(Expected::Alpha)
        );
        assert_eq!(
            needs(Some(Delegated::WebSearch), Operation::WebSearch, None),
            Needs::of(&[Ability::ToolSearch])
        );
        assert_eq!(
            needs(Some(Delegated::WebFetch), Operation::WebFetch, None),
            Needs::of(&[Ability::ToolFetch])
        );
        assert_eq!(
            expected(Some(Delegated::WebSearch), Operation::WebSearch, None),
            None
        );
        assert_eq!(needs(None, Operation::Model, None), Needs::NONE);
        assert_eq!(needs(None, Operation::Compaction, None), Needs::NONE);
    }

    #[test]
    fn an_endpoint_a_provider_lacks_is_told_from_a_request_it_got_wrong() {
        // A router's own page, of whatever kind.
        for status in [404, 405, 501] {
            assert!(unsupported(status, b"404 page not found"), "{status}");
            assert!(unsupported(status, b""), "{status}");
            assert!(unsupported(status, b"<html>Not Found</html>"), "{status}");
        }
        for status in [400, 403, 413, 422, 500, 502] {
            assert!(!unsupported(status, b"404 page not found"), "{status}");
        }
        // New API without a channel for the tool model.
        let new_api = json!({"error": {"code": "model_not_found", "type": "new_api_error",
            "message": "Model deepseek-search is not configured for any group available to this request"}});
        assert!(unsupported(404, new_api.to_string().as_bytes()));
        assert!(unsupported(503, new_api.to_string().as_bytes()));
        // A conversation's model it lacks is the model's, as it always was.
        let chat_model = json!({"error": {"code": "model_not_found", "message": "Model gpt-fixture is not configured"}});
        assert!(!unsupported(404, chat_model.to_string().as_bytes()));
        // Sub2API, for Codex's search and for DeepSeek's tools.
        let alpha = json!({"error": {"type": "invalid_request_error",
            "message": "Codex alpha search is only available for OpenAI and Composite groups"}});
        assert!(unsupported(404, alpha.to_string().as_bytes()));
        assert!(unsupported(400, alpha.to_string().as_bytes()));
        let tools = json!({"error": {"type": "not_found_error",
            "message": "DeepSeek tools API is not supported for this platform"}});
        assert!(unsupported(404, tools.to_string().as_bytes()));
        // DeepSeek's own fetch that found no page answers in JSON: that is
        // the request's, and goes back to the client.
        let no_page = json!({"error": {"message": "Failed to fetch the page content", "type": "invalid_request_error", "param": null, "code": "invalid_request_error"}});
        assert!(!unsupported(404, no_page.to_string().as_bytes()));
        let anthropic_404 = json!({"type": "error", "error": {"type": "not_found_error", "message": "model: fixture"}});
        assert!(!unsupported(404, anthropic_404.to_string().as_bytes()));
    }
}
