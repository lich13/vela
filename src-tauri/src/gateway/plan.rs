//! What a request is read as before its first attempt: what it asks for,
//! whose conversation it is of and which providers may serve it.
use super::{
    admission::Budget,
    attempt::Terms,
    connector::BoxError,
    english::english,
    forward::{caller, EntryKeyId},
    model::{Delegated, Settings},
    relay::content_encoding,
    replay::{self, Replay, WireBody},
    reply::{error, internal, is_messages_path, is_responses_path, words},
    routing::{self, Requirement},
    Gateway, Route,
};
use crate::errors::code;
use hyper::{header, Response, StatusCode, Uri};
/// What is known about a request before the first attempt: what it asks for,
/// which conversation it belongs to and which providers may serve it.
pub(super) struct Plan {
    pub(super) hints: Result<replay::RequestHints, BoxError>,
    pub(super) stream_hint: bool,
    pub(super) model: Option<String>,
    /// The only provider allowed to serve this request, when one is fixed.
    pub(super) pinned: Option<String>,
    /// Set when `previous_response_id` binds the request to a known owner.
    pub(super) cursor_pinned: Option<String>,
    /// A continuation whose owner is unknown: try one provider, never move.
    pub(super) unknown_affinity: bool,
    pub(super) continuation: bool,
    pub(super) operation: crate::usage::model::Operation,
    /// The web tool of DeepSeek Harness the request is a call of.
    pub(super) tool: Option<Delegated>,
    /// The endpoint of DeepSeek's beside its models it calls otherwise.
    pub(super) app: Option<super::deepseek::App>,
    /// The characters a request for speech is charged by, as its text was
    /// read.
    pub(super) characters: Option<u64>,
    pub(super) requirement: Requirement,
    /// The abilities the request needs of its provider; whatever it is
    /// routed as, every provider it goes to has them (`super::ability`).
    pub(super) needs: super::ability::Needs,
    /// Those of them it asks for itself: the endpoint it calls and the
    /// hosted tools it declares, not what keeps the resources it names.
    /// They are what an answer that the provider has no such endpoint is
    /// evidence of.
    pub(super) requested: super::ability::Needs,
    pub(super) fixed_dsh: Option<String>,
    pub(super) responses: bool,
    pub(super) thread: Option<String>,
    pub(super) thread_identity: crate::usage::model::ThreadIdentity,
    pub(super) auxiliary: bool,
    /// The client's conversations each stay with one provider.
    pub(super) threads: bool,
    /// They do for Claude because a provider of its queue asks to be given
    /// new or compacted conversations.
    pub(super) claude_threads: bool,
    /// They do for pi because a provider of the request's protocol asks to
    /// be given new ones, and the request names its session.
    pub(super) pi_threads: bool,
    pub(super) owned_search: bool,
    pub(super) ownership: Option<std::sync::Arc<super::compaction::Lease>>,
    pub(super) established_capacity_owner: Option<String>,
    pub(super) usage_trace: Option<crate::usage::Trace>,
    /// The kind of request this is, when a provider may take it over. A
    /// continuation stays where its conversation is.
    pub(super) delegated: Option<Delegated>,
    /// The request is Codex's review of a command it is about to run, which
    /// a provider may leave to the others (`Delegate::auxiliary_skips_review`).
    pub(super) review: bool,
    /// What the request does with what a Gemini provider, or DeepSeek's,
    /// keeps for the client.
    pub(super) keeping: Option<super::extra::Keeping>,
    /// The client's identity pi's request through a link is sent with.
    pub(super) linked: Option<super::testing::LinkedIdentity>,
}
impl Plan {
    /// What it asks of a provider at `path`, and is bound to; `unidentified`
    /// depends on the mode as it is now.
    pub(super) fn terms<'a>(&'a self, path: &'a str, unidentified: bool) -> Terms<'a> {
        Terms {
            path,
            requirement: &self.requirement,
            needs: self.needs,
            pinned: self.pinned.as_deref(),
            unknown_affinity: self.unknown_affinity,
            ownership: self.ownership.as_deref(),
            unidentified,
        }
    }
}
/// Inspects the request and narrows `ids` to the providers it may use.
#[allow(clippy::too_many_arguments)]
pub(super) async fn plan(
    gateway: &Gateway,
    parts: &hyper::http::request::Parts,
    replay: &Replay,
    mode: &str,
    websocket: bool,
    eligible_ids: &[String],
    ids: &mut Vec<String>,
    routes: &std::collections::HashMap<String, Route>,
) -> Result<Plan, Box<Response<WireBody>>> {
    let content_type = parts
        .headers
        .get(header::CONTENT_TYPE)
        .and_then(|h| h.to_str().ok())
        .unwrap_or("");
    let tool = (!websocket)
        .then(|| super::delegation::dsh_tool(gateway.client_id(), &parts.method, parts.uri.path()))
        .flatten();
    let encoding = content_encoding(&parts.headers).unwrap_or("identity");
    // DeepSeek's files are DSH's, and so are its tools beside the models: an
    // upload asked to parse its document is a call of one.
    let files = (!websocket && gateway.client_id() == super::ClientId::Dsh)
        .then(|| super::deepseek::files(parts.uri.path()))
        .flatten();
    let app = match (!websocket)
        .then(|| super::deepseek::tool(gateway.client_id(), &parts.method, parts.uri.path()))
        .flatten()
    {
        Some(app) => Some(app),
        None if files == Some(None) && parts.method == hyper::Method::POST => {
            let purpose = replay
                .form_field(encoding, content_type, super::deepseek::PURPOSE)
                .await;
            super::deepseek::parses(purpose.as_deref())
                .then_some(super::deepseek::App::DocumentParse)
        }
        None => None,
    };
    // Speech is charged by the characters of its text, counted as the body
    // is read; the text is not kept.
    let characters = if app == Some(super::deepseek::App::Tts) {
        replay
            .read::<super::deepseek::Speech>(encoding, super::deepseek::Speech::NEEDLES)
            .await
            .and_then(|speech| speech.characters())
    } else {
        None
    };
    let hints = if tool.is_some() || app.is_some() || files.is_some() {
        // A call of a tool names no model and continues no conversation: what
        // it holds is the provider's to read. So does a file's request.
        Ok(replay::RequestHints::default())
    } else if content_type.contains("json") || content_type.starts_with("multipart/form-data") {
        replay.inspect(encoding, content_type).await
    } else {
        Ok(replay::RequestHints::default())
    };
    // A Gemini request says in its address what the others say in the body.
    let gemini = if gateway.client_id() == super::ClientId::Pi {
        super::provider_protocol::Protocol::GeminiNative.accepts_pi(parts.uri.path())
    } else {
        super::gemini::request(gateway.client_id(), parts.uri.path())
    };
    let stream_hint = websocket
        || (gemini && super::gemini::streams(parts.uri.path()))
        || hints.as_ref().is_ok_and(|h| h.stream)
        || parts
            .headers
            .get(header::ACCEPT)
            .is_some_and(|h| h.as_bytes().windows(17).any(|w| w == b"text/event-stream"));
    let mut model = if gemini {
        super::gemini::called(parts.uri.path())
    } else {
        hints.as_ref().ok().and_then(|h| h.model.clone())
    };
    let compaction_trigger = (gateway.client_id() != super::ClientId::Claude
        && hints.as_ref().is_ok_and(|h| h.compaction_trigger))
        || (gateway.client_id() == super::ClientId::Claude
            && parts.method == hyper::Method::POST
            && is_messages_path(parts.uri.path())
            && parts
                .headers
                .get("x-claude-code-compaction")
                .and_then(|h| h.to_str().ok())
                .is_some_and(|v| !v.is_empty() && v != "0" && v != "false"));
    let mut pinned = (mode == "manual").then(|| ids.first().cloned()).flatten();
    let mut cursor_pinned = None;
    let mut unknown_affinity = false;
    let continuation = match &hints {
        Ok(hints) if hints.previous_response_id.is_some() => {
            let previous = hints.previous_response_id.as_ref().unwrap();
            let owner = gateway.remembered_affinity(previous);
            if let Some((owner, previous_model, _)) = owner {
                if !eligible_ids.contains(&owner) {
                    return Err(Box::new(error(
                        StatusCode::CONFLICT,
                        code::CONFLICT,
                        english!("The provider that holds this response's context is no longer in the queue, or is not the one selected."),
                    )));
                }
                cursor_pinned = Some(owner.clone());
                pinned = Some(owner.clone());
                *ids = vec![owner];
                if model.is_none() {
                    model = previous_model;
                }
            } else {
                ids.truncate(1);
                unknown_affinity = true;
            }
            true
        }
        // The original bytes may contain an uninspectable continuation. Try only
        // one eligible (unrestricted) route, without cutting off earlier filters.
        Err(_) => {
            unknown_affinity = true;
            true
        }
        _ => false,
    };
    let operation = match (tool, app) {
        (Some(Delegated::WebFetch), _) => crate::usage::model::Operation::WebFetch,
        (Some(_), _) => crate::usage::model::Operation::WebSearch,
        (None, Some(app)) => app.operation(),
        (None, None) if compaction_trigger => crate::usage::model::Operation::Compaction,
        (None, None) => super::extra::operation(gateway.client_id(), parts.uri.path())
            .unwrap_or_else(|| crate::usage::model::Operation::for_path(parts.uri.path())),
    };
    let keeping = match super::extra::keeping(gateway, parts, replay).await {
        Ok(keeping) => keeping,
        Err(e) => return Err(Box::new(internal(StatusCode::BAD_REQUEST, &e))),
    };
    let requested = super::extra::needs(
        gateway.client_id(),
        parts.uri.path(),
        super::special::needs(tool, operation, hints.as_ref().ok()),
        None,
    );
    let needs = super::extra::needs(
        gateway.client_id(),
        parts.uri.path(),
        requested,
        keeping.as_ref(),
    );
    if !needs.is_empty() {
        // A provider that does not serve what the request needs is none of
        // its candidates, the one a DSH request is fixed to included.
        ids.retain(|id| {
            routes
                .get(id)
                .is_none_or(|route| gateway.admits(route, needs))
        });
    }
    if let Some(owner) = keeping.as_ref().and_then(|k| k.owner.as_ref()) {
        // What the request names is kept by one provider, and goes nowhere
        // else: no other has it.
        if !ids.contains(&owner.provider) {
            return Err(Box::new(error(
                StatusCode::BAD_REQUEST,
                code::RESOURCE_UNAVAILABLE,
                words(code::RESOURCE_UNAVAILABLE),
            )));
        }
        pinned = Some(owner.provider.clone());
        *ids = vec![owner.provider.clone()];
    }
    let requirement = if let Some(tool) = tool {
        Requirement::Tool(tool)
    } else if let Some(app) = app {
        Requirement::App(app)
    } else if super::extra::endpoint(operation) {
        // The model is kept as it was asked for; no list of chat models
        // stands in its way.
        model
            .clone()
            .map_or(Requirement::Resource, Requirement::Endpoint)
    } else if super::special::alpha(tool, operation) && model.is_some() {
        // Codex's search names the model it runs on: a provider's list of
        // models holds it to them as it does a conversation.
        Requirement::model(model.as_deref())
    } else if operation == crate::usage::model::Operation::WebSearch
        || (!websocket && routing::resource(&parts.method, parts.uri.path()))
    {
        Requirement::Resource
    } else {
        Requirement::model(model.as_deref())
    };
    let fixed_dsh = if gateway.client_id() == super::ClientId::Dsh {
        let mut eligible = ids.iter().filter(|id| {
            routes
                .get(*id)
                .is_some_and(|route| requirement.allows(route.provider.allowed_models.as_deref()))
        });
        let first = eligible.next().cloned();
        if eligible.next().is_none() {
            first
        } else {
            None
        }
    } else {
        None
    };
    let responses = is_responses_path(parts.uri.path());
    // pi's request through another's gateway is kept as pi's own are: its
    // conversations by the session pi names, and none taken over after a
    // compaction, which pi's requests do not tell of.
    let pi = caller(gateway, &parts.extensions) == super::ClientId::Pi;
    // It goes upstream as that platform's client does, as a test of a
    // provider does, where the client's identity was recorded. pi speaks
    // HTTP alone: a tunnel opened with its key goes as it came.
    let linked = (pi && !websocket && gateway.client_id() != super::ClientId::Pi)
        .then(|| gateway.linked_identity())
        .flatten();
    // Claude's conversations have no owner until a provider of the queue
    // asks for new or compacted ones; until then every request starts at the
    // head of the queue, as it always has.
    let claude_threads = !pi
        && gateway.client_id() == super::ClientId::Claude
        && mode == "auto"
        && parts.method == hyper::Method::POST
        && is_messages_path(parts.uri.path())
        && ids.iter().filter_map(|id| routes.get(id)).any(|route| {
            route.provider.take_new_threads || route.provider.handoff_after_compaction
        });
    // pi's likewise, in each protocol apart, once a provider of the protocol
    // asks for new ones. Only a request that names its session has one: a
    // summary, a call of a Gemini model, or a conversation kept out of the
    // prompt cache names none, and starts at the head of the queue.
    let pi_identity = (pi && parts.method == hyper::Method::POST && !websocket)
        .then(|| pi_conversing(&parts.uri))
        .flatten()
        .map(|protocol| super::compaction::pi_identity(&parts.headers, protocol.name()));
    let pi_threads = mode == "auto"
        && pi_identity
            .as_ref()
            .is_some_and(|(session, _)| session.is_some())
        && ids
            .iter()
            .filter_map(|id| routes.get(id))
            .any(|route| route.provider.take_new_threads);
    let codex = !pi && gateway.client_id() == super::ClientId::Codex;
    let threads = codex || claude_threads || pi_threads;
    let (thread, thread_identity) = if let Some(identity) = pi_identity {
        identity
    } else if codex && operation == crate::usage::model::Operation::WebSearch && !websocket {
        super::compaction::search_identity(&parts.headers)
    } else if claude_threads {
        super::compaction::claude_identity(&parts.headers)
    } else {
        super::compaction::identity(&parts.headers)
    };
    let auxiliary = hints.as_ref().is_ok_and(|h| h.auxiliary)
        || (claude_threads && super::delegation::claude_auxiliary(&parts.headers));
    let mut hints = hints;
    if let (true, Ok(hints), Some(session)) = (claude_threads, &mut hints, &thread) {
        hints.auxiliary |= auxiliary;
        // A Messages request does not carry the window it was compacted to:
        // the conversation's first request after its compaction, an errand
        // aside, is taken to be the one in it.
        if !auxiliary && operation == crate::usage::model::Operation::Model {
            if let Some(window) = gateway.0.compaction.fresh_window(session) {
                hints.compacted_window = Some(window);
                hints.first_turn = false;
                hints.turn = replay::TurnEvidence::History;
            }
        }
    }
    if (auxiliary || hints.is_err()) && threads && mode == "auto" {
        if let Some(owner) = thread
            .as_deref()
            .and_then(|s| gateway.0.compaction.owner(s))
            .filter(|id| ids.contains(id))
        {
            *ids = vec![owner.clone()];
            if hints.is_err() {
                // Metadata failure cannot move a conversation we already know.
                pinned = Some(owner);
            }
        }
    }
    let owned_search = codex
        && mode == "auto"
        && !websocket
        && operation == crate::usage::model::Operation::WebSearch
        && !unknown_affinity
        && pinned.is_none();
    let ownership = if owned_search {
        match thread
            .clone()
            .map(|session| gateway.0.compaction.prepare_search(session))
            .transpose()
        {
            Ok(lease) => lease.flatten().filter(|lease| {
                lease
                    .owner
                    .as_ref()
                    .is_some_and(|owner| eligible_ids.contains(owner))
            }),
            Err(e) => return Err(Box::new(internal(StatusCode::SERVICE_UNAVAILABLE, &e))),
        }
    } else if mode == "auto"
        && ((codex && responses) || claude_threads || pi_threads)
        && !unknown_affinity
        && !auxiliary
    {
        let mut queued = super::compaction::queued(gateway);
        if pi_threads {
            // A pi conversation is kept among the providers of its protocol.
            queued.retain(|provider| routes.contains_key(&provider.id));
        }
        if let Some(session) = thread.clone().filter(|_| {
            queued
                .iter()
                .any(|p| requirement.allows(p.allowed_models.as_deref()))
        }) {
            let lease = gateway.0.compaction.prepare_request(
                session,
                hints.as_ref().ok(),
                !continuation && operation == crate::usage::model::Operation::Model,
                &queued,
                &requirement,
                pinned.as_deref(),
            );
            if lease.is_none() {
                return Err(Box::new(error(
                    StatusCode::SERVICE_UNAVAILABLE,
                    code::CONVERSATION_OWNERSHIP,
                    english!(
                        "The record of the provider this conversation belongs to is not available."
                    ),
                )));
            }
            lease
        } else {
            None
        }
    } else {
        None
    };
    let established_capacity_owner =
        routing::capacity_owner(gateway.client_id(), mode == "manual", ownership.as_deref());
    let entry_key = parts
        .extensions
        .get::<EntryKeyId>()
        .map(|key| key.0.as_str());
    // A count of tokens in Gemini's protocol is no usage of the client's own.
    // Asked with a handed-out key it is a request its holder made of a
    // provider, and is kept as one that used no tokens. A question of what a
    // key has left to spend is no usage with either key.
    let usage_trace = if (matches!(requirement, Requirement::Resource)
        && operation != crate::usage::model::Operation::WebSearch
        && !super::extra::endpoint(operation))
        || (gemini && super::gemini::counts(parts.uri.path()) && entry_key.is_none())
        || (!websocket && routing::balance_query(&parts.method, parts.uri.path()))
    {
        None
    } else {
        gateway.usage_operation(model.as_deref(), operation, entry_key)
    };
    let resource_pinned = keeping.as_ref().is_some_and(|k| k.owner.is_some());
    let review = gateway.client_id() == super::ClientId::Codex
        && super::delegation::codex_review(&parts.headers);
    let delegated = (!websocket && !continuation && !resource_pinned)
        .then(|| {
            // Only the providers a request may be handed to as the mode
            // stands take requests over: those that take nothing else, and
            // those ordinary requests go to.
            let takers = gateway.taker_ids();
            let taken = |kind| {
                takers.iter().any(|id| {
                    routes.get(id).is_some_and(|route| {
                        route.delegate.takes(kind).is_some()
                            && gateway.admits(route, needs)
                            && !super::delegation::leaves(&route.delegate, kind, review)
                    })
                })
            };
            super::delegation::class(
                gateway.client_id(),
                caller(gateway, &parts.extensions),
                parts,
                operation,
                hints.as_ref().ok(),
                taken,
            )
        })
        .flatten();
    Ok(Plan {
        hints,
        stream_hint,
        model,
        pinned,
        cursor_pinned,
        unknown_affinity,
        continuation,
        operation,
        tool,
        app,
        characters,
        requirement,
        needs,
        requested,
        fixed_dsh,
        responses,
        thread,
        thread_identity,
        auxiliary,
        threads,
        claude_threads,
        pi_threads,
        owned_search,
        ownership,
        established_capacity_owner,
        usage_trace,
        delegated,
        review,
        keeping,
        linked,
    })
}
/// The protocol of a pi call that names its session: one of the three whose
/// requests carry it. Gemini's carry none.
fn pi_conversing(uri: &Uri) -> Option<super::provider_protocol::Protocol> {
    use super::{held_stream::Call, provider_protocol::Protocol};
    match Call::of(uri)? {
        Call::Messages => Some(Protocol::Messages),
        Call::Responses => Some(Protocol::Responses),
        Call::Chat => Some(Protocol::ChatCompletions),
        Call::Gemini => None,
    }
}
impl Plan {
    /// Whether the request's route is decided and recorded by its
    /// conversation: a Codex, Claude or pi model call, or a search that
    /// follows its conversation's owner.
    pub(super) fn tracked(&self, mode: &str) -> bool {
        mode == "auto"
            && self.threads
            && (self.responses
                || self.claude_threads
                || self.pi_threads
                || (self.owned_search && self.ownership.is_some()))
    }
}
/// A fresh queue wait for the request as it is planned.
pub(super) fn admission_budget(
    settings: &Settings,
    traffic: &super::freeze::Ticket,
    plan: &Plan,
) -> Budget {
    let mut budget = Budget::new(settings.queue_seconds);
    budget.traffic = Some(traffic.clone());
    budget.set_needs(plan.needs);
    budget.follow(plan.ownership.as_deref());
    if plan.pinned.is_some() || plan.unknown_affinity {
        budget.pin_provider();
    }
    budget
}
