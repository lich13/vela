use super::{
    admission::{Admission, Budget, CapacitySource, Rejected},
    attempt::{DeliveryGuard, DownstreamEnd},
    circuit,
    connector::{self, BoxError},
    health_settlement::observe_protocol,
    model::{Delegated, RetryClass, Settings},
    replay::{self, Replay, WireBody},
    routing::{self, Requirement},
    wait_budget::{Quiet, Silence},
    Active, Gateway, Route,
};
use crate::errors::code;
use crate::events::{Action, Reason};
use bytes::Bytes;
use http_body_util::{BodyExt, StreamBody};
use hyper::body::Body as _;
use hyper::{body::Incoming, header, HeaderMap, Request, Response, StatusCode, Uri};
use hyper_util::rt::TokioIo;
use std::{
    convert::Infallible,
    time::{Duration, Instant},
};
use tokio::sync::watch;
#[cfg(test)]
#[path = "error_frame_delivery_tests.rs"]
mod error_frame_delivery_tests;
#[cfg(test)]
#[path = "pi_forward_tests.rs"]
mod pi_forward_tests;
#[derive(Clone, Copy)]
struct ReceivedAt(i64);
/// The id of the handed-out key a request came in with. A request that came
/// in with the client's own key carries none.
#[derive(Clone)]
pub(super) struct EntryKeyId(pub(super) String);
/// The client whose requests a request is, where that is not the gateway's
/// own: pi's, come in with the key of a link of pi's. It is answered and
/// kept as pi's requests are.
#[derive(Clone, Copy)]
pub(super) struct Caller(pub(super) super::ClientId);
/// The client whose request this is: the one `Caller` names, else the
/// gateway's own.
fn caller(gateway: &Gateway, extensions: &hyper::http::Extensions) -> super::ClientId {
    extensions
        .get::<Caller>()
        .map_or_else(|| gateway.client_id(), |caller| caller.0)
}
const MAX_GATEWAY_CONNECTIONS: usize = 1024;

pub async fn serve(
    registry: std::sync::Arc<super::registry::Registry>,
    listener: tokio::net::TcpListener,
    mut shutdown: watch::Receiver<bool>,
) {
    let permits = std::sync::Arc::new(tokio::sync::Semaphore::new(MAX_GATEWAY_CONNECTIONS));
    loop {
        let permit = tokio::select! {
            _ = shutdown.changed() => break,
            permit = permits.clone().acquire_owned() => match permit {
                Ok(permit) => permit,
                Err(_) => break,
            },
        };
        tokio::select! {
            _ = shutdown.changed() => break,
            result = listener.accept() => {
                let (socket, _) = match result {
                    Ok(accepted) => accepted,
                    Err(_) => {
                        drop(permit);
                        tokio::select! {
                            _ = shutdown.changed() => break,
                            _ = tokio::time::sleep(Duration::from_millis(50)) => continue,
                        }
                    }
                };
                let registry = registry.clone();
                let mut stop = shutdown.clone();
                tokio::spawn(async move {
                    let activity = std::sync::Arc::new(super::wire_progress::Activity::default());
                    let (socket, socket_error) = super::wire_progress::observed_tcp(socket, activity.clone());
                    // Bind the connection permit to the downstream socket so upgraded
                    // WebSocket/tunnel connections retain their slot until final close.
                    let socket =
                        super::wire_progress::Tracked::with_permit(socket, activity.clone(), permit);
                    let connection_activity = activity.clone();
                    let service=hyper::service::service_fn(move|mut request: Request<Incoming>|{
                        let routed = super::listener::routed(request.uri(), request.headers(), &registry).and_then(|(routed, uri)| {
                            *request.uri_mut() = uri;
                            request.extensions_mut().insert(Caller(routed.caller));
                            registry.gateway(routed.client).ok_or(super::listener::RouteError::NotFound)
                        });
                        let delivery = std::sync::Arc::new(super::protocol::Delivery::default());
                        delivery.track(activity.clone());
                        request.extensions_mut().insert(delivery);
                        request.extensions_mut().insert(ReceivedAt(crate::usage::model::now()));
                        request.extensions_mut().insert(activity.clone());
                        async move{
                            Ok::<_,Infallible>(match routed {
                            Ok(g) => {
                                let (client, path) = (caller(&g, request.extensions()), request.uri().path().to_owned());
                                let mut client_stop = stop_signal(&g);
                                answer(client, &path, tokio::select! {
                                    biased;
                                    _ = stopping(&mut client_stop) => error(StatusCode::SERVICE_UNAVAILABLE, code::GATEWAY_STOPPED, "客户端网关已停止"),
                                    response = forward(g,request) => response,
                                })
                            },
                            Err(super::listener::RouteError::NotFound) => error(StatusCode::NOT_FOUND, code::CLIENT, "客户端网关路径不存在"),
                            Err(super::listener::RouteError::Unauthorized) => error(StatusCode::UNAUTHORIZED, code::LOCAL_AUTH, "客户端网关凭据不匹配"),
                        })}
                    });
                    let connection=hyper::server::conn::http1::Builder::new().preserve_header_case(true).half_close(true)
                        .serve_connection(TokioIo::new(socket),service).with_upgrades();
                    tokio::pin!(connection);
                    let result = tokio::select!{
                        result= &mut connection=>result,
                        error=socket_error=>{connection_activity.failed(&error, false);return;},
                        _=stop.changed()=>{connection_activity.event("gateway_stopping");connection.as_mut().graceful_shutdown();connection.await}
                    };
                    if let Err(error) = result {
                        connection_activity.event(if error.is_parse() { "http_parse_failed" } else if error.is_canceled() { "http_cancelled" } else { "http_connection_failed" });
                        connection_activity.connection_failed(if connection_activity.error_code() != 0 { connection_activity.error_code() } else if error.is_canceled() { super::protocol::DownstreamError::Cancelled.into() } else if error.is_closed() || error.is_incomplete_message() { super::protocol::DownstreamError::Closed.into() } else if error.is_parse() { super::protocol::DownstreamError::ProtocolError.into() } else { super::protocol::DownstreamError::ConnectionError.into() });
                    }
                });
            }
        }
    }
}
type ForwardFrame = (Result<hyper::body::Frame<Bytes>, BoxError>, bool, bool, u64);
struct FrameSender {
    tx: tokio::sync::mpsc::Sender<ForwardFrame>,
    ack: watch::Receiver<u64>,
    seq: u64,
}
impl FrameSender {
    fn is_closed(&self) -> bool {
        self.tx.is_closed()
    }
    async fn closed(&self) {
        self.tx.closed().await
    }
}
async fn usage_tail(
    body: &mut WireBody,
    protocol: &mut super::protocol::Protocol,
    shutdown: &mut Option<watch::Receiver<bool>>,
) {
    protocol.begin_usage_tail(false);
    let deadline = tokio::time::Instant::now() + super::model::USAGE_TAIL_DEADLINE;
    let end = loop {
        tokio::select! {
            biased;
            _ = stopping(shutdown) => break "gateway_stopping",
            _ = tokio::time::sleep_until(deadline) => break "usage_tail_deadline",
            next = body.frame() => match next {
                Some(Ok(frame)) => if let Some(data) = frame.data_ref() { protocol.feed(data); },
                None => break "upstream_eof",
                Some(Err(_)) => break "upstream_read_failed",
            }
        }
    };
    protocol.finish_usage_tail(end);
}
async fn finish_delivery(
    delivery: &super::protocol::Delivery,
    protocol: &mut super::protocol::Protocol,
    activity: &super::wire_progress::Activity,
    shutdown: &mut Option<watch::Receiver<bool>>,
    status: u16,
    seconds: u64,
) {
    tokio::select! {
        biased;
        _ = stopping(shutdown) => { protocol.finish(Some(status), code::GATEWAY_STOPPED); }
        result = super::wire_progress::writing(delivery.wait(), activity, seconds) => {
            if result.is_err() {
                DownstreamEnd::Timeout(seconds).record(delivery, protocol);
            }
            if delivery.error.load(std::sync::atomic::Ordering::Acquire) != 0 {
                protocol.finish(Some(status), code::CLIENT_DISCONNECTED);
            }
        }
    }
}
async fn send_frame(
    sender: &mut FrameSender,
    frame: Result<hyper::body::Frame<Bytes>, BoxError>,
    terminal: bool,
    complete: bool,
    activity: &super::wire_progress::Activity,
    seconds: u64,
) -> Result<(), DownstreamEnd> {
    sender.seq = sender.seq.saturating_add(1);
    let seq = sender.seq;
    super::wire_progress::writing(
        async {
            sender
                .tx
                .send((frame, terminal, complete, seq))
                .await
                .map_err(|_| DownstreamEnd::Closed)?;
            sender
                .ack
                .wait_for(|done| *done >= seq)
                .await
                .map(|_| ())
                .map_err(|_| DownstreamEnd::Closed)
        },
        activity,
        seconds,
    )
    .await
    .map_err(|_| DownstreamEnd::Timeout(seconds))?
}

/// An error frame has the same delivery deadline as data. Its failed handoff
/// must settle delivery now, not start a second wait after discarding the error.
async fn send_error_frame(
    sender: &mut FrameSender,
    protocol: &mut super::protocol::Protocol,
    activity: &super::wire_progress::Activity,
    shutdown: &mut Option<watch::Receiver<bool>>,
    status: u16,
    seconds: u64,
) -> bool {
    let delivery = protocol.delivery();
    tokio::select! {
        biased;
        _ = stopping(shutdown) => {
            delivery.event("gateway_stopping");
            delivery.settle();
            protocol.finish(Some(status), code::GATEWAY_STOPPED);
            false
        }
        result = send_frame(sender, Err(std::io::Error::other("上游流中断").into()), false, false, activity, seconds) => {
            if let Err(reason) = result {
                reason.record(&delivery, protocol);
                true
            } else {
                false
            }
        }
    }
}
pub(super) fn error(status: StatusCode, error_code: &str, message: &str) -> Response<WireBody> {
    let mut builder = Response::builder()
        .status(status)
        .header(header::CONTENT_TYPE, "application/json")
        .extension(Said {
            code: error_code.into(),
            message: message.into(),
            quota: false,
        });
    if final_code(error_code) {
        builder = builder.header("x-should-retry", "false");
    }
    builder
        .body(replay::full(own_body(error_code, message)))
        .unwrap()
}
/// Whether the gateway's error is the end of the request, which asking
/// again would not change.
fn final_code(error_code: &str) -> bool {
    matches!(
        error_code,
        code::CANCELLED | code::RETRY_BUDGET_EXHAUSTED | code::STOPPED
    )
}
fn own_body(error_code: &str, message: &str) -> Vec<u8> {
    serde_json::to_vec(
        &serde_json::json!({"error":{"type":"vela_gateway","code":error_code,"message":message}}),
    )
    .unwrap()
}
/// What the gateway answered of its own accord, kept beside the answer so
/// that it can be told again in the words of the client's protocol.
#[derive(Clone)]
pub(super) struct Said {
    code: String,
    message: String,
    /// The provider's quota was asked and found spent.
    quota: bool,
}
/// pi's own words for what is final: pi retries or stops by what the
/// message says and reads no header, and these are among the words it stops
/// on (`out of budget`, pi-ai's `utils/retry.js`).
const PI_FINAL: &str = "out of budget";
/// pi's word for a spent quota, OpenAI's code, which it stops on too.
const PI_QUOTA: &str = "insufficient_quota";
impl Said {
    /// The message as pi is told it: with the word it stops on where asking
    /// again would change nothing.
    pub(super) fn for_pi(&self) -> String {
        if final_code(&self.code) {
            format!("{PI_FINAL}: {}", self.message)
        } else if self.quota {
            format!("{PI_QUOTA}: {}", self.message)
        } else {
            self.message.clone()
        }
    }
}
/// The gateway's own error, told pi in the shape of the protocol it asked
/// in: Anthropic's at the Messages paths, Google's at Gemini's, whose error
/// pi sees no status of but the body's own code. The OpenAI paths keep the
/// gateway's shape, which their SDK reads. What an upstream answered goes
/// back as it came.
fn told_pi(path: &str, mut response: Response<WireBody>) -> Response<WireBody> {
    use super::held_stream::Call;
    let Some(said) = response.extensions().get::<Said>().cloned() else {
        return response;
    };
    let message = said.for_pi();
    let path = path.trim_end_matches('/');
    let shape = if path == "/v1/messages" || path.starts_with("/v1/messages/") {
        Some(Call::Messages)
    } else if super::provider_protocol::Protocol::GeminiNative.accepts_pi(path) {
        Some(Call::Gemini)
    } else {
        None
    };
    let body = match shape {
        Some(call) => {
            serde_json::to_vec(&call.payload(response.status().as_u16(), None, &message).1).unwrap()
        }
        None => own_body(&said.code, &message),
    };
    response.headers_mut().remove(header::CONTENT_LENGTH);
    *response.body_mut() = replay::full(body);
    response
}
/// The answer that leaves the gateway for `client`, whose request it was.
fn answer(client: super::ClientId, path: &str, response: Response<WireBody>) -> Response<WireBody> {
    if client == super::ClientId::Pi {
        told_pi(path, response)
    } else {
        response
    }
}
/// A provider's quota was asked and found spent, and no other could serve.
fn quota_spent() -> Response<WireBody> {
    let mut response = error(
        StatusCode::TOO_MANY_REQUESTS,
        code::HTTP,
        "本次额度查询确认耗尽，没有可用的替代供应商",
    );
    if let Some(said) = response.extensions_mut().get_mut::<Said>() {
        said.quota = true;
    }
    response
}
fn is_messages_path(path: &str) -> bool {
    path.trim_end_matches('/') == "/v1/messages"
}
fn is_chat_path(path: &str) -> bool {
    matches!(
        path.trim_end_matches('/'),
        "/chat/completions" | "/v1/chat/completions"
    )
}
fn is_count_tokens_path(path: &str) -> bool {
    path.trim_end_matches('/') == "/v1/messages/count_tokens"
}
/// A request for a response, or for a conversation compacted.
fn is_responses_path(path: &str) -> bool {
    matches!(
        path.trim_end_matches('/'),
        "/responses" | "/v1/responses" | "/responses/compact" | "/v1/responses/compact"
    )
}
fn count_tokens_not_found() -> Response<WireBody> {
    Response::builder()
        .status(StatusCode::NOT_FOUND)
        .header(header::CONTENT_TYPE, "application/json")
        .body(replay::full(Bytes::from_static(
            br#"{"type":"error","error":{"type":"not_found_error","message":"Token counting is not supported by this provider"}}"#,
        )))
        .unwrap()
}
/// The answer to a request the same provider would not serve after all its
/// retries. Claude Code is told in Anthropic's own terms; the others get the
/// gateway's error with the status of the failure.
fn rejection(
    client: super::ClientId,
    status: Option<u16>,
    kind: &'static str,
    details: &crate::events::Details,
    model_unavailable: bool,
) -> Response<WireBody> {
    if client == super::ClientId::Claude {
        return claude_rejection_response(status, kind, details, model_unavailable);
    }
    if kind == code::UPSTREAM_REJECTED {
        return error(
            StatusCode::BAD_GATEWAY,
            kind,
            "上游业务请求失败，已结束本次重试",
        );
    }
    let mapped = match status.filter(|status| *status >= 400) {
        Some(status) => StatusCode::from_u16(status).unwrap_or(StatusCode::BAD_GATEWAY),
        None if kind.ends_with("TIMEOUT") => StatusCode::GATEWAY_TIMEOUT,
        None => StatusCode::BAD_GATEWAY,
    };
    error(mapped, kind, rejection_message(kind))
}
/// What the client is told of a failure of this kind that says nothing itself.
fn rejection_message(kind: &str) -> &'static str {
    match kind {
        code::FIRST_BYTE_TIMEOUT => "上游首字节超时",
        code::STREAM_TIMEOUT => "上游流式响应超时",
        code::STREAM_INTERRUPTED => "上游响应提前中断",
        code::NETWORK => "连接上游供应商失败",
        _ => "上游拒绝了请求",
    }
}
fn claude_rejection_response(
    status: Option<u16>,
    kind: &'static str,
    details: &crate::events::Details,
    model_unavailable: bool,
) -> Response<WireBody> {
    use crate::events::ErrorBasis;
    let upstream_type = details
        .upstream_type
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let mapped_status = if let Some(s) = status.filter(|s| *s >= 400) {
        StatusCode::from_u16(s).unwrap_or(StatusCode::BAD_GATEWAY)
    } else if matches!(kind, code::FIRST_BYTE_TIMEOUT | code::STREAM_TIMEOUT) {
        StatusCode::GATEWAY_TIMEOUT
    } else {
        let lower = upstream_type.map(str::to_ascii_lowercase);
        match (details.error_basis, lower.as_deref(), model_unavailable) {
            (_, _, true)
            | (Some(ErrorBasis::ModelUnavailable), _, _)
            | (_, Some("not_found_error" | "not_found"), _) => StatusCode::NOT_FOUND,
            (
                Some(
                    ErrorBasis::InvalidRequest
                    | ErrorBasis::RequestTooLarge
                    | ErrorBasis::SafetyRejection,
                ),
                _,
                _,
            )
            | (_, Some("invalid_request_error" | "invalid_request" | "request_too_large"), _) => {
                StatusCode::BAD_REQUEST
            }
            (Some(ErrorBasis::Authentication), _, _) | (_, Some("authentication_error"), _) => {
                StatusCode::UNAUTHORIZED
            }
            (Some(ErrorBasis::Permission), _, _) | (_, Some("permission_error"), _) => {
                StatusCode::FORBIDDEN
            }
            (_, Some("rate_limit_error"), _) => StatusCode::TOO_MANY_REQUESTS,
            _ => StatusCode::BAD_GATEWAY,
        }
    };
    // "error" is the envelope's own type, not a kind Claude Code understands.
    let err_type = upstream_type
        .filter(|kind| !kind.eq_ignore_ascii_case("error"))
        .unwrap_or_else(|| {
            if details.error_basis == Some(ErrorBasis::Capacity) {
                "overloaded_error"
            } else {
                super::held_stream::anthropic_error_type(mapped_status.as_u16())
            }
        });
    let err_msg = details
        .message
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(rejection_message(kind));
    Response::builder()
        .status(mapped_status)
        .header(header::CONTENT_TYPE, "application/json")
        .header("x-should-retry", "false")
        .body(replay::full(
            serde_json::to_vec(&serde_json::json!({
                "type": "error",
                "error": {
                    "type": err_type,
                    "message": err_msg,
                }
            }))
            .unwrap(),
        ))
        .unwrap()
}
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
pub(super) fn capacity_delay(settings: &Settings, retry: Option<Duration>) -> Duration {
    retry.unwrap_or(Duration::from_secs(settings.capacity_retry_seconds))
}
/// Everything the relay task owns once the response head has been accepted.
struct Relay {
    active: Active,
    traffic: super::freeze::Ticket,
    slot: super::admission::Slot,
    protocol: super::protocol::Protocol,
    g: Gateway,
    route: Route,
    model: Option<String>,
    permits: super::health_settlement::Permits,
    cfg: Settings,
    status: StatusCode,
    attempted: usize,
    /// Frames read while inspecting the start of the response.
    prefix: Vec<(hyper::body::Frame<Bytes>, bool, bool)>,
    request_budget: super::wait_budget::WaitBudget,
    sender: FrameSender,
    activity: std::sync::Arc<super::wire_progress::Activity>,
    shutdown: Option<watch::Receiver<bool>>,
    ended: bool,
    failed: bool,
    delivery: std::sync::Arc<super::protocol::Delivery>,
    /// A success makes this the provider the client is left with when the
    /// gateway stops. Not so for a provider that only took the request
    /// over.
    lasting: bool,
    body: WireBody,
    inspected_bytes: u64,
    neutral: bool,
    /// The response may end at `message_stop` rather than the upstream's EOF.
    end_at_stop: bool,
    operation: crate::usage::model::Operation,
    /// The search the response must show it ran, where it was not read
    /// whole before the client had it.
    search: Option<super::special::Expected>,
}
/// The headers say the body is a stream of server-sent events.
pub(super) fn event_stream(headers: &HeaderMap) -> bool {
    headers
        .get(header::CONTENT_TYPE)
        .and_then(|h| h.to_str().ok())
        .and_then(|h| h.split(';').next())
        .is_some_and(|mime| mime.trim().eq_ignore_ascii_case("text/event-stream"))
}
/// The content encoding the headers name, where they name one.
pub(super) fn content_encoding(headers: &HeaderMap) -> Option<&str> {
    headers
        .get(header::CONTENT_ENCODING)
        .and_then(|h| h.to_str().ok())
}
/// Whether a response may be ended at `message_stop`: only an uncompressed
/// event stream whose length was never promised can be cut short unnoticed.
fn ends_at_message_stop(route: &Route, status: StatusCode, headers: &HeaderMap) -> bool {
    route.provider.end_on_message_stop
        && status.as_u16() < 400
        && !headers.contains_key(header::CONTENT_LENGTH)
        && event_stream(headers)
        && headers.get(header::CONTENT_ENCODING).is_none_or(|h| {
            let encoding = h.as_bytes().trim_ascii();
            encoding.is_empty() || encoding.eq_ignore_ascii_case(b"identity")
        })
}
/// Relays the inspected prefix and the rest of the upstream body to the
/// client, settling usage, health and delivery when the stream ends.
async fn relay(relay: Relay) {
    let Relay {
        active,
        traffic,
        slot,
        mut protocol,
        g,
        route,
        model,
        mut permits,
        cfg,
        status,
        attempted,
        prefix,
        request_budget,
        mut sender,
        activity,
        mut shutdown,
        ended,
        failed,
        delivery,
        lasting,
        mut body,
        mut inspected_bytes,
        neutral,
        end_at_stop,
        operation,
        search,
    } = relay;
    let mut active = Some(active);
    let traffic = traffic;
    // The concurrency slot is held until the response has been relayed.
    let _slot = slot;
    remember(&protocol, &g, &route, model.as_deref());
    observe_protocol(
        &protocol,
        &mut permits,
        &cfg,
        &g,
        &route,
        model.as_deref(),
        Some(status.as_u16()),
        attempted,
    );
    let mut disconnected = false;
    let prefix_len = prefix.len();
    for (index, (frame, terminal, business)) in prefix.into_iter().enumerate() {
        tokio::select! {
            biased;
            _ = request_budget.cancelled() => { protocol.finish(Some(status.as_u16()), code::CANCELLED); permits.neutral(&cfg); let _ = send_error_frame(&mut sender, &mut protocol, &activity, &mut shutdown, status.as_u16(), cfg.idle_seconds).await; return; }
            _ = stopping(&mut shutdown) => { protocol.finish(Some(status.as_u16()), code::GATEWAY_STOPPED); permits.neutral(&cfg); return; }
            result = send_frame(&mut sender, Ok(frame), terminal, ended && !failed && index + 1 == prefix_len, &activity, cfg.idle_seconds) => { if let Err(reason) = result { reason.record(&delivery, &mut protocol); disconnected = true; break; } }
        }
        protocol.output_handed(business);
    }
    if ended {
        if failed && !disconnected {
            // Preserve the received prefix, then expose the transport failure.
            // A clean EOF here would hide an incomplete generation.
            disconnected = send_error_frame(
                &mut sender,
                &mut protocol,
                &activity,
                &mut shutdown,
                status.as_u16(),
                cfg.idle_seconds,
            )
            .await;
        }
        drop(sender);
        if disconnected {
            protocol.finish(Some(status.as_u16()), code::CLIENT_DISCONNECTED);
        } else {
            finish_delivery(
                &delivery,
                &mut protocol,
                &activity,
                &mut shutdown,
                status.as_u16(),
                cfg.idle_seconds,
            )
            .await;
        }
        if protocol.succeeded() && lasting {
            g.persist_success(&route.provider).await;
        }
        return;
    }
    let mut remembered: Option<(String, Option<String>)> =
        protocol.observation.response_id.as_ref().map(|id| {
            (
                id.clone(),
                model
                    .as_deref()
                    .or(protocol.observation.model.as_deref())
                    .map(str::to_owned),
            )
        });
    loop {
        if end_at_stop && !disconnected && inspected_bytes == 0 && protocol.message_stopped() {
            // The client holds the whole message: bytes inspected ahead of
            // the relay have all been sent. Some upstreams keep the
            // connection open long after it; stop reading and release it.
            protocol.finish_at_terminal(Some(status.as_u16()));
            break;
        }
        if disconnected || sender.is_closed() {
            disconnected = true;
            DownstreamEnd::Closed.record(&delivery, &mut protocol);
            active.take();
            permits.neutral(&cfg);
            usage_tail(&mut body, &mut protocol, &mut shutdown).await;
            break;
        }
        // Backpressure is awaited separately. Only time spent polling the
        // upstream measures its silence; completed events do not cut off tails.
        let limit = tokio::time::Instant::now() + Duration::from_secs(cfg.idle_seconds);
        // A compaction is given its own limit until the model writes, and none after.
        let silence = if operation != crate::usage::model::Operation::Compaction {
            if route.client_id == super::ClientId::Claude && protocol.output_started() {
                Silence::Flowing(Duration::from_secs(cfg.stall_seconds))
            } else {
                Silence::Started
            }
        } else if protocol.observation.meter.first_token_ms.is_some()
            || protocol.business_observed()
        {
            Silence::Compaction(None)
        } else {
            Silence::Compaction(Some(Duration::from_secs(cfg.compaction_seconds)))
        };
        let next = tokio::select! {
            biased;
            _ = request_budget.cancelled() => {
                protocol.finish(Some(status.as_u16()), code::CANCELLED);
                permits.neutral(&cfg);
                disconnected = send_error_frame(&mut sender, &mut protocol, &activity, &mut shutdown, status.as_u16(), cfg.idle_seconds).await;
                break;
            }
            _ = request_budget.wait() => {
                protocol.timeout("retry_budget", cfg.retry_budget_seconds);
                protocol.finish(Some(status.as_u16()), code::RETRY_BUDGET_EXHAUSTED);
                disconnected = send_error_frame(&mut sender, &mut protocol, &activity, &mut shutdown, status.as_u16(), cfg.idle_seconds).await;
                break;
            }
            _ = stopping(&mut shutdown) => { protocol.finish(Some(status.as_u16()), code::GATEWAY_STOPPED); permits.neutral(&cfg); break; }
            _ = sender.closed(), if !disconnected => { disconnected = true; continue; }
            frame = request_budget.response(limit, silence, body.frame()) => frame,
        };
        match next {
            Ok(Some(Ok(frame))) => {
                if let Some(data) = frame.data_ref() {
                    let skipped = inspected_bytes.min(data.len() as u64) as usize;
                    inspected_bytes -= skipped as u64;
                    if skipped < data.len() {
                        protocol.feed(&data[skipped..]);
                    }
                }
                let complete = body.is_end_stream();
                if complete {
                    protocol.finish(
                        Some(status.as_u16()),
                        if neutral { code::HTTP } else { code::OK },
                    );
                }
                if let Some(id) = protocol.observation.response_id.as_deref() {
                    let effective_model =
                        model.as_deref().or(protocol.observation.model.as_deref());
                    let changed = remembered
                        .as_ref()
                        .is_none_or(|(rid, rm)| rid != id || rm.as_deref() != effective_model);
                    if changed {
                        remember(&protocol, &g, &route, model.as_deref());
                        remembered = Some((id.to_owned(), effective_model.map(str::to_owned)));
                    }
                }
                observe_protocol(
                    &protocol,
                    &mut permits,
                    &cfg,
                    &g,
                    &route,
                    model.as_deref(),
                    Some(status.as_u16()),
                    attempted,
                );
                if !disconnected {
                    tokio::select! {
                        biased;
                        _ = request_budget.cancelled() => { protocol.finish(Some(status.as_u16()), code::CANCELLED); permits.neutral(&cfg); disconnected = send_error_frame(&mut sender, &mut protocol, &activity, &mut shutdown, status.as_u16(), cfg.idle_seconds).await; break; }
                        _ = stopping(&mut shutdown) => { protocol.finish(Some(status.as_u16()), code::GATEWAY_STOPPED); permits.neutral(&cfg); break; }
                        result = send_frame(&mut sender, Ok(frame), protocol.terminal_observed(), complete, &activity, cfg.idle_seconds) => { if let Err(reason) = result { reason.record(&delivery, &mut protocol); disconnected = true; } }
                    }
                    if !disconnected {
                        protocol.output_handed(protocol.business_observed());
                    }
                }
                if complete {
                    break;
                }
            }
            Ok(None) => {
                protocol.finish(
                    Some(status.as_u16()),
                    if neutral { code::HTTP } else { code::OK },
                );
                // EOF may finish a JSON value or an SSE event without a
                // trailing newline. All preceding body frames were acknowledged.
                delivery.handed(0, protocol.terminal_observed());
                protocol.output_handed(protocol.business_observed());
                break;
            }
            result => {
                let unwritten = matches!(silence, Silence::Compaction(Some(_)));
                let category = if result.is_ok() {
                    code::STREAM_INTERRUPTED
                } else if unwritten {
                    code::FIRST_BYTE_TIMEOUT
                } else {
                    code::STREAM_TIMEOUT
                };
                match result.as_ref().err() {
                    Some(Quiet::Stalled) => protocol.timeout("stream_stall", cfg.stall_seconds),
                    Some(Quiet::Held) => protocol.timeout("hold_idle", cfg.hold_idle_seconds),
                    Some(Quiet::Deadline) if unwritten => {
                        protocol.timeout("first_byte", cfg.compaction_seconds)
                    }
                    Some(Quiet::Deadline) => protocol.timeout("stream_idle", cfg.idle_seconds),
                    None => {}
                }
                protocol.finish(Some(status.as_u16()), category);
                if !disconnected && protocol.transport_failure() {
                    disconnected = send_error_frame(
                        &mut sender,
                        &mut protocol,
                        &activity,
                        &mut shutdown,
                        status.as_u16(),
                        cfg.idle_seconds,
                    )
                    .await;
                }
                break;
            }
        }
    }
    if route.endless()
        && route.client_id == super::ClientId::Claude
        && !disconnected
        && !delivery.is_settled()
        && !protocol.terminal_observed()
    {
        disconnected = send_error_frame(
            &mut sender,
            &mut protocol,
            &activity,
            &mut shutdown,
            status.as_u16(),
            cfg.idle_seconds,
        )
        .await;
    }
    // Close the body channel before waiting: Hyper must see its end in
    // order to flush the final chunk/trailers. Socket completion is local
    // write evidence, never an acknowledgement by the client.
    traffic.finishing();
    drop(body);
    drop(sender);
    if disconnected {
        protocol.finish(Some(status.as_u16()), code::CLIENT_DISCONNECTED);
    } else {
        finish_delivery(
            &delivery,
            &mut protocol,
            &activity,
            &mut shutdown,
            status.as_u16(),
            cfg.idle_seconds,
        )
        .await;
    }
    if disconnected {
        return;
    }
    remember(&protocol, &g, &route, model.as_deref());
    observe_protocol(
        &protocol,
        &mut permits,
        &cfg,
        &g,
        &route,
        model.as_deref(),
        Some(status.as_u16()),
        attempted,
    );
    // The client has the answer already: what it shows of the search is
    // only learned from, where the search was the request's to have.
    if let Some(expected) = search.filter(|_| protocol.succeeded()) {
        if super::special::verdict(expected, &protocol) == super::special::Verdict::Skipped {
            super::special::learn_skipped(&g, &route, expected);
            super::health_settlement::publish(
                &g,
                super::special::skipped_event(
                    &g,
                    &route,
                    expected,
                    model.as_deref(),
                    Action::Returned,
                    status.as_u16(),
                    attempted,
                ),
            );
        }
    }
    if protocol.succeeded() && lasting {
        g.persist_success(&route.provider).await;
    }
}
/// The client-facing body: frames from the relay task, with delivery marked
/// before each frame is yielded.
fn delivered(
    receiver: tokio::sync::mpsc::Receiver<ForwardFrame>,
    ack: watch::Sender<u64>,
    output_delivery: std::sync::Arc<super::protocol::Delivery>,
    empty: bool,
) -> WireBody {
    let guard = DeliveryGuard {
        delivery: output_delivery.clone(),
        complete: empty,
    };
    let output = futures_util::stream::unfold(
        (receiver, ack, output_delivery, guard),
        |(mut receiver, ack, output_delivery, mut guard)| async move {
            match receiver.recv().await {
                Some((frame, terminal, complete, seq)) => {
                    let bytes = frame
                        .as_ref()
                        .ok()
                        .and_then(|f| f.data_ref())
                        .map_or(0, Bytes::len);
                    output_delivery.handed(bytes, terminal);
                    if frame.is_err() {
                        guard.complete = true;
                        output_delivery.event("response_body_aborted_upstream");
                        output_delivery.settle();
                    } else if complete {
                        guard.complete = true;
                        output_delivery.body_complete();
                    }
                    let _ = ack.send(seq);
                    Some((frame, (receiver, ack, output_delivery, guard)))
                }
                None => {
                    guard.complete = true;
                    drop(guard);
                    output_delivery.body_complete();
                    None
                }
            }
        },
    );
    StreamBody::new(output).boxed_unsync()
}
/// Why no upstream request was built for a candidate.
enum Unbuilt {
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
async fn upstream_request(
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
                "Vertex AI 只接受带有效模型 ID 的 Messages 请求",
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
                    "改写模型或思考强度需要有效的 JSON 请求",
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
        let refused = |message: &str| {
            Unbuilt::Reject(Box::new(error(
                StatusCode::UNAUTHORIZED,
                code::ACCOUNT,
                message,
            )))
        };
        let login = login.map_err(refused)?;
        login
            .authenticate(upstream.headers_mut())
            .map_err(|()| refused("账号凭据格式无效"))?;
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
                "供应商认证配置无效",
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
fn finish_length(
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
/// What is known about a request before the first attempt: what it asks for,
/// which conversation it belongs to and which providers may serve it.
struct Plan {
    hints: Result<replay::RequestHints, BoxError>,
    stream_hint: bool,
    model: Option<String>,
    /// The only provider allowed to serve this request, when one is fixed.
    pinned: Option<String>,
    /// Set when `previous_response_id` binds the request to a known owner.
    cursor_pinned: Option<String>,
    /// A continuation whose owner is unknown: try one provider, never move.
    unknown_affinity: bool,
    continuation: bool,
    operation: crate::usage::model::Operation,
    /// The web tool of DeepSeek Harness the request is a call of.
    tool: Option<Delegated>,
    /// The endpoint of DeepSeek's beside its models it calls otherwise.
    app: Option<super::deepseek::App>,
    /// The characters a request for speech is charged by, as its text was
    /// read.
    characters: Option<u64>,
    requirement: Requirement,
    /// The abilities the request needs of its provider; whatever it is
    /// routed as, every provider it goes to has them (`super::ability`).
    needs: super::ability::Needs,
    /// Those of them it asks for itself: the endpoint it calls and the
    /// hosted tools it declares, not what keeps the resources it names.
    /// They are what an answer that the provider has no such endpoint is
    /// evidence of.
    requested: super::ability::Needs,
    fixed_dsh: Option<String>,
    responses: bool,
    thread: Option<String>,
    thread_identity: crate::usage::model::ThreadIdentity,
    auxiliary: bool,
    /// The client's conversations each stay with one provider.
    threads: bool,
    /// They do for Claude because a provider of its queue asks to be given
    /// new or compacted conversations.
    claude_threads: bool,
    /// They do for pi because a provider of the request's protocol asks to
    /// be given new ones, and the request names its session.
    pi_threads: bool,
    owned_search: bool,
    ownership: Option<std::sync::Arc<super::compaction::Lease>>,
    established_capacity_owner: Option<String>,
    usage_trace: Option<crate::usage::Trace>,
    /// The kind of request this is, when a provider may take it over. A
    /// continuation stays where its conversation is.
    delegated: Option<Delegated>,
    /// The request is Codex's review of a command it is about to run, which
    /// a provider may leave to the others (`Delegate::auxiliary_skips_review`).
    review: bool,
    /// What the request does with what a Gemini provider, or DeepSeek's,
    /// keeps for the client.
    keeping: Option<super::extra::Keeping>,
    /// The client's identity pi's request through a link is sent with.
    linked: Option<super::testing::LinkedIdentity>,
}
/// Inspects the request and narrows `ids` to the providers it may use.
#[allow(clippy::too_many_arguments)]
async fn plan(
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
                        "响应上下文所属供应商已移出队列或非当前所选供应商",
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
        Err(e) => {
            return Err(Box::new(error(
                StatusCode::BAD_REQUEST,
                &e.code,
                &e.message,
            )))
        }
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
                super::resources::UNAVAILABLE,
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
            Err(e) => {
                return Err(Box::new(error(
                    StatusCode::SERVICE_UNAVAILABLE,
                    &e.code,
                    &e.message,
                )))
            }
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
                    "线程归属记录暂不可用，请检查网关状态",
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
    fn tracked(&self, mode: &str) -> bool {
        mode == "auto"
            && self.threads
            && (self.responses
                || self.claude_threads
                || self.pi_threads
                || (self.owned_search && self.ownership.is_some()))
    }
}
/// A fresh queue wait for the request as it is planned.
fn admission_budget(settings: &Settings, traffic: &super::freeze::Ticket, plan: &Plan) -> Budget {
    let mut budget = Budget::new(settings.queue_seconds);
    budget.traffic = Some(traffic.clone());
    budget.set_needs(plan.needs);
    budget.follow(plan.ownership.as_deref());
    if plan.pinned.is_some() || plan.unknown_affinity {
        budget.pin_provider();
    }
    budget
}
/// How a request comes to a provider of the queue for its kind.
#[derive(Clone, Copy, PartialEq)]
enum Turn {
    /// Asked whether it has room now.
    Offered,
    /// It had no room when asked; the request now waits in line for it.
    Busy,
    /// It is cooling; the request waits for it to recover.
    Cooling,
}
/// A request in the hands of a provider that takes its kind over, and what
/// was planned for it before: the model the client asked for and the
/// ordinary queue, which the request comes back to once no provider of the
/// kind's queue served it.
struct Ordinary {
    kind: Delegated,
    /// The reasoning effort the provider runs the kind on, when it names one.
    effort: Option<String>,
    /// No provider of the kind's queue could serve the request when offered
    /// it, which now waits for this one.
    waits: bool,
    model: Option<String>,
    requirement: Requirement,
    pinned: Option<String>,
    ownership: Option<std::sync::Arc<super::compaction::Lease>>,
    established_capacity_owner: Option<String>,
    ids: Vec<String>,
    routes: std::collections::HashMap<String, Route>,
}
fn stopped() -> Response<WireBody> {
    error(StatusCode::SERVICE_UNAVAILABLE, code::STOPPED, "网关已停止")
}
/// How an attempt ends when it has no response to relay.
enum End {
    /// Go around the attempt loop again.
    Again,
    /// Leave the loop; the request is answered from what the attempts left.
    Stop,
    Reply(Box<Response<WireBody>>),
    /// The client is answered with this, wherever the request is: the
    /// provider found fault with the request itself, which the next provider
    /// of a queue that took it over would find as well, or may have it under
    /// way already where it must not arrive twice.
    Final(Box<Response<WireBody>>),
}
impl End {
    fn reply(response: Response<WireBody>) -> Self {
        Self::Reply(Box::new(response))
    }
}
/// A response head an attempt may hand to the client.
enum Accepted {
    Tunnel(Attempt, Box<Response<Incoming>>),
    Stream(Attempt, Box<Opening>),
}
/// One provider's turn at the request, from admission to its response head.
struct Attempt {
    admission: Admission,
    route: Route,
    protocol: super::protocol::Protocol,
    reset_generation: u64,
    /// This attempt went to a different provider than the previous one.
    rerouted: bool,
    started: Instant,
}
const UNKEPT_RESPONSE: &str = "本机无法暂存响应内容，请检查磁盘空间和 Vela 数据目录的权限";
/// Why a response was not read to its end: `upstream`, unless it was this
/// machine that could not keep it.
fn unread(e: &BoxError, upstream: &'static str) -> &'static str {
    if e.is::<super::spool::Unkept>() {
        code::STORE
    } else {
        upstream
    }
}
/// The start of an accepted response, read before anything reaches the client.
struct Opening {
    status: StatusCode,
    parts: hyper::http::response::Parts,
    body: WireBody,
    /// Each frame with whether a terminal event and business output were seen by then.
    prefix: Vec<(hyper::body::Frame<Bytes>, bool, bool)>,
    prefix_bytes: usize,
    ended: bool,
    failed: bool,
    failure_kind: &'static str,
    /// The start was spooled to disk; `body` replays it before the rest.
    preinspected: bool,
    inspected_bytes: u64,
    /// The response went silent in a way an outage explains, so the network
    /// is probed before the request is sent again.
    probe: bool,
}
/// One HTTP request across its attempts: what was planned for it, the queue it
/// still has, and what the attempts so far have left behind.
struct Exchange<'a> {
    gateway: &'a Gateway,
    settings: &'a Settings,
    /// `settings`' own failure rules, shared by every attempt.
    failure_rules: std::sync::Arc<[super::failure_rules::Rule]>,
    mode: String,
    parts: &'a hyper::http::request::Parts,
    replay: &'a Replay,
    request_budget: &'a super::wait_budget::WaitBudget,
    websocket: bool,
    active: Active,
    traffic: super::freeze::Ticket,
    downstream_upgrade: Option<hyper::upgrade::OnUpgrade>,
    plan: Plan,
    ids: Vec<String>,
    routes: std::collections::HashMap<String, Route>,
    failover: super::failover::Tracker,
    wait_budget: Budget,
    last: Option<Response<WireBody>>,
    last_error: Option<super::health_settlement::Reported>,
    last_category: &'static str,
    attempted: usize,
    total_attempted: usize,
    ordinary_attempts: usize,
    capacity_protected: bool,
    previous_provider: Option<String>,
    capacity_pending: bool,
    capacity_wait_owner: Option<String>,
    hard_denied: std::collections::HashSet<(String, String)>,
    capacity_retry_after: Option<Duration>,
    rpm_retry_after: Option<Duration>,
    capacity_sources: Vec<CapacitySource>,
    transient_retries: u8,
    retry_owner: Option<String>,
    claude_owner: Option<String>,
    /// What endless mode set aside when it fixed the request to a provider:
    /// the providers not yet tried and the attempts counted until then.
    unpinned: Option<(Vec<String>, usize)>,
    /// Every provider this request can go to is in endless mode: it waits
    /// and retries without the limits that would answer it with an error.
    unbounded: bool,
    /// Set while a provider that takes this kind of request has it.
    ordinary: Option<Ordinary>,
    /// The attempts made of the request before it came back from the kind's
    /// queue to the ordinary one. Manual selection keeps a request where it
    /// was sent by those made since.
    taken_attempts: usize,
    /// The providers of the kind's queue that have had the request.
    asked: Vec<String>,
    /// Those of them that had no room for it when asked.
    busy: Vec<String>,
    /// The providers that answered that they have no endpoint or hosted
    /// tool this request needs, or answered without the search it asked
    /// for: none of them has it again, set as each may be.
    unsupported: std::collections::HashSet<String>,
    /// The first answer that showed none of the search the request needed,
    /// which the client has if no provider serves it better.
    unsearched: Option<Unsearched>,
}
/// An answer that showed none of the search its request needed, and whose
/// it is: a request that follows it, once the client has it, goes to the
/// provider it came from.
struct Unsearched {
    response: Response<WireBody>,
    provider: super::model::Provider,
    model: Option<String>,
    response_id: Option<String>,
}
impl Unsearched {
    /// The answer, now the client's: its response is remembered as its
    /// provider's, as the relay of any other answer remembers it.
    fn deliver(self, gateway: &Gateway) -> Response<WireBody> {
        if let Some(id) = &self.response_id {
            remember_response(gateway, &self.provider, id, self.model.as_deref());
        }
        self.response
    }
}
impl Exchange<'_> {
    /// Whether the provider `id` may have the request as the mode stands:
    /// any that is sent requests while one that took it over has it, and
    /// otherwise one ordinary requests go to.
    fn eligible(&self, id: &str) -> bool {
        if self.ordinary.is_some() {
            self.gateway.serves(id)
        } else {
            self.gateway.is_mode_eligible(id)
        }
    }
    /// The providers the request may go to as the mode stands: the one that
    /// took it over alone while it has the request, and otherwise those
    /// ordinary requests go to, or the one of them the request is fixed to.
    fn live_ids(&self) -> Vec<String> {
        match (&self.ordinary, &self.plan.pinned) {
            (Some(_), Some(taker)) => Some(taker.clone())
                .filter(|taker| self.gateway.serves(taker))
                .into_iter()
                .collect(),
            _ => self.gateway.routing_ids(self.plan.pinned.as_deref()),
        }
    }
    /// The answer that showed none of the search, where one was kept: the
    /// client has it now.
    fn unsearched_answer(&mut self) -> Option<Response<WireBody>> {
        self.unsearched
            .take()
            .map(|kept| kept.deliver(self.gateway))
    }
    fn ensure_routes(&mut self, ids: &[String]) {
        let target = match &mut self.ordinary {
            Some(o) => &mut o.routes,
            None => &mut self.routes,
        };
        let missing: Vec<_> = ids
            .iter()
            .filter(|id| !target.contains_key(*id))
            .cloned()
            .collect();
        if missing.is_empty() {
            return;
        }
        let path = self.parts.uri.path();
        for (id, route) in self.gateway.routes_snapshot(Some(&missing)) {
            if route.accepts_protocol(path) {
                target.insert(id, route);
            }
        }
    }
    /// The provider of the queue for `kind` the request goes to next, and
    /// how it comes to it. Each provider of the queue is offered the request
    /// once, those that take nothing else first, each in list order and
    /// without waiting. When none of them had room, the request waits in
    /// line for the first that was only busy; and when the rest are cooling,
    /// for the one that recovers first. Manual selection leaves the queue the
    /// providers that take nothing else and the one chosen.
    fn next_taker(&self, kind: Delegated) -> Option<(super::delegation::Taker, Turn)> {
        let live_manual = self.gateway.request_state().store.mode == "manual";
        let (_, routes, model, requirement) = match &self.ordinary {
            Some(o) => (&o.ids, &o.routes, o.model.as_deref(), &o.requirement),
            None => (
                &self.ids,
                &self.routes,
                self.plan.model.as_deref(),
                &self.plan.requirement,
            ),
        };
        // Without a model of the provider's own, a request that needs none
        // stays what it is there.
        let unnamed = Some(requirement).filter(|r| {
            matches!(
                r,
                Requirement::Resource | Requirement::Tool(_) | Requirement::App(_)
            )
        });
        let mut eligible = self.gateway.taker_ids();
        eligible.retain(|id| {
            !self.unsupported.contains(id)
                && routes.get(id).is_none_or(|route| {
                    self.gateway.admits(route, self.plan.needs)
                        && !super::delegation::leaves(&route.delegate, kind, self.plan.review)
                })
        });
        let owner = if live_manual {
            None
        } else {
            // A compaction is read back where the conversation is, when that
            // provider is still in the queue.
            self.plan
                .thread
                .as_deref()
                .filter(|_| kind == Delegated::Compaction)
                .and_then(|thread| self.gateway.0.compaction.owner(thread))
                .filter(|id| eligible.contains(id))
        };
        let unasked: Vec<_> = eligible
            .iter()
            .filter(|id| !self.asked.contains(*id))
            .cloned()
            .collect();
        // Codex reads back what a compaction wrote, so the thread's own
        // provider has it before any other. Another client's conversation
        // comes first only among the providers of the ordinary queue: those
        // that take nothing else are asked ahead of it, as for any kind.
        let ahead = if owner.is_none() || self.gateway.client_id() == super::ClientId::Codex {
            0
        } else {
            let ordinary = self.gateway.routing_ids(None);
            unasked
                .iter()
                .take_while(|id| !ordinary.contains(id))
                .count()
        };
        let busy: Vec<_> = self
            .busy
            .iter()
            .filter(|id| eligible.contains(*id))
            .cloned()
            .collect();
        let (first, rest) = unasked.split_at(ahead);
        super::delegation::taker(first, &eligible, routes, kind, model, None, unnamed)
            .or_else(|| {
                super::delegation::taker(
                    rest,
                    &eligible,
                    routes,
                    kind,
                    model,
                    owner.as_deref(),
                    unnamed,
                )
            })
            .map(|taker| (taker, Turn::Offered))
            .or_else(|| {
                super::delegation::taker(&busy, &eligible, routes, kind, model, None, unnamed)
                    .map(|taker| (taker, Turn::Busy))
            })
            .or_else(|| {
                super::delegation::recovering(&unasked, &eligible, routes, kind, model, unnamed)
                    .map(|taker| (taker, Turn::Cooling))
            })
    }
    /// Hands the request to the next provider in the queue that takes its
    /// kind. The request is then that provider's alone, on the model and at
    /// the reasoning effort the provider names. Reports whether there was
    /// such a provider. One the request would have to wait for is none while
    /// the ordinary queue can have the request at once. The request is left
    /// as it was where there is none.
    fn delegate(&mut self, kind: Delegated) -> bool {
        let eligible = self.gateway.taker_ids();
        self.ensure_routes(&eligible);
        let Some((taker, turn)) = self.next_taker(kind) else {
            return false;
        };
        if turn != Turn::Offered && self.ordinary_serves() {
            return false;
        }
        let routes = match &self.ordinary {
            Some(o) => &o.routes,
            None => &self.routes,
        };
        let Some(route) = routes.get(&taker.id).cloned() else {
            return false;
        };
        if let Some(ordinary) = self.ordinary.take() {
            self.restore(ordinary);
        }
        let id = taker.id;
        let waits = turn != Turn::Offered;
        if turn == Turn::Busy {
            self.busy.clear();
        } else {
            self.asked.push(id.clone());
        }
        // A request for a resource stays one where the provider names no
        // model of its own for it, and a call of a tool stays one anywhere.
        let requirement = if matches!(
            self.plan.requirement,
            Requirement::Resource | Requirement::Tool(_) | Requirement::App(_)
        ) && taker.model == self.plan.model
        {
            self.plan.requirement.clone()
        } else {
            Requirement::model(taker.model.as_deref())
        };
        self.mode = self.gateway.request_state().store.mode.clone();
        self.ordinary = Some(Ordinary {
            kind,
            effort: taker.effort,
            waits,
            model: std::mem::replace(&mut self.plan.model, taker.model),
            requirement: std::mem::replace(&mut self.plan.requirement, requirement),
            pinned: self.plan.pinned.replace(id.clone()),
            ownership: self.plan.ownership.take(),
            established_capacity_owner: self.plan.established_capacity_owner.take(),
            ids: std::mem::replace(&mut self.ids, vec![id.clone()]),
            routes: std::mem::replace(&mut self.routes, [(id.clone(), route)].into()),
        });
        self.wait_budget = admission_budget(self.settings, &self.traffic, &self.plan);
        if waits {
            // A queue wait, which ends before the request's own waiting
            // budget does.
            self.wait_budget.restart(
                self.settings
                    .queue_seconds
                    .min(self.settings.retry_budget_seconds.saturating_sub(1)),
            );
        }
        self.request_budget
            .describe(Some(&id), self.plan.model.as_deref(), "admission");
        true
    }
    /// Undoes the plan the provider that took the request over ran it on.
    fn restore(&mut self, ordinary: Ordinary) {
        self.plan.model = ordinary.model;
        self.plan.requirement = ordinary.requirement;
        self.plan.pinned = ordinary.pinned;
        self.plan.ownership = ordinary.ownership;
        self.plan.established_capacity_owner = ordinary.established_capacity_owner;
        self.ids = ordinary.ids;
        self.routes = ordinary.routes;
    }
    /// The provider that took the request over did not serve it: the request
    /// goes on to the next provider of that queue, as though it had just
    /// arrived, and after the last provider of it to the ordinary queue
    /// (`fall_back`). `reply` is what the client would have been answered
    /// with, kept in case nothing better comes. Reports whether the request
    /// went on: it does wherever a provider had taken it over.
    fn hand_back(&mut self, reply: Option<Response<WireBody>>) -> bool {
        let Some(kind) = self.ordinary.as_ref().map(|o| o.kind) else {
            return false;
        };
        if reply.is_some() {
            self.last = reply;
        }
        if !self.delegate(kind) {
            return self.fall_back();
        }
        self.unfix();
        self.request_budget.begin_again();
        self.request_budget.attach_traffic(&self.traffic);
        self.attempted = 0;
        self.ordinary_attempts = 0;
        self.transient_retries = 0;
        // What that provider refused says nothing about the next.
        self.hard_denied.clear();
        self.capacity_protected = false;
        self.rpm_retry_after = None;
        self.end_capacity_wait();
        true
    }
    /// No provider of the kind's queue served the request, or none is left
    /// to: the request is the ordinary queue's from here, as the client sent
    /// it and as though it had just arrived. What a provider answered as a
    /// taker is not held against it there, on the client's model; it stays
    /// in the request's record, and is the client's answer where the
    /// ordinary queue gives none. Reports whether a provider had taken the
    /// request over.
    fn fall_back(&mut self) -> bool {
        let Some(ordinary) = self.ordinary.take() else {
            return false;
        };
        self.restore(ordinary);
        self.unfix();
        self.request_budget.begin_again();
        self.request_budget.attach_traffic(&self.traffic);
        self.attempted = 0;
        self.ordinary_attempts = 0;
        self.transient_retries = 0;
        self.taken_attempts = self.total_attempted;
        self.hard_denied.clear();
        self.capacity_protected = false;
        self.rpm_retry_after = None;
        self.end_capacity_wait();
        self.wait_budget = admission_budget(self.settings, &self.traffic, &self.plan);
        self.request_budget.describe(
            self.plan.pinned.as_deref(),
            self.plan.model.as_deref(),
            "admission",
        );
        true
    }
    /// Whether the ordinary queue could have the request now, as the client
    /// sent it: one of the providers planned for it that ordinary requests
    /// still go to serves its model and what it needs, is one the thread
    /// policy lets the request go to, and has room. The policy is read as
    /// `candidates` applies it to a request that has just arrived, without
    /// binding the conversation to anything.
    fn ordinary_serves(&self) -> bool {
        let (ids, routes, requirement, pinned, ownership) = match &self.ordinary {
            Some(o) => (&o.ids, &o.routes, &o.requirement, &o.pinned, &o.ownership),
            None => (
                &self.ids,
                &self.routes,
                &self.plan.requirement,
                &self.plan.pinned,
                &self.plan.ownership,
            ),
        };
        let candidates: Vec<_> = ids
            .iter()
            .filter_map(|id| routes.get(id))
            .filter(|route| {
                self.gateway.is_mode_eligible(&route.provider.id)
                    && !self.unsupported.contains(&route.provider.id)
                    && requirement.allows(route.provider.allowed_models.as_deref())
                    && self.gateway.admits(route, self.plan.needs)
            })
            .cloned()
            .collect();
        let candidates = match ownership.as_ref().filter(|_| pinned.is_none()) {
            // A conversation handed on after its compaction has its owner to
            // go back to, whichever provider is to receive it.
            Some(lease) if lease.handoff => candidates
                .into_iter()
                .filter(|route| lease.owner.as_deref() == Some(&route.provider.id))
                .collect(),
            Some(lease) => lease.preview_after_failure(candidates, requirement),
            None if self.unidentified(pinned) => {
                super::compaction::unidentified_candidates(candidates)
            }
            None => candidates,
        };
        self.gateway
            .0
            .admission
            .peek(&candidates.iter().collect::<Vec<_>>(), requirement)
            .contains(&super::admission::Gate::Ready)
    }
    /// Whether a request planned with `pinned`, which follows no
    /// conversation, is kept from the providers that ask for new or
    /// compacted conversations alone: so it is where the client's
    /// conversations each stay with a provider and the queue chooses, an
    /// errand and a search that names its conversation aside.
    fn unidentified(&self, pinned: &Option<String>) -> bool {
        self.plan.threads
            && self.mode == "auto"
            && pinned.is_none()
            && !self.plan.auxiliary
            && (!self.plan.owned_search || self.plan.thread.is_none())
    }
    /// Whether a request a provider took over has somewhere to go once that
    /// provider has not served it: the next provider of the kind's queue, or
    /// the ordinary queue where it can have the request now.
    fn goes_on(&self) -> bool {
        self.ordinary
            .as_ref()
            .is_some_and(|o| self.next_taker(o.kind).is_some() || self.ordinary_serves())
    }
    /// The request has no provider to go back to any more: not the one
    /// endless mode fixed it to, with what that set aside, nor the one a
    /// retry returns to.
    fn unfix(&mut self) {
        self.claude_owner = None;
        self.retry_owner = None;
        self.unpinned = None;
        self.set_unbounded(false);
    }
    /// No capacity cooldown is left for the request to wait out.
    fn end_capacity_wait(&mut self) {
        self.capacity_pending = false;
        self.capacity_wait_owner = None;
        self.capacity_retry_after = None;
        self.capacity_sources.clear();
    }
    /// A provider that took the request over has it. The request is that
    /// provider's while it is sent anything at all, where any other request
    /// is a provider's only while ordinary requests go to it. Where the
    /// provider fails it in passing, the request is not sent there again
    /// after a while, as it is to the provider a conversation is at: the
    /// next of the kind's queue has it, or the ordinary queue, without the
    /// wait. Endless mode keeps it there all the same (`retry_here`).
    fn taken(&self) -> bool {
        self.ordinary.is_some()
    }
    /// Whether the request, failed at `route`, is asked there again before it
    /// goes anywhere else (`attempt::stays`). One taken over never is.
    fn stays(&self, route: &Route) -> bool {
        !self.taken()
            && !self.plan.unknown_affinity
            && super::attempt::stays(
                route,
                self.plan.pinned.as_deref(),
                self.plan.ownership.as_deref(),
                self.plan.fixed_dsh.as_deref(),
                self.ordinary_attempts,
                self.settings,
            )
    }
    /// The model the client asked for, whatever the request is routed as.
    fn client_model(&self) -> Option<&str> {
        self.ordinary
            .as_ref()
            .map_or(self.plan.model.as_deref(), |o| o.model.as_deref())
    }
    /// What follows a failure the client would otherwise be answered with or
    /// kept waiting on: a request a provider took over goes on to the next
    /// provider of that queue, or to the ordinary queue, while either has it.
    fn after(&self, action: Action) -> Action {
        if matches!(action, Action::Returned | Action::Waiting) && self.goes_on() {
            Action::TryingNext
        } else {
            action
        }
    }
    /// What a request does once `provider` failed it: it goes on to another
    /// provider it retained, where it may and one has room, or is returned.
    /// `threads` is false where the thread policy has no say in who takes it.
    fn fallback(&self, provider: &str, threads: bool) -> Action {
        super::attempt::retained_fallback(
            self.gateway,
            provider,
            &self.ids,
            &self.routes,
            &self.plan.requirement,
            self.plan.needs,
            self.parts.uri.path(),
            self.plan.ownership.as_deref(),
            threads && self.plan.threads && !self.plan.auxiliary,
            super::attempt::may_fail_over(
                self.mode == "manual",
                self.plan.pinned.as_deref(),
                self.plan.unknown_affinity,
                self.ordinary_attempts,
                self.settings.max_retries,
            ),
        )
    }
    /// A request already sent may be sent again on `route`'s own account:
    /// endless mode and whole responses ask again for what can be asked
    /// twice. What may have made something at the provider already ends as
    /// it does without them.
    fn asks_again(&self, route: &Route) -> bool {
        (route.provider.buffer_complete_response || route.endless()) && self.repeatable()
    }
    /// Whether the request may be sent again when nothing says whether it
    /// arrived (`routing::repeatable`).
    fn repeatable(&self) -> bool {
        routing::repeatable(
            self.gateway.client_id(),
            &self.parts.method,
            self.parts.uri.path(),
        )
    }
    /// `route` answers this request whole or not at all: a generation call
    /// to a provider that sends complete responses only.
    fn holds(&self, route: &Route) -> bool {
        route.provider.buffer_complete_response
            && !self.websocket
            && super::held_stream::Call::of(&self.parts.uri).is_some()
    }
    /// The client's stream is opened before `route` answers and kept alive
    /// meanwhile. Endless mode does so for Messages, and for pi in each of
    /// its protocols: pi gives up on a stream that sends nothing for its idle
    /// limit, and any byte, a comment line too, keeps it waiting.
    fn opens_early(&self, route: &Route) -> bool {
        use super::held_stream::Call;
        self.plan.stream_hint
            && !self.websocket
            && Call::of(&self.parts.uri).is_some_and(|call| {
                route.provider.buffer_complete_response
                    || (route.endless()
                        && (call == Call::Messages
                            || caller(self.gateway, &self.parts.extensions) == super::ClientId::Pi))
            })
    }
    fn max_waiting(&self) -> usize {
        if self.unbounded {
            usize::MAX
        } else {
            self.settings.max_waiting
        }
    }
    fn set_unbounded(&mut self, unbounded: bool) {
        if self.unbounded != unbounded {
            self.unbounded = unbounded;
            self.request_budget.set_endless(unbounded);
            self.wait_budget.set_endless(unbounded);
        }
    }
    /// The provider endless mode fixed the request to cannot serve it, which
    /// no retry cures: the request goes on to the providers it had not tried
    /// that serve its model, and the attempts made here are not counted.
    /// Answers whether there is such a provider, when `needed`; otherwise
    /// the request is released whatever is left.
    fn unpin(&mut self, needed: bool) -> bool {
        if self.claude_owner.is_none() {
            return false;
        }
        let (mut ids, attempts) = self.unpinned.clone().unwrap_or_default();
        ids.retain(|id| {
            self.routes.get(id).is_some_and(|r| {
                self.plan
                    .requirement
                    .allows(r.provider.allowed_models.as_deref())
            })
        });
        if needed && ids.is_empty() {
            return false;
        }
        self.unfix();
        self.wait_budget = admission_budget(self.settings, &self.traffic, &self.plan);
        self.ids = ids;
        self.ordinary_attempts = attempts;
        true
    }
    /// Manual selection, when the request began or now, keeps a request that
    /// was sent once where it is. What the providers of a kind's queue had
    /// of it before it came back to the ordinary queue is not counted.
    fn manual_locked(&self) -> bool {
        self.total_attempted > self.taken_attempts
            && (self.mode == "manual" || self.gateway.request_state().store.mode == "manual")
    }
    /// The queue is free to send the request elsewhere: it follows no response
    /// cursor, and no provider took it over.
    fn reselects(&self) -> bool {
        !self.manual_locked()
            && self.plan.cursor_pinned.is_none()
            && !(self.plan.unknown_affinity && self.total_attempted > 0)
            && self.ordinary.is_none()
    }
    /// The provider `id`, which the request was to be sent to next, has lost
    /// live mode eligibility: the request leaves it for the queue or manual
    /// selection as it is now. Delegated requests move to the next eligible
    /// taker, or to the ordinary queue after the last;
    /// cursor-bound requests terminate without sending to an ineligible route.
    fn release(&mut self, id: &str) -> bool {
        if self.eligible(id) {
            return false;
        }
        if self.ordinary.is_some() {
            if self.previous_provider.as_deref() != Some(id) {
                self.asked.retain(|asked| asked != id);
            }
            self.busy.retain(|busy| busy != id);
            return self.hand_back(None);
        }
        if !self.reselects() {
            self.unfix();
            self.end_capacity_wait();
            self.ids.clear();
            if self.plan.cursor_pinned.is_some()
                || (self.plan.unknown_affinity && self.total_attempted > 0)
            {
                self.last = Some(error(
                    StatusCode::CONFLICT,
                    code::CONFLICT,
                    "响应上下文所属供应商已移出队列或非当前所选供应商",
                ));
            }
            return false;
        }
        if let Some((_, attempts)) = self.unpinned.take() {
            self.ordinary_attempts = attempts;
        }
        if self.unbounded {
            // The time endless mode held the request is no more counted
            // against its budget than the attempts it made there.
            self.request_budget.begin_again();
            self.request_budget.attach_traffic(&self.traffic);
            self.request_budget
                .describe(None, self.plan.model.as_deref(), "admission");
        }
        self.mode = self.gateway.request_state().store.mode.clone();
        self.plan.pinned = (self.mode == "manual")
            .then(|| self.gateway.routing_ids(None).into_iter().next())
            .flatten();
        self.unfix();
        self.end_capacity_wait();
        self.wait_budget = admission_budget(self.settings, &self.traffic, &self.plan);
        (self.ids, self.routes) = super::attempt::queue(
            self.gateway,
            self.live_ids(),
            &self.hard_denied,
            self.parts.uri.path(),
        );
        if self.plan.unknown_affinity {
            self.ids.truncate(1);
        }
        true
    }
    /// Applies the providers' current endless settings to this request, so an
    /// edit reaches a request already in flight on its next attempt.
    fn refresh_endless(&mut self) {
        self.gateway.refresh_endless(&mut self.routes);
        if let Some(owner) = &self.claude_owner {
            if !self.routes.get(owner).is_some_and(|r| r.endless()) {
                // Endless mode was switched off: the ordinary limits apply again.
                self.claude_owner = None;
                self.set_unbounded(false);
            }
        }
    }
    /// A manual interruption drops the attempt or wait in progress and sends
    /// the request again, to the same provider when it has one that is still
    /// in the queue. The dropped attempt is not counted, and the waiting
    /// budget starts over.
    fn resend(&mut self, before: (usize, usize, Vec<String>)) {
        self.request_budget.begin_again();
        self.request_budget.attach_traffic(&self.traffic);
        if self.unbounded {
            self.request_budget.set_endless(true);
        }
        (self.attempted, self.ordinary_attempts, self.ids) = before;
        if let Some(owner) = self.claude_owner.clone() {
            if !self.release(&owner) {
                self.ids = vec![owner.clone()];
                self.retry_owner = Some(owner);
            }
        } else {
            if self.ids.is_empty() && self.capacity_pending {
                // Interrupted while waiting out a capacity cooldown: the
                // queue is rebuilt now instead of after the wait.
                (self.ids, self.routes) = super::attempt::queue(
                    self.gateway,
                    self.live_ids(),
                    &self.hard_denied,
                    self.parts.uri.path(),
                );
                self.end_capacity_wait();
            }
            if let Some(position) = self
                .previous_provider
                .as_ref()
                .and_then(|id| self.ids.iter().position(|other| other == id))
            {
                // The provider it was interrupted at is still among those it
                // may go to, so it is not one that already failed this
                // request. Taken out of the queue meanwhile, it leaves the
                // request to the queue as it is now.
                let id = self.ids.remove(position);
                if !self.release(&id) {
                    let ready = self.live_ids().contains(&id)
                        && self
                            .routes
                            .get(&id)
                            .is_some_and(|r| r.health_for(&self.plan.requirement).available);
                    self.ids.insert(0, id.clone());
                    self.retry_owner = ready.then_some(id);
                }
            } else if self.previous_provider.is_none() {
                if let Some(first) = self.ids.first().cloned() {
                    self.release(&first);
                }
            }
        }
        // The resend does not skip a cooldown: with every provider still
        // cooling, the queue wait also covers the first one to recover, so
        // the request is not answered with the failure it was waiting out.
        // A cooldown without end is over when it is reset by hand, and no
        // wait covers it.
        let cooling = self
            .ids
            .iter()
            .filter_map(|id| self.routes.get(id))
            .filter_map(|route| {
                let health = route.health_for(&self.plan.requirement);
                if health.available {
                    Some(0)
                } else {
                    health.retry_seconds().map(|seconds| seconds.max(1))
                }
            })
            .min()
            .unwrap_or(0);
        self.wait_budget
            .restart(self.settings.queue_seconds.saturating_add(cooling));
        self.request_budget.describe(
            self.claude_owner.as_deref().or(self.plan.pinned.as_deref()),
            self.plan.model.as_deref(),
            "admission",
        );
    }
    /// A dispatched compaction has its own limit for the wait before output.
    fn first_byte_seconds(&self) -> u64 {
        if self.plan.operation == crate::usage::model::Operation::Compaction {
            self.settings.compaction_seconds
        } else {
            self.settings.first_byte_seconds
        }
    }
    fn first_silence(&self) -> Silence {
        if self.plan.operation == crate::usage::model::Operation::Compaction {
            Silence::Compaction(Some(Duration::from_secs(self.settings.compaction_seconds)))
        } else {
            Silence::Ordinary
        }
    }
    /// The silence allowed once the response head has arrived.
    fn started_silence(&self) -> Silence {
        match self.first_silence() {
            Silence::Ordinary => Silence::Started,
            silence => silence,
        }
    }
    /// Waits and sends the request to the same provider again: what endless
    /// mode and a provider answering whole do with a failure, so that the
    /// client hears of none of them. Past the ordinary retries of a provider
    /// not in endless mode the request ends with the failure.
    async fn retry_here(
        &mut self,
        mut attempt: Attempt,
        status: Option<u16>,
        kind: &'static str,
        mut details: crate::events::Details,
        retry_after: Option<Duration>,
        probe: bool,
    ) -> End {
        let route = attempt.route.clone();
        let infinite = route.endless();
        let can_retry = infinite || self.ordinary_attempts <= self.settings.max_retries;
        let source = CapacitySource {
            provider_id: route.provider.id.clone(),
            reset_generation: attempt.reset_generation,
        };
        // An endless retry is paced by the provider's own settings alone; the
        // upstream's Retry-After does not move it.
        let retry = infinite.then(|| {
            use crate::events::ErrorBasis;
            let class = super::model::retry_class(route.risk_codes(), status, &details);
            match class {
                RetryClass::Risk => details.error_basis = Some(ErrorBasis::RiskControl),
                // Without a named limit this is a rate-limit retry, also for
                // a 429 that only said the service was unavailable: not a
                // capacity cooldown.
                RetryClass::Limit if !super::failure_policy::dimensioned(&details) => {
                    details.error_basis = Some(ErrorBasis::LimitRetry)
                }
                _ => {}
            }
            // Any 429 rests the provider, also one listed as risk control.
            let limited = class == RetryClass::Limit
                || status == Some(429)
                || details.upstream_code.as_deref() == Some("429");
            self.gateway.0.admission.retry(&source, class, limited)
        });
        let delay = match &retry {
            Some((_, delay)) => *delay,
            None => Duration::from_secs(self.settings.rate_limit_seconds)
                .max(retry_after.unwrap_or_default()),
        };
        let wait_seconds = delay.as_millis().div_ceil(1000) as u64;
        details.local_code.get_or_insert(kind.into());
        details.wait_seconds = can_retry.then_some(wait_seconds);
        details.phase.get_or_insert(if kind == code::NETWORK {
            crate::events::Phase::Connect
        } else if kind == code::FIRST_BYTE_TIMEOUT {
            crate::events::Phase::Headers
        } else {
            crate::events::Phase::Response
        });
        let policy = super::failure_policy::decision(status, &details);
        let rate_limited = status == Some(429)
            || policy.temporary
            || (infinite && details.error_basis == Some(crate::events::ErrorBasis::QuotaExhausted));
        if infinite {
            details.health_scope = Some(crate::events::HealthScope::Provider);
            details.counted_failure = Some(false);
        } else {
            details.counted_failure =
                Some(!rate_limited && (details.error_basis.is_none() || policy.counted_failure));
        }
        self.failover.failure(if rate_limited {
            super::failover::Failure::RateLimit
        } else {
            super::failover::Failure::Transport
        });
        let reason = if status == Some(429) && details.error_basis.is_none() {
            Reason::RateLimit
        } else if status.is_some_and(|s| s >= 400) || details.error_basis.is_some() {
            policy.reason
        } else {
            Reason::Network
        };
        let mut event = attempt.admission.permits.prepare_report(
            self.gateway,
            &route,
            self.plan.model.as_deref(),
            reason,
            if can_retry {
                Action::RetryingSame
            } else {
                self.after(Action::Returned)
            },
            status,
            self.attempted,
            details.clone(),
        );
        event.details.wait_seconds = can_retry.then_some(wait_seconds);
        if infinite {
            attempt.admission.permits.observed(self.settings);
        } else if matches!(
            kind,
            code::NETWORK
                | code::FIRST_BYTE_TIMEOUT
                | code::STREAM_TIMEOUT
                | code::STREAM_INTERRUPTED
        ) {
            attempt
                .admission
                .permits
                .failure(self.settings, retry_after);
        } else if status == Some(429) && details.error_basis.is_none() {
            attempt
                .admission
                .permits
                .rate_limited(self.settings, retry_after);
        } else {
            attempt
                .admission
                .permits
                .policy(self.settings, status, &details, retry_after);
        }
        self.last_error = Some(self.failover.report_failure(Some(&attempt.protocol), || {
            super::health_settlement::publish(self.gateway, event)
        }));
        self.last_category = kind;
        drop(attempt);
        // Where the request stops here the failure answers it, unless an
        // upstream response does.
        let answer = |last: &mut Option<Response<WireBody>>| {
            if last.is_none() || kind != code::HTTP {
                *last = Some(rejection(route.client_id, status, kind, &details, false));
            }
        };
        if !can_retry {
            answer(&mut self.last);
            return End::Stop;
        }
        // A request held until the network came back is sent at once.
        let verdict = if probe {
            super::connectivity::settle(
                self.gateway,
                &route,
                self.settings,
                self.request_budget,
                self.plan.model.as_deref(),
                true,
                self.taken(),
            )
            .await
        } else {
            super::connectivity::Verdict::Reachable
        };
        if !self.eligible(&route.provider.id) {
            answer(&mut self.last);
            return if self.release(&route.provider.id) {
                End::Again
            } else {
                End::Stop
            };
        }
        let restored = verdict == super::connectivity::Verdict::Restored;
        self.failover.wait(
            super::failover::WaitKind::TransientRetry,
            Some(if restored { 0 } else { wait_seconds }),
        );
        self.request_budget.describe(
            Some(&route.provider.id),
            self.plan.model.as_deref(),
            "retry",
        );
        let result = match retry {
            Some((retry, _)) => {
                if restored {
                    retry.release();
                }
                retry.wait().await
            }
            None => {
                self.gateway
                    .0
                    .admission
                    .wait_transient(
                        source,
                        if restored { Duration::ZERO } else { delay },
                        self.max_waiting(),
                    )
                    .await
            }
        };
        match result {
            Ok(()) => {
                if !self.eligible(&route.provider.id) {
                    answer(&mut self.last);
                    return if self.release(&route.provider.id) {
                        End::Again
                    } else {
                        End::Stop
                    };
                }
                self.ids = vec![route.provider.id.clone()];
                self.retry_owner = Some(route.provider.id.clone());
                End::Again
            }
            Err(Rejected::Stopped) => End::reply(stopped()),
            Err(_) => End::Stop,
        }
    }
    /// The queue is empty: waits out a pending capacity cooldown and rebuilds
    /// the queue, or stops.
    async fn await_capacity(&mut self) -> End {
        if self.capacity_pending && self.ordinary_attempts <= self.settings.max_retries {
            let delay = capacity_delay(self.settings, self.capacity_retry_after);
            self.failover.wait(
                if self.capacity_retry_after.is_some() {
                    super::failover::WaitKind::RetryAfter
                } else {
                    super::failover::WaitKind::CapacityRetry
                },
                Some(delay.as_secs()),
            );
            let owner_route = self
                .capacity_wait_owner
                .as_deref()
                .or_else(|| {
                    self.last_error
                        .as_ref()
                        .and_then(|e| e.provider_id.as_deref())
                })
                .and_then(|id| self.routes.get(id));
            self.request_budget
                .describe(None, self.plan.model.as_deref(), "capacity");
            let waited = self
                .gateway
                .wait_capacity_checked(
                    &self.capacity_sources,
                    delay,
                    self.max_waiting(),
                    self.capacity_wait_owner.is_some(),
                    owner_route,
                    self.last_error.as_deref(),
                )
                .await;
            match waited {
                Ok(true) => {
                    if let Some(route) = owner_route {
                        self.hard_denied
                            .insert((route.provider.id.clone(), route.provider.version.clone()));
                    }
                    self.capacity_wait_owner = None;
                    self.failover
                        .failure(super::failover::Failure::AccountRejected);
                }
                Ok(false) => {}
                Err(Rejected::Stopped) => {
                    self.failover.finish(super::failover::Exit::Stopped);
                    return End::reply(stopped());
                }
                Err(_) => return End::Stop,
            }

            if self.plan.cursor_pinned.is_some()
                || (self.plan.unknown_affinity && self.total_attempted > 0)
            {
                if let Some(bound) = self
                    .plan
                    .cursor_pinned
                    .clone()
                    .or_else(|| self.previous_provider.clone())
                {
                    if !self.gateway.is_mode_eligible(&bound) {
                        self.release(&bound);
                        return End::Stop;
                    }
                }
            } else if self.reselects() {
                let next_mode = self.gateway.request_state().store.mode.clone();
                let next_pinned = (next_mode == "manual")
                    .then(|| self.gateway.routing_ids(None).into_iter().next())
                    .flatten();
                if self.mode != next_mode || self.plan.pinned != next_pinned {
                    self.mode = next_mode;
                    self.plan.pinned = next_pinned;
                    self.wait_budget = admission_budget(self.settings, &self.traffic, &self.plan);
                    if self.capacity_protected {
                        self.wait_budget.protect_capacity();
                    }
                }
            } else if self
                .plan
                .pinned
                .as_deref()
                .is_some_and(|id| !self.eligible(id))
            {
                return End::Stop;
            }
            (self.ids, self.routes) = super::attempt::queue(
                self.gateway,
                self.live_ids(),
                &self.hard_denied,
                self.parts.uri.path(),
            );
            if self.plan.unknown_affinity && self.attempted == 0 {
                self.ids.truncate(1);
            }
            if self.ids.is_empty() {
                return End::Stop;
            }
            self.retry_owner = self
                .capacity_wait_owner
                .take()
                .filter(|owner| self.ids.contains(owner));
            self.end_capacity_wait();
            return End::Again;
        }
        End::Stop
    }
    /// The providers this attempt may be admitted to, and whether a provider
    /// that takes new threads was passed over for not serving the model.
    async fn candidates(&mut self) -> Result<(Vec<Route>, bool), End> {
        let mut candidates: Vec<_> = self
            .ids
            .iter()
            .filter_map(|id| self.routes.get(id).cloned())
            .filter(|route| {
                !self.unsupported.contains(&route.provider.id)
                    && self.gateway.admits(route, self.plan.needs)
            })
            .collect();
        let mut observed_candidates = candidates.clone();
        let live_ids = self.live_ids();
        let live_snapshot = self.gateway.routes_snapshot(Some(&live_ids));
        observed_candidates.extend(
            live_ids
                .iter()
                .filter_map(|id| live_snapshot.get(id))
                .filter(|r| !r.accepts_protocol(self.parts.uri.path()))
                .cloned(),
        );
        let (matches_model, new_thread_model_denied) = super::attempt::serving_model(
            &mut candidates,
            &self.plan.requirement,
            self.plan.ownership.as_deref(),
        );
        self.wait_budget.capacity_owner = None;
        if let Some(owner) = self.retry_owner.take() {
            candidates.retain(|route| route.provider.id == owner);
        } else if let Some(lease) = self
            .plan
            .ownership
            .as_ref()
            .filter(|_| self.plan.pinned.is_none())
        {
            candidates = if self.attempted > 0 || !self.hard_denied.is_empty() {
                lease.candidates_after_failure(candidates, &self.plan.requirement)
            } else {
                lease.candidates_for_admission(
                    candidates,
                    &self.plan.requirement,
                    &mut self.wait_budget,
                )
            };
        } else if self.unidentified(&self.plan.pinned) {
            candidates = super::compaction::unidentified_candidates(candidates);
        }
        let unbounded = self.claude_owner.is_some()
            || (!candidates.is_empty() && candidates.iter().all(|r| r.endless()));
        self.set_unbounded(unbounded);
        // A second request entering during its owner's capacity cooldown must
        // wait as well. Read the reset generation before the health snapshot.
        if self.attempted == 0 && candidates.len() == 1 {
            let owner = &candidates[0];
            let source = self.gateway.0.admission.capacity_source(&owner.provider.id);
            let health = owner.health_for(&self.plan.requirement);
            if let Some(seconds) = routing::owner_wait(
                self.plan.established_capacity_owner.as_deref(),
                &owner.provider.id,
                &health,
            ) {
                self.wait_budget.protect_capacity();
                self.failover
                    .wait(super::failover::WaitKind::CapacityRetry, Some(seconds));
                let cause = self.gateway.capacity_cause(
                    &owner.provider.id,
                    self.plan.model.as_deref(),
                    &health,
                );
                match self
                    .gateway
                    .wait_capacity_checked(
                        &[source],
                        Duration::from_secs(seconds),
                        self.max_waiting(),
                        true,
                        Some(owner),
                        cause.as_ref(),
                    )
                    .await
                {
                    Ok(true) => {
                        self.hard_denied
                            .insert((owner.provider.id.clone(), owner.provider.version.clone()));
                        self.failover
                            .failure(super::failover::Failure::AccountRejected);
                        self.last = Some(quota_spent());
                        self.last_category = code::HTTP;
                        self.last_error = cause.map(Into::into);
                    }
                    Ok(false) => {}
                    Err(Rejected::Stopped) => return Err(End::reply(stopped())),
                    Err(_) => {
                        return Err(End::reply(error(
                            StatusCode::TOO_MANY_REQUESTS,
                            code::CAPACITY,
                            "等待队列已满",
                        )))
                    }
                }
                (self.ids, self.routes) = super::attempt::queue(
                    self.gateway,
                    self.live_ids(),
                    &self.hard_denied,
                    self.parts.uri.path(),
                );
                return Err(End::Again);
            }
        }
        let stage = if self.ordinary.is_some() {
            super::failover::Stage::Delegated
        } else if self.plan.unknown_affinity {
            super::failover::Stage::UnknownOwner
        } else if self.plan.pinned.is_some() {
            super::failover::Stage::CursorPinned
        } else if self.attempted > 0 || !self.hard_denied.is_empty() {
            super::failover::Stage::FailureFallback
        } else if self.plan.ownership.as_ref().is_some_and(|l| l.handoff) {
            super::failover::Stage::ProactiveHandoff
        } else {
            super::failover::Stage::Initial
        };
        self.failover.candidates(
            self.gateway,
            stage,
            &observed_candidates,
            &candidates,
            &self.plan.requirement,
            self.parts.uri.path(),
        );
        if matches_model
            && !candidates.iter().any(|r| {
                self.plan
                    .requirement
                    .allows(r.provider.allowed_models.as_deref())
            })
        {
            if self.attempted > 0 {
                return Err(self.unadmitted());
            }
            self.failover
                .finish(super::failover::Exit::NoEligibleProvider);
            return Err(self.policy_rejection());
        }
        if self.plan.threads
            && self.mode == "auto"
            && self.plan.pinned.is_none()
            && !self.plan.auxiliary
            && (!self.plan.owned_search
                || self.plan.thread.is_none()
                || self.plan.ownership.is_some())
        {
            let (intake, owner) = self
                .plan
                .ownership
                .as_ref()
                .map_or((super::compaction::Intake::Ordinary, None), |lease| {
                    lease.admission_policy()
                });
            self.wait_budget.set_intake(intake, owner);
        }
        if self.attempted > 0 || !self.hard_denied.is_empty() {
            // Admission rechecks policy atomically. Its proactive priority gate
            // must also yield to the failure queue, without dropping the claim.
            self.wait_budget.handoff_owner = None;
        }
        Ok((candidates, new_thread_model_denied))
    }
    /// Takes a slot at one of the candidates.
    async fn admit(&mut self, candidates: &[Route]) -> Result<Admission, End> {
        let taken = self.taken();
        // A provider that takes the request over is first only offered it:
        // with no room there, the next of its queue is asked before the
        // request waits for any of them.
        // A provider endless mode has fixed the request to is waited for.
        let offered =
            self.ordinary.as_ref().is_some_and(|o| !o.waits) && self.claude_owner.is_none();
        self.wait_budget.set_taken(taken);
        let admission = self
            .gateway
            .0
            .admission
            .acquire_live(
                candidates,
                self.max_waiting(),
                &mut self.wait_budget,
                &self.plan.requirement,
                self.capacity_pending || offered,
            )
            .await;
        // No candidate has a slot to wait for any more, and one of them was
        // taken out of the queue: nothing refused the request, which goes to
        // the queue as it is now.
        if matches!(admission, Err(Rejected::Unavailable))
            && candidates.iter().any(|r| self.release(&r.provider.id))
        {
            return Err(End::Again);
        }
        let admission = admission.inspect_err(|reason| {
            if !taken {
                self.failover.rejected(reason)
            }
        });
        if offered
            && self.attempted == 0
            && matches!(
                admission,
                Err(Rejected::Full | Rejected::Timeout | Rejected::RateLimited(_))
            )
        {
            self.busy
                .extend(candidates.first().map(|r| r.provider.id.clone()));
        }
        let admission = match admission {
            Ok(value) => value,
            Err(Rejected::Full | Rejected::Timeout) => {
                if self.attempted > 0 {
                    return Err(self.unadmitted());
                }
                let mut response = error(
                    StatusCode::TOO_MANY_REQUESTS,
                    code::CAPACITY,
                    "供应商并发已满，等待队列已满或等待超时",
                );
                response
                    .headers_mut()
                    .insert(header::RETRY_AFTER, header::HeaderValue::from_static("5"));
                return Err(End::reply(response));
            }
            Err(Rejected::Cooling(seconds)) => {
                if self.attempted > 0 {
                    return Err(self.unadmitted());
                }
                let mut response = error(
                    StatusCode::SERVICE_UNAVAILABLE,
                    code::PROVIDERS_COOLING_DOWN,
                    "供应商正在冷却或恢复探测，请稍后重试",
                );
                response
                    .headers_mut()
                    .insert(header::RETRY_AFTER, seconds.max(1).into());
                return Err(End::reply(response));
            }
            Err(Rejected::RateLimited(seconds)) => {
                self.rpm_retry_after = Some(Duration::from_secs(seconds.max(1)));
                if self.attempted > 0 {
                    self.last_category = code::RPM_LIMIT;
                    return Err(End::Stop);
                }
                let mut response = error(
                    StatusCode::TOO_MANY_REQUESTS,
                    code::RPM_LIMIT,
                    "供应商已达到 RPM 上限，等待后重试",
                );
                response
                    .headers_mut()
                    .insert(header::RETRY_AFTER, seconds.max(1).into());
                return Err(End::reply(response));
            }
            Err(Rejected::Stopped) => {
                return Err(End::reply(stopped()));
            }
            Err(Rejected::Model) => {
                if self.attempted > 0 {
                    return Err(self.unadmitted());
                }
                return Err(End::reply(error(
                    StatusCode::BAD_REQUEST,
                    self.plan.requirement.code(),
                    if self.gateway.client_id() == super::ClientId::Dsh {
                        "没有供应商配置此 DSH 模型映射，请编辑 Flash / Pro 映射"
                    } else {
                        self.plan.requirement.message()
                    },
                )));
            }
            Err(Rejected::Policy) => {
                if self.attempted > 0 {
                    return Err(self.unadmitted());
                }
                return Err(self.policy_rejection());
            }
            Err(reason @ (Rejected::Unavailable | Rejected::Reconnect)) => {
                if reason == Rejected::Unavailable && self.unbounded && self.reroute(candidates) {
                    self.retry_owner = self.claude_owner.clone();
                    return Err(End::Again);
                }
                return Err(self.unadmitted());
            }
        };
        Ok(admission)
    }
    /// How a round ends that found the request no provider: with a capacity
    /// cooldown pending the queue is emptied, for the request to wait it out;
    /// otherwise the request is over, answered from what the attempts left.
    fn unadmitted(&mut self) -> End {
        if self.capacity_pending {
            self.ids.clear();
            End::Again
        } else {
            End::Stop
        }
    }
    /// Records and answers a request the thread policy leaves no provider for.
    fn policy_rejection(&self) -> End {
        self.gateway.record_policy_rejection(
            self.plan.model.as_deref(),
            false,
            super::compaction::rejection_reason(
                self.plan.thread.as_deref(),
                self.plan.hints.as_ref().ok(),
            ),
        );
        End::reply(error(
            StatusCode::SERVICE_UNAVAILABLE,
            code::NO_ELIGIBLE_PROVIDER,
            "没有符合线程接管策略的供应商",
        ))
    }
    /// A provider edited while an endless request waited for it is picked up
    /// in its new version, as long as it still runs endless mode and serves
    /// this path. Reports whether any candidate was replaced.
    fn reroute(&mut self, candidates: &[Route]) -> bool {
        let mut replaced = false;
        for old in candidates {
            let Some(new) = self.gateway.route(&old.provider.id) else {
                continue;
            };
            if new.provider.version != old.provider.version
                && new.endless()
                && new.accepts_protocol(self.parts.uri.path())
            {
                self.routes.insert(new.provider.id.clone(), new);
                replaced = true;
            }
        }
        replaced
    }
    /// Settles the admitted provider's endpoint and the thread's claim on it.
    async fn endpoint(&mut self, admission: &mut Admission) -> Result<Route, End> {
        let owner = self.plan.keeping.as_ref().and_then(|k| k.owner.as_ref());
        let route = match owner {
            // What the request names is at the address it was made at.
            Some(owner) => self
                .gateway
                .resource_route(admission.route.clone(), owner)
                .map_err(|reason| (StatusCode::BAD_REQUEST, reason)),
            None => self
                .gateway
                .endpoint_route(
                    admission.route.clone(),
                    self.plan.thread.as_deref(),
                    self.plan
                        .hints
                        .as_ref()
                        .ok()
                        .and_then(|h| h.previous_response_id.as_deref()),
                    self.plan
                        .ownership
                        .as_ref()
                        .is_some_and(|lease| lease.handoff || lease.establishing())
                        || self.plan.hints.as_ref().is_ok_and(|h| h.first_turn),
                )
                .await
                .map_err(|reason| (StatusCode::SERVICE_UNAVAILABLE, reason)),
        };
        let route = match route {
            Ok(route) => route,
            Err((status, reason)) => {
                self.failover
                    .finish(super::failover::Exit::AdmissionRejected);
                admission.permits.neutral(self.settings);
                return Err(End::reply(error(status, &reason.code, &reason.message)));
            }
        };
        let owner_admitted = self.plan.ownership.as_ref().map_or(Ok(true), |lease| {
            lease.admit_request(
                self.gateway,
                &route.provider,
                &self.plan.requirement,
                self.plan.pinned.is_some(),
            )
        });
        let owner_admitted = match owner_admitted {
            Ok(value) => value,
            Err(e) => {
                admission.permits.neutral(self.settings);
                // Taken out of the queue just as it gave the slot: nothing
                // was sent, and the request goes to the queue as it is now.
                if self.release(&route.provider.id) {
                    return Err(End::Again);
                }
                return Err(End::reply(error(
                    StatusCode::SERVICE_UNAVAILABLE,
                    &e.code,
                    &e.message,
                )));
            }
        };
        if !owner_admitted {
            admission.permits.neutral(self.settings);
            if self.gateway.0.compaction.error().is_some() {
                return Err(End::reply(error(
                    StatusCode::SERVICE_UNAVAILABLE,
                    code::CONVERSATION_OWNERSHIP,
                    "线程归属记录暂不可用",
                )));
            }
            return Err(End::Again);
        }
        if self.plan.unknown_affinity {
            self.plan.pinned = Some(route.provider.id.clone());
            self.wait_budget.pin_provider();
        }
        self.ids.retain(|id| id != &route.provider.id);
        Ok(route)
    }
    /// Counts the attempt and prepares the protocol observer for it.
    fn begin(
        &mut self,
        mut admission: Admission,
        route: Route,
        upstream_model: Option<String>,
        new_thread_model_denied: bool,
    ) -> Attempt {
        let reset_generation = admission.reset_generation;
        admission.commit_rpm();
        self.attempted = self.attempted.saturating_add(1);
        self.total_attempted = self.total_attempted.saturating_add(1);
        self.ordinary_attempts = self.ordinary_attempts.saturating_add(1);
        let rerouted = self
            .previous_provider
            .as_deref()
            .is_some_and(|id| id != admission.route.provider.id);
        self.previous_provider = Some(admission.route.provider.id.clone());
        let started = Instant::now();
        let mut protocol = super::protocol::Protocol::new(self.plan.stream_hint);
        protocol.attach_wait_budget(self.request_budget);
        protocol.buffer_output(self.holds(&route));
        protocol.attach_failure_rules(&self.failure_rules);
        self.request_budget.describe(
            Some(&route.provider.id),
            self.plan.model.as_deref(),
            "headers",
        );
        self.request_budget
            .watch_endpoint(self.settings.network_probe.then(|| {
                (
                    self.gateway.0.links.clone(),
                    super::connectivity::endpoint_key(&route),
                    Duration::from_secs(self.settings.hold_idle_seconds),
                )
            }));
        protocol.set_operation(self.plan.operation);
        protocol.set_tool(self.plan.tool.is_some());
        protocol.set_app(self.plan.app, self.plan.characters);
        if self.plan.claude_threads {
            protocol.leaves_unnamed_window();
        }
        protocol.diagnostics(self.gateway, &route.provider.id, self.plan.model.as_deref());
        match &self.ordinary {
            // The conversation stays with its owner; only a compaction the
            // provider writes for it is recorded.
            Some(ordinary) => protocol.attach_takeover(
                ordinary
                    .ownership
                    .clone()
                    .filter(|_| ordinary.kind == Delegated::Compaction),
                &route.provider.id,
            ),
            None => protocol.attach_ownership(self.plan.ownership.clone(), &route.provider.id),
        }
        protocol.attach_routing_log(self.failover.routing());
        protocol.request_headers(&self.parts.headers);
        // Whatever uses a handed-out key says nothing of the client itself,
        // and neither does a call of one of its tools.
        if self.parts.extensions.get::<EntryKeyId>().is_none()
            && self.plan.tool.is_none()
            && self.plan.app.is_none()
            && !routing::resource(&self.parts.method, self.parts.uri.path())
        {
            protocol.business_request(self.gateway, &self.parts.headers);
        }
        protocol.request_speed(self.plan.hints.as_ref().ok().and_then(|h| h.speed.clone()));
        // A provider that takes the request over at an effort of its own is
        // sent that one in the client's place.
        protocol.request_effort(
            self.ordinary
                .as_ref()
                .and_then(|o| o.effort.clone())
                .or_else(|| self.plan.hints.as_ref().ok().and_then(|h| h.effort.clone())),
        );
        protocol.thread_identity(self.plan.thread_identity);
        if let Some(at) = self.parts.extensions.get::<ReceivedAt>() {
            protocol.request_received(at.0);
        }
        if let Some(delivery) = self
            .parts
            .extensions
            .get::<std::sync::Arc<super::protocol::Delivery>>()
        {
            protocol.set_delivery(delivery.clone());
        }
        if let Some(trace) = &self.plan.usage_trace {
            let mut attempt = trace.attempt(
                &route.provider.id,
                self.plan.stream_hint,
                if self.websocket { "websocket" } else { "http" },
            );
            if route.endless() {
                attempt.omit_unbilled_rejections();
            }
            attempt.subscription(route.subscription());
            attempt.upstream_model(upstream_model.clone());
            protocol.attach_usage(attempt);
        }
        let decision = match &self.ordinary {
            Some(ordinary) => Some(match ordinary.kind {
                Delegated::Compaction => crate::usage::model::RoutingDecision::CompactionTakeover,
                Delegated::Auxiliary => crate::usage::model::RoutingDecision::AuxiliaryTakeover,
                Delegated::WebSearch => crate::usage::model::RoutingDecision::WebSearchTakeover,
                Delegated::WebFetch => crate::usage::model::RoutingDecision::WebFetchTakeover,
            }),
            None => self.plan.tracked(&self.mode).then(|| {
                admission
                    .handoff_wait
                    .or(
                        (new_thread_model_denied && !route.provider.take_new_threads)
                            .then_some(crate::usage::model::RoutingDecision::NewThreadModelDenied),
                    )
                    .unwrap_or_else(|| {
                        super::compaction::decision(
                            self.plan.thread.as_deref(),
                            self.plan.hints.as_ref().ok(),
                            self.plan.continuation,
                            self.plan.ownership.as_deref(),
                            &route.provider.id,
                        )
                    })
            }),
        };
        protocol.context(self.plan.thread.clone(), decision);
        if self.plan.tracked(&self.mode) {
            protocol.routing_evidence(self.plan.hints.as_ref().ok());
        }
        protocol.watch_lifecycle(stop_signal(self.gateway), None);
        Attempt {
            admission,
            route,
            protocol,
            reset_generation,
            rerouted,
            started,
        }
    }
    /// The request never got a response head: the connection failed.
    async fn unreached(
        &mut self,
        attempt: Attempt,
        e: &(dyn std::error::Error + Send + Sync + 'static),
    ) -> End {
        let mut attempt = attempt;
        let category = connector::classify(e);
        // A failed TLS handshake is a failed connection: same retries, same
        // answer. Only its diagnostic code tells the two apart.
        let finished = match category {
            Some(connector::ConnectError::Tls) => code::TLS,
            _ => code::NETWORK,
        };
        let connection = !matches!(category, Some(connector::ConnectError::Loop));
        // What may be under way at the provider already is sent again, here
        // or elsewhere, only where it may arrive twice: otherwise only a
        // request that never left is, its connection having failed or the
        // request given back unsent.
        let replayable = self.repeatable() || connector::unsent(e);
        if attempt.route.endless() && connection && replayable {
            attempt.protocol.finish(None, finished);
            let details = attempt.protocol.observation.error.clone();
            return self
                .retry_here(attempt, None, code::NETWORK, details, None, true)
                .await;
        }
        let Attempt {
            mut admission,
            route,
            mut protocol,
            reset_generation,
            ..
        } = attempt;
        self.failover.failure(super::failover::Failure::Transport);
        self.last_category = code::NETWORK;
        // Use the same owner and budget as 5xx for connection failures,
        // including a peer closing before response headers arrive.
        // Header timeouts still use the separate no-replay boundary.
        let retry_same = connection && replayable && self.stays(&route);
        protocol.finish(None, finished);
        // Endless mode counts no failure against its provider, also for a
        // request it does not ask for again.
        let counted = replayable || !route.endless();
        let mut event = admission.permits.prepare_report(
            self.gateway,
            &route,
            self.plan.model.as_deref(),
            Reason::Network,
            if replayable {
                self.after(self.fallback(&route.provider.id, true))
            } else {
                Action::Returned
            },
            None,
            self.attempted,
            crate::events::Details {
                phase: Some(crate::events::Phase::Connect),
                local_code: Some(connector::diagnostic_code(e).into()),
                counted_failure: Some(counted),
                ..Default::default()
            },
        );
        if counted {
            admission.permits.failure(self.settings, None);
        } else {
            admission.permits.observed(self.settings);
        }
        let retry_delay = super::attempt::same_provider_delay(
            retry_same,
            &route.health_for(&self.plan.requirement),
            &mut self.transient_retries,
            None,
        );
        // With nowhere else to go, a request whose network is down is held
        // rather than answered with the failure.
        let stranded = event.action == Action::Returned;
        if let Some(delay) = retry_delay {
            event.action = Action::RetryingSame;
            event.details.wait_seconds = Some(delay.as_secs());
        }
        self.last_error = Some(self.failover.report_failure(Some(&protocol), || {
            super::health_settlement::publish(self.gateway, event)
        }));
        let mut retry_delay = retry_delay;
        drop(admission);
        if !replayable {
            // The provider may be reading the pages, or making the file,
            // already: the client has the failure, wherever the request is.
            self.failover.finish(super::failover::Exit::ReplayUnsafe);
            return End::Final(Box::new(error(
                StatusCode::BAD_GATEWAY,
                code::NETWORK,
                "上游连接中断，请求可能已开始处理，未自动重放",
            )));
        }
        if connection && (retry_delay.is_some() || stranded) {
            match super::connectivity::settle(
                self.gateway,
                &route,
                self.settings,
                self.request_budget,
                self.plan.model.as_deref(),
                stranded,
                self.taken(),
            )
            .await
            {
                super::connectivity::Verdict::Reachable => {}
                super::connectivity::Verdict::Unreachable => {
                    retry_delay = None;
                    // Held or not, a provider taken out of the queue leaves
                    // the request to the queue as it is now.
                    self.release(&route.provider.id);
                }
                super::connectivity::Verdict::Restored => {
                    self.ordinary_attempts = self.ordinary_attempts.saturating_sub(1);
                    self.transient_retries = 0;
                    retry_delay = Some(Duration::ZERO);
                }
            }
        }
        if let Some(delay) = retry_delay {
            if let Err(end) = self.transient_retry(&route, reset_generation, delay).await {
                return end;
            }
        }
        End::Again
    }
    /// Waits out the delay before the request goes back to the provider that
    /// just failed it, which it then tries first if that provider is still
    /// queued and available. The failed attempt is released before this.
    async fn transient_retry(
        &mut self,
        route: &Route,
        reset_generation: u64,
        delay: Duration,
    ) -> Result<(), End> {
        self.failover.wait(
            super::failover::WaitKind::TransientRetry,
            Some(delay.as_secs()),
        );
        self.request_budget
            .describe(None, self.plan.model.as_deref(), "retry");
        let id = &route.provider.id;
        let waited = self
            .gateway
            .0
            .admission
            .wait_transient(
                CapacitySource {
                    provider_id: id.clone(),
                    reset_generation,
                },
                delay,
                self.max_waiting(),
            )
            .await;
        match waited {
            Ok(()) => {
                if self.live_ids().contains(id)
                    && route.health_for(&self.plan.requirement).available
                {
                    self.ids.insert(0, id.clone());
                    self.retry_owner = Some(id.clone());
                } else {
                    // Taken out of the queue meanwhile: the queue as it is now.
                    self.release(id);
                }
                Ok(())
            }
            Err(Rejected::Stopped) => {
                self.failover.finish(super::failover::Exit::Stopped);
                Err(End::reply(stopped()))
            }
            Err(_) => Err(End::Stop),
        }
    }
    /// No response head arrived in time.
    async fn headers_timeout(&mut self, mut attempt: Attempt) -> End {
        if attempt.route.endless() && self.asks_again(&attempt.route) {
            attempt
                .protocol
                .timeout("response_headers", self.first_byte_seconds());
            attempt.protocol.finish(None, code::FIRST_BYTE_TIMEOUT);
            let details = attempt.protocol.observation.error.clone();
            return self
                .retry_here(
                    attempt,
                    None,
                    code::FIRST_BYTE_TIMEOUT,
                    details,
                    None,
                    false,
                )
                .await;
        }
        let Attempt {
            mut admission,
            route,
            mut protocol,
            ..
        } = attempt;
        self.failover.failure(super::failover::Failure::Transport);
        // DSH's requests go on to the next provider, those that may arrive
        // twice without harm.
        let retry_dsh = route.client_id == super::ClientId::Dsh
            && self.repeatable()
            && self.fallback(&route.provider.id, false) == Action::TryingNext;
        protocol.timeout("response_headers", self.first_byte_seconds());
        protocol.finish(None, code::FIRST_BYTE_TIMEOUT);
        // Endless mode counts no failure against its provider, also for a
        // request it does not ask for again.
        let counted = !route.endless();
        self.last_error = Some(self.failover.report_failure(Some(&protocol), || {
            admission.permits.report(
                self.gateway,
                &route,
                self.plan.model.as_deref(),
                Reason::Network,
                self.after(if retry_dsh {
                    Action::TryingNext
                } else {
                    Action::Returned
                }),
                None,
                self.attempted,
                crate::events::Details {
                    phase: Some(crate::events::Phase::Headers),
                    local_code: Some(code::FIRST_BYTE_TIMEOUT.into()),
                    counted_failure: Some(counted),
                    ..protocol.observation.error.clone()
                },
            )
        }));
        if counted {
            admission.permits.failure(self.settings, None);
        } else {
            admission.permits.observed(self.settings);
        }
        if retry_dsh {
            self.last_category = code::FIRST_BYTE_TIMEOUT;
            return End::Again;
        }
        self.failover.finish(super::failover::Exit::ReplayUnsafe);
        // The HTTP client already owns the request. Not seeing headers
        // cannot establish that its body never reached the provider.
        End::reply(error(
            StatusCode::GATEWAY_TIMEOUT,
            code::FIRST_BYTE_TIMEOUT,
            "上游首字节超时，请求可能已开始处理，未自动重放",
        ))
    }
    /// The provider accepted a WebSocket upgrade: joins the two sockets.
    fn tunnel(mut self, attempt: Attempt, mut response: Response<Incoming>) -> Response<WireBody> {
        let Attempt {
            mut admission,
            route,
            mut protocol,
            rerouted,
            ..
        } = attempt;
        let status = response.status();
        let (active, traffic) = (self.active, self.traffic);
        self.failover.finish(super::failover::Exit::Forwarded);
        admission.permits.success(self.settings);
        let Admission { permits, slot, .. } = admission;
        let upstream_upgrade = hyper::upgrade::on(&mut response);
        let (mut response_parts, _) = response.into_parts();
        clean_headers(&mut response_parts.headers, true);
        let downstream = self.downstream_upgrade.expect("upgrade exists");
        let g = self.gateway.clone();
        let cfg = self.settings.clone();
        let provider_for_tunnel = route.provider.clone();
        // Nothing read here says whose the connection is, so it is not ended
        // with a key. It is ended with the client's gateway.
        let mut shutdown = stop_signal(&g);
        tokio::spawn(async move {
            let _active = active;
            let _traffic = traffic;
            let _slot = slot;
            let mut permits = permits;
            let connected = tokio::select! {
                biased;
                _ = stopping(&mut shutdown) => return,
                connected = async { tokio::try_join!(upstream_upgrade, downstream) } => connected,
            };
            if let Ok((a, b)) = connected {
                let (mut a, mut b) = (TokioIo::new(a), TokioIo::new(b));
                // Opaque tunnel preserves every data/control/close frame, including binary payloads.
                let ended = tokio::select! {
                    biased;
                    _ = stopping(&mut shutdown) => code::GATEWAY_STOPPED,
                    result = tokio::io::copy_bidirectional(&mut a, &mut b) => {
                        if result.is_ok() {
                            code::OK
                        } else {
                            code::STREAM_INTERRUPTED
                        }
                    }
                };
                protocol.finish(Some(101), ended);
                if protocol.succeeded() {
                    g.persist_success(&provider_for_tunnel).await;
                }
                permits.neutral(&cfg);
            }
        });
        if rerouted {
            self.gateway.record(
                Some(&route.provider.id),
                self.plan.model.as_deref(),
                Reason::Failover,
                Action::Routed,
                Some(status.as_u16()),
                Some(self.attempted.min(u32::MAX as usize) as u32),
            );
        }
        Response::from_parts(response_parts, replay::empty())
    }
    /// The provider answered with an error status.
    /// `route` answered that it has no endpoint or hosted tool this request
    /// needs. It is taken not to have the one the answer shows it lacks,
    /// where it is set to tell, and has no more of this request either way;
    /// the request goes on to the next provider that may, as though this one
    /// had never been tried, and nothing is held against the provider's
    /// health. With none left the client is told that no provider serves the
    /// request.
    fn unsupported_by(
        &mut self,
        route: &Route,
        admission: &mut Admission,
        protocol: &super::protocol::Protocol,
        status: StatusCode,
        mut details: crate::events::Details,
    ) -> End {
        let now = std::time::SystemTime::now();
        for ability in super::special::lacking(self.plan.requested).iter() {
            self.gateway
                .abilities()
                .learn_unsupported(&route.provider, ability, now);
        }
        self.unsupported.insert(route.provider.id.clone());
        if !self.unpin(false) {
            self.ordinary_attempts = self.ordinary_attempts.saturating_sub(1);
        }
        self.retry_owner = None;
        self.ids.retain(|id| id != &route.provider.id);
        let next = self.ids.iter().any(|id| {
            !self.unsupported.contains(id)
                && self
                    .routes
                    .get(id)
                    .is_some_and(|r| self.gateway.admits(r, self.plan.needs))
        });
        // What the provider said stays beside why it was passed over.
        details.error_basis = Some(crate::events::ErrorBasis::Unsupported);
        details.phase = Some(crate::events::Phase::Response);
        details.health_scope = Some(crate::events::HealthScope::Request);
        details.counted_failure = Some(false);
        details.wait_seconds = None;
        let event = admission.permits.prepare_report(
            self.gateway,
            route,
            self.plan.model.as_deref(),
            Reason::ProtocolError,
            self.after(if next {
                Action::TryingNext
            } else {
                Action::Returned
            }),
            Some(status.as_u16()),
            self.attempted,
            details,
        );
        admission.permits.neutral(self.settings);
        self.failover.failure(super::failover::Failure::Protocol);
        self.last_error = Some(self.failover.report_failure(Some(protocol), || {
            super::health_settlement::publish(self.gateway, event)
        }));
        self.last = Some(error(
            StatusCode::SERVICE_UNAVAILABLE,
            code::NO_PROVIDER,
            "没有供应商支持此接口",
        ));
        self.last_category = code::NO_PROVIDER;
        if self.ordinary.is_some() {
            End::Stop
        } else {
            End::Again
        }
    }
    /// The search a response of `route` must show it ran: none where the
    /// provider is one whose own service it is, whose model may answer
    /// without one (`ability::own_search`).
    fn expected(&self, route: &Route) -> Option<super::special::Expected> {
        if self.websocket || super::ability::own_search(route.client_id, &route.provider) {
            return None;
        }
        super::special::expected(self.plan.needs, self.plan.hints.as_ref().ok())
    }
    /// A response that had to search, read whole before the client has any
    /// of it, shows no search: its provider is taken not to run it where the
    /// request named or required the search, and the request goes on to the
    /// next provider that may, keeping the answer in case none serves it
    /// better. With no such provider the client has the answer it got.
    fn unsearched(
        &mut self,
        mut attempt: Attempt,
        opening: Opening,
    ) -> Result<(Attempt, Opening), End> {
        let Some(expected) = self.expected(&attempt.route) else {
            return Ok((attempt, opening));
        };
        if !opening.ended
            || opening.failed
            || !attempt.protocol.succeeded()
            || super::special::verdict(expected, &attempt.protocol)
                != super::special::Verdict::Skipped
        {
            return Ok((attempt, opening));
        }
        let id = attempt.route.provider.id.clone();
        super::special::learn_skipped(self.gateway, &attempt.route, expected);
        self.unsupported.insert(id.clone());
        let next = match &self.ordinary {
            Some(_) => self.goes_on(),
            None => {
                let rest = match (&self.claude_owner, &self.unpinned) {
                    (Some(_), Some((rest, _))) => rest,
                    _ => &self.ids,
                };
                rest.iter().any(|other| {
                    other != &id
                        && !self.unsupported.contains(other)
                        && self
                            .routes
                            .get(other)
                            .is_some_and(|r| self.gateway.admits(r, self.plan.needs))
                })
            }
        };
        let status = opening.status.as_u16();
        let event = super::special::skipped_event(
            self.gateway,
            &attempt.route,
            expected,
            self.plan.model.as_deref(),
            self.after(if next {
                Action::TryingNext
            } else {
                Action::Returned
            }),
            status,
            self.attempted,
        );
        if !next {
            super::health_settlement::publish(self.gateway, event);
            return Ok((attempt, opening));
        }
        attempt.admission.permits.neutral(self.settings);
        self.failover.failure(super::failover::Failure::Protocol);
        self.last_error = Some(self.failover.report_failure(Some(&attempt.protocol), || {
            super::health_settlement::publish(self.gateway, event)
        }));
        if !self.unpin(false) {
            self.ordinary_attempts = self.ordinary_attempts.saturating_sub(1);
        }
        self.retry_owner = None;
        self.ids.retain(|other| other != &id);
        let Opening {
            parts,
            body,
            prefix,
            preinspected,
            ..
        } = opening;
        let body = if preinspected {
            body
        } else {
            let mut whole = Vec::new();
            for (frame, _, _) in &prefix {
                if let Some(data) = frame.data_ref() {
                    whole.extend_from_slice(data);
                }
            }
            replay::full(whole)
        };
        let mut parts = parts;
        parts.headers.remove(header::CONTENT_LENGTH);
        if self.unsearched.is_none() {
            let observation = &attempt.protocol.observation;
            self.unsearched = Some(Unsearched {
                response: Response::from_parts(parts, body),
                provider: attempt.route.provider.clone(),
                model: self
                    .plan
                    .model
                    .clone()
                    .or_else(|| observation.model.clone()),
                response_id: observation.response_id.clone(),
            });
        }
        Err(if self.ordinary.is_some() {
            End::Stop
        } else {
            End::Again
        })
    }
    async fn rejected(&mut self, attempt: Attempt, response: Response<Incoming>) -> End {
        let Attempt {
            mut admission,
            route,
            mut protocol,
            reset_generation,
            ..
        } = attempt;
        let status = response.status();
        let cooldown = response
            .headers()
            .get(header::RETRY_AFTER)
            .and_then(|h| h.to_str().ok())
            .and_then(circuit::retry_after);
        let (mut response_parts, body) = response.into_parts();
        clean_headers(&mut response_parts.headers, false);
        let captured = Replay::capture_observed(
            body,
            &self.gateway.0.spool,
            Some(Duration::from_secs(self.settings.idle_seconds)),
            |bytes| protocol.feed(bytes),
        )
        .await;
        if captured
            .as_ref()
            .err()
            .and_then(|e| e.downcast_ref::<std::io::Error>())
            .is_some_and(|e| e.kind() == std::io::ErrorKind::TimedOut)
        {
            protocol.timeout("error_body_idle", self.settings.idle_seconds);
        }
        // The answer was read and decoded to its end: only then does what it
        // says of an endpoint tell anything.
        let mut whole = false;
        let decoded = match &captured {
            Ok(body) => {
                let encoded = body.prefix(2 * 1024 * 1024).await.unwrap_or_default();
                protocol.finish(Some(status.as_u16()), code::HTTP);
                let encoding = content_encoding(&response_parts.headers).unwrap_or("identity");
                let limit = 128 * 1024;
                match replay::decode_prefix(&encoded, encoding, limit) {
                    Ok(text) => {
                        whole = encoded.len() as u64 == body.length && text.len() < limit;
                        text
                    }
                    Err(_) => Vec::new(),
                }
            }
            Err(e) => {
                protocol.finish(Some(status.as_u16()), unread(e, code::STREAM_INTERRUPTED));
                Vec::new()
            }
        };
        if let Some(account) = &route.account {
            // DeepSeek says so where DSH's login no longer stands.
            let code = serde_json::from_slice::<serde_json::Value>(&decoded)
                .ok()
                .and_then(|value| super::failure_policy::details_value(&value, true).upstream_code);
            account.answered(status.as_u16(), code.as_deref());
        }
        let (classified, server_retry) = super::failure_policy::http_with_rules(
            status.as_u16(),
            &response_parts.headers,
            &decoded,
            &self.settings.custom_failure_rules,
        );
        let mut cooldown = cooldown
            .max(server_retry)
            .max(protocol.observation.retry_after);
        let compact_error = self.plan.ownership.as_ref().is_some_and(|lease| {
            lease.handoff && lease.owner.as_deref() != Some(&route.provider.id)
        }) && protocol.observation.compaction_incompatible;
        if compact_error {
            if let Some(owner) = self
                .plan
                .ownership
                .as_ref()
                .and_then(|lease| lease.owner.as_ref())
                .filter(|owner| self.ids.contains(owner))
            {
                self.retry_owner = Some(owner.clone());
            }
        }
        let model_error = protocol.observation.terminal
            == Some(super::protocol::Terminal::ModelUnavailable)
            || super::failure_policy::model_http(status.as_u16(), &decoded);
        let mut details = if protocol.observation.error.raw.is_some() {
            protocol.observation.error.clone()
        } else {
            classified
        };
        if details == crate::events::Details::default() {
            details = protocol.observation.error.clone();
        }
        if route.client_id == super::ClientId::Dsh
            && !model_error
            && matches!(status.as_u16(), 401..=403)
        {
            details.health_scope = Some(crate::events::HealthScope::Provider);
        }
        let policy = super::failure_policy::decision(Some(status.as_u16()), &details);
        // A provider without the endpoint or hosted tool the request needs is
        // never retried for it, in endless mode either: the request goes on
        // to the next provider that may have it.
        if whole
            && !self.plan.needs.is_empty()
            && super::special::unsupported(status.as_u16(), &decoded)
        {
            return self.unsupported_by(&route, &mut admission, &protocol, status, details);
        }
        // What a request for a special endpoint or hosted tool got wrong, any
        // other provider gets wrong too: the client has it at once, in
        // endless mode and with the status listed as well, and the next
        // provider of a queue that took the request over does not have it.
        let request_fault = !self.plan.needs.is_empty()
            && matches!(status.as_u16(), 400 | 404 | 413 | 422)
            && !(compact_error || model_error || policy.hard || policy.retryable);
        // A model this provider does not have is not waited out, whatever the
        // status: the request goes on to the next provider at once.
        let moved = model_error && self.unpin(true);
        if !moved && !request_fault && route.endless() {
            let reply = match captured {
                Ok(body) => Response::from_parts(response_parts, body.body()),
                Err(_) => error(status, code::UPSTREAM_BODY, "上游错误响应未完整接收"),
            };
            let code = status.as_u16();
            let transient = !policy.hard
                && policy.retryable
                && (policy.temporary
                    || matches!(code, 408 | 425 | 429)
                    || circuit::is_server_error(code));
            // A day, week or month's quota comes back on its own, so endless
            // mode waits for it; a balance, a key or an account does not.
            let window = details.error_basis == Some(crate::events::ErrorBasis::QuotaExhausted);
            // A listed status is retried whatever the body says.
            let listed = route.risk_codes().contains(&code);
            if !model_error && !compact_error && (transient || window || listed) {
                self.last = Some(reply);
                return self
                    .retry_here(
                        Attempt {
                            admission,
                            route,
                            protocol,
                            reset_generation,
                            rerouted: false,
                            started: Instant::now(),
                        },
                        Some(status.as_u16()),
                        code::HTTP,
                        details,
                        cooldown,
                        false,
                    )
                    .await;
            }
            let event = admission.permits.prepare_report(
                self.gateway,
                &route,
                self.plan.model.as_deref(),
                policy.reason,
                self.after(Action::Returned),
                Some(status.as_u16()),
                self.attempted,
                details.clone(),
            );
            admission
                .permits
                .policy(self.settings, Some(status.as_u16()), &details, cooldown);
            self.failover.report_failure(Some(&protocol), || {
                super::health_settlement::publish(self.gateway, event)
            });
            return End::reply(reply);
        }
        let hard_rejection = policy.hard;
        if hard_rejection {
            self.hard_denied
                .insert((route.provider.id.clone(), route.provider.version.clone()));
        }
        let capacity = !model_error && !hard_rejection && policy.temporary;
        let wait_same =
            capacity && self.plan.established_capacity_owner.as_deref() == Some(&route.provider.id);
        if capacity && !self.websocket {
            self.ordinary_attempts = self.ordinary_attempts.saturating_sub(1);
            self.capacity_protected = true;
            self.wait_budget.protect_capacity();
        }
        let retryable = compact_error || model_error || hard_rejection || policy.retryable;
        let retry_same = circuit::is_server_error(status.as_u16())
            && !compact_error
            && !model_error
            && !capacity
            && !hard_rejection
            && self.stays(&route);
        self.failover.failure(if hard_rejection {
            super::failover::Failure::AccountRejected
        } else if model_error {
            super::failover::Failure::ModelUnavailable
        } else if status == StatusCode::TOO_MANY_REQUESTS || capacity {
            super::failover::Failure::RateLimit
        } else if compact_error {
            super::failover::Failure::Protocol
        } else {
            super::failover::Failure::UpstreamService
        });
        let will_retry = retryable && self.fallback(&route.provider.id, true) == Action::TryingNext;
        let reason = if compact_error {
            Reason::ProtocolError
        } else {
            policy.reason
        };
        details.phase = Some(crate::events::Phase::Response);
        details.counted_failure = Some(!compact_error && policy.counted_failure);
        details.wait_seconds =
            cooldown.map(|d| d.as_secs().saturating_add(u64::from(d.subsec_nanos() > 0)));
        protocol.finish(
            Some(status.as_u16()),
            match &captured {
                Ok(_) => code::HTTP,
                Err(e) => unread(e, code::STREAM_INTERRUPTED),
            },
        );
        let mut event = admission.permits.prepare_report(
            self.gateway,
            &route,
            self.plan.model.as_deref(),
            reason,
            if request_fault {
                Action::Returned
            } else {
                self.after(if wait_same {
                    Action::RetryingSame
                } else if will_retry {
                    Action::TryingNext
                } else if capacity {
                    Action::Waiting
                } else {
                    Action::Returned
                })
            },
            Some(status.as_u16()),
            self.attempted,
            details,
        );
        if model_error || compact_error {
            admission.permits.neutral(self.settings);
        } else if capacity {
            admission.permits.capacity_limited(self.settings, cooldown);
        } else if hard_rejection {
            admission.permits.failure(self.settings, cooldown);
        } else if status == StatusCode::TOO_MANY_REQUESTS {
            admission.permits.rate_limited(self.settings, cooldown);
        } else if retryable {
            admission.permits.failure(self.settings, cooldown);
        } else {
            admission.permits.neutral(self.settings);
        }
        let retry_delay = super::attempt::same_provider_delay(
            retry_same,
            &route.health_for(&self.plan.requirement),
            &mut self.transient_retries,
            cooldown,
        );
        if let Some(delay) = retry_delay {
            event.action = Action::RetryingSame;
            event.details.wait_seconds = Some(delay.as_secs());
        }
        self.last_error = Some(self.failover.report_failure(Some(&protocol), || {
            super::health_settlement::publish(self.gateway, event)
        }));
        if capacity {
            cooldown = cooldown.max(Some(Duration::from_secs(
                route.health_for(&self.plan.requirement).retry_in,
            )));
        }
        if !retryable {
            self.ids.clear();
        }
        if let Ok(body) = captured {
            self.last = Some(Response::from_parts(response_parts, body.body()));
        }
        self.last_category = code::HTTP;
        if !retryable {
            self.failover
                .finish(super::failover::Exit::PermanentRejection);
            let reply = self.last.take().unwrap_or_else(|| {
                error(
                    StatusCode::BAD_GATEWAY,
                    code::UPSTREAM_BODY,
                    "上游错误响应读取失败",
                )
            });
            if request_fault {
                return End::Final(Box::new(reply));
            }
            return End::reply(reply);
        }
        if let Some(delay) = retry_delay {
            // Release the failed attempt before registering a bounded wait.
            // Keep the original spool, model, and response cursor untouched.
            drop(admission);
            if let Err(end) = self.transient_retry(&route, reset_generation, delay).await {
                return end;
            }
        }
        if capacity {
            if wait_same {
                self.capacity_wait_owner = Some(route.provider.id.clone());
                self.ids.clear();
            }
            self.capacity_pending = true;
            self.capacity_sources.push(CapacitySource {
                provider_id: route.provider.id.clone(),
                reset_generation,
            });
            self.capacity_retry_after = self.capacity_retry_after.max(cooldown);
        }
        End::Again
    }
    /// Reads the start of an accepted response until it shows output, a
    /// terminal outcome or a failure.
    async fn opening(
        &mut self,
        attempt: &mut Attempt,
        response: Response<Incoming>,
        stream: bool,
    ) -> Opening {
        if self.holds(&attempt.route) {
            return self.buffered_opening(attempt, response).await;
        }
        let status = response.status();
        let protocol = &mut attempt.protocol;
        let started = attempt.started;
        let (mut response_parts, body) = response.into_parts();
        let mut body = body
            .map_err(|error| Box::new(error) as BoxError)
            .boxed_unsync();
        clean_headers(&mut response_parts.headers, false);
        let mut first_deadline = tokio::time::Instant::now()
            + Duration::from_secs(self.settings.first_byte_seconds)
                .saturating_sub(started.elapsed());
        // Buffer through initialization and heartbeats until effective output or a
        // terminal outcome (or bounded JSON); preserve
        // the original frames and encoding exactly, including comments/trailers.
        let json = response_parts
            .headers
            .get(header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .is_some_and(|v| v.to_ascii_lowercase().contains("json"));
        // DeepSeek's OCR keeps its connection alive with newlines until its
        // JSON is read: they are handed on as they come, and from the first
        // of them the answer is the client's, wherever it ends.
        let kept_alive = self.plan.app == Some(super::deepseek::App::Ocr);
        let mut preinspected = false;
        let mut inspected_bytes = 0u64;
        let mut prefix = Vec::new();
        let mut prefix_bytes = 0;
        let mut ended = false;
        let mut failed = false;
        let mut failure_kind = code::FIRST_BYTE_TIMEOUT;
        let mut quiet = None;
        loop {
            match self
                .request_budget
                .response(first_deadline, self.started_silence(), body.frame())
                .await
            {
                Ok(Some(Ok(frame))) => {
                    if let Some(bytes) = frame.data_ref() {
                        prefix_bytes += bytes.len();
                        protocol.feed(bytes);
                        if !stream
                            && !bytes.is_empty()
                            && (kept_alive || (!json && !protocol.possible_bare_capacity()))
                        {
                            protocol.effective_output();
                        }
                        if !bytes.is_empty() {
                            first_deadline = tokio::time::Instant::now()
                                + Duration::from_secs(self.settings.idle_seconds);
                        }
                    }
                    prefix.push((
                        frame,
                        protocol.terminal().is_some(),
                        protocol.business_observed(),
                    ));
                    if body.is_end_stream() {
                        ended = true;
                    }
                    if !ended
                        && (prefix_bytes >= 2 * 1024 * 1024 || prefix.len() >= 4096)
                        && !protocol.search_content_observed()
                        && protocol.terminal().is_none()
                    {
                        let frames = std::mem::take(&mut prefix);
                        let mut observed = prefix_bytes;
                        let captured = {
                            let upstream = &mut body;
                            let prefix_stream = futures_util::stream::iter(
                                frames
                                    .into_iter()
                                    .map(|(frame, _, _)| Ok::<_, std::io::Error>(frame)),
                            );
                            let tail_stream =
                                futures_util::stream::unfold(upstream, |upstream| async move {
                                    upstream
                                        .frame()
                                        .await
                                        .map(|res| (res.map_err(std::io::Error::other), upstream))
                                });
                            let remainder: std::pin::Pin<
                                Box<
                                    dyn futures_util::Stream<
                                            Item = Result<
                                                hyper::body::Frame<Bytes>,
                                                std::io::Error,
                                            >,
                                        > + Send
                                        + '_,
                                >,
                            > = Box::pin(futures_util::StreamExt::chain(
                                prefix_stream,
                                tail_stream,
                            ));
                            let mut remainder =
                                StreamBody::new(remainder).map_err(|error: std::io::Error| error);
                            Replay::capture_until(
                                &mut remainder,
                                &self.gateway.0.spool,
                                Some(Duration::from_secs(self.settings.idle_seconds)),
                                |bytes| {
                                    if observed > 0 {
                                        observed = observed.saturating_sub(bytes.len());
                                    } else {
                                        protocol.feed(bytes);
                                    }
                                    stream
                                        && (protocol.search_content_observed()
                                            || protocol.terminal().is_some())
                                },
                            )
                            .await
                        };
                        ended = body.is_end_stream();
                        match captured {
                            Ok(spooled) => {
                                inspected_bytes = spooled.length;
                                let buffered = spooled.body();
                                let upstream = body;
                                body = StreamBody::new(futures_util::stream::unfold(
                                    (Some(buffered), upstream),
                                    |(mut buffered, mut upstream)| async move {
                                        if let Some(b) = buffered.as_mut() {
                                            if let Some(frame) = b.frame().await {
                                                return Some((frame, (buffered, upstream)));
                                            }
                                            buffered = None;
                                        }
                                        upstream
                                            .frame()
                                            .await
                                            .map(|frame| (frame, (buffered, upstream)))
                                    },
                                ))
                                .boxed_unsync();
                                preinspected = true;
                            }
                            Err(e) => {
                                failed = true;
                                failure_kind = unread(&e, code::UPSTREAM_BODY);
                            }
                        }
                        break;
                    }
                    if ended
                        || (!stream && kept_alive)
                        || (!stream && !json && !protocol.possible_bare_capacity())
                        || (stream
                            && (protocol.search_content_observed()
                                || protocol.terminal().is_some()))
                    {
                        break;
                    }
                }
                Ok(None) => {
                    ended = true;
                    break;
                }
                result => {
                    failed = true;
                    quiet = result.as_ref().err().copied();
                    failure_kind = if result.is_err() && prefix_bytes != 0 {
                        code::STREAM_TIMEOUT
                    } else if result.is_err() {
                        code::FIRST_BYTE_TIMEOUT
                    } else {
                        code::STREAM_INTERRUPTED
                    };
                    break;
                }
            }
        }
        if failed {
            if quiet == Some(Quiet::Held) {
                protocol.timeout("hold_idle", self.settings.hold_idle_seconds);
            } else if failure_kind.ends_with("TIMEOUT") {
                protocol.timeout(
                    if prefix_bytes == 0 {
                        "first_byte"
                    } else {
                        "first_event_idle"
                    },
                    if prefix_bytes == 0 {
                        self.first_byte_seconds()
                    } else {
                        self.settings.idle_seconds
                    },
                );
            }
            protocol.finish(Some(status.as_u16()), failure_kind);
        }
        Opening {
            status,
            parts: response_parts,
            body,
            prefix,
            prefix_bytes,
            ended,
            failed,
            failure_kind,
            preinspected,
            inspected_bytes,
            probe: quiet == Some(Quiet::Held),
        }
    }
    async fn buffered_opening(
        &mut self,
        attempt: &mut Attempt,
        response: Response<Incoming>,
    ) -> Opening {
        let status = response.status();
        let end_at_stop = ends_at_message_stop(&attempt.route, status, response.headers());
        let messages = is_messages_path(self.parts.uri.path());
        let (mut parts, upstream) = response.into_parts();
        clean_headers(&mut parts.headers, false);
        let deadline = tokio::time::Instant::now()
            + Duration::from_secs(self.settings.first_byte_seconds)
                .saturating_sub(attempt.started.elapsed());
        let mut failure_kind = code::STREAM_INTERRUPTED;
        let mut received = false;
        let mut quiet = None;
        let output = std::sync::atomic::AtomicBool::new(false);
        // The model is writing: a Claude stream is then held to the stall limit.
        let flowing = std::sync::atomic::AtomicBool::new(false);
        let stall = (attempt.route.client_id == super::ClientId::Claude)
            .then(|| Duration::from_secs(self.settings.stall_seconds));
        let first_byte_seconds = self.first_byte_seconds();
        let protocol = &mut attempt.protocol;
        let captured = {
            let failure_kind = &mut failure_kind;
            let received = &mut received;
            let quiet = &mut quiet;
            let request_budget = self.request_budget;
            let compaction = self.plan.operation == crate::usage::model::Operation::Compaction;
            let idle_seconds = self.settings.idle_seconds;
            let first_silence = self.started_silence();
            let (output, flowing) = (&output, &flowing);
            let frames: std::pin::Pin<
                Box<
                    dyn futures_util::Stream<
                            Item = Result<hyper::body::Frame<Bytes>, std::io::Error>,
                        > + Send
                        + '_,
                >,
            > = Box::pin(futures_util::stream::unfold(
                (upstream, deadline, received, quiet, failure_kind, false),
                move |(mut upstream, mut deadline, received, quiet, failure_kind, done)| async move {
                    if done {
                        return None;
                    }
                    let silence = match (first_silence, stall) {
                        (Silence::Compaction(_), _)
                            if output.load(std::sync::atomic::Ordering::Relaxed) =>
                        {
                            Silence::Compaction(None)
                        }
                        (Silence::Started, Some(stall))
                            if flowing.load(std::sync::atomic::Ordering::Relaxed) =>
                        {
                            Silence::Flowing(stall)
                        }
                        (silence, _) => silence,
                    };
                    match request_budget
                        .response(deadline, silence, upstream.frame())
                        .await
                    {
                        Ok(Some(Ok(frame))) => {
                            if frame.data_ref().is_some_and(|data| !data.is_empty()) {
                                *received = true;
                                deadline =
                                    tokio::time::Instant::now() + Duration::from_secs(idle_seconds);
                            }
                            Some((
                                Ok::<_, std::io::Error>(frame),
                                (upstream, deadline, received, quiet, failure_kind, false),
                            ))
                        }
                        Ok(None) => None,
                        Ok(Some(Err(error))) => Some((
                            Err(std::io::Error::other(error)),
                            (upstream, deadline, received, quiet, failure_kind, true),
                        )),
                        Err(cause) => {
                            *quiet = Some(cause);
                            // Keep-alives are not a compaction's output.
                            *failure_kind =
                                if *received && !matches!(silence, Silence::Compaction(Some(_))) {
                                    code::STREAM_TIMEOUT
                                } else {
                                    code::FIRST_BYTE_TIMEOUT
                                };
                            Some((
                                Err(std::io::Error::new(
                                    std::io::ErrorKind::TimedOut,
                                    "上游响应超时",
                                )),
                                (upstream, deadline, received, quiet, failure_kind, true),
                            ))
                        }
                    }
                },
            ));
            let mut body = StreamBody::new(frames).map_err(|error: std::io::Error| error);
            let mut streaming = false;
            Replay::capture_until(&mut body, &self.gateway.0.spool, None, |data| {
                protocol.feed(data);
                if protocol.output_started() {
                    flowing.store(true, std::sync::atomic::Ordering::Relaxed);
                }
                if !streaming
                    && !protocol.explicit_failure()
                    && (protocol.observation.meter.first_token_ms.is_some()
                        || protocol.business_observed())
                {
                    streaming = true;
                    output.store(true, std::sync::atomic::Ordering::Relaxed);
                    self.traffic.streaming();
                    if !compaction {
                        self.request_budget.buffering();
                    }
                }
                end_at_stop && protocol.message_stopped()
            })
            .await
        };
        if captured.is_err() && failure_kind.ends_with("TIMEOUT") {
            let idle = failure_kind == code::STREAM_TIMEOUT;
            let (phase, seconds) = match quiet {
                Some(Quiet::Stalled) => ("stream_stall", self.settings.stall_seconds),
                Some(Quiet::Held) => ("hold_idle", self.settings.hold_idle_seconds),
                _ if idle => ("buffer_idle", self.settings.idle_seconds),
                _ => ("first_byte", first_byte_seconds),
            };
            protocol.timeout(phase, seconds);
        }
        if let Err(e) = &captured {
            failure_kind = unread(e, failure_kind);
        }
        let complete = protocol.finish_buffer(
            status.as_u16(),
            captured.as_ref().err().map(|_| failure_kind),
            end_at_stop,
            messages,
        );
        let (body, inspected_bytes) = captured.map_or_else(
            |_| (replay::empty(), 0),
            |replay| (replay.body(), replay.length),
        );
        Opening {
            status,
            parts,
            body,
            prefix: Vec::new(),
            prefix_bytes: 0,
            ended: true,
            failed: !complete,
            failure_kind,
            preinspected: true,
            inspected_bytes,
            probe: matches!(quiet, Some(Quiet::Stalled | Quiet::Held)),
        }
    }
    /// This machine could not keep the response, of which the client has had
    /// nothing: the provider answered and is not held to it, and another
    /// answer would find no more room.
    fn unkept(&mut self, attempt: Attempt, status: StatusCode) -> End {
        let Attempt {
            mut admission,
            route,
            protocol,
            ..
        } = attempt;
        let event = admission.permits.prepare_report(
            self.gateway,
            &route,
            self.plan.model.as_deref(),
            Reason::RequestInterrupted,
            self.after(Action::Returned),
            Some(status.as_u16()),
            self.attempted,
            crate::events::Details {
                phase: Some(crate::events::Phase::Response),
                health_scope: Some(crate::events::HealthScope::Request),
                local_code: Some(code::STORE.into()),
                message: Some(UNKEPT_RESPONSE.into()),
                counted_failure: Some(false),
                ..Default::default()
            },
        );
        admission.permits.neutral(self.settings);
        self.last_error = Some(self.failover.report_failure(Some(&protocol), || {
            super::health_settlement::publish(self.gateway, event)
        }));
        self.last_category = code::STORE;
        End::reply(error(
            StatusCode::INTERNAL_SERVER_ERROR,
            code::STORE,
            UNKEPT_RESPONSE,
        ))
    }
    /// The response broke off before any output, where a replay is still safe.
    async fn interrupted(
        &mut self,
        attempt: Attempt,
        status: StatusCode,
        failure_kind: &'static str,
        probe: bool,
    ) -> End {
        if self.asks_again(&attempt.route) {
            let details = attempt.protocol.observation.error.clone();
            return self
                .retry_here(
                    attempt,
                    Some(status.as_u16()),
                    failure_kind,
                    details,
                    None,
                    probe,
                )
                .await;
        }
        // What endless mode does not ask for again leaves the provider it was
        // fixed to: the rules without it decide where the request goes.
        self.unpin(false);
        let Attempt {
            mut admission,
            route,
            protocol,
            reset_generation,
            ..
        } = attempt;
        self.failover.failure(super::failover::Failure::Transport);
        let counted = !route.endless();
        // A page DSH asked to be read, or a document to be parsed, may be
        // under way at the provider still: it is charged there, and is not
        // asked for twice.
        let fallback = if route.client_id == super::ClientId::Dsh && !self.repeatable() {
            Action::Returned
        } else {
            self.fallback(&route.provider.id, true)
        };
        let mut event = admission.permits.prepare_report(
            self.gateway,
            &route,
            self.plan.model.as_deref(),
            Reason::Network,
            self.after(fallback),
            Some(status.as_u16()),
            self.attempted,
            crate::events::Details {
                phase: Some(crate::events::Phase::Response),
                local_code: Some(failure_kind.into()),
                counted_failure: Some(counted),
                ..protocol.observation.error.clone()
            },
        );
        if counted {
            admission.permits.failure(self.settings, None);
        } else {
            admission.permits.observed(self.settings);
        }
        let retry_delay = if failure_kind == code::STREAM_INTERRUPTED
            && self.repeatable()
            && self.plan.fixed_dsh.as_deref() == Some(&route.provider.id)
            && !self.plan.unknown_affinity
            && self.ordinary_attempts <= self.settings.max_retries
            && route.health_for(&self.plan.requirement).available
        {
            routing::transient_delay(&mut self.transient_retries, None)
        } else {
            None
        };
        if let Some(delay) = retry_delay {
            event.action = Action::RetryingSame;
            event.details.wait_seconds = Some(delay.as_secs());
        }
        self.last_error = Some(self.failover.report_failure(Some(&protocol), || {
            super::health_settlement::publish(self.gateway, event)
        }));
        self.last_category = failure_kind;
        if let Some(delay) = retry_delay {
            drop(admission);
            if let Err(end) = self.transient_retry(&route, reset_generation, delay).await {
                return end;
            }
        } else if route.client_id == super::ClientId::Dsh && fallback != Action::TryingNext {
            self.failover.finish(super::failover::Exit::ReplayUnsafe);
            return End::reply(error(
                if failure_kind.ends_with("TIMEOUT") {
                    StatusCode::GATEWAY_TIMEOUT
                } else {
                    StatusCode::BAD_GATEWAY
                },
                failure_kind,
                if failure_kind.ends_with("TIMEOUT") {
                    "上游响应超时"
                } else {
                    "上游响应流中断"
                },
            ));
        }
        End::Again
    }
    /// Settles a response whose start is itself a rejection; any other
    /// response goes on to the client.
    async fn initial_rejection(
        &mut self,
        attempt: Attempt,
        opening: &mut Opening,
    ) -> Result<Attempt, End> {
        let moved = attempt.protocol.terminal()
            == Some(super::protocol::Terminal::ModelUnavailable)
            && !attempt.protocol.observation.meter.content_seen
            && !attempt.protocol.observation.search_content
            && !attempt.protocol.observation.opaque_output
            && self.unpin(true);
        if !moved
            && (attempt.route.endless() || attempt.route.provider.buffer_complete_response)
            && attempt.protocol.explicit_failure()
        {
            let mut attempt = attempt;
            let details = attempt.protocol.observation.error.clone();
            let model_unavailable =
                attempt.protocol.terminal() == Some(super::protocol::Terminal::ModelUnavailable);
            let policy = super::failure_policy::decision(Some(opening.status.as_u16()), &details);
            // A listed code carried inside the response is retried whatever
            // else the rejection says, like a listed status.
            let endless = attempt.route.endless();
            let listed = endless
                && super::model::retry_class(
                    attempt.route.risk_codes(),
                    Some(opening.status.as_u16()),
                    &details,
                ) == RetryClass::Risk;
            // Endless mode also waits for a quota that comes back on its own.
            let window =
                endless && details.error_basis == Some(crate::events::ErrorBasis::QuotaExhausted);
            if !model_unavailable
                && (listed
                    || window
                    || (!policy.hard
                        && (policy.temporary
                            || details.error_basis
                                == Some(crate::events::ErrorBasis::ServiceError))))
            {
                let retry = attempt.protocol.observation.retry_after;
                return Err(self
                    .retry_here(
                        attempt,
                        Some(opening.status.as_u16()),
                        code::UPSTREAM_REJECTED,
                        details,
                        retry,
                        false,
                    )
                    .await);
            }
            observe_protocol(
                &attempt.protocol,
                &mut attempt.admission.permits,
                self.settings,
                self.gateway,
                &attempt.route,
                self.plan.model.as_deref(),
                Some(opening.status.as_u16()),
                self.attempted,
            );
            // Answered here: the general path below would rebuild the queue
            // and leave the provider endless mode fixed.
            return Err(End::reply(rejection(
                attempt.route.client_id,
                Some(opening.status.as_u16()),
                code::UPSTREAM_REJECTED,
                &details,
                model_unavailable,
            )));
        }
        let Attempt {
            mut admission,
            route,
            mut protocol,
            reset_generation,
            rerouted,
            started,
        } = attempt;
        let (status, failed) = (opening.status, opening.failed);
        if let Some(account) = &route.account {
            // DeepSeek may say so in a body it sends as a success.
            account.answered(
                status.as_u16(),
                protocol.observation.error.upstream_code.as_deref(),
            );
        }
        opening.ended |= failed;
        if opening.ended {
            protocol.finish(
                Some(status.as_u16()),
                if status.is_success() {
                    code::OK
                } else {
                    code::HTTP
                },
            );
            if protocol.terminal_observed() {
                if let Some((_, terminal, business)) = opening.prefix.last_mut() {
                    *terminal = true;
                    *business = true;
                }
            }
        }
        let before_output = !protocol.observation.meter.content_seen
            && !protocol.observation.search_content
            && !protocol.observation.opaque_output;
        let initial_model_error = before_output
            && protocol.terminal() == Some(super::protocol::Terminal::ModelUnavailable);
        let initial_compact_error = protocol.observation.compaction_incompatible
            && self.plan.ownership.as_ref().is_some_and(|lease| {
                lease.handoff && lease.owner.as_deref() != Some(&route.provider.id)
            });
        if initial_compact_error {
            if let Some(owner) = self
                .plan
                .ownership
                .as_ref()
                .and_then(|lease| lease.owner.as_ref())
                .filter(|owner| self.ids.contains(owner))
            {
                self.retry_owner = Some(owner.clone());
            }
        }
        let policy =
            super::failure_policy::decision(Some(status.as_u16()), &protocol.observation.error);
        let initial_hard_rejection = before_output && policy.hard;
        if initial_hard_rejection {
            self.hard_denied
                .insert((route.provider.id.clone(), route.provider.version.clone()));
        }
        let initial_capacity = before_output
            && !initial_hard_rejection
            && !self.websocket
            && !initial_model_error
            && policy.temporary;
        // This whole prefix is still private to the gateway. A body frame
        // can contain both generated deltas and a terminal service error;
        // observing those deltas is not proof that the client received them.
        let initial_service_error = (before_output || protocol.explicit_failure())
            && protocol.observation.error.error_basis
                == Some(crate::events::ErrorBasis::ServiceError);
        let initial_other_error = before_output && !failed && protocol.explicit_failure();
        let wait_same = initial_capacity
            && self.plan.established_capacity_owner.as_deref() == Some(&route.provider.id);
        if initial_model_error
            || initial_capacity
            || initial_compact_error
            || initial_hard_rejection
            || initial_service_error
            || initial_other_error
        {
            self.failover.failure(if initial_hard_rejection {
                super::failover::Failure::AccountRejected
            } else if initial_capacity {
                super::failover::Failure::RateLimit
            } else if initial_model_error {
                super::failover::Failure::ModelUnavailable
            } else if initial_service_error {
                super::failover::Failure::UpstreamService
            } else {
                super::failover::Failure::Protocol
            });
            let mut cooldown = opening
                .parts
                .headers
                .get(header::RETRY_AFTER)
                .and_then(|h| h.to_str().ok())
                .and_then(circuit::retry_after)
                .max(protocol.observation.retry_after);
            if initial_capacity {
                if wait_same {
                    self.capacity_wait_owner = Some(route.provider.id.clone());
                    self.ids.clear();
                }
                self.ordinary_attempts = self.ordinary_attempts.saturating_sub(1);
                self.capacity_protected = true;
                self.wait_budget.protect_capacity();

                self.capacity_pending = true;
                self.capacity_sources.push(CapacitySource {
                    provider_id: route.provider.id.clone(),
                    reset_generation,
                });
                self.capacity_retry_after = self.capacity_retry_after.max(cooldown);
            }
            protocol.finish(Some(status.as_u16()), code::HTTP);
            let retry_same = initial_service_error && self.stays(&route);
            let will_retry =
                policy.retryable && self.fallback(&route.provider.id, true) == Action::TryingNext;
            let mut details = protocol.observation.error.clone();
            details.phase = Some(crate::events::Phase::Response);
            details.counted_failure = Some(!initial_compact_error && policy.counted_failure);
            details.wait_seconds =
                cooldown.map(|d| d.as_secs().saturating_add(u64::from(d.subsec_nanos() > 0)));
            let mut event = admission.permits.prepare_report(
                self.gateway,
                &route,
                self.plan.model.as_deref(),
                if initial_compact_error {
                    Reason::ProtocolError
                } else {
                    policy.reason
                },
                self.after(if wait_same {
                    Action::RetryingSame
                } else if will_retry {
                    Action::TryingNext
                } else if initial_capacity {
                    Action::Waiting
                } else {
                    Action::Returned
                }),
                Some(status.as_u16()),
                self.attempted,
                details,
            );
            if initial_capacity {
                admission.permits.capacity_limited(self.settings, cooldown);
            } else if initial_hard_rejection || initial_service_error {
                admission.permits.failure(self.settings, cooldown);
            } else {
                admission.permits.neutral(self.settings);
            }
            let retry_delay = super::attempt::same_provider_delay(
                retry_same,
                &route.health_for(&self.plan.requirement),
                &mut self.transient_retries,
                cooldown,
            );
            if let Some(delay) = retry_delay {
                event.action = Action::RetryingSame;
                event.details.wait_seconds = Some(delay.as_secs());
            }
            self.last_error = Some(self.failover.report_failure(Some(&protocol), || {
                super::health_settlement::publish(self.gateway, event)
            }));
            if initial_capacity {
                cooldown = cooldown.max(Some(Duration::from_secs(
                    route.health_for(&self.plan.requirement).retry_in,
                )));
                self.capacity_retry_after = self.capacity_retry_after.max(cooldown);
            }
            // Rejected initialization frames are never a successful client response.
            // The upstream payload remains available in the error log.
            self.last = Some(error(
                StatusCode::BAD_GATEWAY,
                code::UPSTREAM_REJECTED,
                "上游业务请求失败，已结束本次重试",
            ));
            if !policy.retryable && !initial_compact_error {
                self.failover
                    .finish(super::failover::Exit::PermanentRejection);
                return Err(End::reply(self.last.take().unwrap()));
            }
            if let Some(delay) = retry_delay {
                // Release the failed attempt before registering a bounded wait.
                // Keep the original spool, model, and response cursor untouched.
                drop(admission);
                self.transient_retry(&route, reset_generation, delay)
                    .await?;
            } else if !will_retry && !initial_capacity {
                self.ids.clear();
            }
            self.last_category = if initial_hard_rejection || initial_service_error {
                code::UPSTREAM_REJECTED
            } else if initial_capacity {
                code::CAPACITY
            } else if initial_model_error {
                code::MODEL_UNAVAILABLE
            } else {
                code::UPSTREAM_REJECTED
            };
            return Err(End::Again);
        }
        Ok(Attempt {
            admission,
            route,
            protocol,
            reset_generation,
            rerouted,
            started,
        })
    }
    /// One round of the request: admission to a provider, the upstream
    /// request, and what its response head means for the request.
    async fn round(
        &mut self,
        stream_started: &mut Option<tokio::sync::oneshot::Sender<()>>,
    ) -> Result<Accepted, End> {
        self.traffic.waiting();
        // The provider this round goes back to: the one a retry returns to,
        // or the one endless mode fixed. Taken out of the queue while the
        // request waited, it no longer has the request.
        if let Some(id) = self
            .retry_owner
            .clone()
            .or_else(|| self.claude_owner.clone())
        {
            self.release(&id);
        }
        // An unknown previous_response_id has no safe owner to replay against;
        // preserve the existing one-attempt rule instead of silently
        // repeating the request on an arbitrary provider.
        if self.claude_owner.is_none()
            && ((self.plan.unknown_affinity && !self.capacity_protected)
                || (self.gateway.client_id() == super::ClientId::Claude && self.plan.continuation))
            && self.total_attempted > 0
        {
            return Err(End::Stop);
        }
        if self.ids.is_empty() {
            if self.ordinary.is_some() {
                // The provider that took the request over has had its turn.
                return Err(End::Stop);
            }
            return Err(self.await_capacity().await);
        }
        let (candidates, new_thread_model_denied) = self.candidates().await?;
        if self.parts.method == hyper::Method::POST
            && is_count_tokens_path(self.parts.uri.path())
            && !candidates.is_empty()
            && candidates.iter().all(|c| c.provider.filter_count_tokens)
        {
            return Err(End::reply(count_tokens_not_found()));
        }
        if !candidates.is_empty() && candidates.iter().all(|c| self.opens_early(c)) {
            if let Some(started) = stream_started.take() {
                let _ = started.send(());
            }
        }
        let mut admission = self.admit(&candidates).await?;
        let mut route = self.endpoint(&mut admission).await?;
        if route.provider.filter_count_tokens
            && self.parts.method == hyper::Method::POST
            && is_count_tokens_path(self.parts.uri.path())
        {
            return Err(End::reply(count_tokens_not_found()));
        }
        if self.opens_early(&route) {
            if let Some(started) = stream_started.take() {
                let _ = started.send(());
            }
        }
        if route.endless() {
            let rest = std::mem::take(&mut self.ids);
            if self.claude_owner.as_deref() != Some(&route.provider.id) {
                self.unpinned = Some((rest, self.ordinary_attempts));
            }
            self.claude_owner = Some(route.provider.id.clone());
            self.set_unbounded(true);
            self.wait_budget.pin_provider();
        }
        let (upstream, upstream_model) = match upstream_request(
            &mut route,
            self.parts,
            self.replay,
            self.plan.model.as_deref(),
            self.client_model(),
            self.ordinary.as_ref().and_then(|o| o.effort.as_deref()),
            self.plan.linked.as_ref(),
            self.plan.operation,
            self.request_budget,
            self.websocket,
        )
        .await
        {
            Ok(built) => built,
            Err(Unbuilt::Skip) => {
                // Nothing was sent: a fixed request moves on as well.
                self.unpin(false);
                return Err(End::Again);
            }
            Err(Unbuilt::Reject(response)) => return Err(End::Reply(response)),
        };
        if !self.eligible(&route.provider.id) {
            let mut admission = admission;
            admission.permits.neutral(self.settings);
            drop(admission);
            if self.release(&route.provider.id) {
                return Err(End::Again);
            }
            return Err(End::Stop);
        }
        let mut attempt = self.begin(admission, route, upstream_model, new_thread_model_denied);
        let deadline =
            tokio::time::Instant::now() + Duration::from_secs(self.settings.first_byte_seconds);
        let response = self
            .request_budget
            .response(
                deadline,
                self.first_silence(),
                attempt.route.client.request(upstream),
            )
            .await;
        let response = match response {
            Ok(Ok(response)) => response,
            Ok(Err(e)) => return Err(self.unreached(attempt, &e).await),
            Err(_) => return Err(self.headers_timeout(attempt).await),
        };
        let status = response.status();
        let stream = event_stream(response.headers());
        let encoding = content_encoding(response.headers()).unwrap_or("");
        attempt.protocol.response(status.as_u16(), stream, encoding);
        attempt.protocol.response_headers(response.headers());
        if status == StatusCode::SWITCHING_PROTOCOLS && self.websocket {
            return Ok(Accepted::Tunnel(attempt, Box::new(response)));
        }
        if status.as_u16() >= 400 {
            return Err(self.rejected(attempt, response).await);
        }
        let mut opening = self.opening(&mut attempt, response, stream).await;
        if opening.failed && opening.failure_kind == code::STORE {
            return Err(self.unkept(attempt, status));
        }
        if attempt.route.endless()
            && !attempt.route.provider.buffer_complete_response
            && opening.ended
            && !opening.failed
            && is_messages_path(self.parts.uri.path())
        {
            opening.failed = !attempt
                .protocol
                .finish_buffer(status.as_u16(), None, false, true);
            opening.failure_kind = code::STREAM_INTERRUPTED;
        }
        if opening.failed
            && (attempt.route.client_id == super::ClientId::Dsh
                || (self.asks_again(&attempt.route) && !attempt.protocol.explicit_failure())
                || super::attempt::transport_retry(
                    opening.prefix_bytes != 0,
                    attempt.protocol.transport_failure(),
                    opening.failure_kind,
                ))
        {
            return Err(self
                .interrupted(attempt, opening.status, opening.failure_kind, opening.probe)
                .await);
        }
        let attempt = self.initial_rejection(attempt, &mut opening).await?;
        let (attempt, opening) = self.unsearched(attempt, opening)?;
        Ok(Accepted::Stream(attempt, Box::new(opening)))
    }
    /// Starts the relay task for an accepted response and returns its head.
    fn hand_over(mut self, mut attempt: Attempt, opening: Opening) -> Response<WireBody> {
        self.request_budget.delivering();
        // One read whole was judged before it was handed over.
        let search = if opening.ended {
            None
        } else {
            self.expected(&attempt.route)
        };
        if self.holds(&attempt.route) {
            attempt.protocol.buffer_output(false);
            attempt.protocol.effective_output();
        }
        let Attempt {
            admission,
            route,
            protocol,
            rerouted,
            ..
        } = attempt;
        let Opening {
            status,
            parts: mut response_parts,
            body,
            prefix,
            mut ended,
            failed,
            failure_kind,
            preinspected,
            inspected_bytes,
            ..
        } = opening;
        if preinspected {
            ended = false;
        }
        let body = super::extra::answered(
            self.gateway,
            self.plan.keeping.as_ref(),
            &route,
            status,
            self.parts,
            &mut response_parts,
            &prefix,
            body,
        );
        let replay_unsafe = failed && failure_kind == code::FIRST_BYTE_TIMEOUT;
        if replay_unsafe {
            self.failover.failure(super::failover::Failure::Transport);
            protocol.associate_failure(self.failover.failure_generation());
        }
        self.failover.finish(if replay_unsafe {
            super::failover::Exit::ReplayUnsafe
        } else {
            super::failover::Exit::Forwarded
        });
        let Admission { permits, slot, .. } = admission;
        let g = self.gateway.clone();
        let cfg = self.settings.clone();
        let neutral = status.as_u16() >= 400;
        let end_at_stop = ends_at_message_stop(&route, status, &response_parts.headers);
        if rerouted {
            self.gateway.record(
                Some(&route.provider.id),
                self.plan.model.as_deref(),
                Reason::Failover,
                Action::Routed,
                Some(status.as_u16()),
                Some(self.attempted.min(u32::MAX as usize) as u32),
            );
        }
        let delivery = protocol.delivery();
        let output_delivery = delivery.clone();
        let activity = self
            .parts
            .extensions
            .get::<std::sync::Arc<super::wire_progress::Activity>>()
            .cloned()
            .unwrap_or_default();
        let (tx, receiver) = tokio::sync::mpsc::channel::<ForwardFrame>(2);
        let (ack_tx, ack_rx) = watch::channel(0u64);
        let sender = FrameSender {
            tx,
            ack: ack_rx,
            seq: 0,
        };
        let empty = ended && !failed && prefix.is_empty();
        if empty {
            output_delivery.body_complete();
        }
        let shutdown = stop_signal(self.gateway);
        tokio::spawn(relay(Relay {
            active: self.active,
            traffic: self.traffic,
            slot,
            protocol,
            g,
            route,
            model: self.plan.model,
            permits,
            cfg,
            status,
            attempted: self.attempted,
            prefix,
            request_budget: self.request_budget.clone(),
            sender,
            activity,
            shutdown,
            ended,
            failed,
            delivery,
            lasting: self.ordinary.is_none(),
            body,
            inspected_bytes,
            neutral,
            end_at_stop,
            operation: self.plan.operation,
            search,
        }));
        // Hyper may drop a Content-Length body immediately after its last frame,
        // without polling it again for None. Mark that frame before yielding it.
        Response::from_parts(
            response_parts,
            delivered(receiver, ack_tx, output_delivery, empty),
        )
    }
    /// No attempt produced a response to relay.
    fn exhausted(mut self) -> Response<WireBody> {
        self.failover
            .finish(if self.ordinary_attempts > self.settings.max_retries {
                super::failover::Exit::AttemptsExhausted
            } else {
                super::failover::Exit::NoEligibleProvider
            });
        self.gateway.record_final(
            self.last_error.as_ref(),
            self.failover.failure_reported(),
            self.previous_provider.as_deref(),
            self.plan.model.as_deref(),
            self.last.as_ref().map(|r| r.status().as_u16()),
            self.total_attempted,
        );
        if let Some(last) = self.unsearched_answer().or_else(|| self.last.take()) {
            return last;
        }
        {
            if self.last_category == code::RPM_LIMIT {
                let mut response = error(
                    StatusCode::TOO_MANY_REQUESTS,
                    code::RPM_LIMIT,
                    "供应商已达到 RPM 上限，等待后重试",
                );
                response.headers_mut().insert(
                    header::RETRY_AFTER,
                    self.rpm_retry_after
                        .unwrap_or(Duration::from_secs(1))
                        .as_secs()
                        .max(1)
                        .into(),
                );
                response
            } else if self.total_attempted == 0 && self.unserved() {
                error(
                    StatusCode::SERVICE_UNAVAILABLE,
                    code::NO_PROVIDER,
                    "没有供应商支持此接口",
                )
            } else {
                error(
                    if self.total_attempted == 0 {
                        StatusCode::SERVICE_UNAVAILABLE
                    } else {
                        StatusCode::BAD_GATEWAY
                    },
                    self.last_category,
                    if self.total_attempted == 0 {
                        "没有可用供应商，请检查队列和熔断状态"
                    } else {
                        "所有可用供应商均请求失败"
                    },
                )
            }
        }
    }
    /// The request needs what the queue's providers are set, or were seen,
    /// not to serve: none of those that would take its path has it, neither
    /// of the ordinary queue nor of the queue of its kind.
    fn unserved(&self) -> bool {
        if self.plan.needs.is_empty() {
            return false;
        }
        let ordinary = self.gateway.routing_ids(None);
        // The providers of the ordinary queue are among them.
        let live = self.gateway.taker_ids();
        let path = self.parts.uri.path();
        let routes: Vec<_> = self
            .gateway
            .routes_snapshot(Some(&live))
            .into_values()
            .filter(|route| {
                route.accepts_protocol(path)
                    && (ordinary.contains(&route.provider.id)
                        || self
                            .plan
                            .delegated
                            .is_some_and(|kind| route.delegate.takes(kind).is_some()))
            })
            .collect();
        !routes.is_empty()
            && routes.iter().all(|route| {
                self.unsupported.contains(&route.provider.id)
                    || !self.gateway.admits(route, self.plan.needs)
            })
    }
}
async fn forward(gateway: Gateway, request: Request<Incoming>) -> Response<WireBody> {
    let call = super::held_stream::Call::of(request.uri()).filter(|_| {
        gateway
            .request_state()
            .store
            .providers
            .iter()
            .any(|p| p.buffer_complete_response || p.endless_mode)
    });
    if let Some(call) = call {
        let (started, received) = tokio::sync::oneshot::channel();
        let client = caller(&gateway, request.extensions());
        // Keep the unboxed forwarding state out of the waiting future.
        super::held_stream::waiting(
            Box::pin(forward_inner(gateway, request, Some(started))),
            received,
            call,
            client,
        )
        .await
    } else {
        forward_inner(gateway, request, None).await
    }
}
async fn forward_inner(
    gateway: Gateway,
    mut request: Request<Incoming>,
    mut stream_started: Option<tokio::sync::oneshot::Sender<()>>,
) -> Response<WireBody> {
    let (settings, mode, mut ids, credential, origin, running, pi_only) = {
        let s = gateway.request_state();
        // The listener chose the client by the credentials as they were
        // published; these are the ones the client has now.
        let credential = super::listener::credential(
            request.headers(),
            &s.store.local_token,
            &s.store.entry_keys,
        );
        let origin = credential.flatten().and_then(|id| {
            s.store
                .entry_keys
                .iter()
                .find(|key| key.id == id)
                .and_then(|key| key.origin)
        });
        // The providers ordinary requests go to; one that only takes
        // requests over is found by the kind of request it takes.
        let ids: Vec<_> = s.store.in_use().into_iter().map(|p| p.id.clone()).collect();
        (
            s.store.settings.clone(),
            s.store.mode.clone(),
            ids,
            credential.map(|key| key.map(str::to_owned)),
            origin,
            s.running,
            s.pi_only(),
        )
    };
    if !running {
        return stopped();
    }
    let Some(entry_key) = credential else {
        return error(
            StatusCode::UNAUTHORIZED,
            code::LOCAL_AUTH,
            "本地网关认证失败",
        );
    };
    if pi_only && origin != Some(super::ClientId::Pi) {
        // Run for pi alone, the gateway serves the keys of pi's links and
        // nothing else: the client's own token and its other keys are told
        // as a stopped gateway's are.
        return error(
            StatusCode::SERVICE_UNAVAILABLE,
            code::PI_ONLY,
            &super::pi_only::refused(gateway.client_id()),
        );
    }
    if gateway.client_id() == super::ClientId::Pi && request.headers().contains_key(header::UPGRADE)
    {
        // pi speaks HTTP and server-sent events alone: what asks to become
        // something else is not pi's, and is neither bridged nor tunnelled.
        return error(
            StatusCode::BAD_REQUEST,
            code::WS_UNSUPPORTED,
            "pi 网关不支持协议升级",
        );
    }
    let websocket = request
        .headers()
        .get(header::UPGRADE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.eq_ignore_ascii_case("websocket"));
    let responses_socket = websocket
        && matches!(
            request.uri().path().trim_end_matches('/'),
            "/responses" | "/v1/responses"
        );
    if let Some(id) = entry_key {
        // A handed-out key is let in wherever the client's own is. What it
        // asks for is kept under it.
        request.extensions_mut().insert(EntryKeyId(id));
    }
    // Whose requests the key carries is what the client has it as now.
    request
        .extensions_mut()
        .insert(Caller(origin.unwrap_or_else(|| gateway.client_id())));
    if gateway.client_id() == super::ClientId::Agy && super::gemini::telemetry(request.uri().path())
    {
        // Antigravity's own metrics: a gateway answers them and sends nothing on.
        return Response::builder()
            .header(header::CONTENT_TYPE, "application/json")
            .body(replay::full("{}"))
            .expect("metric response");
    }
    if request.method() == hyper::Method::GET {
        if let Some(response) =
            super::catalog::codex_catalog(&gateway, &ids, request.uri(), request.headers()).await
        {
            return response;
        }
        if let Some(response) =
            super::catalog::local_list(&gateway, request.uri(), request.headers())
        {
            return response;
        }
        if let Some(response) = super::catalog::gemini_list(&gateway, request.uri()).await {
            return response;
        }
    }
    if gateway.client_id() == super::ClientId::Dsh
        && (super::delegation::dsh_tool_path(request.uri().path()).is_some()
            || super::deepseek::tool_address(request.uri().path()))
        && (websocket || request.method() != hyper::Method::POST)
    {
        // The addresses of DeepSeek Harness's tools take a POST and nothing
        // else: whatever else is asked of them finds no provider, as
        // everything asked there did before providers answered it. Speech
        // streamed in over a WebSocket is among it.
        return error(
            StatusCode::SERVICE_UNAVAILABLE,
            code::NO_PROVIDER,
            "没有可用供应商，请检查队列和熔断状态",
        );
    }
    let active = Active::new(gateway.clone());
    if responses_socket {
        // Each turn plans itself as the gateway then stands.
        return super::websocket::accept(gateway, request, settings, active);
    }
    // Capture all route versions before receiving the request body: edits only affect new requests.
    let eligible_ids = ids.clone();
    let mut routes = gateway.routes_snapshot(None);
    routes.retain(|_, route| route.accepts_protocol(request.uri().path()));
    let downstream_upgrade = websocket.then(|| hyper::upgrade::on(&mut request));
    let traffic = gateway.0.registry.freeze.request(gateway.client_id());
    let (mut parts, body) = request.into_parts();
    if let Some(refused) = super::extra::resume(&gateway, &mut parts) {
        return refused;
    }
    let replay = match Replay::capture_progress(
        body,
        &gateway.0.spool,
        Some(Duration::from_secs(settings.idle_seconds)),
    )
    .await
    {
        Ok(body) => body,
        // This machine's fault and none of the request's, which the client
        // may well send again: a full disk, or no leave to write to it.
        Err(e) if e.is::<super::spool::Unkept>() => {
            return error(
                StatusCode::INTERNAL_SERVER_ERROR,
                code::STORE,
                "本机无法暂存请求内容，请检查磁盘空间和 Vela 数据目录的权限",
            );
        }
        Err(_) => {
            return error(
                StatusCode::BAD_REQUEST,
                code::BODY,
                "请求未完整接收、超过 1 GiB 或已取消",
            );
        }
    };
    let request_budget = super::wait_budget::WaitBudget::tracked(
        settings.retry_budget_seconds,
        &gateway.0.pending_requests,
    );
    traffic.waiting();
    request_budget.begin();
    request_budget.attach_traffic(&traffic);
    let forwarding = async {
        let plan = match plan(
            &gateway,
            &parts,
            &replay,
            &mode,
            websocket,
            &eligible_ids,
            &mut ids,
            &routes,
        )
        .await
        {
            Ok(plan) => plan,
            Err(response) => return *response,
        };
        let mut failover = super::failover::Tracker::new(plan.usage_trace.clone());
        failover.attach_wait_budget(&request_budget);
        if mode == "auto"
            && plan.threads
            && (plan.responses || plan.claude_threads || plan.pi_threads)
        {
            failover.diagnostics(&gateway);
            if let Some(log) = failover.routing() {
                log.pending(
                    &parts.headers,
                    plan.hints.as_ref().ok(),
                    plan.ownership.as_deref(),
                    plan.continuation,
                );
            }
        }
        request_budget.describe(plan.pinned.as_deref(), plan.model.as_deref(), "admission");
        let wait_budget = admission_budget(&settings, &traffic, &plan);
        let mut cx = Exchange {
            gateway: &gateway,
            settings: &settings,
            failure_rules: settings.custom_failure_rules.as_slice().into(),
            mode,
            parts: &parts,
            replay: &replay,
            request_budget: &request_budget,
            websocket,
            active,
            traffic,
            downstream_upgrade,
            plan,
            ids,
            routes,
            failover,
            wait_budget,
            last: None,
            last_error: None,
            last_category: code::NO_PROVIDER,
            attempted: 0,
            total_attempted: 0,
            ordinary_attempts: 0,
            capacity_protected: false,
            previous_provider: None,
            capacity_pending: false,
            capacity_wait_owner: None,
            hard_denied: std::collections::HashSet::new(),
            capacity_retry_after: None,
            rpm_retry_after: None,
            capacity_sources: Vec::new(),
            transient_retries: 0,
            retry_owner: None,
            claude_owner: None,
            unpinned: None,
            unbounded: false,
            ordinary: None,
            taken_attempts: 0,
            asked: Vec::new(),
            busy: Vec::new(),
            unsupported: std::collections::HashSet::new(),
            unsearched: None,
        };
        if let Some(kind) = cx.plan.delegated {
            // With no provider of the kind's queue to have it, the request
            // is the ordinary queue's as it came.
            cx.delegate(kind);
        }
        loop {
            cx.refresh_endless();
            if cx.claude_owner.is_none() && cx.ordinary_attempts > cx.settings.max_retries {
                if cx.hand_back(None) {
                    continue;
                }
                break;
            }
            let before = (cx.attempted, cx.ordinary_attempts, cx.ids.clone());
            // A manual interruption drops the round in progress, with its
            // upstream request and slot, and the request is sent again.
            // Boxed: the round's state is too large to keep on the stack
            // beside the rest of the request.
            let round = {
                let mut round = Box::pin(cx.round(&mut stream_started));
                tokio::select! {
                    biased;
                    _ = request_budget.cancelled() => None,
                    round = &mut round => Some(round),
                }
            };
            match round {
                None => cx.resend(before),
                Some(Err(End::Again)) => {}
                // Before any output, a provider that took the request over
                // failing it is not the request failing: the next of its
                // queue has it, and the ordinary queue after the last.
                Some(Err(End::Stop)) => {
                    if !cx.hand_back(None) {
                        break;
                    }
                }
                Some(Err(End::Final(response))) => {
                    return cx.unsearched_answer().unwrap_or(*response)
                }
                Some(Err(End::Reply(response))) => {
                    if cx.ordinary.is_none() {
                        return cx.unsearched_answer().unwrap_or(*response);
                    }
                    cx.hand_back(Some(*response));
                }
                Some(Ok(Accepted::Tunnel(attempt, response))) => {
                    return cx.tunnel(attempt, *response)
                }
                Some(Ok(Accepted::Stream(attempt, opening))) => {
                    return cx.hand_over(attempt, *opening)
                }
            }
        }
        cx.exhausted()
    };
    let mut shutdown = stop_signal(&gateway);
    tokio::select! {
        biased;
        _ = stopping(&mut shutdown) => stopped(),
        _ = request_budget.wait() => error(StatusCode::GATEWAY_TIMEOUT, code::RETRY_BUDGET_EXHAUSTED, "排队与重试等待预算已耗尽"),
        response = forwarding => response,
    }
}
/// Told when the gateway stops, for as long as it runs.
fn stop_signal(gateway: &Gateway) -> Option<watch::Receiver<bool>> {
    gateway
        .request_state()
        .shutdown
        .as_ref()
        .map(watch::Sender::subscribe)
}
pub(super) async fn stopping(stop: &mut Option<watch::Receiver<bool>>) {
    if let Some(stop) = stop {
        if !*stop.borrow() {
            let _ = stop.changed().await;
        }
    } else {
        std::future::pending::<()>().await;
    }
}
fn remember(protocol: &super::protocol::Protocol, g: &Gateway, route: &Route, model: Option<&str>) {
    if let Some(id) = &protocol.observation.response_id {
        remember_response(
            g,
            &route.provider,
            id,
            model.or(protocol.observation.model.as_deref()),
        );
    }
}
/// The response `id` is `provider`'s, made on `model`: a request that
/// follows it goes there, to the endpoint that made it.
fn remember_response(
    g: &Gateway,
    provider: &super::model::Provider,
    id: &str,
    model: Option<&str>,
) {
    g.0.endpoints.remember(provider, id);
    g.remember_model(id, &provider.id, model);
}
