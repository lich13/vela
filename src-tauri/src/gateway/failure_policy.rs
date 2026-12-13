//! Shared classification, retry timing and health decisions for HTTP, SSE and WebSocket.
//! Inspect explicit error envelopes only; never scan successful output for keywords.
use crate::events::{Details, ErrorBasis, HealthScope, Reason};
use serde_json::Value;
use std::time::Duration;

#[derive(Clone, Copy)]
pub(super) struct Decision {
    pub temporary: bool,
    pub hard: bool,
    pub retryable: bool,
    pub counted_failure: bool,
    pub reason: Reason,
}

/// Explicit billing/account denials cannot recover by retrying every minute.
/// Status 429 alone is deliberately insufficient to classify a permanent denial.
pub(super) fn hard_rejection(d: &Details) -> bool {
    matches!(
        d.error_basis,
        Some(
            ErrorBasis::QuotaExhausted
                | ErrorBasis::Billing
                | ErrorBasis::Authentication
                | ErrorBasis::Permission
        )
    )
}

pub(super) fn temporary(d: &Details) -> bool {
    temporary_basis(d.error_basis)
}
/// The rejection names the limit it hit, such as requests or tokens a minute
/// or the quota of a day.
pub(super) fn dimensioned(d: &Details) -> bool {
    d.error_basis == Some(ErrorBasis::QuotaExhausted)
        || (temporary(d)
            && !matches!(
                d.error_basis,
                Some(
                    ErrorBasis::Capacity
                        | ErrorBasis::UnknownRateLimit
                        | ErrorBasis::RiskControl
                        | ErrorBasis::LimitRetry
                )
            ))
}
fn temporary_basis(basis: Option<ErrorBasis>) -> bool {
    matches!(
        basis,
        Some(
            ErrorBasis::Rpm
                | ErrorBasis::Rps
                | ErrorBasis::Tpm
                | ErrorBasis::InputTokens
                | ErrorBasis::OutputTokens
                | ErrorBasis::Concurrency
                | ErrorBasis::Acceleration
                | ErrorBasis::SpendingRate
                | ErrorBasis::UnknownRateLimit
                | ErrorBasis::Capacity
                | ErrorBasis::UsageLimit
                | ErrorBasis::RiskControl
                | ErrorBasis::LimitRetry
        )
    )
}

pub(super) fn decision(status: Option<u16>, d: &Details) -> Decision {
    let hard = hard_rejection(d);
    let temporary = temporary(d);
    let model = d.error_basis == Some(ErrorBasis::ModelUnavailable);
    // What the provider does not serve, or did not run, says nothing of its
    // health: the gateway sends the request on itself where it can.
    let rejected = matches!(
        d.error_basis,
        Some(
            ErrorBasis::InvalidRequest
                | ErrorBasis::RequestTooLarge
                | ErrorBasis::SafetyRejection
                | ErrorBasis::Unsupported
                | ErrorBasis::SearchSkipped
        )
    );
    let service = d.error_basis == Some(ErrorBasis::ServiceError);
    let retryable = !rejected
        && (hard || temporary || model || service || status.is_some_and(retryable_status));
    Decision {
        hard,
        temporary,
        retryable,
        counted_failure: retryable && !hard && !temporary && !model,
        reason: if model {
            Reason::ModelUnavailable
        } else if matches!(
            d.error_basis,
            Some(ErrorBasis::Authentication | ErrorBasis::Permission)
        ) {
            Reason::Authentication
        } else if d.error_basis == Some(ErrorBasis::Capacity) {
            Reason::Capacity
        } else if temporary {
            Reason::RateLimit
        } else if hard || service {
            Reason::UpstreamService
        } else if rejected || status.is_some_and(|s| s < 400) {
            Reason::ProtocolError
        } else {
            Reason::UpstreamService
        },
    }
}

pub(super) fn retryable_status(status: u16) -> bool {
    matches!(status, 401 | 402 | 403 | 408 | 425 | 429 | 500 | 502..=599)
}

pub(super) fn outcome(
    status: Option<u16>,
    d: &Details,
    retry: Option<Duration>,
) -> super::circuit::Outcome {
    use super::circuit::Outcome;
    let policy = decision(status, d);
    if policy.hard {
        Outcome::HardRejected(retry)
    } else if d.error_basis == Some(ErrorBasis::Capacity) {
        Outcome::CapacityLimited(retry)
    } else if policy.temporary {
        Outcome::RateLimited(retry)
    } else if policy.counted_failure {
        Outcome::Failure(retry)
    } else {
        Outcome::Neutral
    }
}

// Exponential local backoff never shortens a server deadline. A stable salt
// makes the calculation testable; callers obtain it once for each rejection.
pub(super) fn rate_delay(base: u64, streak: u32, server: Option<Duration>, salt: u16) -> Duration {
    let seconds = base
        .saturating_mul(1u64 << streak.saturating_sub(1).min(16))
        .min(base.max(60));
    let local = Duration::from_secs(seconds);
    let floor = local.max(server.unwrap_or_default());
    let jitter = Duration::from_millis(u64::from(salt % 101).saturating_mul(seconds));
    let with_jitter = floor.saturating_add(jitter);
    if std::time::Instant::now().checked_add(with_jitter).is_some() {
        with_jitter
    } else {
        floor
    }
}

fn structured_codes(error: &Value) -> impl Iterator<Item = &str> {
    error
        .pointer("/details/error_code")
        .and_then(Value::as_str)
        .into_iter()
        .chain(
            ["code", "reason", "errorKey"]
                .into_iter()
                .filter_map(|k| error.get(k).and_then(Value::as_str)),
        )
        .chain(
            error
                .get("details")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter(|d| {
                    d.get("@type").and_then(Value::as_str)
                        == Some("type.googleapis.com/google.rpc.ErrorInfo")
                })
                .filter_map(|d| d.get("reason").and_then(Value::as_str)),
        )
}

fn explicit_type(error: &Value) -> Option<ErrorBasis> {
    let kind = error
        .get("type")
        .and_then(Value::as_str)?
        .to_ascii_lowercase();
    // Generic wrappers do not override concrete reasons inside the envelope.
    (!matches!(
        kind.as_str(),
        "invalid_request_error" | "invalid_request" | "rate_limit_error" | "not_found_error"
    ))
    .then(|| specific_code_kind(&kind))
    .flatten()
}

fn code_kind(code: &str) -> Option<ErrorBasis> {
    let code = code.to_ascii_lowercase();
    super::failure_rules::CODES
        .iter()
        .find(|r| r.value == code)
        .map(|r| r.category)
        .or_else(|| is_permanent_reason(Some(&code)).then_some(ErrorBasis::QuotaExhausted))
        // What new-api charges for content its upstream refused.
        .or_else(|| {
            code.starts_with("violation_fee.")
                .then_some(ErrorBasis::SafetyRejection)
        })
        .or_else(|| model_message(&code).then_some(ErrorBasis::ModelUnavailable))
}

/// Generic wrappers only say that the upstream failed or that the request was
/// refused. They never outrank a concrete message, quota detail or user rule
/// in the same envelope.
fn specific_code_kind(code: &str) -> Option<ErrorBasis> {
    (!matches!(
        code.to_ascii_lowercase().as_str(),
        "api_error"
            | "server_error"
            | "internal_error"
            | "internal_server_error"
            | "upstream_error"
            | "invalid_request_error"
            | "not_found_error"
    ))
    .then(|| code_kind(code))
    .flatten()
}

/// The basis an envelope states in a code, a type or a quota detail of its own.
fn structured_kind(error: &Value) -> Option<ErrorBasis> {
    cloudflare(error)
        .or_else(|| structured_codes(error).find_map(specific_code_kind))
        .or_else(|| explicit_type(error))
        .or_else(|| quota_details(error).map(|q| q.0))
}

/// The code of an error Cloudflare answers itself: its plain body, the page
/// it shows a browser or the problem document it sends an agent.
fn cloudflare_code(error: &Value) -> Option<u64> {
    let Some(text) = error.as_str() else {
        return (error.get("cloudflare_error") == Some(&Value::Bool(true)))
            .then(|| error.get("error_code").and_then(Value::as_u64))
            .flatten();
    };
    let text = text.trim();
    let code = text.strip_prefix("error code: ").or_else(|| {
        let (_, rest) = text.split_once("class=\"cf-error-code\">")?;
        rest.split('<').next()
    })?;
    code.trim().parse().ok()
}

/// Cloudflare bans the caller or the site behind it is at fault. Its rate
/// limits are left to the status and the words beside the code.
fn cloudflare(error: &Value) -> Option<ErrorBasis> {
    let code = cloudflare_code(error)?;
    if super::failure_rules::CLOUDFLARE_BLOCKS.contains(&code) {
        Some(ErrorBasis::Permission)
    } else if super::failure_rules::CLOUDFLARE_LIMITS.contains(&code) {
        None
    } else {
        matches!(code, 500..=599 | 1000..=1999).then_some(ErrorBasis::ServiceError)
    }
}

/// new-api appends its request id to every message it relays, once a hop.
fn without_request_id(text: &str) -> &str {
    let mut text = text.trim_end();
    while let Some(at) = text.rfind(" (request id: ") {
        let id = &text[at + 14..];
        if !id.ends_with(')') || id[..id.len() - 1].contains(['(', ')']) {
            break;
        }
        text = text[..at].trim_end();
    }
    text
}

fn positive_message(text: &str) -> bool {
    !super::failure_rules::QUOTA_NEGATIVES
        .iter()
        .any(|p| text.to_lowercase().contains(p))
}

/// Some compatible providers return this rejection without an error envelope.
/// Match the entire response, never quoted model output or an arbitrary substring.
pub(super) fn bare_capacity(text: &str) -> bool {
    let normalized = text
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase();
    matches!(
        without_request_id(&normalized).trim_end_matches('.'),
        "selected model is at capacity"
            | "selected model is at capacity. please try a different model"
    )
}

/// A 429 whose whole message only says the service is unavailable carries no
/// limit dimension; it is the upstream shedding load.
fn bare_unavailable(text: &str) -> bool {
    let normalized = text
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase();
    matches!(
        without_request_id(&normalized).trim_end_matches(['.', '。']),
        "service unavailable"
            | "service temporarily unavailable"
            | "server overloaded"
            | "服务不可用"
            | "服务暂时不可用"
            | "服務不可用"
            | "服務暫時不可用"
    )
}

pub(crate) fn unavailable_429(status: Option<u16>, d: &mut Details) {
    if status == Some(429)
        && matches!(d.error_basis, None | Some(ErrorBasis::UnknownRateLimit))
        && d.message.as_deref().is_some_and(bare_unavailable)
    {
        d.error_basis = Some(ErrorBasis::Capacity);
        d.health_scope = None;
    }
}

fn message_kind(text: &str) -> Option<ErrorBasis> {
    use ErrorBasis::*;
    if !positive_message(text) {
        return None;
    }
    let s = text.to_lowercase();
    let has = |words: &[&str]| words.iter().any(|w| s.contains(w));
    if has(super::failure_rules::REQUEST_WORDS) {
        return Some(InvalidRequest);
    }
    if has(super::failure_rules::MSG_0)
        || (has(super::failure_rules::MSG_1) && has(super::failure_rules::MSG_2))
    {
        return Some(RequestTooLarge);
    }
    if has(super::failure_rules::MSG_3) {
        return Some(SafetyRejection);
    }
    if let Some(pool) = pool_kind(&s) {
        return Some(pool);
    }
    if model_message(text) {
        return Some(ModelUnavailable);
    }
    if quota_message(text) {
        return Some(QuotaExhausted);
    }
    if has(super::failure_rules::MSG_4) {
        return Some(SpendingRate);
    }
    if has(super::failure_rules::MSG_5) {
        return Some(QuotaExhausted);
    }
    if has(super::failure_rules::MSG_6) {
        return Some(Authentication);
    }
    if hard_message(text) {
        return Some(Billing);
    }
    if has(super::failure_rules::MSG_7) {
        return Some(Permission);
    }
    // A ramp names the tokens or requests it limits: read it before those.
    if has(super::failure_rules::MSG_13) {
        return Some(Acceleration);
    }
    if has(super::failure_rules::MSG_8) {
        return Some(InputTokens);
    }
    if has(super::failure_rules::MSG_9) {
        return Some(OutputTokens);
    }
    if has(super::failure_rules::MSG_10) {
        return Some(Tpm);
    }
    if has(super::failure_rules::MSG_11) {
        return Some(Concurrency);
    }
    if has(super::failure_rules::MSG_12) {
        return Some(Rps);
    }
    if rpm_message(text) {
        return Some(Rpm);
    }
    if s.trim() == "capacity" || has(super::failure_rules::MSG_14) {
        return Some(Capacity);
    }
    if has(super::failure_rules::MSG_15) {
        return Some(UsageLimit);
    }
    if has(super::failure_rules::MSG_16) {
        return Some(UnknownRateLimit);
    }
    None
}

/// A message that is nothing but a builtin code reads as that code.
fn bare_code(text: &str) -> Option<ErrorBasis> {
    let text = text.to_lowercase();
    let code = without_request_id(text.trim());
    super::failure_rules::CODES
        .iter()
        .find(|known| known.value == code)
        .map(|known| known.category)
}

fn messages(error: &Value) -> impl Iterator<Item = &str> {
    ["message", "detail", "errorMessage"]
        .into_iter()
        .filter_map(|key| error.get(key).and_then(Value::as_str))
}

/// What the words of an envelope say, apart from its codes and types.
fn told(error: &Value) -> Option<ErrorBasis> {
    error
        .as_str()
        .into_iter()
        .chain(messages(error))
        .find_map(|text| bare_code(text).or_else(|| message_kind(text)))
}

/// What the message adds to a code or type that names only a broad class.
fn refined(explicit: ErrorBasis, error: &Value) -> ErrorBasis {
    use ErrorBasis::*;
    match (explicit, messages(error).find_map(message_kind)) {
        // A relay may refuse for its load in the envelope of a missing model.
        (ModelUnavailable, Some(load)) if temporary_basis(Some(load)) => load,
        // The day, week or month a message names is that quota running out.
        (UsageLimit | Billing, Some(QuotaExhausted)) => QuotaExhausted,
        // A refusal of the content is about the request, not the account.
        (Permission | InvalidRequest, Some(SafetyRejection)) => SafetyRejection,
        _ => explicit,
    }
}

/// Gemini states a limit of zero only in the line its message has for the metric.
fn zero_limit(message: &str, metric: &str) -> bool {
    message
        .split_once(&format!("metric: {metric}, limit: 0"))
        .is_some_and(|(_, rest)| !rest.starts_with(|c: char| c.is_ascii_digit() || c == '.'))
}

fn quota_details(error: &Value) -> Option<(ErrorBasis, Option<HealthScope>)> {
    let message = error.get("message").and_then(Value::as_str).unwrap_or("");
    let mut found = None;
    for d in error
        .get("details")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .take(32)
    {
        if d.get("@type").and_then(Value::as_str)
            != Some("type.googleapis.com/google.rpc.QuotaFailure")
        {
            continue;
        }
        for v in d
            .get("violations")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .take(32)
        {
            let metric = ["quotaId", "quotaMetric"]
                .iter()
                .filter_map(|k| v.get(k).and_then(Value::as_str))
                .collect::<Vec<_>>()
                .join(" ")
                .chars()
                .filter(char::is_ascii_alphanumeric)
                .collect::<String>()
                .to_ascii_lowercase();
            let scope =
                if v.pointer("/quotaDimensions/model").is_some() || metric.contains("permodel") {
                    HealthScope::Model
                } else {
                    HealthScope::Provider
                };
            let zero = v.get("quotaValue").is_some_and(|v| v == 0 || v == "0")
                || v.get("quotaMetric")
                    .and_then(Value::as_str)
                    .is_some_and(|metric| zero_limit(message, metric));
            let basis = if zero
                || ["perday", "perweek", "permonth"]
                    .iter()
                    .any(|p| metric.contains(p))
            {
                ErrorBasis::QuotaExhausted
            } else if metric.contains("spend") {
                ErrorBasis::SpendingRate
            } else if metric.contains("input") && metric.contains("token") {
                ErrorBasis::InputTokens
            } else if metric.contains("output") && metric.contains("token") {
                ErrorBasis::OutputTokens
            } else if metric.contains("token") {
                ErrorBasis::Tpm
            } else if metric.contains("persecond") {
                ErrorBasis::Rps
            } else if metric.contains("perminute") && metric.contains("request") {
                ErrorBasis::Rpm
            } else {
                continue;
            };
            // A hard window dominates a transient window; any project-wide
            // hard violation must not be narrowed to another model's metric.
            if found.is_none() || basis == ErrorBasis::QuotaExhausted {
                found = Some((basis, Some(scope)));
            }
            if found == Some((ErrorBasis::QuotaExhausted, Some(HealthScope::Provider))) {
                return found;
            }
        }
    }
    found
}

fn classification(error: &Value) -> (Option<ErrorBasis>, Option<HealthScope>) {
    let explicit = cloudflare(error)
        .or_else(|| structured_codes(error).find_map(specific_code_kind))
        .or_else(|| {
            error
                .as_str()
                .and_then(|_| known_reason(error))
                .as_deref()
                .and_then(code_kind)
        });
    let quota = quota_details(error);
    let explicit = explicit
        .or_else(|| explicit_type(error))
        .map(|basis| refined(basis, error));
    let matched = explicit
        .or_else(|| quota.map(|q| q.0))
        .or_else(|| told(error))
        .or_else(|| is_model(error).then_some(ErrorBasis::ModelUnavailable))
        .or_else(|| {
            error
                .get("type")
                .and_then(Value::as_str)
                .and_then(code_kind)
        })
        .or_else(|| strings(error).find_map(message_kind))
        .or_else(|| {
            let status = error.get("status").or_else(|| error.get("code"))?;
            let number = status
                .as_u64()
                .or_else(|| status.as_str().and_then(|s| s.parse().ok()));
            number
                .and_then(|n| u16::try_from(n).ok())
                .and_then(|code| match code {
                    529 => Some(ErrorBasis::Capacity),
                    500 | 502..=599 => Some(ErrorBasis::ServiceError),
                    other => status_error_basis(other),
                })
                .or_else(|| {
                    status.as_str().and_then(|value| {
                        super::failure_rules::STATUS_CODES
                            .iter()
                            .find(|c| c.value == value)
                            .map(|c| c.category)
                    })
                })
        })
        .or_else(|| structured_codes(error).find_map(code_kind));
    // `upstream_error` reports the account a relay used, which the relay
    // replaces: what the message says about that account is a fault here.
    let relayed = ["type", "code"]
        .into_iter()
        .filter_map(|key| error.get(key).and_then(Value::as_str))
        .any(|kind| kind.eq_ignore_ascii_case("upstream_error"));
    let basis = match matched {
        Some(
            ErrorBasis::Billing
            | ErrorBasis::Authentication
            | ErrorBasis::Permission
            | ErrorBasis::QuotaExhausted,
        ) if relayed && explicit.is_none() => Some(ErrorBasis::ServiceError),
        matched => matched,
    };
    let scope = if quota.is_some() && (explicit.is_none() || quota.map(|q| q.0) == explicit) {
        quota.and_then(|q| q.1)
    } else if matches!(basis, Some(ErrorBasis::ModelUnavailable))
        || (basis == Some(ErrorBasis::Permission) && about_model(error))
        || (basis == Some(ErrorBasis::QuotaExhausted) && metered_model(error))
    {
        Some(HealthScope::Model)
    } else if matches!(
        basis,
        Some(
            ErrorBasis::InvalidRequest | ErrorBasis::RequestTooLarge | ErrorBasis::SafetyRejection
        )
    ) {
        Some(HealthScope::Request)
    } else if matches!(
        basis,
        Some(
            ErrorBasis::Rpm
                | ErrorBasis::Rps
                | ErrorBasis::QuotaExhausted
                | ErrorBasis::Billing
                | ErrorBasis::Authentication
                | ErrorBasis::Permission
        )
    ) || (basis.is_some()
        && error
            .get("message")
            .and_then(Value::as_str)
            .is_some_and(|message| {
                positive_message(message)
                    && pool_kind(&message.to_lowercase()).is_none()
                    && [
                        "organization",
                        "project",
                        "workspace",
                        "account",
                        "组织",
                        "项目",
                        "账户",
                        "账号",
                    ]
                    .iter()
                    .any(|s| message.to_lowercase().contains(s))
            }))
    {
        Some(HealthScope::Provider)
    } else {
        None
    };
    (basis, scope)
}

pub(super) fn http_with_rules(
    status: u16,
    headers: &hyper::HeaderMap,
    body: &[u8],
    rules: &[super::failure_rules::Rule],
) -> (Details, Option<Duration>) {
    let value = serde_json::from_slice::<Value>(body).unwrap_or_else(|_| {
        if status >= 400 {
            std::str::from_utf8(body)
                .map(|s| Value::String(s.into()))
                .unwrap_or_default()
        } else {
            Value::Null
        }
    });
    http_value_with_rules(status, headers, &value, rules)
}

fn status_error_basis(status: u16) -> Option<ErrorBasis> {
    match status {
        401 => Some(ErrorBasis::Authentication),
        402 => Some(ErrorBasis::Billing),
        403 => Some(ErrorBasis::Permission),
        429 => Some(ErrorBasis::UnknownRateLimit),
        413 | 414 => Some(ErrorBasis::RequestTooLarge),
        408 | 504 => Some(ErrorBasis::ServiceError),
        529 => Some(ErrorBasis::Capacity),
        400 | 404 | 405 | 406 | 409 | 415 | 422 | 426 | 501 => Some(ErrorBasis::InvalidRequest),
        _ => None,
    }
}

pub(super) fn http_value_with_rules(
    status: u16,
    headers: &hyper::HeaderMap,
    value: &Value,
    rules: &[super::failure_rules::Rule],
) -> (Details, Option<Duration>) {
    let mut d = details_value(value, status >= 400);
    let structured = envelope(value, true, 0).and_then(structured_kind);
    let allow_temporary_text = retryable_status(status) || status < 400 || structured.is_some();
    if !allow_temporary_text && temporary(&d) {
        d.error_basis = Some(ErrorBasis::InvalidRequest);
        d.health_scope = Some(HealthScope::Request);
    }
    unavailable_429(Some(status), &mut d);
    // A wrapper that says no more than "bad request" or "upstream failed"
    // yields to a status that says which. A 401 to 403 beside "upstream
    // failed" is about the account a relay used, so that stays a fault, and
    // so does a message that was read as one.
    let said = envelope(value, true, 0).and_then(told);
    let wrapper = structured.is_none()
        && said.is_none_or(|said| Some(said) == d.error_basis)
        && match d.error_basis {
            Some(ErrorBasis::InvalidRequest) => matches!(status, 401 | 402 | 408 | 413 | 414),
            Some(ErrorBasis::ServiceError) => !matches!(status, 401..=403),
            _ => false,
        };
    if d.error_basis.is_none() || wrapper {
        if let Some(basis) = status_error_basis(status) {
            d.error_basis = Some(basis);
            d.health_scope = hard_rejection(&d).then_some(HealthScope::Provider);
        }
    }
    refine_headers(&mut d, headers, structured.is_some());
    if status == 429 && d.error_basis.is_none_or(vague) {
        if let Some(window) = unified_window(headers) {
            d.error_basis = Some(ErrorBasis::UsageLimit);
            if let Some(window) = window {
                d.upstream_reason = Some(window.into());
            }
        }
    }
    if d.error_basis == Some(ErrorBasis::UsageLimit) {
        if let Some(basis) = workspace_stop(headers) {
            d.error_basis = Some(basis);
            d.health_scope = Some(HealthScope::Provider);
        }
    }
    if let Some(error) = envelope(value, status >= 400, 0) {
        apply_custom(&mut d, error, headers, rules, allow_temporary_text);
    }
    let retry = envelope(value, true, 0)
        .and_then(retry_after_fields)
        .max(retry_headers(headers, &d));
    if status < 400 && d.error_basis.is_none() && has_error(value) {
        d.error_basis = Some(ErrorBasis::ServiceError);
    }
    (d, retry)
}

fn refine_headers(d: &mut Details, headers: &hyper::HeaderMap, structured: bool) {
    // Only actual error envelopes can contribute limit evidence.
    if !structured && temporary(d) {
        let exhausted = |name: &str| {
            headers
                .get(name)
                .and_then(|h| h.to_str().ok())
                .and_then(|s| s.parse::<u64>().ok())
                == Some(0)
        };
        let Some((_, basis)) = super::failure_rules::LIMIT_HEADERS
            .iter()
            .find(|(name, _)| exhausted(name))
        else {
            return;
        };
        d.error_basis = Some(*basis);
        if matches!(basis, ErrorBasis::Rpm | ErrorBasis::Rps) {
            d.health_scope = Some(HealthScope::Provider);
        }
        if !matches!(d.error_basis, Some(ErrorBasis::Rpm | ErrorBasis::Rps)) {
            d.health_scope = None;
        }
    }
}

/// ChatGPT words a workspace out of credits, or past the cap its owner set,
/// as any usage limit and names which only in a header.
fn workspace_stop(headers: &hyper::HeaderMap) -> Option<ErrorBasis> {
    match headers
        .get(WORKSPACE_STOP)
        .and_then(|value| value.to_str().ok())?
    {
        "workspace_owner_credits_depleted" | "workspace_member_credits_depleted" => {
            Some(ErrorBasis::Billing)
        }
        "workspace_owner_usage_limit_reached" | "workspace_member_usage_limit_reached" => {
            Some(ErrorBasis::QuotaExhausted)
        }
        _ => None,
    }
}
const WORKSPACE_STOP: &str = "x-codex-rate-limit-reached-type";

/// Subscription windows report a rejection in the unified headers. The outer
/// `Some` means a window rejected the request; the inner value names it.
fn unified_window(headers: &hyper::HeaderMap) -> Option<Option<&'static str>> {
    const PREFIX: &str = "anthropic-ratelimit-unified-";
    let get = |name: &str| {
        headers
            .get(format!("{PREFIX}{name}"))
            .and_then(|v| v.to_str().ok())
            .map(|s| s.trim().to_ascii_lowercase())
    };
    let rejected = |name: &str| get(name).as_deref() == Some("rejected");
    let (five, seven) = (rejected("5h-status"), rejected("7d-status"));
    if !(rejected("status") || five || seven) {
        return None;
    }
    let claim = get("representative-claim").unwrap_or_default();
    Some(if claim.starts_with("five_hour") {
        Some("five_hour")
    } else if claim.starts_with("seven_day") {
        Some("seven_day")
    } else if five {
        Some("five_hour")
    } else if seven {
        Some("seven_day")
    } else {
        None
    })
}

/// Unified reset headers carry a Unix timestamp in seconds, not a duration.
fn epoch_wait(value: &str) -> Option<Duration> {
    let at = value.trim().parse::<u64>().ok()?;
    (at > 1_000_000_000).then(|| {
        Duration::from_secs(at.saturating_sub(chrono::Utc::now().timestamp().max(0) as u64))
    })
}

pub(super) fn details_with_headers(
    value: &Value,
    headers: &hyper::HeaderMap,
    rules: &[super::failure_rules::Rule],
) -> (Details, Option<Duration>) {
    let mut details = details_value(value, false);
    let Some(error) = envelope(value, false, 0) else {
        return (details, None);
    };
    refine_headers(&mut details, headers, structured_kind(error).is_some());
    apply_custom(&mut details, error, headers, rules, true);
    details.error_basis.get_or_insert(ErrorBasis::ServiceError);
    let wait = retry_after_fields(error).max(retry_headers(headers, &details));
    (details, wait)
}

pub(super) fn limit_headers(headers: &hyper::HeaderMap) -> hyper::HeaderMap {
    headers
        .iter()
        .filter(|(name, value)| {
            value.len() <= 80
                && (name.as_str() == "retry-after"
                    || name.as_str() == WORKSPACE_STOP
                    || name.as_str().starts_with("x-ratelimit-")
                    || name.as_str().starts_with("anthropic-ratelimit-"))
        })
        .take(32)
        .map(|(name, value)| (name.clone(), value.clone()))
        .collect()
}

fn duration_value(value: &str) -> Option<Duration> {
    if value.is_empty() || value.len() > 80 {
        return None;
    }
    if let Some(v) = super::circuit::retry_after(value) {
        return Some(v);
    }
    if let Ok(at) = chrono::DateTime::parse_from_rfc3339(value) {
        return Some(Duration::from_millis(
            at.timestamp_millis()
                .saturating_sub(chrono::Utc::now().timestamp_millis())
                .max(0) as u64,
        ));
    }
    let mut rest = value;
    let mut total = Duration::ZERO;
    for _ in 0..8 {
        let end = rest.find(|c: char| !c.is_ascii_digit() && c != '.')?;
        let number = super::circuit::retry_seconds(&rest[..end])?;
        rest = &rest[end..];
        let (unit, scale) = [("ms", 0), ("s", 1), ("m", 60), ("h", 3600), ("d", 86400)]
            .into_iter()
            .find(|(u, _)| rest.starts_with(u))?;
        total = total.checked_add(if scale == 0 {
            number / 1000
        } else {
            number.checked_mul(scale)?
        })?;
        rest = &rest[unit.len()..];
        if rest.is_empty() {
            return Some(total);
        }
    }
    None
}

pub(super) fn retry_headers(headers: &hyper::HeaderMap, d: &Details) -> Option<Duration> {
    let mut retry = headers
        .get(hyper::header::RETRY_AFTER)
        .and_then(|h| h.to_str().ok())
        .and_then(super::circuit::retry_after);
    if !temporary(d) {
        return retry;
    }
    for (remaining, reset, basis) in [
        (
            "x-ratelimit-remaining-requests",
            "x-ratelimit-reset-requests",
            ErrorBasis::Rpm,
        ),
        (
            "x-ratelimit-remaining-tokens",
            "x-ratelimit-reset-tokens",
            ErrorBasis::Tpm,
        ),
        (
            "x-ratelimit-remaining-project-tokens",
            "x-ratelimit-reset-project-tokens",
            ErrorBasis::Tpm,
        ),
        (
            "anthropic-ratelimit-requests-remaining",
            "anthropic-ratelimit-requests-reset",
            ErrorBasis::Rpm,
        ),
        (
            "anthropic-ratelimit-tokens-remaining",
            "anthropic-ratelimit-tokens-reset",
            ErrorBasis::Tpm,
        ),
        (
            "anthropic-ratelimit-input-tokens-remaining",
            "anthropic-ratelimit-input-tokens-reset",
            ErrorBasis::InputTokens,
        ),
        (
            "anthropic-ratelimit-output-tokens-remaining",
            "anthropic-ratelimit-output-tokens-reset",
            ErrorBasis::OutputTokens,
        ),
    ] {
        if headers
            .get(remaining)
            .and_then(|v| v.to_str().ok())
            .and_then(|s| s.parse::<u64>().ok())
            == Some(0)
            || (!headers.contains_key(remaining) && d.error_basis == Some(basis))
        {
            retry = retry.max(
                headers
                    .get(reset)
                    .and_then(|v| v.to_str().ok())
                    .and_then(duration_value),
            );
        }
    }
    if d.error_basis == Some(ErrorBasis::UsageLimit) {
        if let Some(window) = unified_window(headers) {
            let names: &[&str] = match window {
                Some("five_hour") => &["5h-reset", "reset"],
                Some("seven_day") => &["7d-reset", "reset"],
                _ => &["reset"],
            };
            retry = retry.max(names.iter().find_map(|name| {
                headers
                    .get(format!("anthropic-ratelimit-unified-{name}"))
                    .and_then(|v| v.to_str().ok())
                    .and_then(epoch_wait)
            }));
        }
    }
    retry
}

/// Classifies an error another client wrote to its own log from the status,
/// that client's error kind and the message text, with the gateway's rules.
pub fn external_details(
    status: Option<u16>,
    kind: &str,
    text: &str,
) -> (Option<ErrorBasis>, Option<HealthScope>, Option<Reason>) {
    let mut body = text.trim();
    body = body
        .strip_prefix("API Error:")
        .map_or(body, str::trim_start);
    if let Some(rest) = body.strip_prefix("Request rejected") {
        body = rest
            .trim_start()
            .trim_start_matches(|c: char| matches!(c, '(' | ')') || c.is_ascii_digit())
            .trim_start()
            .trim_start_matches('·')
            .trim_start();
    }
    if let Some(at) = body.find('{') {
        if body[..at].trim().bytes().all(|b| b.is_ascii_digit()) {
            body = &body[at..];
        }
    }
    let value = serde_json::from_str::<Value>(body)
        .ok()
        .filter(Value::is_object)
        .unwrap_or_else(|| Value::String(body.into()));
    let mut d = details_value(&value, true);
    let from_kind = match kind {
        "rate_limit" => Some(ErrorBasis::UnknownRateLimit),
        "authentication_failed" => Some(ErrorBasis::Authentication),
        "overloaded" => Some(ErrorBasis::Capacity),
        other => specific_code_kind(other),
    };
    if d.error_basis.is_none_or(vague) {
        if let Some(basis) = from_kind.filter(|b| !vague(*b)) {
            d.error_basis = Some(basis);
            d.health_scope = None;
        }
    }
    unavailable_429(status, &mut d);
    if d.error_basis.is_none() {
        d.error_basis = from_kind.or_else(|| status.and_then(status_error_basis));
    }
    if d.health_scope.is_none() {
        d.health_scope = if hard_rejection(&d) {
            Some(HealthScope::Provider)
        } else if matches!(
            d.error_basis,
            Some(
                ErrorBasis::InvalidRequest
                    | ErrorBasis::RequestTooLarge
                    | ErrorBasis::SafetyRejection
            )
        ) {
            Some(HealthScope::Request)
        } else {
            None
        };
    }
    let reason = d.error_basis.map(|_| decision(status, &d).reason);
    (d.error_basis, d.health_scope, reason)
}
pub fn capacity_message(message: &str) -> bool {
    if rpm_message(message) {
        return true;
    }
    let s = message.to_lowercase();
    [
        "at capacity",
        "capacity is exhausted",
        "too many requests",
        "rate limit",
        "rate_limit",
        "overload",
        "model_capacity",
        "usage_limit",
        "slow_down",
        "容量",
        "限流",
        "繁忙",
        "负载过高",
    ]
    .iter()
    .any(|p| s.contains(p))
}
/// Why sub2api found no upstream account for the request, from a lowercased
/// message. The pool is busy or cooling down unless the message names another
/// cause; the counts are the ones it reports beside a model.
fn pool_kind(s: &str) -> Option<ErrorBasis> {
    if !((s.contains("no available") || s.contains("no healthy")) && s.contains("account"))
        && !s.contains("failover budget exhausted")
    {
        return None;
    }
    let count = |name: &str| {
        s.split_once(name)
            .and_then(|(_, rest)| rest.split(|c: char| !c.is_ascii_digit()).next())
            .and_then(|n| n.parse::<u64>().ok())
            .unwrap_or(0)
    };
    Some(if s.contains("only allows claude code clients") {
        // It refuses this client, not the provider.
        ErrorBasis::InvalidRequest
    } else if s.contains("channel pricing restriction")
        || s.contains("composite target platform unknown")
        || (count("model_unsupported=") > 0
            && count("model_unsupported=") + count("platform_filtered=") >= count("total="))
    {
        ErrorBasis::ModelUnavailable
    } else if count("model_rate_limited=") > 0 {
        // The same refusal is a 429 on its OpenAI routes.
        ErrorBasis::UnknownRateLimit
    } else {
        ErrorBasis::Capacity
    })
}
pub fn model_message(message: &str) -> bool {
    if !positive_message(message) || capacity_message(message) {
        return false;
    }
    let s = message.trim().to_lowercase();
    if super::failure_rules::PARAMETER_PREFIXES
        .iter()
        .any(|p| s.starts_with(p))
        || super::failure_rules::PARAMETER_PHRASES
            .iter()
            .any(|p| s.contains(p))
    {
        return false;
    }
    super::failure_rules::MODEL_CODES.contains(&s.as_str())
        || (s.contains("model") && super::failure_rules::MODEL_EN.iter().any(|p| s.contains(p)))
        || (s.contains("模型") && super::failure_rules::MODEL_ZH.iter().any(|p| s.contains(p)))
        || super::failure_rules::MODEL_PHRASES
            .iter()
            .any(|p| s.contains(p))
}
/// Anthropic answers for a model an account may not use with only its name.
fn model_prefix(message: &str) -> bool {
    message.trim_start().to_lowercase().starts_with("model:")
}
/// The envelope refuses the model it names rather than the account.
fn about_model(error: &Value) -> bool {
    error.get("param").and_then(Value::as_str) == Some("model")
        || error
            .get("message")
            .and_then(Value::as_str)
            .is_some_and(|message| model_message(message) || model_prefix(message))
}
/// Google names beside its reason the model whose quota ran out.
fn metered_model(error: &Value) -> bool {
    error
        .get("details")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .any(|d| {
            d.get("@type").and_then(Value::as_str)
                == Some("type.googleapis.com/google.rpc.ErrorInfo")
                && d.pointer("/metadata/model").is_some()
        })
}
// Explicit wrappers only: never recurse into arbitrary user content.
pub(super) fn has_error(value: &Value) -> bool {
    envelope(value, false, 0).is_some()
}

pub(super) fn envelope(v: &Value, http_error: bool, depth: usize) -> Option<&Value> {
    if depth > 5
        || v.get("success") == Some(&Value::Bool(true))
        || v.get("status")
            .is_some_and(|s| s == "completed" || s == "succeeded")
        || v.get("type").is_some_and(|s| s == "response.completed")
    {
        return None;
    }
    if let Some(error) = v
        .get("error")
        .filter(|e| !e.is_null() && **e != Value::Bool(false))
    {
        return envelope(error, true, depth + 1).or(Some(error));
    }
    let kind = v.get("type").and_then(Value::as_str).unwrap_or("");
    let explicit = kind == "error"
        || kind == "response.failed"
        || kind.ends_with("_error")
        || v.get("success") == Some(&Value::Bool(false))
        || v.get("status").is_some_and(|s| s == "failed");
    for key in ["response", "data", "result"] {
        if let Some(inner) = v.get(key).filter(|x| x.is_object()) {
            if let Some(error) = envelope(inner, http_error || explicit, depth + 1) {
                return Some(error);
            }
        }
    }
    let bare = ![
        "output",
        "choices",
        "candidates",
        "content",
        "response",
        "result",
        "data",
    ]
    .iter()
    .any(|key| v.get(key).is_some())
        && v.as_str()
            .or_else(|| v.get("message").and_then(Value::as_str))
            .is_some_and(bare_capacity);
    let known_code = !["output", "choices", "candidates", "content"]
        .iter()
        .any(|key| v.get(key).is_some())
        && structured_codes(v).any(|code| code_kind(code).is_some());
    if explicit || bare || known_code {
        return Some(v);
    }
    if (http_error || explicit)
        && (v.is_string()
            || [
                "code",
                "type",
                "reason",
                "message",
                "detail",
                "errorKey",
                "errorMessage",
            ]
            .iter()
            .any(|k| v.get(k).is_some()))
    {
        Some(v)
    } else {
        None
    }
}
fn strings(error: &Value) -> impl Iterator<Item = &str> {
    error.as_str().into_iter().chain(
        [
            "code",
            "type",
            "reason",
            "message",
            "detail",
            "errorKey",
            "errorMessage",
        ]
        .into_iter()
        .filter_map(move |k| error.get(k).and_then(Value::as_str)),
    )
}

// Read named fields from explicit textual error envelopes.
fn text_field<'a>(text: &'a str, name: &str) -> Option<&'a str> {
    let lower = text.to_ascii_lowercase();
    for (at, _) in lower.match_indices(&name.to_ascii_lowercase()) {
        if at > 0
            && text[..at]
                .chars()
                .next_back()
                .is_some_and(|c| c.is_alphanumeric() || c == '_')
        {
            continue;
        }
        let rest = text[at + name.len()..].trim_start();
        let Some(rest) = rest.strip_prefix('=').or_else(|| rest.strip_prefix(':')) else {
            continue;
        };
        let rest = rest.trim_start();
        if let Some(quote) = rest.chars().next().filter(|c| matches!(c, '\'' | '"')) {
            return rest[1..].split_once(quote).map(|(value, _)| value);
        }
        return rest
            .split(|c: char| c.is_whitespace() || matches!(c, ',' | ';' | '}' | ')'))
            .next();
    }
    None
}
fn known_reason(error: &Value) -> Option<String> {
    let safe = crate::events::safe_upstream_reason;
    error
        .get("reason")
        .and_then(Value::as_str)
        .and_then(safe)
        .or_else(|| error.get("errorKey").and_then(Value::as_str).and_then(safe))
        .or_else(|| error.get("code").and_then(Value::as_str).and_then(safe))
        .or_else(|| error.get("type").and_then(Value::as_str).and_then(safe))
        .or_else(|| {
            ["message", "detail", "errorMessage"]
                .into_iter()
                .filter_map(|key| error.get(key).and_then(Value::as_str))
                .find_map(safe)
        })
        .or_else(|| {
            let text = error.as_str()?.trim_start();
            text.get(..6)
                .is_some_and(|prefix| prefix.eq_ignore_ascii_case("error:"))
                .then(|| {
                    [
                        "reason",
                        "message",
                        "detail",
                        "errorMessage",
                        "code",
                        "type",
                    ]
                    .into_iter()
                    .find_map(|field| text_field(text, field).and_then(safe))
                })
                .flatten()
        })
}
pub(super) fn is_permanent_reason(reason: Option<&str>) -> bool {
    reason.is_some_and(|value| {
        super::failure_rules::PERMANENT_CODES
            .iter()
            .any(|known| value.eq_ignore_ascii_case(known))
    })
}
fn is_model(error: &Value) -> bool {
    if is_permanent_reason(known_reason(error).as_deref())
        || strings(error).any(|s| capacity_message(s) || global_fault(s))
    {
        return false;
    }
    if error
        .get("type")
        .and_then(Value::as_str)
        .is_some_and(|t| t.eq_ignore_ascii_case("not_found_error"))
        && error
            .get("message")
            .and_then(Value::as_str)
            .is_some_and(model_prefix)
    {
        return true;
    }
    strings(error).any(model_message)
}
pub fn model_error(value: &Value) -> bool {
    envelope(value, false, 0)
        .is_some_and(|e| classification(e).0 == Some(ErrorBasis::ModelUnavailable))
}
/// Explicit retry/reset fields from an error envelope. Free-form text
/// and successful response content are never interpreted as timing evidence.
fn retry_after_fields(error: &Value) -> Option<std::time::Duration> {
    let number = |v: &Value| v.as_u64().or_else(|| v.as_str()?.parse().ok());
    let relative = ["retry_after", "retry_after_seconds", "resets_in_seconds"]
        .into_iter()
        .filter_map(|key| error.get(key))
        .filter_map(|v| {
            super::circuit::retry_seconds(
                &v.as_str()
                    .map(str::to_owned)
                    .unwrap_or_else(|| v.to_string()),
            )
        })
        .max();
    let now = chrono::Utc::now().timestamp().max(0) as u64;
    let absolute = ["resets_at", "reset_at", "reset_at_unix"]
        .into_iter()
        .filter_map(|key| error.get(key))
        .filter_map(|value| {
            number(value).or_else(|| {
                chrono::DateTime::parse_from_rfc3339(value.as_str()?)
                    .ok()
                    .and_then(|date| u64::try_from(date.timestamp()).ok())
            })
        })
        .filter(|at| *at <= 253_402_300_799)
        .map(|at| at.saturating_sub(now))
        .max();
    let nested = error
        .get("details")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|d| {
            d.get("@type").and_then(Value::as_str)
                == Some("type.googleapis.com/google.rpc.RetryInfo")
        })
        .filter_map(|d| d.get("retryDelay").and_then(Value::as_str))
        .filter_map(duration_value)
        .max();
    relative.max(absolute.map(Duration::from_secs)).max(nested)
}
pub fn model_http(status: u16, bytes: &[u8]) -> bool {
    if status < 400 {
        return false;
    }
    match serde_json::from_slice::<Value>(bytes) {
        Ok(v) => envelope(&v, true, 0)
            .is_some_and(|e| classification(e).0 == Some(ErrorBasis::ModelUnavailable)),
        Err(_) => std::str::from_utf8(bytes).is_ok_and(model_message),
    }
}
pub fn details_value(value: &Value, http_error: bool) -> Details {
    let Some(error) = envelope(value, http_error, 0) else {
        return Details::default();
    };
    let (basis, scope) = classification(error);
    Details {
        error_basis: basis,
        upstream_reason: error
            .get("reason")
            .and_then(Value::as_str)
            .map(str::to_owned)
            .or_else(|| structured_codes(error).find_map(crate::events::safe_upstream_reason))
            .or_else(|| known_reason(error)),
        health_scope: scope,
        upstream_code: error
            .get("code")
            .or_else(|| error.get("errorKey"))
            .and_then(|v| match v {
                Value::String(s) => Some(s.clone()),
                Value::Number(n) if n.is_i64() || n.is_u64() => Some(n.to_string()),
                _ => None,
            })
            .or_else(|| strings(error).find_map(|s| text_field(s, "code").map(str::to_owned))),
        upstream_type: error.get("type").and_then(Value::as_str).map(str::to_owned),
        parameter: error
            .get("param")
            .and_then(Value::as_str)
            .map(str::to_owned),
        message: error
            .as_str()
            .or_else(|| error.get("message").and_then(Value::as_str))
            .or_else(|| error.get("detail").and_then(Value::as_str))
            .or_else(|| error.get("errorMessage").and_then(Value::as_str))
            .map(str::to_owned),
        ..Details::default()
    }
    .sanitized()
}

fn hard_message(text: &str) -> bool {
    let text = text.to_ascii_lowercase();
    super::failure_rules::BILLING_WORDS
        .iter()
        .any(|marker| text.contains(marker))
}

fn quota_message(text: &str) -> bool {
    if is_permanent_reason(Some(text.trim())) {
        return true;
    }
    if text
        .trim_start()
        .get(..6)
        .is_some_and(|s| s.eq_ignore_ascii_case("error:"))
        && ["code", "type", "reason"]
            .iter()
            .any(|field| is_permanent_reason(text_field(text, field)))
    {
        return true;
    }
    let text = text.to_lowercase();
    if super::failure_rules::QUOTA_NEGATIVES
        .iter()
        .any(|s| text.contains(s))
    {
        return false;
    }
    super::failure_rules::QUOTA_WORDS
        .iter()
        .any(|s| text.contains(s))
}
fn rpm_message(text: &str) -> bool {
    let s = text.to_ascii_lowercase();
    if super::failure_rules::RPM_NEGATIVES
        .iter()
        .any(|negative| s.contains(negative))
    {
        return false;
    }
    super::failure_rules::RPM_WORDS
        .iter()
        .any(|m| s.contains(m))
        || minute_limit_message(without_request_id(s.trim()))
}

// Explicit new-api total/success request-limit messages. Require the whole
// envelope message and positive numeric limits, not generic quota prose.
fn minute_limit_message(text: &str) -> bool {
    let count = |value: &str| {
        !value.is_empty()
            && value.bytes().all(|c| c.is_ascii_digit())
            && value.parse::<u32>().is_ok_and(|n| n > 0)
    };
    [
        (
            "you have reached the request limit: maximum ",
            " requests in ",
            " minutes",
        ),
        (
            "you have reached the total request limit: maximum ",
            " requests in ",
            " minutes, including failed attempts. please check that your requests are correct",
        ),
        ("您已达到请求数限制：", "分钟内最多请求", "次"),
        (
            "您已达到总请求数限制：",
            "分钟内最多请求",
            "次，包括失败次数，请检查您的请求是否正确",
        ),
        ("您已達到請求數限制：", "分鐘內最多請求", "次"),
        (
            "您已達到總請求數限制：",
            "分鐘內最多請求",
            "次，包括失敗次數，請檢查您的請求是否正確",
        ),
    ]
    .iter()
    .any(|(prefix, separator, suffix)| {
        text.strip_prefix(prefix)
            .and_then(|s| s.strip_suffix(suffix))
            .and_then(|s| s.split_once(separator))
            .is_some_and(|(a, b)| count(a) && count(b))
    })
}
// Only explicit account/key-wide evidence broadens health scope.
fn global_fault(text: &str) -> bool {
    if model_message(text) {
        return false;
    }
    let lower = text.to_lowercase();
    quota_message(text)
        || hard_message(text)
        || super::failure_rules::MSG_6
            .iter()
            .any(|s| lower.contains(s))
}

fn vague(basis: ErrorBasis) -> bool {
    matches!(
        basis,
        ErrorBasis::Unknown | ErrorBasis::UnknownRateLimit | ErrorBasis::UsageLimit
    )
}
fn apply_custom(
    details: &mut Details,
    error: &Value,
    headers: &hyper::HeaderMap,
    rules: &[super::failure_rules::Rule],
    allow_temporary_text: bool,
) {
    use super::failure_rules::MatchKind;
    if rules.is_empty() {
        return;
    }
    let specific = structured_codes(error)
        .filter_map(specific_code_kind)
        .chain(explicit_type(error))
        .chain(quota_details(error).map(|q| q.0))
        .chain(
            strings(error)
                .filter_map(message_kind)
                .filter(|b| allow_temporary_text || !temporary_basis(Some(*b))),
        )
        .any(|b| !vague(b))
        || is_model(error)
        || error
            .get("status")
            .and_then(Value::as_str)
            .is_some_and(|status| {
                super::failure_rules::STATUS_CODES
                    .iter()
                    .any(|code| code.value == status && !vague(code.category))
            });
    let header_evidence = temporary(details)
        && super::failure_rules::LIMIT_HEADERS.iter().any(|(name, _)| {
            headers
                .get(*name)
                .and_then(|v| v.to_str().ok())
                .and_then(|v| v.parse::<u64>().ok())
                == Some(0)
        });
    if specific || header_evidence {
        return;
    }
    let codes: Vec<_> = [
        details.upstream_code.as_deref(),
        details.upstream_reason.as_deref(),
        details.upstream_type.as_deref(),
        error.get("status").and_then(Value::as_str),
    ]
    .into_iter()
    .flatten()
    .chain(structured_codes(error))
    .collect();
    let message = details.message.as_deref().unwrap_or("").to_lowercase();
    for kind in [MatchKind::Code, MatchKind::Keyword] {
        let matched: Vec<_> = rules
            .iter()
            .filter(|r| {
                r.match_kind == kind
                    && match kind {
                        MatchKind::Code => {
                            codes.iter().any(|code| code.eq_ignore_ascii_case(&r.value))
                        }
                        MatchKind::Keyword => {
                            !message.is_empty()
                                && positive_message(&message)
                                && message.contains(&r.value.to_lowercase())
                        }
                    }
            })
            .collect();
        let Some(first) = matched.first() else {
            continue;
        };
        if matched.iter().any(|r| r.category != first.category) {
            details.rule_conflict = Some(true);
            return;
        }
        details.error_basis = Some(first.category);
        details.custom_rule_id = Some(first.id.clone());
        details.health_scope = match first.category {
            ErrorBasis::InvalidRequest
            | ErrorBasis::RequestTooLarge
            | ErrorBasis::SafetyRejection => Some(HealthScope::Request),
            ErrorBasis::ModelUnavailable => Some(HealthScope::Model),
            ErrorBasis::Rpm
            | ErrorBasis::Rps
            | ErrorBasis::QuotaExhausted
            | ErrorBasis::Billing
            | ErrorBasis::Authentication
            | ErrorBasis::Permission => Some(HealthScope::Provider),
            _ => None,
        };
        return;
    }
}
pub(super) fn details_with_rules(value: &Value, rules: &[super::failure_rules::Rule]) -> Details {
    let mut details = details_value(value, false);
    if let Some(error) = envelope(value, false, 0) {
        apply_custom(&mut details, error, &hyper::HeaderMap::new(), rules, true);
        details.error_basis.get_or_insert(ErrorBasis::ServiceError);
    }
    details
}

#[cfg(test)]
pub(super) mod test_support {
    use super::*;
    pub fn http(
        status: u16,
        headers: &hyper::HeaderMap,
        body: &[u8],
    ) -> (Details, Option<Duration>) {
        http_with_rules(status, headers, body, &[])
    }
    pub fn temporary_capacity_event(value: &Value) -> bool {
        temporary(&details_value(value, false))
    }
    pub fn retry_after_value(value: &Value) -> Option<std::time::Duration> {
        retry_after_fields(envelope(value, false, 0)?)
    }
    pub fn retry_after_http(bytes: &[u8]) -> Option<std::time::Duration> {
        let value = serde_json::from_slice::<Value>(bytes).ok()?;
        retry_after_fields(envelope(&value, true, 0)?)
    }
    pub fn details_http(bytes: &[u8]) -> Details {
        match serde_json::from_slice::<Value>(bytes) {
            Ok(v) => details_value(&v, true),
            Err(_) => std::str::from_utf8(bytes).map_or_else(
                |_| Details::default(),
                |text| details_value(&Value::String(text.into()), true),
            ),
        }
    }
    pub fn permanent_rejection(body: &[u8]) -> bool {
        hard_rejection(&details_http(body))
    }
}
