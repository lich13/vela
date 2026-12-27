//! Model policy is independent of transport versions, health and capacity.
use crate::errors::code;
/// Capture before admission: admitting a first request must not retroactively
/// turn its ordinary capacity fallback into an established-thread wait.
pub(super) fn capacity_owner(
    client: super::ClientId,
    manual: bool,
    lease: Option<&super::compaction::Lease>,
) -> Option<String> {
    if client != super::ClientId::Codex || manual {
        return None;
    }
    lease
        // A legal compaction handoff retains its own receiver/fallback policy;
        // the existing-thread capacity wait applies only to an ordinary bound
        // owner, never to a handoff turn that is already authorized to move.
        .filter(|l| l.follows_owner() && !l.handoff)
        .and_then(|l| l.admission_policy().1)
}
pub(super) fn capacity_cooling(health: &super::circuit::Health) -> bool {
    !health.available
        && health.state == super::circuit::CircuitState::Closed
        && matches!(
            health.cooldown_reason.as_deref(),
            Some("capacity_retry" | "rate_limit")
        )
        && health.cause.as_ref().is_some_and(|cause| {
            matches!(
                cause.reason,
                crate::events::Reason::RateLimit | crate::events::Reason::Capacity
            )
        })
}
/// The seconds a conversation established at `owner` waits for `provider`, its
/// owner, to be done with the capacity limit `health` tells of. Of a limit
/// only a reset ends there are none, and no wait covers it: the request takes
/// its turn like any other, and is told so if none comes.
pub(super) fn owner_wait(
    owner: Option<&str>,
    provider: &str,
    health: &super::circuit::Health,
) -> Option<u64> {
    health
        .retry_seconds()
        .filter(|_| owner == Some(provider) && capacity_cooling(health))
}
/// Give an established conversation two short, cancellable retries on its
/// owner before ordinary failover. These still consume the normal retry budget.
pub fn transient_delay(
    retries: &mut u8,
    retry_after: Option<std::time::Duration>,
) -> Option<std::time::Duration> {
    if *retries >= 2 {
        return None;
    }
    *retries += 1;
    Some(std::time::Duration::from_secs(u64::from(*retries)).max(retry_after.unwrap_or_default()))
}

#[derive(Clone, Debug, PartialEq)]
pub enum Requirement {
    Resource,
    /// A call of a tool the provider runs beside its models, at an address
    /// the client has for it. It needs no model, and a provider keeps the
    /// health of each tool apart from that of its models.
    Tool(super::model::Delegated),
    /// A call of one of DeepSeek's endpoints beside its models that DSH
    /// asks for: OCR, ASR, TTS, or a document parsed on upload. Like a tool
    /// it needs no model, and its health is kept apart from the models'.
    App(super::deepseek::App),
    Model(String),
    /// A call of one of the provider's models at an endpoint beside its chat
    /// ones: images it makes, vectors it embeds. The model is the one asked
    /// for, kept for its price and its health; a list of chat models is no
    /// list of these, and what serves them is the provider's ability to.
    Endpoint(String),
    Unknown,
}
impl Requirement {
    pub fn model(model: Option<&str>) -> Self {
        model
            .filter(|m| !m.is_empty())
            .map(|m| Self::Model(m.into()))
            .unwrap_or(Self::Unknown)
    }
    pub fn allows(&self, allowed: Option<&[String]>) -> bool {
        match (self, allowed) {
            (Self::Resource | Self::Tool(_) | Self::App(_) | Self::Endpoint(_), _) | (_, None) => {
                true
            }
            (Self::Model(model), Some(allowed)) => allowed.contains(model),
            (Self::Unknown, Some(_)) => false,
        }
    }
    pub fn code(&self) -> &'static str {
        if matches!(self, Self::Unknown) {
            code::MODEL_UNDETERMINED
        } else {
            code::MODEL_NOT_ALLOWED
        }
    }
    pub fn message(&self) -> &'static str {
        if matches!(self, Self::Unknown) {
            "无法识别请求模型，且没有不限模型的供应商"
        } else {
            "当前候选供应商不允许此模型，请检查模型白名单和上下文归属"
        }
    }
}
/// The path without the API version before it.
fn unversioned(path: &str) -> String {
    let path = super::gemini::path(path);
    path.strip_prefix("/v1/")
        .map(|p| format!("/{p}"))
        .unwrap_or_else(|| path.to_owned())
}
fn under(path: &str, prefix: &str) -> bool {
    path == prefix || path.starts_with(&format!("{prefix}/"))
}
pub fn resource(method: &hyper::Method, path: &str) -> bool {
    if super::gemini::called(path).is_some() {
        return false;
    }
    if super::gemini::upload(path) || super::gemini::kept(path).is_some() {
        return true;
    }
    if super::deepseek::files(path).is_some() {
        return true;
    }
    let path = unversioned(path);
    ["/models", "/files", "/uploads"]
        .iter()
        .any(|prefix| under(&path, prefix))
        || (*method == hyper::Method::GET && path.starts_with("/responses/"))
}
/// A question of what a key has left to spend: the address the gateway asks
/// a provider's quota at itself (`super::quota`) and those of OpenAI's
/// billing dashboard. New API's of a token is not under the version, where
/// the listener answers 404 before anything is forwarded. It goes to a
/// provider as whatever else does and is no use of a model, so no usage is
/// kept of it. Only a GET asks; whatever else is sent there is kept as any
/// request is. The one version before it is taken off as forwarding takes it
/// off (`super::forward::target`), and no second: what stands under two is
/// sent on under one, and is no address of a balance there.
pub fn balance_query(method: &hyper::Method, path: &str) -> bool {
    if *method != hyper::Method::GET {
        return false;
    }
    let Some(asked) = path.strip_prefix("/v1") else {
        return false;
    };
    asked == "/usage" || asked.starts_with("/dashboard/billing/")
}
/// What may be sent a second time when nothing says whether the first
/// arrived: what a provider keeps as it is however often it is asked, and a
/// call of a model, which makes nothing that would then be there twice.
/// So does a web tool of DeepSeek Harness, which only reads what is there,
/// and speech written down or spoken (`super::deepseek::App::repeatable`).
/// Whatever else is posted may have made a file, an upload or a batch already,
/// or read a document it charges for by the page, and the bytes of a Gemini
/// upload are not sent twice by whatever method.
pub fn repeatable(client: super::ClientId, method: &hyper::Method, path: &str) -> bool {
    (method.is_idempotent() && !super::gemini::upload(path))
        || super::delegation::dsh_tool(client, method, path).is_some()
        || super::deepseek::tool(client, method, path).is_some_and(super::deepseek::App::repeatable)
        || (*method == hyper::Method::POST
            && (super::gemini::called(path).is_some()
                || matches!(
                    unversioned(path.trim_end_matches('/')).as_str(),
                    "/responses"
                        | "/responses/compact"
                        | "/chat/completions"
                        | "/messages"
                        | "/messages/count_tokens"
                        | "/alpha/search"
                )))
}

#[cfg(test)]
mod tests {
    use super::balance_query;
    use hyper::Method;

    #[test]
    fn only_a_get_at_an_address_of_a_balance_asks_for_one() {
        for path in [
            "/v1/usage",
            "/v1/dashboard/billing/subscription",
            "/v1/dashboard/billing/usage",
            "/v1/dashboard/billing/credit_grants",
        ] {
            assert!(balance_query(&Method::GET, path), "{path}");
            for method in [Method::POST, Method::PUT, Method::DELETE] {
                assert!(!balance_query(&method, path), "{method} {path}");
            }
        }
        // Whatever else a GET asks for is a request like any other.
        for path in [
            "/v1/batches",
            "/v1/chat/completions",
            "/v1/conversations/fixture-conversation/items",
            "/v1/responses/fixture-response",
            "/v1/models",
            "/v1/usage/fixture",
            "/v1/usages",
            "/v1/organization/usage",
            "/v1/dashboard/billing",
            "/v1/dashboard",
            // Forwarded with one version taken off, these ask elsewhere.
            "/v1/v1/usage",
            "/v1/v1/dashboard/billing/subscription",
            "/v1beta/usage",
            // And the listener answers these itself.
            "/usage",
            "/dashboard/billing/credit_grants",
            "/v1/api/usage/token",
            "/api/usage/token",
            "/api/usage/token/",
            "/api/usage",
            "/api/status",
        ] {
            assert!(!balance_query(&Method::GET, path), "{path}");
        }
    }
}
