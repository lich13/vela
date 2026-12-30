//! Keeps a client's streamed request alive while admission, retries or
//! buffering wait, in the events of the protocol the client is speaking.
use super::{
    connector::BoxError, english::foreign, replay::WireBody, response_decoder::Decoder, ClientId,
};
use bytes::Bytes;
use http_body_util::{BodyExt, StreamBody};
use hyper::{body::Frame, header, Response};
use serde_json::{json, Value};
use std::{
    borrow::Cow,
    future::Future,
    io::{self, Write},
    time::Duration,
};

const ERROR_BODY_LIMIT: usize = 64 * 1024;
const RAW_ERROR_LIMIT: usize = 256 * 1024;

struct BoundedSink {
    buf: Vec<u8>,
}

impl Write for BoundedSink {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        let remaining = ERROR_BODY_LIMIT.saturating_sub(self.buf.len());
        if remaining == 0 {
            return Err(io::Error::new(io::ErrorKind::WriteZero, "limit"));
        }
        let take = data.len().min(remaining);
        self.buf.extend_from_slice(&data[..take]);
        if take < data.len() {
            Err(io::Error::new(io::ErrorKind::WriteZero, "limit"))
        } else {
            Ok(take)
        }
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// The generation call a request is, by its address. Only these have an end
/// of their own to wait for, so only these can be answered whole. Gemini's
/// stream of a JSON array is not among them: its end is the array's, which
/// says nothing of the answer in it, and it is sent on as it comes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Call {
    Messages,
    Responses,
    Chat,
    Gemini,
}

impl Call {
    pub(super) fn of(uri: &hyper::Uri) -> Option<Self> {
        let path = uri.path().trim_end_matches('/');
        if path == "/v1/messages" {
            return Some(Self::Messages);
        }
        if super::gemini::model(path).is_some() {
            let events = uri
                .query()
                .is_some_and(|query| query.split('&').any(|pair| pair == "alt=sse"));
            return (!super::gemini::counts(path) && (events || !super::gemini::streams(path)))
                .then_some(Self::Gemini);
        }
        match path.strip_prefix("/v1").unwrap_or(path) {
            "/responses" => Some(Self::Responses),
            "/chat/completions" => Some(Self::Chat),
            _ => None,
        }
    }
    /// The protocol an error at `path` is said in: OpenAI's wherever the path
    /// is not another's.
    pub(super) fn spoken(path: &str) -> Self {
        let path = path.trim_end_matches('/');
        if path == "/v1/messages" || path.starts_with("/v1/messages/") {
            Self::Messages
        } else if super::provider_protocol::Protocol::GeminiNative.accepts_pi(path) {
            Self::Gemini
        } else if super::reply::is_responses_path(path) {
            Self::Responses
        } else {
            Self::Chat
        }
    }
    /// What is sent while there is nothing to say. Codex counts only events
    /// against its idle limit, so it gets one its parser passes over; other
    /// clients of the OpenAI and Gemini protocols get a comment line, which
    /// every event-stream parser drops.
    fn keep_alive(self, client: ClientId) -> &'static [u8] {
        match self {
            Self::Messages => b"event: ping\ndata: {\"type\":\"ping\"}\n\n",
            Self::Responses if client == ClientId::Codex => {
                b"event: response.in_progress\ndata: {\"type\":\"response.in_progress\"}\n\n"
            }
            _ => b": keepalive\n\n",
        }
    }
    /// The failure that ends a stream already opened, as this protocol says
    /// it. `kind` is the upstream's own name for the error where it gave one.
    /// The head went out before: what it would have said of the failure, its
    /// status and when to ask again, is said in the error.
    fn failure(
        self,
        status: u16,
        kind: Option<&str>,
        message: &str,
        again: &Again,
    ) -> Frame<Bytes> {
        let message = match again.wait {
            Some(wait) if !message.to_ascii_lowercase().contains("try again in") => {
                Cow::from(format!("{message} Please try again in {wait}s."))
            }
            _ => Cow::from(message),
        };
        let (event, mut payload) = self.payload(status, kind, &message);
        let error = match self {
            Self::Responses => &mut payload["response"]["error"],
            _ => &mut payload["error"],
        };
        if self == Self::Gemini {
            if let Some(wait) = again.wait {
                error["details"] = json!([{
                    "@type": "type.googleapis.com/google.rpc.RetryInfo",
                    "retryDelay": format!("{wait}s"),
                }]);
            }
        } else {
            error["status"] = status.into();
            if let Some(wait) = again.wait {
                error["retry_after"] = wait.into();
            }
            if let Some(at) = &again.resets_at {
                error["resets_at"] = at.clone();
            }
        }
        let event = event
            .map(|name| format!("event: {name}\n"))
            .unwrap_or_default();
        Frame::data(Bytes::from(format!("\n\n{event}data: {payload}\n\n")))
    }
    /// An error as this protocol says it, and the event that carries it in
    /// a stream. Anthropic's and Google's are the same as a whole answer.
    pub(super) fn payload(
        self,
        status: u16,
        kind: Option<&str>,
        message: &str,
    ) -> (Option<&'static str>, Value) {
        match self {
            Self::Messages => (
                Some("error"),
                json!({
                    "type": "error",
                    "error": {"type": kind.unwrap_or(anthropic_error_type(status)), "message": message},
                }),
            ),
            Self::Responses => (
                Some("response.failed"),
                json!({
                    "type": "response.failed",
                    "response": {
                        "status": "failed",
                        "error": {"code": kind.unwrap_or(openai_error_code(status)), "message": message},
                    },
                }),
            ),
            Self::Chat => (
                None,
                json!({
                    "error": {
                        "message": message,
                        "type": kind.unwrap_or(openai_error_code(status)),
                        "code": kind.unwrap_or(openai_error_code(status)),
                    },
                }),
            ),
            Self::Gemini => (
                None,
                json!({
                    "error": {"code": status, "message": message, "status": google_status(status)},
                }),
            ),
        }
    }
    /// An error as the whole answer to a request made in this protocol.
    pub(super) fn answer(self, status: u16, kind: Option<&str>, message: &str) -> Value {
        match self {
            Self::Responses => Self::Chat.payload(status, kind, message).1,
            call => call.payload(status, kind, message).1,
        }
    }
}

pub(super) fn openai_error_code(status: u16) -> &'static str {
    match status {
        400 | 422 => "invalid_request_error",
        401 => "invalid_api_key",
        403 => "permission_denied",
        404 => "model_not_found",
        429 => "rate_limit_exceeded",
        _ => "server_error",
    }
}

fn google_status(status: u16) -> &'static str {
    match status {
        400 | 422 => "INVALID_ARGUMENT",
        401 => "UNAUTHENTICATED",
        403 => "PERMISSION_DENIED",
        404 => "NOT_FOUND",
        402 | 429 => "RESOURCE_EXHAUSTED",
        504 => "DEADLINE_EXCEEDED",
        _ => "UNAVAILABLE",
    }
}

pub(super) fn anthropic_error_type(status: u16) -> &'static str {
    match status {
        400 | 422 => "invalid_request_error",
        401 => "authentication_error",
        402 => "billing_error",
        403 => "permission_error",
        404 => "not_found_error",
        413 => "request_too_large",
        429 => "rate_limit_error",
        529 => "overloaded_error",
        _ => "api_error",
    }
}

/// When the client may ask again, as the answer it did not see the head of
/// says.
#[derive(Default)]
struct Again {
    /// Seconds from now, as `Retry-After` gives them.
    wait: Option<u64>,
    /// The time the upstream names in its error, as it names it.
    resets_at: Option<Value>,
}

fn fallback_failure(call: Call, status: u16) -> Frame<Bytes> {
    call.failure(
        status,
        None,
        &format!("Upstream request failed (HTTP {status})"),
        &Again::default(),
    )
}

async fn response_error_frame(
    call: Call,
    response: Response<WireBody>,
    fallback_status: u16,
    client: ClientId,
) -> Frame<Bytes> {
    let status = response.status().as_u16();
    let effective_status = if status >= 400 {
        status
    } else {
        fallback_status
    };
    let mut again = Again {
        wait: response
            .headers()
            .get(header::RETRY_AFTER)
            .and_then(|value| value.to_str().ok())
            .and_then(super::circuit::retry_after)
            .map(|wait| super::attempt::told_seconds(wait).max(1)),
        resets_at: None,
    };
    // Inside a stream pi sees no status, and of Chat's error no more than
    // its message: whatever it decides by is put in the message.
    let pi = client == ClientId::Pi;
    let fail = |kind: Option<&str>, message: &str, again: &Again| {
        if pi {
            let message = format!("{effective_status} {message}");
            call.failure(effective_status, kind, &message, again)
        } else {
            call.failure(effective_status, kind, message, again)
        }
    };
    if let Some(said) = response
        .extensions()
        .get::<super::forward::Said>()
        .filter(|_| pi)
    {
        return fail(None, &said.for_pi(), &again);
    }
    let encoding = super::forward::content_encoding(response.headers()).unwrap_or("");
    let (mut decoder, unsupported) = Decoder::new(
        BoundedSink {
            buf: Vec::with_capacity(512),
        },
        encoding,
    );
    if unsupported {
        return fallback_failure(call, effective_status);
    }
    let mut body = response.into_body();
    let mut raw_read = 0usize;
    while let Some(frame) = body.frame().await {
        let Ok(frame) = frame else {
            break;
        };
        if let Some(bytes) = frame.data_ref() {
            let take = bytes.len().min(RAW_ERROR_LIMIT.saturating_sub(raw_read));
            if take == 0 {
                break;
            }
            raw_read += take;
            if decoder.feed(&bytes[..take]).is_err() {
                break;
            }
        }
    }
    let _ = decoder.finish();
    let bytes = std::mem::take(&mut decoder.sink().buf);
    if let Ok(value) = serde_json::from_slice::<Value>(&bytes) {
        let err_obj = value.get("error").unwrap_or(&value);
        again.resets_at = err_obj
            .get("resets_at")
            .filter(|at| at.is_number())
            .cloned();
        // An answer that is no error may hold a text of any script.
        let text = |key: &str| {
            err_obj
                .get(key)
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty() && !foreign(s))
        };
        let raw_type = text("type");
        // The gateway's own errors are named for the client by their status.
        let kind = match call {
            _ if raw_type == Some("vela_gateway") => None,
            Call::Messages => raw_type,
            _ => text("code").or(raw_type),
        };
        let raw_message = text("message").or_else(|| {
            value
                .get("message")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty() && !foreign(s))
        });
        if let Some(message) = raw_message {
            return fail(kind, message, &again);
        }
        if let Some(kind) = kind.filter(|kind| *kind != "message") {
            return call.failure(
                effective_status,
                Some(kind),
                &format!("Upstream request failed (HTTP {effective_status})"),
                &again,
            );
        }
    }
    if status >= 400 {
        if let Ok(text) = std::str::from_utf8(&bytes) {
            let trimmed = text.trim();
            let lower = trimmed.to_ascii_lowercase();
            if !trimmed.is_empty() && !lower.starts_with("<!doctype") && !lower.starts_with("<html")
            {
                let snippet: String = trimmed.chars().take(512).collect();
                return fail(None, &snippet, &again);
            }
        }
    }
    fallback_failure(call, effective_status)
}

pub(super) async fn waiting(
    mut pending: std::pin::Pin<Box<impl Future<Output = Response<WireBody>> + Send + 'static>>,
    started: tokio::sync::oneshot::Receiver<()>,
    call: Call,
    client: ClientId,
) -> Response<WireBody> {
    tokio::select! {
        response = &mut pending => return response,
        result = started => if result.is_err() { return pending.await; },
    }
    let (tx, rx) = tokio::sync::mpsc::channel::<Result<Frame<Bytes>, BoxError>>(4);
    tokio::spawn(async move {
        let mut ticks = tokio::time::interval(Duration::from_secs(5));
        ticks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        let response = loop {
            tokio::select! {
                biased;
                _ = tx.closed() => return,
                response = &mut pending => break response,
                _ = ticks.tick() => {
                    if tx
                        .send(Ok(Frame::data(Bytes::from_static(call.keep_alive(client)))))
                        .await
                        .is_err()
                    {
                        return;
                    }
                }
            }
        };
        let failed = if !response.status().is_success() {
            Some(response.status().as_u16())
        } else if !super::forward::event_stream(response.headers()) {
            // A streamed request must get events; JSON cannot be spliced into an SSE body.
            Some(502)
        } else {
            None
        };
        if let Some(status) = failed {
            // Its body is read to say why, and given back as soon as the client leaves.
            tokio::select! {
                biased;
                _ = tx.closed() => {}
                frame = response_error_frame(call, response, status, client) => {
                    let _ = tx.send(Ok(frame)).await;
                }
            }
            return;
        }
        let encoding = super::forward::content_encoding(response.headers()).unwrap_or("");
        let (mut decoder, unsupported) = Decoder::new(Vec::new(), encoding);
        if unsupported {
            let _ = tx.send(Ok(fallback_failure(call, 502))).await;
            return;
        }
        let mut body = response.into_body();
        loop {
            // A client that left gives the response back at once, not at the
            // upstream's next frame: the relay behind it frees its provider.
            let frame = tokio::select! {
                biased;
                _ = tx.closed() => return,
                frame = body.frame() => frame,
            };
            let Some(frame) = frame else {
                break;
            };
            match frame {
                Ok(frame) => {
                    let Ok(data) = frame.into_data() else {
                        continue;
                    };
                    let bytes = if matches!(decoder, Decoder::Plain(_)) {
                        // Nothing to decode: the frame goes on as it came.
                        data
                    } else {
                        if decoder.feed(&data).is_err() {
                            let _ = tx.send(Ok(fallback_failure(call, 502))).await;
                            return;
                        }
                        Bytes::from(std::mem::take(decoder.sink()))
                    };
                    if !bytes.is_empty() && tx.send(Ok(Frame::data(bytes))).await.is_err() {
                        return;
                    }
                }
                Err(_) => {
                    let _ = tx.send(Ok(fallback_failure(call, 502))).await;
                    return;
                }
            }
        }
        if decoder.finish().is_err() {
            let _ = tx.send(Ok(fallback_failure(call, 502))).await;
            return;
        }
        let bytes = std::mem::take(decoder.sink());
        if !bytes.is_empty() {
            let _ = tx.send(Ok(Frame::data(Bytes::from(bytes)))).await;
        }
    });
    let body = futures_util::stream::unfold(rx, |mut rx| async move {
        rx.recv().await.map(|item| (item, rx))
    });
    Response::builder()
        .header(header::CONTENT_TYPE, "text/event-stream")
        .header(header::CACHE_CONTROL, "no-cache")
        .body(StreamBody::new(Box::pin(body)).boxed_unsync())
        .unwrap()
}

#[cfg(test)]
mod tests {
    use super::Call;

    #[test]
    fn only_generation_calls_with_an_end_of_their_own_are_answered_whole() {
        for (uri, call) in [
            ("/v1/messages", Some(Call::Messages)),
            ("/v1/messages?beta=true", Some(Call::Messages)),
            ("/v1/messages/count_tokens", None),
            ("/v1/responses", Some(Call::Responses)),
            ("/responses", Some(Call::Responses)),
            ("/v1/responses/compact", None),
            ("/v1/chat/completions", Some(Call::Chat)),
            ("/v1/models", None),
            (
                "/v1beta/models/gemini-fixture:generateContent",
                Some(Call::Gemini),
            ),
            (
                "/v1beta/models/gemini-fixture:streamGenerateContent?key=fixture&alt=sse",
                Some(Call::Gemini),
            ),
            // A JSON array has no event to wait for.
            ("/v1beta/models/gemini-fixture:streamGenerateContent", None),
            ("/v1beta/models/gemini-fixture:countTokens", None),
        ] {
            assert_eq!(Call::of(&uri.parse().unwrap()), call, "{uri}");
        }
    }

    /// The frame that ends an opened stream, as text.
    async fn told(
        call: Call,
        response: super::Response<super::WireBody>,
        client: super::ClientId,
    ) -> String {
        let frame = super::response_error_frame(call, response, 502, client).await;
        String::from_utf8(frame.into_data().unwrap().to_vec()).unwrap()
    }

    #[tokio::test]
    async fn pi_is_told_inside_its_stream_what_it_decides_by() {
        use super::super::{english::english, forward::error};
        use hyper::StatusCode;
        let upstream = || {
            hyper::Response::builder()
                .status(429)
                .body(super::super::replay::full(
                    r#"{"error":{"message":"fixture slow down"}}"#,
                ))
                .unwrap()
        };
        let budget = || {
            error(
                StatusCode::GATEWAY_TIMEOUT,
                crate::errors::code::RETRY_BUDGET_EXHAUSTED,
                english!("The time set for waiting is used up."),
            )
        };
        // Chat's error reaches pi as its message alone: the status is in it.
        let chat = told(Call::Chat, upstream(), super::ClientId::Pi).await;
        assert!(
            chat.contains(r#""message":"429 fixture slow down""#),
            "{chat}"
        );
        let gemini = told(Call::Gemini, upstream(), super::ClientId::Pi).await;
        assert!(gemini.contains(r#""code":429"#), "{gemini}");
        assert!(
            gemini.contains(r#""message":"429 fixture slow down""#),
            "{gemini}"
        );
        // The gateway's own end, in pi's words for it.
        let chat = told(Call::Chat, budget(), super::ClientId::Pi).await;
        assert!(
            chat.contains(r#""message":"504 out of budget: The time set for waiting is used up.""#),
            "{chat}"
        );
        let messages = told(Call::Messages, budget(), super::ClientId::Pi).await;
        assert!(messages.starts_with("\n\nevent: error\n"), "{messages}");
        assert!(messages.contains("504 out of budget"), "{messages}");
        // Every other client is told as before.
        for client in [
            super::ClientId::Claude,
            super::ClientId::Grok,
            super::ClientId::Dsh,
        ] {
            let chat = told(Call::Chat, upstream(), client).await;
            assert!(chat.contains(r#""message":"fixture slow down""#), "{chat}");
            let chat = told(Call::Chat, budget(), client).await;
            assert!(
                chat.contains(r#""message":"The time set for waiting is used up.""#),
                "{chat}"
            );
        }
    }

    /// The head of the answer is not seen inside a stream already opened.
    #[tokio::test]
    async fn what_the_head_would_have_said_is_said_in_the_error() {
        let upstream = |body: &str| {
            hyper::Response::builder()
                .status(429)
                .header("retry-after", "90")
                .body(super::super::replay::full(body.to_owned()))
                .unwrap()
        };
        let limited = r#"{"error":{"type":"usage_limit_reached","message":"The usage limit was reached.","resets_at":1893456000}}"#;
        for (call, at) in [
            (Call::Responses, "/response/error"),
            (Call::Messages, "/error"),
            (Call::Chat, "/error"),
        ] {
            let said = told(call, upstream(limited), super::ClientId::Codex).await;
            let (_, said) = said.split_once("data: ").unwrap();
            let said: serde_json::Value = serde_json::from_str(said).unwrap();
            let error = said.pointer(at).unwrap();
            assert_eq!(error["status"], 429, "{said}");
            assert_eq!(error["retry_after"], 90, "{said}");
            assert_eq!(error["resets_at"], 1_893_456_000, "{said}");
            // The words Codex reads the wait in.
            let words = "The usage limit was reached. Please try again in 90s.";
            assert_eq!(error["message"], words);
        }
        let said = told(Call::Gemini, upstream(limited), super::ClientId::Agy).await;
        assert!(said.contains(r#""code":429"#), "{said}");
        assert!(said.contains(r#""retryDelay":"90s""#), "{said}");
        // A part of a second is told as a whole one.
        let mut part = upstream(limited);
        part.headers_mut()
            .insert("retry-after", "1.25".parse().unwrap());
        let said = told(Call::Chat, part, super::ClientId::Grok).await;
        assert!(said.contains(r#""retry_after":2"#), "{said}");
        assert!(said.contains("try again in 2s"), "{said}");
        // Said by the provider, the wait is not said twice.
        let words = r#"{"error":{"message":"Slow down, try again in 5s"}}"#;
        let said = told(Call::Chat, upstream(words), super::ClientId::Grok).await;
        assert_eq!(said.matches("try again in").count(), 1, "{said}");
    }

    #[tokio::test]
    async fn a_client_gone_while_an_answer_that_is_no_stream_is_read_gets_it_given_back() {
        use http_body_util::{BodyExt, StreamBody};
        let (answer, answered) = tokio::sync::oneshot::channel();
        let (open, opened) = tokio::sync::oneshot::channel();
        let (read, partly_read) = tokio::sync::oneshot::channel();
        let (held, given_back) = tokio::sync::oneshot::channel::<()>();
        // Some of the answer, then nothing: the relay behind a body frees its
        // provider when the body is dropped.
        let frames = async_stream::stream! {
            let _held = held;
            yield Ok::<_, super::BoxError>(super::Frame::data(super::Bytes::from_static(
                b"partial fixture",
            )));
            let _ = read.send(());
            std::future::pending::<()>().await;
        };
        open.send(()).unwrap();
        let response = super::waiting(
            Box::pin(async move { answered.await.unwrap() }),
            opened,
            Call::Messages,
            super::ClientId::Claude,
        )
        .await;
        let plain = super::Response::builder()
            .header(super::header::CONTENT_TYPE, "text/plain")
            .body(StreamBody::new(frames).boxed_unsync())
            .unwrap();
        assert!(answer.send(plain).is_ok());
        partly_read.await.unwrap();
        drop(response);
        tokio::time::timeout(std::time::Duration::from_secs(2), given_back)
            .await
            .expect("the answer was kept after its client left")
            .unwrap_err();
    }
}
