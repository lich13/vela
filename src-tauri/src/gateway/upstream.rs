//! The request sent to one provider: its address, its credentials and the
//! body as it is replayed or rewritten there.
use super::{
    connector::BoxError,
    english::{english, English},
    relay::content_encoding,
    replay::{self, Replay, WireBody},
    reply::{error, is_chat_path, is_messages_path, is_responses_path},
    Route,
};
use crate::errors::code;
use http_body_util::BodyExt;
use hyper::{header, HeaderMap, Request, Response, StatusCode, Uri};
pub(super) fn target(base: &str, incoming: &Uri) -> Result<Uri, BoxError> {
    let mut base = url::Url::parse(base)?;
    super::model::normalize_api_path(&mut base);
    let path = incoming.path();
    let suffix = path
        .strip_prefix("/v1/")
        .map(|s| format!("/{s}"))
        .unwrap_or_else(|| {
            if path == "/v1" {
                String::new()
            } else {
                path.into()
            }
        });
    format!(
        "{}{}{}",
        base.as_str().trim_end_matches('/'),
        suffix,
        incoming
            .query()
            .map(|q| format!("?{q}"))
            .unwrap_or_default()
    )
    .parse()
    .map_err(Into::into)
}
pub(super) fn clean_headers(headers: &mut HeaderMap, upgrade: bool) {
    let nominated: Vec<_> = headers
        .get_all(header::CONNECTION)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|s| s.split(',').map(str::trim).map(str::to_owned))
        .collect();
    for name in nominated {
        if !(upgrade && name.eq_ignore_ascii_case("upgrade")) {
            headers.remove(&name);
        }
    }
    for name in [
        "connection",
        "proxy-connection",
        "keep-alive",
        "proxy-authenticate",
        "proxy-authorization",
        "te",
        "trailer",
        "transfer-encoding",
    ] {
        headers.remove(name);
    }
    if upgrade {
        headers.insert(
            header::CONNECTION,
            header::HeaderValue::from_static("upgrade"),
        );
    } else {
        headers.remove(header::UPGRADE);
    }
}
/// Why no upstream request was built for a candidate.
pub(super) enum Unbuilt {
    /// The provider cannot take this request; try the next candidate.
    Skip,
    Reject(Box<Response<WireBody>>),
}
/// How a request at `path` is made to run at the reasoning effort `level` a
/// provider names. Anthropic keeps the effort among the output settings of a
/// message, OpenAI among the reasoning settings of a response and at the top
/// of a chat completion. `model::EFFORT_NONE` runs it without thinking: a
/// message has thinking turned off where it is set and no effort beside it;
/// a chat completion that sets `thinking`, which comes before its effort
/// where both are read, has it turned off there as well, and one that sets
/// none is given none, for the providers that know no such member.
pub(super) fn effort_patches(path: &str, level: &str) -> Vec<replay::Patch> {
    use replay::Patch;
    let off = level == super::model::EFFORT_NONE;
    let disabled = |added| Patch::Replace {
        member: "thinking",
        value: serde_json::json!({"type": "disabled"}),
        added,
    };
    if is_messages_path(path) {
        if off {
            return vec![
                disabled(true),
                Patch::Remove {
                    holder: "output_config",
                    member: "effort",
                },
            ];
        }
        return vec![Patch::Within {
            holder: "output_config",
            member: "effort",
            text: level.to_owned(),
        }];
    }
    if is_chat_path(path) {
        let effort = Patch::Top {
            member: "reasoning_effort",
            text: level.to_owned(),
        };
        return if off {
            vec![effort, disabled(false)]
        } else {
            vec![effort]
        };
    }
    vec![Patch::Within {
        holder: "reasoning",
        member: "effort",
        text: level.to_owned(),
    }]
}
/// The request sent to one provider: the replayed body, the provider's
/// address and its credentials. `model` is what the request is routed as and
/// `client_model` what the client wrote: the body is rewritten when the
/// provider maps the model, or when the request was given another one. Also
/// returns the model sent in the client's place, if any. `linked` is the
/// client's identity pi's request through a link goes with.
#[allow(clippy::too_many_arguments)]
pub(super) async fn upstream_request(
    route: &mut Route,
    parts: &hyper::http::request::Parts,
    replay: &Replay,
    model: Option<&str>,
    client_model: Option<&str>,
    effort: Option<&str>,
    linked: Option<&super::testing::LinkedIdentity>,
    operation: crate::usage::model::Operation,
    request_budget: &super::wait_budget::WaitBudget,
    websocket: bool,
) -> Result<(Request<WireBody>, Option<String>), Unbuilt> {
    let mut uri = match route.target(&parts.uri) {
        Ok(uri) => uri,
        Err(_) => return Err(Unbuilt::Skip),
    };
    let vertex = route.vertex();
    let upstream_model = route
        .dsh_models
        .as_ref()
        .and_then(|mapping| model.and_then(|m| mapping.resolve(m)))
        .or_else(|| model.and_then(|m| super::model::mapped_model(&route.model_map, m)))
        .or(model.filter(|_| model != client_model))
        .map(str::to_owned);
    let sent_model = upstream_model
        .as_deref()
        .filter(|upstream| Some(*upstream) != client_model);
    // Codex's installation goes in a request for a response as well, where
    // the body is held in memory: a larger one is sent on as it streams, and
    // carries it in its headers alone.
    let installation = linked.and_then(|linked| linked.installation()).filter(|_| {
        parts.method == hyper::Method::POST
            && is_responses_path(parts.uri.path())
            && replay.length <= replay::MEMORY_LIMIT as u64
    });
    let within: Vec<_> = effort
        .map(|level| effort_patches(parts.uri.path(), level))
        .unwrap_or_default()
        .into_iter()
        .chain(installation.map(|id| replay::Patch::Within {
            holder: "client_metadata",
            member: "x-codex-installation-id",
            text: id.to_owned(),
        }))
        .collect();
    let encoding = content_encoding(&parts.headers).unwrap_or("identity");
    let mapped = if route.client_id == super::ClientId::Agy {
        // Antigravity labels every request for billing, which only Vertex AI
        // takes: the Gemini API refuses a request that carries the field. The
        // bytes of an uploaded file are no request of its.
        if parts.method == hyper::Method::POST
            && !super::gemini::vertex(&route.provider.base_url)
            && !super::gemini::upload(parts.uri.path())
        {
            replay.without(encoding, "labels").await
        } else {
            None
        }
    } else if vertex {
        // Vertex AI has the Messages API alone, and names the model and the
        // method in an address of its own.
        if parts.method != hyper::Method::POST {
            return Err(Unbuilt::Skip);
        }
        let address = (route.provider.base_url.as_str(), parts.uri.path());
        let built = replay
            .rewritten(encoding, sent_model, &within, Some(address))
            .await
            .ok()
            .and_then(|(body, address)| Some((body, address?.parse().ok()?)));
        let Some((body, address)) = built else {
            return Err(Unbuilt::Reject(Box::new(error(
                StatusCode::BAD_REQUEST,
                code::CONFIG,
                english!("Vertex AI takes only a Messages request that names a model."),
            ))));
        };
        uri = address;
        Some(body)
    } else if sent_model.is_some() || !within.is_empty() {
        match replay.rewritten(encoding, sent_model, &within, None).await {
            Ok((body, _)) => Some(body),
            // The client's identity is no reason to refuse a request: one
            // that cannot carry it goes as it came.
            Err(_) if sent_model.is_none() && effort.is_none() => None,
            Err(_) => {
                return Err(Unbuilt::Reject(Box::new(error(
                    StatusCode::BAD_REQUEST,
                    code::CONFIG,
                    english!(
                        "The request must be JSON for its model or reasoning effort to be changed."
                    ),
                ))))
            }
        }
    } else {
        None
    };
    let mapped_length = mapped.as_ref().map(|b| b.len());
    let mut request_body = mapped.map(replay::full).unwrap_or_else(|| replay.body());
    if operation == crate::usage::model::Operation::Compaction {
        let budget = request_budget.clone();
        let identity = budget.deadline();
        let mut dispatched = false;
        request_body = request_body
            .map_frame(move |frame| {
                // Hyper polls the upload only after acquiring a connection.
                // Queueing and connection setup retain their original budget.
                if !dispatched {
                    dispatched = true;
                    budget.compaction_execution(identity, true);
                }
                frame
            })
            .boxed_unsync();
    }
    let mut upstream = Request::new(request_body);
    *upstream.method_mut() = parts.method.clone();
    *upstream.uri_mut() = uri;
    *upstream.headers_mut() = parts.headers.clone();
    clean_headers(upstream.headers_mut(), websocket);
    upstream.headers_mut().remove(header::HOST);
    upstream.headers_mut().remove(header::AUTHORIZATION);
    upstream.headers_mut().remove("x-api-key");
    upstream.headers_mut().remove("x-goog-api-key");
    // Before the credentials, as a test sends it: an account's login keeps
    // the originator, and a provider's own headers still come over it.
    if let Some(linked) = linked {
        linked.apply(upstream.headers_mut());
    }
    // An account sends the login it stands signed in as now, and nothing
    // else of a provider's.
    if let Some(login) = route.login() {
        let refused = |message: English| {
            Unbuilt::Reject(Box::new(error(
                StatusCode::UNAUTHORIZED,
                code::ACCOUNT,
                message,
            )))
        };
        let login = login.map_err(|reason| refused(super::account::told(reason)))?;
        login.authenticate(upstream.headers_mut()).map_err(|()| {
            refused(english!(
                "The account's credential is not one that can be sent."
            ))
        })?;
        if let Some(account) = &mut route.account {
            account.sent(&login);
        }
        return Ok((
            finish_length(upstream, mapped_length, replay),
            upstream_model,
        ));
    }
    let Ok(auth) = header::HeaderValue::from_str(&format!("Bearer {}", route.provider.token))
    else {
        return Err(Unbuilt::Skip);
    };
    upstream.headers_mut().insert(header::AUTHORIZATION, auth);
    if let Some(connection) = &route.grok {
        if connection
            .authenticate(upstream.headers_mut(), &route.provider.token)
            .is_err()
        {
            return Err(Unbuilt::Reject(Box::new(error(
                StatusCode::BAD_GATEWAY,
                code::GROK_AUTH,
                english!("The provider's authentication settings are not valid."),
            ))));
        }
    }
    // Last: Google's key takes the place of whatever the connection set.
    if vertex && super::vertex::headers(upstream.headers_mut(), &route.provider.token).is_none() {
        return Err(Unbuilt::Skip);
    }
    Ok((
        finish_length(upstream, mapped_length, replay),
        upstream_model,
    ))
}
/// Says how long the body sent upstream is, as it was rewritten or replayed.
pub(super) fn finish_length(
    mut upstream: Request<WireBody>,
    mapped_length: Option<usize>,
    replay: &Replay,
) -> Request<WireBody> {
    if let Some(length) = mapped_length {
        upstream.headers_mut().remove(header::CONTENT_ENCODING);
        upstream.headers_mut().remove(header::TRAILER);
        upstream
            .headers_mut()
            .insert(header::CONTENT_LENGTH, length.into());
    } else if !replay.has_trailers() {
        upstream.headers_mut().insert(
            header::CONTENT_LENGTH,
            header::HeaderValue::from(replay.length),
        );
    } else {
        upstream.headers_mut().remove(header::CONTENT_LENGTH);
    }
    upstream
}
