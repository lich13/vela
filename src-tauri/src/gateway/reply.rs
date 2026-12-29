//! What the gateway answers of its own accord: its errors, in the shape and
//! words each client's protocol reads them in.
use super::replay::{self, WireBody};
use crate::errors::code;
use bytes::Bytes;
use hyper::{header, Response, StatusCode};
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
pub(super) fn final_code(error_code: &str) -> bool {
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
pub(super) fn told_pi(path: &str, mut response: Response<WireBody>) -> Response<WireBody> {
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
pub(super) fn answer(
    client: super::ClientId,
    path: &str,
    response: Response<WireBody>,
) -> Response<WireBody> {
    if client == super::ClientId::Pi {
        told_pi(path, response)
    } else {
        response
    }
}
/// A provider's quota was asked and found spent, and no other could serve.
pub(super) fn quota_spent() -> Response<WireBody> {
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
pub(super) fn is_messages_path(path: &str) -> bool {
    path.trim_end_matches('/') == "/v1/messages"
}
pub(super) fn is_chat_path(path: &str) -> bool {
    matches!(
        path.trim_end_matches('/'),
        "/chat/completions" | "/v1/chat/completions"
    )
}
pub(super) fn is_count_tokens_path(path: &str) -> bool {
    path.trim_end_matches('/') == "/v1/messages/count_tokens"
}
/// A request for a response, or for a conversation compacted.
pub(super) fn is_responses_path(path: &str) -> bool {
    matches!(
        path.trim_end_matches('/'),
        "/responses" | "/v1/responses" | "/responses/compact" | "/v1/responses/compact"
    )
}
pub(super) fn count_tokens_not_found() -> Response<WireBody> {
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
pub(super) fn rejection(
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
pub(super) fn rejection_message(kind: &str) -> &'static str {
    match kind {
        code::FIRST_BYTE_TIMEOUT => "上游首字节超时",
        code::STREAM_TIMEOUT => "上游流式响应超时",
        code::STREAM_INTERRUPTED => "上游响应提前中断",
        code::NETWORK => "连接上游供应商失败",
        _ => "上游拒绝了请求",
    }
}
pub(super) fn claude_rejection_response(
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
