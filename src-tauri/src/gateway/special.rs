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
/// The searches of the web whose use a response counts (`ToolUse`):
/// DeepSeek's own is not among them, and is never judged by it.
const COUNTED: [HostedTool; 2] = [HostedTool::WebSearch, HostedTool::GoogleSearch];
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
    /// Codex's search endpoint: `results`, empty or not, or an `output`
    /// that is not an empty text.
    Alpha,
    /// A hosted search of the web, of X, or of either where both are
    /// declared and neither is named; `forced` where the request names a
    /// tool to be called or requires one.
    Hosted { web: bool, x: bool, forced: bool },
}
impl Expected {
    /// The request cannot be served without the search: a call of Codex's
    /// search endpoint, or a search the request names or requires. A model
    /// may answer one that declares searches alone without them, so that a
    /// response shows none says nothing of what its provider serves.
    pub(super) fn forced(self) -> bool {
        match self {
            Self::Alpha => true,
            Self::Hosted { forced, .. } => forced,
        }
    }
    /// The abilities a provider is taken not to have when its answer shows
    /// none of what was expected.
    pub(super) fn abilities(self) -> Needs {
        match self {
            Self::Alpha => Needs::of(&[Ability::AlphaSearch]),
            Self::Hosted { web, x, .. } => {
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
/// search: a call of Codex's search endpoint (one that `needs` it), a
/// request that names a search to be called, or one that declares nothing
/// but searches. A request a model may answer without searching is judged
/// by nothing, and neither is one whose search no response counts.
pub(super) fn expected(needs: Needs, hints: Option<&RequestHints>) -> Option<Expected> {
    if needs.contains(Ability::AlphaSearch) {
        return Some(Expected::Alpha);
    }
    let tools = &hints?.tools;
    let x_named = tools.forces(HostedTool::XSearch);
    let (web, x) = if x_named || WEB.iter().any(|tool| tools.forces(*tool)) {
        (COUNTED.iter().any(|tool| tools.forces(*tool)), x_named)
    } else if searches_alone(tools) && !tools.has(HostedTool::DeepseekWebSearch) {
        (
            COUNTED.iter().any(|tool| tools.has(*tool)),
            tools.has(HostedTool::XSearch),
        )
    } else {
        (false, false)
    };
    (web || x).then_some(Expected::Hosted {
        web,
        x,
        forced: tools.forced(),
    })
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
        Expected::Hosted { web, x, .. } => {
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

/// `route`'s provider answered a request that had to search without
/// searching: it is taken not to run that search, where it is set to tell,
/// for as long as it would be had it said so. Where the request only left
/// the search to the model, nothing is learned.
pub(super) fn learn_skipped(g: &super::Gateway, route: &super::Route, expected: Expected) {
    if !expected.forced() {
        return;
    }
    let now = std::time::SystemTime::now();
    for ability in expected.abilities().iter() {
        g.abilities()
            .learn_unsupported(&route.provider, ability, now);
    }
}

/// What the event of a request `route`'s provider did not serve as asked
/// says, by `basis`: none of it is held against the provider's health.
pub(super) fn details(basis: crate::events::ErrorBasis) -> crate::events::Details {
    crate::events::Details {
        error_basis: Some(basis),
        phase: Some(crate::events::Phase::Response),
        health_scope: Some(crate::events::HealthScope::Request),
        counted_failure: Some(false),
        ..Default::default()
    }
}

/// What the event of a search that was not run says where the request left
/// it to the model.
pub(super) const UNFORCED: &str = "未强制搜索，未标记为不支持";

/// The event of a search `route`'s provider did not run, told apart from
/// the attempt's own outcome.
pub(super) fn skipped_event(
    g: &super::Gateway,
    route: &super::Route,
    expected: Expected,
    model: Option<&str>,
    action: crate::events::Action,
    status: u16,
    attempt: usize,
) -> crate::events::Record {
    let reason = crate::events::Reason::ProtocolError;
    let mut details = details(crate::events::ErrorBasis::SearchSkipped);
    if !expected.forced() {
        details.message = Some(UNFORCED.to_owned());
    }
    details.local_code = serde_json::to_value(reason.code())
        .ok()
        .and_then(|v| v.as_str().map(str::to_owned));
    let mut event = crate::events::Record::new(
        Some(g.0.client),
        Some(&route.provider.id),
        model,
        reason,
        action,
        Some(status),
        Some(attempt.min(u32::MAX as usize) as u32),
    );
    event.details = details.sanitized();
    event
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

/// The tool model of DeepSeek's a text names.
pub(super) fn tool_model(text: &str) -> Option<&'static str> {
    let text = text.to_ascii_lowercase();
    TOOL_MODELS.into_iter().find(|model| text.contains(model))
}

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
    (text("code") == "model_not_found" && tool_model(&message).is_some())
        || message.contains("only available for openai and composite groups")
        || (text("type") == "not_found_error" && message.contains("tools api"))
}

/// What a provider that answered it has no endpoint or hosted tool a request
/// needs (`unsupported`) is taken to lack, of what the request `asked` for
/// itself: the ability of the endpoint it calls, or of the hosted tools it
/// declares. What keeps the resources it names is no part of it. Where it
/// declares X's search beside a search of the web, the answer cannot tell
/// which of the two is missing: X's, which far fewer providers have, is
/// taken to be, and the web's is left to a request that asks for it alone.
pub(super) fn lacking(asked: Needs) -> Needs {
    if !asked.contains(Ability::XSearch) {
        return asked;
    }
    asked
        .iter()
        .filter(|ability| *ability != Ability::HostedSearch)
        .fold(Needs::NONE, Needs::with)
}

/// Where a call of one of DeepSeek Harness's tools goes at a provider whose
/// API is at `base`: `/v1/tools/<tool>` under the provider's address, less
/// the version and Anthropic-compatible path its conversations go to. Any
/// other path, a relay's own prefix, is kept. So do DeepSeek's files: at
/// `/v1/files` whether the client asked for them under `/v1` or not, and in
/// Anthropic's shape at `/anthropic/v1/files`.
pub(super) fn tool_target(
    base: &str,
    incoming: &hyper::Uri,
) -> Result<hyper::Uri, Box<dyn std::error::Error + Send + Sync>> {
    let mut url = url::Url::parse(base)?;
    super::model::normalize_api_path(&mut url);
    let mut path = url.path().trim_end_matches('/').to_owned();
    while let Some((rest, last)) = path.rsplit_once('/') {
        let version = last
            .strip_prefix('v')
            .is_some_and(|v| v.as_bytes().first().is_some_and(u8::is_ascii_digit));
        if !version && last != "anthropic" {
            break;
        }
        path = rest.to_owned();
    }
    if incoming.path().starts_with("/anthropic/") {
        url.set_path(&format!("{path}{}", incoming.path()));
    } else {
        let tool = incoming
            .path()
            .strip_prefix("/v1")
            .unwrap_or(incoming.path());
        url.set_path(&format!("{path}/v1{tool}"));
    }
    url.set_query(incoming.query());
    Ok(url.as_str().parse()?)
}

#[cfg(test)]
#[path = "special_tests.rs"]
mod http_tests;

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
        let needs = needs(None, Operation::Model, Some(&hints));
        (needs, expected(needs, Some(&hints)))
    }
    const fn hosted(web: bool, x: bool, forced: bool) -> Expected {
        Expected::Hosted { web, x, forced }
    }
    const WEB_ONLY: Expected = hosted(true, false, true);
    const WEB_ALONE: Expected = hosted(true, false, false);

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
        // Claude Code's search: the dated tool alone, left to the model.
        assert_eq!(
            of(json!({
                "model": "claude-fixture", "max_tokens": 32,
                "tools": [{"type": "web_search_20250305", "name": "web_search", "max_uses": 8}],
                "messages": [{"role": "user", "content": "fixture"}]
            })),
            (hosted, Some(WEB_ALONE))
        );
        // Claude Code's search as it names the tool.
        assert_eq!(
            of(json!({
                "model": "claude-fixture", "max_tokens": 32,
                "tools": [{"type": "web_search_20250305", "name": "web_search", "max_uses": 8}],
                "tool_choice": {"type": "tool", "name": "web_search"},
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
            (hosted, Some(WEB_ALONE))
        );
        // A search named among functions must run all the same.
        assert_eq!(
            of(json!({
                "model": "fixture", "tool_choice": {"type": "web_search"},
                "tools": [{"type": "function", "name": "fixture"}, {"type": "web_search"}]
            })),
            (hosted, Some(WEB_ONLY))
        );
        // DeepSeek's search must run as well; no response counts it, so
        // nothing judges whether it did.
        assert_eq!(
            of(json!({
                "model": "deepseek-fixture",
                "tool_choice": {"type": "function", "function": {"name": "deepseek_web_search"}},
                "tools": [{"type": "deepseek_web_search"}, {"type": "function", "function": {"name": "fixture"}}]
            })),
            (hosted, None)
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
            of(
                json!({"model": "grok-fixture", "tools": [{"type": "function", "name": "f"}, {"type": "web_search"}, {"type": "x_search"}]})
            ),
            (x, None)
        );
        // pi-web-access's xAI search: both, left to the model.
        assert_eq!(
            of(
                json!({"model": "grok-fixture", "tools": [{"type": "web_search"}, {"type": "x_search"}]})
            ),
            (
                x.with(Ability::HostedSearch),
                Some(hosted(true, true, false))
            )
        );
        assert_eq!(
            of(
                json!({"model": "grok-fixture", "tool_choice": "required", "tools": [{"type": "web_search"}, {"type": "x_search"}]})
            ),
            (
                x.with(Ability::HostedSearch),
                Some(hosted(true, true, true))
            )
        );
        assert_eq!(
            of(
                json!({"model": "grok-fixture", "tool_choice": {"type": "x_search"}, "tools": [{"type": "function", "name": "f"}, {"type": "x_search"}]})
            ),
            (x, Some(hosted(false, true, true)))
        );
        assert_eq!(
            hosted(true, true, false).abilities(),
            x.with(Ability::HostedSearch)
        );
        assert!(Expected::Alpha.forced());
    }

    #[test]
    fn codex_search_and_dsh_tools_need_their_endpoints() {
        assert_eq!(
            needs(None, Operation::WebSearch, None),
            Needs::of(&[Ability::AlphaSearch])
        );
        assert_eq!(
            expected(needs(None, Operation::WebSearch, None), None),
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
            expected(
                needs(Some(Delegated::WebSearch), Operation::WebSearch, None),
                None
            ),
            None
        );
        assert_eq!(needs(None, Operation::Model, None), Needs::NONE);
        assert_eq!(needs(None, Operation::Compaction, None), Needs::NONE);
    }

    /// What a whole response of `stream` read through the gateway's eyes
    /// shows of what was `expected`; `cut` ends it before its last bytes.
    fn judged(expected: Expected, stream: bool, body: &str, cut: usize) -> Verdict {
        let mut protocol = super::super::protocol::Protocol::new(stream);
        protocol.response(200, stream, "identity");
        for part in body.as_bytes()[..body.len() - cut].chunks(5) {
            protocol.feed(part);
        }
        protocol.finish(Some(200), "OK");
        verdict(expected, &protocol)
    }

    #[test]
    fn a_response_shows_the_search_it_ran_web_and_x_apart() {
        let answer = |items: Value| {
            json!({"id": "resp_fixture", "object": "response", "status": "completed",
                "model": "fixture", "output": items,
                "usage": {"input_tokens": 1, "output_tokens": 1, "total_tokens": 2}})
            .to_string()
        };
        let message = json!({"type": "message", "id": "msg_1", "role": "assistant",
            "content": [{"type": "output_text", "text": "fixture"}]});
        let web = json!({"type": "web_search_call", "id": "ws_1", "status": "completed",
            "action": {"type": "search", "query": "fixture"}});
        let x = json!({"type": "x_search_call", "id": "xs_1", "status": "completed"});
        let both = hosted(true, true, false);
        let x_only = hosted(false, true, true);
        for (expected, items, verdict) in [
            (WEB_ONLY, json!([message]), Verdict::Skipped),
            (WEB_ONLY, json!([web, message]), Verdict::Served),
            (WEB_ONLY, json!([x, message]), Verdict::Skipped),
            (x_only, json!([web, message]), Verdict::Skipped),
            (x_only, json!([x, message]), Verdict::Served),
            (both, json!([x, message]), Verdict::Served),
            (both, json!([message]), Verdict::Skipped),
        ] {
            assert_eq!(
                judged(expected, false, &answer(items.clone()), 0),
                verdict,
                "{expected:?} {items}"
            );
        }
        // One not read whole tells nothing.
        assert_eq!(
            judged(WEB_ONLY, false, &answer(json!([message])), 8),
            Verdict::Unknown
        );
        // Anthropic and Gemini count theirs.
        let claude = json!({"id": "msg_fixture", "type": "message", "role": "assistant",
            "content": [{"type": "text", "text": "fixture"}], "stop_reason": "end_turn",
            "usage": {"input_tokens": 1, "output_tokens": 1,
                "server_tool_use": {"web_search_requests": 1}}});
        assert_eq!(
            judged(WEB_ONLY, false, &claude.to_string(), 0),
            Verdict::Served
        );
        let gemini = json!({"candidates": [{"content": {"parts": [{"text": "fixture"}]},
            "finishReason": "STOP",
            "groundingMetadata": {"webSearchQueries": ["fixture"]}}],
            "usageMetadata": {"promptTokenCount": 1, "candidatesTokenCount": 1}});
        assert_eq!(
            judged(WEB_ONLY, false, &gemini.to_string(), 0),
            Verdict::Served
        );
    }

    #[test]
    fn codex_search_answers_with_results_empty_or_not_or_an_output_that_holds_something() {
        for (body, verdict) in [
            (json!({"results": []}), Verdict::Served),
            (
                json!({"results": [{"url": "https://example.invalid"}]}),
                Verdict::Served,
            ),
            (json!({"output": "fixture"}), Verdict::Served),
            (json!({"output": "x".repeat(8192)}), Verdict::Served),
            (json!({"output": []}), Verdict::Served),
            // As DeepSeek's endpoint answers a search it ran, and one that
            // found nothing.
            (
                json!({"output": "[{\"url\":\"https://example.invalid\"}]",
                    "results": [{"url": "https://example.invalid"}]}),
                Verdict::Served,
            ),
            (json!({"output": "", "results": []}), Verdict::Served),
            // And what it does not know how to run: an empty text alone.
            (json!({"output": ""}), Verdict::Skipped),
            (json!({"provider": "ordinary"}), Verdict::Skipped),
            (json!({}), Verdict::Skipped),
        ] {
            assert_eq!(
                judged(Expected::Alpha, false, &body.to_string(), 0),
                verdict,
                "{body}"
            );
        }
        assert_eq!(
            judged(Expected::Alpha, false, r#"{"provider":"ordinary"}"#, 3),
            Verdict::Unknown
        );
    }

    #[test]
    fn deepseek_tools_go_under_the_address_less_its_version_and_anthropic_path() {
        let search: hyper::Uri = "/v1/tools/search".parse().unwrap();
        for (base, target) in [
            (
                "https://api.deepseek.com",
                "https://api.deepseek.com/v1/tools/search",
            ),
            (
                "https://api.deepseek.com/",
                "https://api.deepseek.com/v1/tools/search",
            ),
            (
                "https://api.deepseek.com/v1",
                "https://api.deepseek.com/v1/tools/search",
            ),
            (
                "https://api.deepseek.com/anthropic",
                "https://api.deepseek.com/v1/tools/search",
            ),
            (
                "https://api.deepseek.com/anthropic/v1/messages",
                "https://api.deepseek.com/v1/tools/search",
            ),
            (
                "https://relay.example.invalid/tenant/v1",
                "https://relay.example.invalid/tenant/v1/tools/search",
            ),
            (
                "https://relay.example.invalid/tenant/anthropic/v1",
                "https://relay.example.invalid/tenant/v1/tools/search",
            ),
            (
                "https://relay.example.invalid/tenant/anthropic",
                "https://relay.example.invalid/tenant/v1/tools/search",
            ),
            (
                "https://relay.example.invalid/api/v1/",
                "https://relay.example.invalid/api/v1/tools/search",
            ),
            (
                "http://127.0.0.1:8080/v1",
                "http://127.0.0.1:8080/v1/tools/search",
            ),
        ] {
            assert_eq!(
                tool_target(base, &search).unwrap().to_string(),
                target,
                "{base}"
            );
        }
        let fetch: hyper::Uri = "/v1/tools/fetch?fixture=1".parse().unwrap();
        assert_eq!(
            tool_target("https://relay.example.invalid/tenant/anthropic", &fetch)
                .unwrap()
                .to_string(),
            "https://relay.example.invalid/tenant/v1/tools/fetch?fixture=1"
        );
        // DeepSeek's OCR, speech and files beside them, its Anthropic-shaped
        // files where Anthropic's API is.
        for (incoming, target) in [
            ("/v1/tools/tts", "https://api.deepseek.com/v1/tools/tts"),
            ("/files", "https://api.deepseek.com/v1/files"),
            (
                "/v1/files/file-api-x",
                "https://api.deepseek.com/v1/files/file-api-x",
            ),
            (
                "/anthropic/v1/files?limit=20",
                "https://api.deepseek.com/anthropic/v1/files?limit=20",
            ),
        ] {
            assert_eq!(
                tool_target(
                    "https://api.deepseek.com/anthropic",
                    &incoming.parse().unwrap()
                )
                .unwrap()
                .to_string(),
                target,
                "{incoming}"
            );
        }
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
