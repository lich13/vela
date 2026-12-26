//! Requests a client makes beside its conversation, and the queues of
//! providers set to take them from the ordinary one. There are five queues:
//! the ordinary one, and those of the providers that take compactions, that
//! take web searches, that take the fetching of web pages and that take
//! auxiliary requests, each in list order: the providers that take nothing
//! else first, then those of the ordinary queue.
//! A request of a kind that has a queue goes from one provider of it to the
//! next, and to the ordinary queue once none of them served it.
use super::{
    declared::HostedTool,
    model::{Delegate, Delegated},
    replay::RequestHints,
    routing::Requirement,
    ClientId, Route,
};
use crate::usage::model::Operation;

/// What Codex says a thread is for. These threads are the client's own
/// errands: reviewing a command before it runs, writing memories, naming or
/// recapping a thread, suggesting what to ask next. A thread the user or an
/// agent works in is not on the list, and neither is a purpose not seen yet.
const CODEX_THREADS: &[&str] = &[
    "guardian_review",
    "memory_consolidation",
    "thread_title",
    "system",
    "ambient_suggestions",
];
/// The same errands, named by the agent that runs them.
const CODEX_AGENTS: &[&str] = &["guardian", "memory_consolidation"];

#[derive(serde::Deserialize)]
struct TurnMetadata {
    #[serde(default)]
    thread_source: Option<String>,
    #[serde(default)]
    request_kind: Option<String>,
}

/// The agents Codex says the request is run by.
fn codex_agents(headers: &hyper::HeaderMap) -> impl Iterator<Item = &str> {
    headers
        .get_all("x-openai-subagent")
        .iter()
        .filter_map(|value| value.to_str().ok())
        .map(str::trim)
}
/// What Codex says of the turn the request is part of.
fn codex_turns(headers: &hyper::HeaderMap) -> impl Iterator<Item = TurnMetadata> + '_ {
    headers
        .get_all("x-codex-turn-metadata")
        .iter()
        .filter(|value| value.len() <= 64 * 1024)
        .filter_map(|value| serde_json::from_slice::<TurnMetadata>(value.as_bytes()).ok())
}
fn codex_auxiliary(headers: &hyper::HeaderMap) -> bool {
    codex_agents(headers).any(|agent| CODEX_AGENTS.contains(&agent))
        || codex_turns(headers).any(|metadata| {
            metadata.request_kind.as_deref() == Some("memory")
                || metadata
                    .thread_source
                    .as_deref()
                    .is_some_and(|source| CODEX_THREADS.contains(&source))
        })
}
/// Whether the request is Codex's review of a command it is about to run:
/// one of the errands `codex_auxiliary` tells, named by the guardian agent
/// that runs it or by the thread it runs in.
pub(super) fn codex_review(headers: &hyper::HeaderMap) -> bool {
    codex_agents(headers).any(|agent| agent == "guardian")
        || codex_turns(headers)
            .any(|metadata| metadata.thread_source.as_deref() == Some("guardian_review"))
}
/// Whether a provider set to take requests of `kind` leaves this one to the
/// others: Codex's `review` of a command, where the provider is set to.
pub(super) fn leaves(delegate: &Delegate, kind: Delegated, review: bool) -> bool {
    review && kind == Delegated::Auxiliary && delegate.auxiliary_skips_review
}

/// Whether Claude Code marks the request as an errand of its own (a title, a
/// summary) rather than a turn of the conversation.
pub(super) fn claude_auxiliary(headers: &hyper::HeaderMap) -> bool {
    headers
        .get("x-claude-code-request-class")
        .and_then(|value| value.to_str().ok())
        .is_some_and(|class| class.trim().eq_ignore_ascii_case("auxiliary"))
}

/// The web tool of DeepSeek Harness that answers at `path`. The client calls
/// its search and its fetch at addresses of their own, beside the one its
/// conversations go to.
pub(super) fn dsh_tool_path(path: &str) -> Option<Delegated> {
    match path {
        "/v1/tools/search" => Some(Delegated::WebSearch),
        "/v1/tools/fetch" => Some(Delegated::WebFetch),
        _ => None,
    }
}
/// The web tool a request is a call of: a POST of DeepSeek Harness's to the
/// tool's address. Everything that sets such a request apart goes by this
/// one test: it names no model and is held to no list of models, it is
/// counted as a search or a fetch and charged by the request, it says
/// nothing of the client's own traffic, and what goes wrong with it is the
/// tool's and not the provider's. No other client has these addresses.
pub(super) fn dsh_tool(client: ClientId, method: &hyper::Method, path: &str) -> Option<Delegated> {
    (client == ClientId::Dsh && *method == hyper::Method::POST)
        .then(|| dsh_tool_path(path))
        .flatten()
}
/// What a tool is called wherever it stands beside the models: in the usage
/// it is counted under, and in the health a provider keeps of it.
pub(super) fn tool_name(kind: Delegated) -> Option<&'static str> {
    match kind {
        Delegated::WebSearch => Some(Operation::WebSearch.as_str()),
        Delegated::WebFetch => Some(Operation::WebFetch.as_str()),
        Delegated::Compaction | Delegated::Auxiliary => None,
    }
}

/// Whether the request is a web search of the client's, whether or not a
/// provider is set to take searches. Codex searches on a path of its own and
/// sends there what must be searched; pi-web-access asks it for a response
/// that must search the web. Claude Code's search tool sends a message that
/// declares a `web_search_…` tool; pi's conversations through the same
/// gateway are pi's, never searches. Grok Build's search tool and
/// pi-web-access send a response whose only tools are searches of the web
/// and of X; a turn of Grok's that declares them beside its others is the
/// conversation. Antigravity and pi-web-access ask Gemini to ground an
/// answer in Google's search and declare nothing else.
pub(super) fn search(
    client: ClientId,
    caller: ClientId,
    parts: &hyper::http::request::Parts,
    operation: Operation,
    hints: Option<&RequestHints>,
) -> bool {
    let path = parts.uri.path().trim_end_matches('/');
    let responses = matches!(path, "/responses" | "/v1/responses");
    let Some(tools) = hints.map(|hints| &hints.tools) else {
        return client == ClientId::Codex && operation == Operation::WebSearch;
    };
    let forced = tools.forces(HostedTool::WebSearch);
    match client {
        ClientId::Codex => operation == Operation::WebSearch || (responses && forced),
        ClientId::Claude => {
            path == "/v1/messages" && caller != ClientId::Pi && tools.has(HostedTool::WebSearch)
        }
        ClientId::Grok => {
            responses && (forced || tools.only(&[HostedTool::WebSearch, HostedTool::XSearch]))
        }
        ClientId::Agy => {
            super::gemini::model(path).is_some()
                && !super::gemini::counts(path)
                && (tools.forces(HostedTool::GoogleSearch)
                    || tools.only(&[HostedTool::GoogleSearch]))
        }
        _ => false,
    }
}

/// The kind of request this is, when it is one a provider can take over.
/// Codex and Claude Code name their compactions and errands themselves: Codex
/// in its thread metadata, Claude Code in the request class it sends while
/// the gateway manages its settings. A web search is told by `search`, and
/// DeepSeek Harness calls its two web tools at addresses of their own.
///
/// A request of two kinds is the one that comes first: a compaction, then a
/// search, then an errand. A search or a fetch is one only while `taken`
/// says a provider is set to take that kind: Claude Code classes its searches
/// as errands, and with no such provider they stay the errands they were; a
/// tool of DeepSeek Harness is then a request of the ordinary queue.
pub(super) fn class(
    client: ClientId,
    caller: ClientId,
    parts: &hyper::http::request::Parts,
    operation: Operation,
    hints: Option<&RequestHints>,
    taken: impl Fn(Delegated) -> bool,
) -> Option<Delegated> {
    if parts.method != hyper::Method::POST {
        return None;
    }
    if client == ClientId::Dsh {
        return dsh_tool(client, &parts.method, parts.uri.path()).filter(|tool| taken(*tool));
    }
    if operation == Operation::Compaction {
        return matches!(client, ClientId::Codex | ClientId::Claude)
            .then_some(Delegated::Compaction);
    }
    let path = parts.uri.path().trim_end_matches('/');
    let auxiliary = match client {
        ClientId::Codex => {
            matches!(path, "/responses" | "/v1/responses") && codex_auxiliary(&parts.headers)
        }
        ClientId::Claude => path == "/v1/messages" && claude_auxiliary(&parts.headers),
        _ => false,
    };
    if search(client, caller, parts, operation, hints) && taken(Delegated::WebSearch) {
        Some(Delegated::WebSearch)
    } else {
        auxiliary.then_some(Delegated::Auxiliary)
    }
}

/// The provider a request is handed to, and what it runs the request on.
#[derive(Debug, PartialEq)]
pub(super) struct Taker {
    pub id: String,
    /// The model the request is routed as there: the one the provider names,
    /// or else the client's.
    pub model: Option<String>,
    /// The reasoning effort the provider names. It replaces the client's,
    /// which is the conversation's and not this request's to inherit.
    pub effort: Option<String>,
}

/// The provider `id` as a taker of `kind` and its health there, when `id` is
/// among `eligible` and its whitelist allows the model the request is routed as
/// there. A request that is `unnamed`, such as a Codex search, needs no model
/// unless the provider names one, and stays the requirement it was; a call of
/// a client's own tool runs on no model at all, whatever the provider names.
fn fit(
    id: &String,
    eligible: &[String],
    routes: &std::collections::HashMap<String, Route>,
    kind: Delegated,
    model: Option<&str>,
    unnamed: Option<&Requirement>,
) -> Option<(Taker, super::Health)> {
    if !eligible.contains(id) {
        return None;
    }
    let route = routes.get(id)?;
    let (named, effort) = route.delegate.takes(kind)?;
    let (named, effort) = if matches!(unnamed, Some(Requirement::Tool(_))) {
        (None, None)
    } else {
        (named, effort)
    };
    let routed = named.or(model);
    let requirement = match unnamed {
        Some(unnamed) if named.is_none() => unnamed.clone(),
        _ => Requirement::model(routed),
    };
    requirement
        .allows(route.provider.allowed_models.as_deref())
        .then(|| {
            (
                Taker {
                    id: id.clone(),
                    model: routed.map(str::to_owned),
                    effort: effort.map(str::to_owned),
                },
                route.health_for(&requirement),
            )
        })
}

/// Picks the provider next in the queue for requests of `kind` among `order`,
/// the providers the request may still be handed to in list order. A taker
/// must be in `eligible` and able to serve now: on the model the request is
/// routed as there, its whitelist allows it and it is not cooling. The
/// conversation's own provider comes first of `order` when it is one of it,
/// so that a compaction is read back where it was written; which providers
/// are asked ahead of it is the caller's to say, by what it leaves out.
pub(super) fn taker(
    order: &[String],
    eligible: &[String],
    routes: &std::collections::HashMap<String, Route>,
    kind: Delegated,
    model: Option<&str>,
    owner: Option<&str>,
    unnamed: Option<&Requirement>,
) -> Option<Taker> {
    order
        .iter()
        .filter(|id| Some(id.as_str()) == owner)
        .chain(order.iter())
        .filter_map(|id| fit(id, eligible, routes, kind, model, unnamed))
        .find_map(|(taker, health)| health.available.then_some(taker))
}

/// The provider of the queue for `kind` among `order` that is cooling and
/// recovers first: the one a request waits for when none can serve it now.
pub(super) fn recovering(
    order: &[String],
    eligible: &[String],
    routes: &std::collections::HashMap<String, Route>,
    kind: Delegated,
    model: Option<&str>,
    unnamed: Option<&Requirement>,
) -> Option<Taker> {
    order
        .iter()
        .filter_map(|id| fit(id, eligible, routes, kind, model, unnamed))
        .filter(|(_, health)| !health.available)
        .min_by_key(|(_, health)| health.retry_in)
        .map(|(taker, _)| taker)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gateway::{
        circuit::Outcome,
        model::{Delegate, Settings},
        test_support::{policy_provider, route},
    };
    use std::collections::HashMap;

    /// A route to provider `id` that takes requests over on `compaction` and
    /// `auxiliary`: `None` takes none, an empty model the client's own.
    fn taking(id: &str, compaction: Option<&str>, auxiliary: Option<&str>) -> Route {
        let model = |model: Option<&str>| model.filter(|m| !m.is_empty()).map(str::to_owned);
        Route {
            delegate: Delegate {
                compaction: compaction.is_some(),
                compaction_model: model(compaction),
                auxiliary: auxiliary.is_some(),
                auxiliary_model: model(auxiliary),
                ..Default::default()
            },
            ..route(policy_provider(id, false, false))
        }
    }
    fn among(routes: impl IntoIterator<Item = Route>) -> (Vec<String>, HashMap<String, Route>) {
        let routes: Vec<_> = routes.into_iter().collect();
        (
            routes.iter().map(|r| r.provider.id.clone()).collect(),
            routes
                .into_iter()
                .map(|r| (r.provider.id.clone(), r))
                .collect(),
        )
    }
    /// The taker of a request that needs a model.
    fn taker(
        order: &[String],
        routes: &HashMap<String, Route>,
        kind: Delegated,
        model: Option<&str>,
        owner: Option<&str>,
    ) -> Option<Taker> {
        super::taker(order, order, routes, kind, model, owner, None)
    }
    fn pick(id: &str, model: Option<&str>) -> Option<Taker> {
        Some(Taker {
            id: id.to_owned(),
            model: model.map(str::to_owned),
            effort: None,
        })
    }

    #[test]
    fn the_first_provider_set_to_take_the_kind_takes_it_on_its_model() {
        let (order, routes) = among([
            taking("first", None, None),
            taking("compacts", Some("compact-fixture"), None),
            taking("assists", None, Some("")),
            taking("both", Some(""), Some("small-fixture")),
        ]);
        let asked = Some("asked-fixture");
        assert_eq!(
            taker(&order, &routes, Delegated::Compaction, asked, None),
            pick("compacts", Some("compact-fixture"))
        );
        // Without a model of its own the taker runs what the client asked for.
        assert_eq!(
            taker(&order, &routes, Delegated::Auxiliary, asked, None),
            pick("assists", asked)
        );
        assert_eq!(
            taker(&order, &routes, Delegated::Auxiliary, None, None),
            pick("assists", None)
        );
        // The conversation's own provider comes first when it takes the kind.
        assert_eq!(
            taker(&order, &routes, Delegated::Compaction, asked, Some("both")),
            pick("both", asked)
        );
        assert_eq!(
            taker(&order, &routes, Delegated::Compaction, asked, Some("first")),
            pick("compacts", Some("compact-fixture")),
            "an owner that takes nothing over changes nothing"
        );
        // Only the providers the request may consider are asked.
        let considered = ["first".to_owned(), "both".to_owned()];
        assert_eq!(
            taker(&considered, &routes, Delegated::Compaction, asked, None),
            pick("both", asked)
        );
        assert_eq!(
            taker(&order[..1], &routes, Delegated::Auxiliary, asked, None),
            None
        );
    }

    #[test]
    fn a_taker_names_the_effort_of_each_kind_apart_from_its_model() {
        let mut route = taking("sets", Some(""), Some("small-fixture"));
        route.delegate.compaction_effort = Some("high".into());
        route.delegate.auxiliary_effort = Some("low".into());
        route.delegate.web_search = true;
        route.delegate.web_search_model = Some("search-fixture".into());
        route.delegate.web_search_effort = Some("medium".into());
        let (order, routes) = among([route, taking("follows", Some(""), Some(""))]);
        let asked = Some("asked-fixture");
        let effort = |order: &[String], kind| {
            let taker = taker(order, &routes, kind, asked, None).unwrap();
            (taker.id, taker.model, taker.effort)
        };
        assert_eq!(
            effort(&order, Delegated::Compaction),
            (
                "sets".into(),
                Some("asked-fixture".into()),
                Some("high".into())
            )
        );
        assert_eq!(
            effort(&order, Delegated::Auxiliary),
            (
                "sets".into(),
                Some("small-fixture".into()),
                Some("low".into())
            )
        );
        // Without one the client's effort is left as it is.
        assert_eq!(
            effort(&order[1..], Delegated::Auxiliary),
            ("follows".into(), Some("asked-fixture".into()), None)
        );
        // Searches are a kind of their own, taken only where they are set.
        assert_eq!(
            effort(&order, Delegated::WebSearch),
            (
                "sets".into(),
                Some("search-fixture".into()),
                Some("medium".into())
            )
        );
        assert_eq!(
            taker(&order[1..], &routes, Delegated::WebSearch, asked, None),
            None
        );
    }

    #[test]
    fn a_taker_must_be_able_to_serve_the_model_it_would_run() {
        let listed = |mut route: Route, models: &[&str]| {
            route.provider.allowed_models = Some(models.iter().map(|m| (*m).to_owned()).collect());
            route
        };
        let asked = Some("asked-fixture");
        // The whitelist is read for the model the request is routed as.
        let (order, routes) = among([
            listed(
                taking("names-other", None, Some("small-fixture")),
                &["asked-fixture"],
            ),
            listed(taking("follows", None, Some("")), &["small-fixture"]),
            listed(
                taking("serves", None, Some("small-fixture")),
                &["small-fixture"],
            ),
        ]);
        assert_eq!(
            taker(&order, &routes, Delegated::Auxiliary, asked, None),
            pick("serves", Some("small-fixture"))
        );
        assert_eq!(
            taker(
                &order,
                &routes,
                Delegated::Auxiliary,
                Some("small-fixture"),
                None
            ),
            pick("follows", Some("small-fixture"))
        );

        // A request for a resource, such as a Codex search, is no model's:
        // a whitelist turns it away only when the provider names a model.
        let searching = |id: &str, model: Option<&str>| {
            let mut route = taking(id, None, None);
            route.delegate.web_search = true;
            route.delegate.web_search_model = model.map(str::to_owned);
            listed(route, &["small-fixture"])
        };
        let (order, routes) = among([
            searching("names-other", Some("other-fixture")),
            searching("follows", None),
        ]);
        assert_eq!(
            super::taker(
                &order,
                &order,
                &routes,
                Delegated::WebSearch,
                asked,
                None,
                Some(&Requirement::Resource)
            ),
            pick("follows", asked)
        );
        assert_eq!(
            taker(&order, &routes, Delegated::WebSearch, asked, None),
            None
        );
        // Nor does a provider outside the eligible set, even if named as owner.
        assert_eq!(
            super::taker(
                &order,
                &[],
                &routes,
                Delegated::WebSearch,
                asked,
                Some("follows"),
                Some(&Requirement::Resource)
            ),
            None
        );

        // Neither does one that is cooling down.
        let (order, routes) = among([
            taking("cooling", Some(""), None),
            taking("ready", Some(""), None),
        ]);
        routes["cooling"]
            .provider_circuit
            .acquire()
            .unwrap()
            .finish(Outcome::HardRejected(None), &Settings::default());
        assert_eq!(
            taker(
                &order,
                &routes,
                Delegated::Compaction,
                asked,
                Some("cooling")
            ),
            pick("ready", asked)
        );
        // It is the one a request waits for when none is ready.
        assert_eq!(
            recovering(&order, &order, &routes, Delegated::Compaction, asked, None),
            pick("cooling", asked)
        );
        assert_eq!(
            recovering(&order, &[], &routes, Delegated::Compaction, asked, None),
            None
        );
        assert_eq!(
            recovering(&order, &order, &routes, Delegated::Auxiliary, asked, None),
            None
        );
    }

    fn parts(path: &str, headers: &[(&'static str, &str)]) -> hyper::http::request::Parts {
        let mut request = hyper::Request::builder().method("POST").uri(path);
        for (name, value) in headers {
            request = request.header(*name, *value);
        }
        request.body(()).unwrap().into_parts().0
    }

    #[test]
    fn claude_names_auxiliary_requests_in_its_request_class() {
        let class = |value| {
            class(
                ClientId::Claude,
                ClientId::Claude,
                &parts("/v1/messages", &[("x-claude-code-request-class", value)]),
                Operation::Model,
                None,
                |_| true,
            )
        };
        assert_eq!(class("auxiliary"), Some(Delegated::Auxiliary));
        for other in [
            "main",
            "subagent",
            "workflow",
            "side_reply",
            "compaction",
            "",
        ] {
            assert_eq!(class(other), None, "{other}");
        }
        assert_eq!(
            super::class(
                ClientId::Claude,
                ClientId::Claude,
                &parts("/v1/messages", &[]),
                Operation::Model,
                None,
                |_| true
            ),
            None
        );
        // Counting tokens is not a model turn, whatever class it carries.
        assert_eq!(
            super::class(
                ClientId::Claude,
                ClientId::Claude,
                &parts(
                    "/v1/messages/count_tokens",
                    &[("x-claude-code-request-class", "auxiliary")]
                ),
                Operation::Model,
                None,
                |_| true
            ),
            None
        );
    }

    #[test]
    fn codex_names_auxiliary_threads_in_its_metadata() {
        let class = |headers: &[(&'static str, &str)]| {
            class(
                ClientId::Codex,
                ClientId::Codex,
                &parts("/v1/responses", headers),
                Operation::Model,
                None,
                |_| true,
            )
        };
        assert_eq!(
            class(&[("x-openai-subagent", "guardian")]),
            Some(Delegated::Auxiliary)
        );
        for source in CODEX_THREADS {
            let metadata = format!(r#"{{"thread_source":"{source}","request_kind":"turn"}}"#);
            assert_eq!(
                class(&[("x-codex-turn-metadata", &metadata)]),
                Some(Delegated::Auxiliary),
                "{source}"
            );
        }
        assert_eq!(
            class(&[("x-codex-turn-metadata", r#"{"request_kind":"memory"}"#)]),
            Some(Delegated::Auxiliary)
        );
        // The user's turns, spawned agents, reviews and anything unknown stay.
        for headers in [
            &[][..],
            &[("x-openai-subagent", "collab_spawn")],
            &[("x-openai-subagent", "review")],
            &[(
                "x-codex-turn-metadata",
                r#"{"thread_source":"user","request_kind":"turn"}"#,
            )],
            &[(
                "x-codex-turn-metadata",
                r#"{"thread_source":"subagent","request_kind":"prewarm"}"#,
            )],
            &[("x-codex-turn-metadata", r#"{"thread_source":"automation"}"#)],
            &[("x-codex-turn-metadata", "not json")],
        ] {
            assert_eq!(class(headers), None, "{headers:?}");
        }
    }

    #[test]
    fn compaction_is_delegated_for_codex_and_claude_only() {
        let request = parts("/v1/responses", &[("x-openai-subagent", "guardian")]);
        for client in [ClientId::Codex, ClientId::Claude] {
            assert_eq!(
                class(
                    client,
                    client,
                    &request,
                    Operation::Compaction,
                    None,
                    |_| true
                ),
                Some(Delegated::Compaction)
            );
        }
        for client in [ClientId::Grok, ClientId::Dsh] {
            assert_eq!(
                class(
                    client,
                    client,
                    &request,
                    Operation::Compaction,
                    None,
                    |_| true
                ),
                None
            );
            assert_eq!(
                class(client, client, &request, Operation::Model, None, |_| true),
                None
            );
        }
    }

    #[test]
    fn a_dsh_tool_is_a_post_to_its_address_and_no_other_client_has_one() {
        let request = |method: &str, path: &str| {
            hyper::Request::builder()
                .method(method)
                .uri(path)
                .body(())
                .unwrap()
                .into_parts()
                .0
        };
        for (path, tool, operation) in [
            (
                "/v1/tools/search",
                Delegated::WebSearch,
                Operation::WebSearch,
            ),
            ("/v1/tools/fetch", Delegated::WebFetch, Operation::WebFetch),
        ] {
            let post = request("POST", path);
            assert_eq!(dsh_tool(ClientId::Dsh, &post.method, path), Some(tool));
            assert_eq!(tool_name(tool), Some(operation.as_str()));
            // It is taken over only while a provider takes that very tool:
            // with none it is a request of the ordinary queue.
            let class = |taken: &dyn Fn(Delegated) -> bool| {
                class(ClientId::Dsh, ClientId::Dsh, &post, operation, None, taken)
            };
            assert_eq!(class(&|kind| kind == tool), Some(tool));
            assert_eq!(class(&|kind| kind != tool), None);
            assert_eq!(class(&|_| false), None);
            for method in ["GET", "HEAD", "PUT", "DELETE", "OPTIONS"] {
                let other = request(method, path);
                assert_eq!(dsh_tool(ClientId::Dsh, &other.method, path), None);
                assert_eq!(
                    super::class(
                        ClientId::Dsh,
                        ClientId::Dsh,
                        &other,
                        Operation::Model,
                        None,
                        |_| true
                    ),
                    None,
                    "{method}"
                );
            }
            // The address means nothing to any other client.
            for client in [
                ClientId::Codex,
                ClientId::Claude,
                ClientId::Grok,
                ClientId::Agy,
            ] {
                assert_eq!(dsh_tool(client, &post.method, path), None);
                assert_eq!(
                    super::class(
                        client,
                        client,
                        &post,
                        Operation::for_path(path),
                        None,
                        |_| true
                    ),
                    None,
                    "{client:?}"
                );
                assert!(!crate::gateway::routing::repeatable(
                    client,
                    &post.method,
                    path
                ));
            }
            // A tool only reads, so its call may be sent again.
            assert!(crate::gateway::routing::repeatable(
                ClientId::Dsh,
                &post.method,
                path
            ));
        }
        for path in [
            "/v1/tools",
            "/v1/tools/search/",
            "/v1/tools/search/more",
            "/v1/tools/fetch/",
            "/v1/tools/other",
            "/tools/search",
            "/tools/fetch",
        ] {
            assert_eq!(
                dsh_tool(ClientId::Dsh, &hyper::Method::POST, path),
                None,
                "{path}"
            );
            assert!(!crate::gateway::routing::repeatable(
                ClientId::Dsh,
                &hyper::Method::POST,
                path
            ));
        }
        // A turn of the conversation is no tool's, whoever takes what.
        assert_eq!(
            class(
                ClientId::Dsh,
                ClientId::Dsh,
                &request("POST", "/v1/chat/completions"),
                Operation::Model,
                None,
                |_| true
            ),
            None
        );
        assert_eq!(tool_name(Delegated::Compaction), None);
        assert_eq!(tool_name(Delegated::Auxiliary), None);
    }

    #[test]
    fn a_tool_is_taken_on_no_model_and_judged_by_a_health_of_its_own() {
        // Both tools, a list of models that holds neither, and a model and an
        // effort for searches that came from somewhere else.
        let serving = |id: &str| {
            let mut route = taking(id, None, None);
            route.delegate.web_search = true;
            route.delegate.web_search_model = Some("search-fixture".into());
            route.delegate.web_search_effort = Some("high".into());
            route.delegate.web_fetch = true;
            route.provider.allowed_models = Some(vec!["mapped-fixture".into()]);
            route
        };
        let (order, routes) = among([serving("first"), serving("second")]);
        let search = Requirement::Tool(Delegated::WebSearch);
        let fetch = Requirement::Tool(Delegated::WebFetch);
        let taker = |kind, tool: &Requirement| {
            super::taker(&order, &order, &routes, kind, None, None, Some(tool))
        };
        // No list of models turns a tool away, and it is given no model.
        assert_eq!(taker(Delegated::WebSearch, &search), pick("first", None));
        assert_eq!(taker(Delegated::WebFetch, &fetch), pick("first", None));
        // A provider that takes only searches is not asked for a page.
        let (searching, only) = among([{
            let mut route = serving("searches");
            route.delegate.web_fetch = false;
            route
        }]);
        assert_eq!(
            super::taker(
                &searching,
                &searching,
                &only,
                Delegated::WebFetch,
                None,
                None,
                Some(&fetch)
            ),
            None
        );

        // What a tool is limited by is the tool's: the search goes on to the
        // next provider, while the page and the conversation stay.
        routes["first"]
            .model_circuit(&search)
            .unwrap()
            .acquire()
            .unwrap()
            .finish(
                Outcome::RateLimited(Some(std::time::Duration::from_secs(60))),
                &Settings::default(),
            );
        assert_eq!(taker(Delegated::WebSearch, &search), pick("second", None));
        assert_eq!(taker(Delegated::WebFetch, &fetch), pick("first", None));
        let chat = Requirement::model(Some("mapped-fixture"));
        assert!(routes["first"].health_for(&chat).available);
        assert!(routes["first"].provider_circuit.health().available);
        assert!(!routes["first"].health_for(&search).available);
        assert!(routes["first"].health_for(&fetch).available);
        // It is the one a search waits for when no other is left.
        assert_eq!(
            recovering(
                &order[..1],
                &order,
                &routes,
                Delegated::WebSearch,
                None,
                Some(&search)
            ),
            pick("first", None)
        );
        // A conversation that cools the provider itself cools its tools too.
        routes["second"]
            .provider_circuit
            .acquire()
            .unwrap()
            .finish(Outcome::HardRejected(None), &Settings::default());
        assert_eq!(taker(Delegated::WebSearch, &search), None);
        assert_eq!(taker(Delegated::WebFetch, &fetch), pick("first", None));
    }

    /// What the gateway keeps of a request body, read the way a request is.
    fn hints(body: serde_json::Value) -> RequestHints {
        let mut projector = crate::gateway::metadata::Projector::default();
        projector.feed(body.to_string().as_bytes());
        RequestHints::from_value(projector.finish().unwrap(), true).unwrap()
    }
    const ERRAND: (&str, &str) = ("x-claude-code-request-class", "auxiliary");

    #[test]
    fn a_claude_search_is_a_message_that_declares_a_web_search_tool() {
        use serde_json::json;
        let message = |tools: serde_json::Value| {
            hints(json!({
                "model": "claude-fixture", "max_tokens": 32, "tools": tools,
                "messages": [{"role": "user", "content": "fixture"}]
            }))
        };
        // What Claude Code's search tool sends, and what a turn of the
        // conversation declares: tools of the client's own, the one named
        // WebSearch among them.
        let search = message(json!([
            {"type": "web_search_20250305", "name": "web_search", "max_uses": 8}
        ]));
        let turn = message(json!([
            {"name": "WebSearch", "description": "fixture", "input_schema": {"type": "object"}},
            {"type": "custom", "name": "fixture", "input_schema": {"type": "object"}}
        ]));
        let class = |headers: &[(&'static str, &str)], hints: &RequestHints, taken| {
            class(
                ClientId::Claude,
                ClientId::Claude,
                &parts("/v1/messages", headers),
                Operation::Model,
                Some(hints),
                |_| taken,
            )
        };
        assert_eq!(class(&[], &search, true), Some(Delegated::WebSearch));
        assert_eq!(class(&[], &turn, true), None);
        // Claude Code classes its searches as errands. One is a search first,
        // and the errand it was while no provider takes searches.
        assert_eq!(class(&[ERRAND], &search, true), Some(Delegated::WebSearch));
        assert_eq!(class(&[ERRAND], &search, false), Some(Delegated::Auxiliary));
        assert_eq!(class(&[], &search, false), None);
        assert_eq!(class(&[ERRAND], &turn, true), Some(Delegated::Auxiliary));
        // A compaction comes before either.
        assert_eq!(
            super::class(
                ClientId::Claude,
                ClientId::Claude,
                &parts("/v1/messages", &[ERRAND]),
                Operation::Compaction,
                Some(&search),
                |_| true
            ),
            Some(Delegated::Compaction)
        );
        // The tool is found wherever it stands among the others.
        let mut tools = vec![json!({"name": "fixture", "input_schema": {"type": "object"}}); 100];
        tools.push(json!({"type": "web_search_20260209", "name": "web_search"}));
        assert_eq!(
            class(&[], &message(tools.into()), true),
            Some(Delegated::WebSearch)
        );
        // Counting the tokens of a search is not searching.
        assert_eq!(
            super::class(
                ClientId::Claude,
                ClientId::Claude,
                &parts("/v1/messages/count_tokens", &[]),
                Operation::Model,
                Some(&search),
                |_| true
            ),
            None
        );
        // pi's requests through the gateway are pi's conversation, whatever
        // tools they declare: never a search, nor an errand by Claude Code's
        // headers.
        for headers in [&[][..], &[ERRAND]] {
            assert_eq!(
                super::class(
                    ClientId::Claude,
                    ClientId::Pi,
                    &parts("/v1/messages", headers),
                    Operation::Model,
                    Some(&search),
                    |_| true
                )
                .filter(|kind| *kind == Delegated::WebSearch),
                None
            );
        }
    }

    #[test]
    fn a_grok_search_is_a_response_whose_only_tools_are_searches() {
        use serde_json::json;
        // What Grok Build's search tool sends.
        let search = hints(json!({
            "model": "fixture-search", "input": "fixture query", "store": false,
            "max_output_tokens": 1024, "temperature": 0.2, "top_p": 0.9,
            "tools": [{"type": "web_search", "filters": {"allowed_domains": ["example.invalid"]}}]
        }));
        let turn = |tools: serde_json::Value| {
            hints(json!({
                "model": "fixture-model", "stream": true, "tools": tools,
                "input": [{"role": "user", "content": "fixture"}]
            }))
        };
        let class = |path: &str, hints: &RequestHints, taken| {
            class(
                ClientId::Grok,
                ClientId::Grok,
                &parts(path, &[]),
                Operation::Model,
                Some(hints),
                |_| taken,
            )
        };
        for path in ["/v1/responses", "/responses"] {
            assert_eq!(class(path, &search, true), Some(Delegated::WebSearch));
        }
        assert_eq!(class("/v1/responses", &search, false), None);
        // pi-web-access searches the web and X at once, and X alone.
        for tools in [
            json!([{"type": "web_search"}, {"type": "x_search"}]),
            json!([{"type": "x_search"}]),
        ] {
            assert_eq!(
                class("/v1/responses", &turn(tools.clone()), true),
                Some(Delegated::WebSearch),
                "{tools}"
            );
        }
        // A model that searches for itself has the tools beside the others of
        // its turn, which is the conversation and stays where it is.
        for tools in [
            json!([{"type": "function", "name": "fixture"}, {"type": "web_search"}, {"type": "x_search"}]),
            json!([{"type": "function", "name": "web_search"}]),
            json!([]),
        ] {
            assert_eq!(
                class("/v1/responses", &turn(tools.clone()), true),
                None,
                "{tools}"
            );
        }
        assert_eq!(class("/v1/chat/completions", &search, true), None);
        // A body that could not be read tells nothing.
        assert_eq!(
            super::class(
                ClientId::Grok,
                ClientId::Grok,
                &parts("/v1/responses", &[]),
                Operation::Model,
                None,
                |_| true
            ),
            None
        );
    }

    #[test]
    fn a_codex_search_is_a_request_on_its_search_path() {
        use serde_json::json;
        // Codex declares the tool in its turns and searches on a path of its
        // own: a turn that declares the tool is the conversation.
        let declared = hints(json!({
            "model": "gpt-fixture", "tools": [{"type": "web_search"}],
            "input": [{"role": "user", "content": "fixture"}]
        }));
        let class = |path: &str, headers: &[(&'static str, &str)], operation| {
            class(
                ClientId::Codex,
                ClientId::Codex,
                &parts(path, headers),
                operation,
                Some(&declared),
                |_| true,
            )
        };
        assert_eq!(class("/v1/responses", &[], Operation::Model), None);
        assert_eq!(
            class(
                "/v1/responses",
                &[("x-openai-subagent", "guardian")],
                Operation::Model
            ),
            Some(Delegated::Auxiliary)
        );
        assert_eq!(
            class("/v1/alpha/search", &[], Operation::WebSearch),
            Some(Delegated::WebSearch)
        );
        // With no provider set to take searches it is the ordinary queue's.
        assert_eq!(
            super::class(
                ClientId::Codex,
                ClientId::Codex,
                &parts("/v1/alpha/search", &[]),
                Operation::WebSearch,
                Some(&declared),
                |_| false,
            ),
            None
        );
        // pi-web-access asks for a response that must search the web.
        let forced = hints(json!({
            "model": "gpt-fixture", "stream": true, "store": false,
            "tools": [{"type": "web_search"}], "tool_choice": "required",
            "include": ["web_search_call.action.sources"],
            "input": [{"role": "user", "content": [{"type": "input_text", "text": "fixture"}]}]
        }));
        for caller in [ClientId::Pi, ClientId::Codex] {
            assert_eq!(
                super::class(
                    ClientId::Codex,
                    caller,
                    &parts("/v1/responses", &[]),
                    Operation::Model,
                    Some(&forced),
                    |_| true,
                ),
                Some(Delegated::WebSearch)
            );
        }
    }

    #[test]
    fn a_gemini_search_grounds_in_google_search_alone() {
        use serde_json::json;
        let request = |tools: serde_json::Value| {
            hints(json!({
                "contents": [{"role": "user", "parts": [{"text": "fixture"}]}],
                "tools": tools
            }))
        };
        let class = |path: &str, hints: &RequestHints| {
            super::class(
                ClientId::Agy,
                ClientId::Pi,
                &parts(path, &[]),
                Operation::Model,
                Some(hints),
                |_| true,
            )
        };
        let search = request(json!([{"google_search": {}}]));
        for path in [
            "/v1beta/models/gemini-fixture:generateContent",
            "/v1beta/models/gemini-fixture:streamGenerateContent",
        ] {
            assert_eq!(class(path, &search), Some(Delegated::WebSearch), "{path}");
            assert_eq!(
                class(path, &request(json!([{"googleSearch": {}}]))),
                Some(Delegated::WebSearch)
            );
        }
        assert_eq!(
            class("/v1beta/models/gemini-fixture:countTokens", &search),
            None
        );
        // Antigravity's own turns ground beside the functions they declare.
        assert_eq!(
            class(
                "/v1beta/models/gemini-fixture:generateContent",
                &request(
                    json!([{"googleSearch": {}}, {"functionDeclarations": [{"name": "fixture"}]}])
                )
            ),
            None
        );
    }
}
