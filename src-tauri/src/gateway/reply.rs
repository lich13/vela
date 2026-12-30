//! What the gateway answers of its own accord: its errors, in the shape and
//! words each client's protocol reads them in.
use super::{
    attempt::told_seconds,
    english::{english, sentence, English},
    failure_policy,
    held_stream::{openai_error_code, Call},
    replay::{self, WireBody},
};
use crate::{
    errors::code,
    events::{Details, ErrorBasis},
    storage::AppError,
};
use bytes::Bytes;
use hyper::{header, Response, StatusCode};
use std::time::Duration;
pub(super) fn error(status: StatusCode, error_code: &str, message: English) -> Response<WireBody> {
    let mut builder = Response::builder()
        .status(status)
        .header(header::CONTENT_TYPE, "application/json");
    if final_code(error_code) {
        builder = builder.header("x-should-retry", "false");
    }
    let body = own_body(error_code, message.as_str());
    builder
        .extension(Said {
            code: error_code.into(),
            message,
            quota: false,
        })
        .body(replay::full(body))
        .unwrap()
}
/// An error raised inside the gateway, whose own message is the user's to
/// read in Vela: the client is told what its code stands for.
pub(super) fn internal(status: StatusCode, e: &AppError) -> Response<WireBody> {
    error(status, &e.code, words(&e.code))
}
/// What a client is told of an error of the gateway's that has this code.
pub(super) fn words(error_code: &str) -> English {
    match error_code {
        code::ENDPOINT_AFFINITY => english!(
            "The record of the endpoint this conversation uses is not available; nothing was sent."
        ),
        code::ENDPOINT_REMOVED => english!(
            "The endpoint this conversation used was removed; restore it in Vela or start a new conversation."
        ),
        code::PROVIDER => {
            english!("The provider's settings changed while the request waited; send it again.")
        }
        code::RESOURCE_UNAVAILABLE => english!(
            "No one provider in use keeps every file this request names; upload them again."
        ),
        code::STORE => english!("The gateway could not write to this machine's disk."),
        code::CONVERSATION_OWNERSHIP => english!(
            "The record of the provider this conversation belongs to changed or is not available; send the request again."
        ),
        code::NO_ELIGIBLE_PROVIDER => {
            english!("No provider in the queue is set to take this conversation now.")
        }
        code::MODEL_UNDETERMINED => english!(
            "The gateway could not tell which model the request is for, and no provider takes every model."
        ),
        code::MODEL_NOT_ALLOWED => english!(
            "The model is not allowed at any provider this request may go to; check the model lists in Vela."
        ),
        _ => english!("The gateway could not send this request."),
    }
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
    message: English,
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
        let message = self.message.as_str();
        if final_code(&self.code) {
            format!("{PI_FINAL}: {message}")
        } else if self.quota {
            format!("{PI_QUOTA}: {message}")
        } else {
            message.to_owned()
        }
    }
}
/// The gateway's own error, told pi in the shape of the protocol it asked
/// in: Anthropic's at the Messages paths, Google's at Gemini's, whose error
/// pi sees no status of but the body's own code. The OpenAI paths keep the
/// gateway's shape, which their SDK reads. What an upstream answered goes
/// back as it came.
pub(super) fn told_pi(path: &str, mut response: Response<WireBody>) -> Response<WireBody> {
    let Some(said) = response.extensions().get::<Said>().cloned() else {
        return response;
    };
    let message = said.for_pi();
    let body = match Call::spoken(path) {
        call @ (Call::Messages | Call::Gemini) => {
            serde_json::to_vec(&call.answer(response.status().as_u16(), None, &message)).unwrap()
        }
        Call::Responses | Call::Chat => own_body(&said.code, &message),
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
        english!("The provider's quota was checked and is used up, and no other provider can take the request."),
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
/// The status of a refusal that came with none of its own: by its class, else
/// by its type.
fn refusal_status(call: Call, basis: Option<ErrorBasis>, kind: Option<&str>) -> u16 {
    use ErrorBasis::*;
    let kind = kind.map(str::to_ascii_lowercase);
    let overloaded = if call == Call::Messages { 529 } else { 503 };
    match (basis, kind.as_deref()) {
        (Some(ModelUnavailable), _) | (_, Some("not_found_error" | "not_found")) => 404,
        (Some(InvalidRequest | RequestTooLarge | SafetyRejection), _) => 400,
        (Some(Authentication), _) => 401,
        // OpenAI's status for an account out of funds, by which Codex says so.
        (Some(Billing), _) if call == Call::Responses => 429,
        (Some(Billing), _) => 402,
        (Some(Permission), _) => 403,
        (Some(Capacity), _) => overloaded,
        (
            Some(
                QuotaExhausted | Rpm | Rps | Tpm | InputTokens | OutputTokens | Concurrency
                | Acceleration | SpendingRate | UsageLimit | UnknownRateLimit | RiskControl
                | LimitRetry,
            ),
            _,
        ) => 429,
        (_, Some("invalid_request_error" | "invalid_request" | "request_too_large")) => 400,
        (_, Some("authentication_error")) => 401,
        (_, Some("permission_error")) => 403,
        (_, Some("rate_limit_error")) => 429,
        _ => 502,
    }
}
/// The code OpenAI's protocols give a refusal of this class.
fn refusal_code(status: u16, basis: Option<ErrorBasis>) -> &'static str {
    match basis {
        Some(ErrorBasis::QuotaExhausted | ErrorBasis::Billing) => "insufficient_quota",
        Some(ErrorBasis::Capacity) => "server_is_overloaded",
        Some(ErrorBasis::SafetyRejection) => "content_policy_violation",
        Some(ErrorBasis::RequestTooLarge) => "request_too_large",
        _ => openai_error_code(status),
    }
}
/// When a provider says it may be asked again, and when the limit it refused
/// by is over.
#[derive(Clone, Copy, Default)]
pub(super) struct Again {
    pub(super) wait: Option<Duration>,
    /// In seconds since 1970.
    pub(super) resets_at: Option<u64>,
}
/// A provider's refusal in the protocol's shape: under `status`, or where it
/// came inside a response sent as a success, under the one a refusal of its
/// class has, with its type and code; in the provider's words where it gave
/// some. They leave in English, as every answer does.
pub(super) fn refused(
    call: Call,
    status: Option<u16>,
    details: &Details,
    model_unavailable: bool,
    otherwise: Option<English>,
    again: Again,
) -> Response<WireBody> {
    fn given(text: &Option<String>) -> Option<&str> {
        text.as_deref().map(str::trim).filter(|s| !s.is_empty())
    }
    let basis = if model_unavailable {
        Some(ErrorBasis::ModelUnavailable)
    } else {
        details.error_basis
    };
    // "error" is the envelope's own type, not a kind a client knows.
    let kind = given(&details.upstream_type).filter(|kind| !kind.eq_ignore_ascii_case("error"));
    let status = status.unwrap_or_else(|| refusal_status(call, basis, kind));
    let overloaded = call == Call::Messages && basis == Some(ErrorBasis::Capacity);
    let kind = kind.or(overloaded.then_some("overloaded_error"));
    let message = given(&details.message)
        .or(otherwise.as_ref().map(English::as_str))
        .unwrap_or(sentence(basis));
    let mut body = call.answer(status, kind, message);
    let wait = again.wait.map(|wait| told_seconds(wait).max(1));
    if matches!(call, Call::Responses | Call::Chat) {
        body["error"]["code"] = given(&details.upstream_code)
            .unwrap_or(refusal_code(status, basis))
            .into();
        // Codex tells its user by this alone when a usage limit is over. Not
        // told by the provider, it is over when that may be asked again.
        let resets_at = again.resets_at.or_else(|| {
            let wait = wait.filter(|_| basis == Some(ErrorBasis::UsageLimit))?;
            let at = crate::storage::now_secs().checked_add(wait)?;
            (at <= failure_policy::LAST_MOMENT).then_some(at)
        });
        if let Some(at) = resets_at {
            body["error"]["resets_at"] = at.into();
        }
    }
    let mut response = Response::builder()
        .status(status)
        .header(header::CONTENT_TYPE, "application/json");
    if let Some(wait) = wait {
        response = response.header(header::RETRY_AFTER, wait);
    }
    response.body(replay::full(body.to_string())).unwrap()
}
/// The answer to a request the same provider would not serve after all its
/// retries, or refused inside a response it sent as a success. Claude Code
/// is told in Anthropic's own terms and not to ask again; the others get the
/// gateway's error with the status of a failure that is no refusal.
pub(super) fn rejection(
    client: super::ClientId,
    call: Call,
    status: Option<u16>,
    kind: &'static str,
    details: &Details,
    model_unavailable: bool,
    again: Again,
) -> Response<WireBody> {
    let failed = status.filter(|status| *status >= 400).or(kind
        .ends_with("TIMEOUT")
        .then_some(StatusCode::GATEWAY_TIMEOUT.as_u16()));
    if client == super::ClientId::Claude {
        let mut response = refused(
            Call::Messages,
            failed,
            details,
            model_unavailable,
            broken(kind),
            again,
        );
        let ended = header::HeaderValue::from_static("false");
        response.headers_mut().insert("x-should-retry", ended);
        return response;
    }
    if failed.is_none() && kind == code::UPSTREAM_REJECTED {
        return refused(call, None, details, model_unavailable, None, again);
    }
    let status = failed.and_then(|status| StatusCode::from_u16(status).ok());
    error(
        status.unwrap_or(StatusCode::BAD_GATEWAY),
        kind,
        broken(kind).unwrap_or(english!("The provider refused the request.")),
    )
}
/// What the client is told of a response that did not come, or not whole.
fn broken(kind: &str) -> Option<English> {
    Some(match kind {
        code::FIRST_BYTE_TIMEOUT => {
            english!("The provider sent no response before the first-byte timeout.")
        }
        code::STREAM_TIMEOUT => {
            english!("The provider's response stopped and reached the stream timeout.")
        }
        code::STREAM_INTERRUPTED => {
            english!("The provider's response ended before it was complete.")
        }
        code::NETWORK => english!("The connection to the provider failed."),
        _ => return None,
    })
}
