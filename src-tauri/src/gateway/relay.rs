//! An accepted response on its way to the client: each frame relayed as it
//! comes, and usage, health and delivery settled when the stream ends.
use super::{
    attempt::{DeliveryGuard, DownstreamEnd},
    connector::BoxError,
    health_settlement::observe_protocol,
    model::Settings,
    replay::WireBody,
    wait_budget::{Quiet, Silence},
    Active, Gateway, Route,
};
use crate::errors::code;
use crate::events::Action;
use bytes::Bytes;
use http_body_util::{BodyExt, StreamBody};
use hyper::body::Body as _;
use hyper::{header, HeaderMap, StatusCode};
use std::time::Duration;
use tokio::sync::watch;
pub(super) type ForwardFrame = (Result<hyper::body::Frame<Bytes>, BoxError>, bool, bool, u64);
pub(super) struct FrameSender {
    pub(super) tx: tokio::sync::mpsc::Sender<ForwardFrame>,
    pub(super) ack: watch::Receiver<u64>,
    pub(super) seq: u64,
    /// Puts what the body says of an error into English, where the body is
    /// one that may say one.
    pub(super) english: Option<super::english::Filter>,
}
impl FrameSender {
    fn is_closed(&self) -> bool {
        self.tx.is_closed()
    }
    async fn closed(&self) {
        self.tx.closed().await
    }
}
pub(super) async fn usage_tail(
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
pub(super) async fn finish_delivery(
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
/// Hands the client a frame of the body, in English where it says an error:
/// every frame goes this way, the ones that end the body included. What
/// `FrameSender::english` keeps for the rest of an event is no delivery.
pub(super) async fn send_frame(
    sender: &mut FrameSender,
    frame: Result<hyper::body::Frame<Bytes>, BoxError>,
    terminal: bool,
    complete: bool,
    activity: &super::wire_progress::Activity,
    seconds: u64,
) -> Result<(), DownstreamEnd> {
    use hyper::body::Frame;
    let Some(english) = &mut sender.english else {
        return hand_frame(sender, frame, terminal, complete, activity, seconds).await;
    };
    let (told, last) = match frame.map(Frame::into_data) {
        Ok(Ok(data)) => match english.feed(data) {
            Ok(told) if complete => ([told, english.rest()].concat().into(), None),
            Ok(told) => (told, None),
            // It would be no answer to the client either.
            Err(error) => (Bytes::new(), Some(Err(error.into()))),
        },
        Ok(Err(trailers)) => (english.rest(), Some(Ok(trailers))),
        Err(error) => (english.rest(), Some(Err(error))),
    };
    let Some(last) = last else {
        if told.is_empty() && !terminal && !complete {
            return Ok(());
        }
        let told = Ok(Frame::data(told));
        return hand_frame(sender, told, terminal, complete, activity, seconds).await;
    };
    if !told.is_empty() {
        let told = Ok(Frame::data(told));
        hand_frame(sender, told, terminal, false, activity, seconds).await?;
    }
    hand_frame(sender, last, terminal, complete, activity, seconds).await
}
/// Hands the client what is still kept of the body, which ends here.
async fn send_rest(
    sender: &mut FrameSender,
    protocol: &super::protocol::Protocol,
    activity: &super::wire_progress::Activity,
    seconds: u64,
) -> Result<(), DownstreamEnd> {
    let rest = sender.english.as_mut().map(super::english::Filter::rest);
    let Some(rest) = rest.filter(|rest| !rest.is_empty()) else {
        return Ok(());
    };
    let rest = Ok(hyper::body::Frame::data(rest));
    let terminal = protocol.terminal_observed();
    hand_frame(sender, rest, terminal, false, activity, seconds).await
}
async fn hand_frame(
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
pub(super) async fn send_error_frame(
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
/// Everything the relay task owns once the response head has been accepted.
pub(super) struct Relay {
    pub(super) active: Active,
    pub(super) traffic: super::freeze::Ticket,
    pub(super) slot: super::admission::Slot,
    pub(super) protocol: super::protocol::Protocol,
    pub(super) g: Gateway,
    pub(super) route: Route,
    pub(super) model: Option<String>,
    pub(super) permits: super::health_settlement::Permits,
    pub(super) cfg: Settings,
    pub(super) status: StatusCode,
    pub(super) attempted: usize,
    /// Frames read while inspecting the start of the response.
    pub(super) prefix: Vec<(hyper::body::Frame<Bytes>, bool, bool)>,
    pub(super) request_budget: super::wait_budget::WaitBudget,
    pub(super) sender: FrameSender,
    pub(super) activity: std::sync::Arc<super::wire_progress::Activity>,
    pub(super) shutdown: Option<watch::Receiver<bool>>,
    pub(super) ended: bool,
    pub(super) failed: bool,
    pub(super) delivery: std::sync::Arc<super::protocol::Delivery>,
    /// A success makes this the provider the client is left with when the
    /// gateway stops. Not so for a provider that only took the request
    /// over.
    pub(super) lasting: bool,
    pub(super) body: WireBody,
    pub(super) inspected_bytes: u64,
    pub(super) neutral: bool,
    /// The response may end at `message_stop` rather than the upstream's EOF.
    pub(super) end_at_stop: bool,
    pub(super) operation: crate::usage::model::Operation,
    /// The search the response must show it ran, where it was not read
    /// whole before the client had it.
    pub(super) search: Option<super::special::Expected>,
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
pub(super) fn ends_at_message_stop(route: &Route, status: StatusCode, headers: &HeaderMap) -> bool {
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
pub(super) async fn relay(relay: Relay) {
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
            let _ = send_rest(&mut sender, &protocol, &activity, cfg.idle_seconds).await;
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
                if let Err(reason) =
                    send_rest(&mut sender, &protocol, &activity, cfg.idle_seconds).await
                {
                    reason.record(&delivery, &mut protocol);
                    disconnected = true;
                    break;
                }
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
pub(super) fn delivered(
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
/// Told when the gateway stops, for as long as it runs.
pub(super) fn stop_signal(gateway: &Gateway) -> Option<watch::Receiver<bool>> {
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
pub(super) fn remember(
    protocol: &super::protocol::Protocol,
    g: &Gateway,
    route: &Route,
    model: Option<&str>,
) {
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
pub(super) fn remember_response(
    g: &Gateway,
    provider: &super::model::Provider,
    id: &str,
    model: Option<&str>,
) {
    g.0.endpoints.remember(provider, id);
    g.remember_model(id, &provider.id, model);
}
