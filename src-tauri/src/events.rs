//! Exception journal; complete upstream errors live in separately loaded attachments.
use crate::errors::code;
#[path = "event_details.rs"]
mod details;
use crate::{
    gateway::ClientId,
    storage::{self, AppError, Result},
};
pub(crate) use details::safe_upstream_reason;
pub use details::{
    safe_message, CircuitEvidence, DeliveryEvidence, Details, ErrorBasis, HealthScope, Phase,
    PiDetails, QuotaBasis, QuotaCheck, QuotaSource, QuotaVerdict, RoutingDetails, RoutingOutcome,
    RpmWaitReason,
};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::{
    collections::{hash_map::Entry, HashMap, HashSet, VecDeque},
    io::{BufRead, BufReader},
    path::Path,
    sync::{mpsc, Arc},
    time::{SystemTime, UNIX_EPOCH},
};
use tokio::sync::{broadcast, oneshot};
const RETENTION: u64 = 7 * 86400;
/// The rows kept within that time. One failure told again and again stays one
/// row for five minutes, so five of them going on all week without a pause
/// just reach this, while a week of ordinary use leaves some tens. What gets
/// past is a storm of failures that each read differently, one row to each.
const MAX_ROWS: usize = 10_000;
/// How many rows more a storm may add before the rewrite that removes them.
const ROW_BATCH: usize = 1_000;
const MERGE: u64 = 300;
use crate::storage::now_secs as now;
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Reason {
    ModelUnavailable,
    Authentication,
    UpstreamService,
    Network,
    RateLimit,
    Capacity,
    FailoverExhausted,
    Failover,
    CircuitOpen,
    ConfigConflict,
    StartupRecovery,
    AccountSync,
    ProtocolError,
    ThreadHandoff,
    ThreadRouting,
    RequestInterrupted,
    NetworkHold,
    NetworkRestored,
    /// What became of the SSH connection to the instance this machine
    /// shows: lost, dialed again, back.
    InstanceLink,
}
impl Reason {
    pub fn notifiable(self, _action: Action) -> bool {
        matches!(
            self,
            Self::CircuitOpen | Self::ThreadHandoff | Self::NetworkHold | Self::NetworkRestored
        )
    }
    #[cfg(any(feature = "desktop", test))]
    pub fn text(self) -> &'static str {
        match self {
            Self::ModelUnavailable => "指定模型不存在或无权使用",
            Self::Authentication => "上游认证失败",
            Self::UpstreamService => "上游服务异常",
            Self::Network => "上游连接失败",
            Self::RateLimit => "上游限流",
            Self::Capacity => "模型容量不足",
            Self::FailoverExhausted => "请求未完成",
            Self::Failover => "自动换商",
            Self::CircuitOpen => "供应商已熔断",
            Self::ConfigConflict => "配置发生冲突",
            Self::StartupRecovery => "启动恢复失败",
            Self::AccountSync => "账号同步异常",
            Self::ProtocolError => "上游协议返回错误",
            Self::ThreadHandoff => "线程已接管",
            Self::ThreadRouting => "线程路由结果",
            Self::RequestInterrupted => "请求交付提前结束",
            Self::NetworkHold => "网络不通，请求已暂存",
            Self::NetworkRestored => "网络已恢复",
            Self::InstanceLink => "实例连接",
        }
    }
    pub fn code(self) -> ErrorCode {
        match self {
            Self::ModelUnavailable => ErrorCode::ModelUnavailable,
            Self::Authentication => ErrorCode::AuthenticationFailed,
            Self::UpstreamService => ErrorCode::UpstreamServiceError,
            Self::Network => ErrorCode::NetworkError,
            Self::RateLimit => ErrorCode::RateLimited,
            Self::Capacity => ErrorCode::CapacityLimited,
            Self::FailoverExhausted => ErrorCode::FailoverExhausted,
            Self::Failover => ErrorCode::Failover,
            Self::CircuitOpen => ErrorCode::CircuitOpen,
            Self::ConfigConflict => ErrorCode::ConfigConflict,
            Self::StartupRecovery => ErrorCode::StartupRecoveryFailed,
            Self::AccountSync => ErrorCode::AccountSyncError,
            Self::ProtocolError => ErrorCode::ProtocolError,
            Self::ThreadHandoff => ErrorCode::ThreadHandoff,
            Self::ThreadRouting => ErrorCode::ThreadRouting,
            Self::RequestInterrupted => ErrorCode::RequestInterrupted,
            Self::NetworkHold => ErrorCode::NetworkHold,
            Self::NetworkRestored => ErrorCode::NetworkRestored,
            Self::InstanceLink => ErrorCode::InstanceLink,
        }
    }
}
pub use crate::errors::ErrorCode;
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    TryingNext,
    Returned,
    Waiting,
    Stopped,
    Routed,
    Reconnecting,
    RetryingSame,
    NotRetried,
}
impl Action {
    #[cfg(any(feature = "desktop", test))]
    pub fn text(self) -> &'static str {
        match self {
            Self::TryingNext => "尝试下一供应商",
            Self::Returned => "已反馈客户端",
            Self::Waiting => "等待后重试",
            Self::Stopped => "需要处理",
            Self::Routed => "已切换供应商",
            Self::Reconnecting => "等待后重新连接",
            Self::RetryingSame => "原供应商等待重试",
            Self::NotRetried => "响应已开始，未重试",
        }
    }
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Level {
    Warning,
    Error,
    Info,
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Category {
    OrdinaryError,
    CircuitError,
    Status,
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Origin {
    Upstream,
    Gateway,
    Antigravity,
    ClaudeCode,
    #[serde(rename = "pi_session")]
    Pi,
}
// External identities must not become executable gateway clients.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(untagged)]
pub enum JournalClient {
    Active(ClientId),
    External(ExternalClient),
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ExternalClient {
    Antigravity,
    /// Errors Claude Code wrote to its own session files. The name differs
    /// from the gateway client `claude`, which would otherwise win the
    /// untagged match and make these records look like gateway traffic.
    #[serde(rename = "claude_code")]
    ClaudeCode,
    /// Errors pi wrote to its own session files, named apart from the
    /// gateway client `pi` for the same reason.
    #[serde(rename = "pi_session")]
    Pi,
}
impl From<ClientId> for JournalClient {
    fn from(value: ClientId) -> Self {
        Self::Active(value)
    }
}
impl JournalClient {
    pub fn active(self) -> Option<ClientId> {
        match self {
            Self::Active(c) => Some(c),
            Self::External(_) => None,
        }
    }
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Active(client) => client.name(),
            Self::External(ExternalClient::Antigravity) => "Antigravity",
            Self::External(ExternalClient::ClaudeCode) => "Claude Code",
            Self::External(ExternalClient::Pi) => "pi",
        }
    }
}
/// Query-only classification. Persisted records keep their original schema.
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ClassifiedRecord {
    #[serde(flatten)]
    pub record: Record,
    pub category: Category,
    pub origin: Origin,
}
impl std::ops::Deref for ClassifiedRecord {
    type Target = Record;
    fn deref(&self) -> &Record {
        &self.record
    }
}
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum StatusGroup {
    Success,
    ClientError,
    ServerError,
    NoStatus,
}
impl StatusGroup {
    pub fn matches(self, status: Option<u16>) -> bool {
        match self {
            Self::Success => status.is_some_and(|v| (200..300).contains(&v)),
            Self::ClientError => status.is_some_and(|v| (400..500).contains(&v)),
            Self::ServerError => status.is_some_and(|v| (500..600).contains(&v)),
            Self::NoStatus => status.is_none(),
        }
    }
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Record {
    #[serde(skip)]
    pub notification_message: Option<String>,
    #[serde(skip)]
    pub notification_provider: Option<String>,
    pub id: String,
    pub first_at: u64,
    pub last_at: u64,
    pub count: u32,
    pub client_id: Option<JournalClient>,
    pub provider_id: Option<String>,
    pub model: Option<String>,
    pub reason: Reason,
    pub action: Action,
    pub level: Level,
    pub status: Option<u16>,
    pub attempt: Option<u32>,
    pub error_code: ErrorCode,
    pub notified_at: u64,
    pub details: Details,
}
impl Record {
    pub fn configuration_failure(
        client: ClientId,
        error: &AppError,
        startup: bool,
    ) -> Option<Self> {
        let reason = if matches!(error.code.as_str(), code::CONFLICT | code::RESUME_CONFLICT) {
            Reason::ConfigConflict
        } else if startup {
            Reason::StartupRecovery
        } else {
            return None;
        };
        let mut record = Self::new(
            Some(client),
            None,
            None,
            reason,
            Action::Stopped,
            None,
            None,
        );
        record.details.local_code = safe_message(&error.code);
        record.details.message = safe_message(&error.message);
        Some(record)
    }
    fn visible(&self) -> bool {
        if self.reason != Reason::ThreadRouting {
            return true;
        }
        self.details.routing.as_ref().is_none_or(|routing| {
            routing.failure.is_some()
                || self.level != Level::Info
                || self.status.is_some_and(|status| status >= 400)
                || self.action == Action::Stopped
                || matches!(
                    routing.evidence.identity,
                    Some(crate::usage::model::ThreadIdentity::Conflict)
                )
                || routing.outcome == RoutingOutcome::SaveFailed
        })
    }
    pub fn origin(&self) -> Origin {
        match self.client_id {
            Some(JournalClient::External(ExternalClient::Antigravity)) => {
                return Origin::Antigravity
            }
            Some(JournalClient::External(ExternalClient::ClaudeCode)) => return Origin::ClaudeCode,
            Some(JournalClient::External(ExternalClient::Pi)) => return Origin::Pi,
            _ => {}
        }
        let response_error = matches!(
            self.reason,
            Reason::ModelUnavailable
                | Reason::Authentication
                | Reason::UpstreamService
                | Reason::RateLimit
                | Reason::Capacity
                | Reason::ProtocolError
        );
        if response_error
            && !(self.level == Level::Info && self.details.quota_check.is_some())
            && (self.details.raw_error.is_some()
                || self.details.raw.is_some()
                || self.details.upstream_code.is_some()
                || self.details.upstream_type.is_some()
                || self.status.is_some_and(|s| s >= 400)
                || (self.status.is_some() && self.details.error_basis.is_some()))
        {
            Origin::Upstream
        } else {
            Origin::Gateway
        }
    }
    pub fn antigravity_error(
        key: &str,
        timestamp: u64,
        model: Option<&str>,
        raw_error: &str,
    ) -> Self {
        use crate::antigravity::AntigravityErrorKind;
        let (reason, status, code_label) = match crate::antigravity::classify_error(raw_error) {
            Some(AntigravityErrorKind::StreamTimeout) => {
                (Reason::RequestInterrupted, None, "STREAM_TIMEOUT")
            }
            Some(AntigravityErrorKind::StreamInterrupted) => {
                (Reason::RequestInterrupted, None, "STREAM_INTERRUPTED")
            }
            Some(AntigravityErrorKind::RateLimit) => {
                (Reason::RateLimit, Some(429), "RESOURCE_EXHAUSTED")
            }
            Some(AntigravityErrorKind::Unauthenticated) => {
                (Reason::Authentication, Some(401), "UNAUTHENTICATED")
            }
            Some(AntigravityErrorKind::ModelUnavailable) => {
                (Reason::ModelUnavailable, Some(404), "MODEL_UNAVAILABLE")
            }
            Some(AntigravityErrorKind::UpstreamError) | None => {
                (Reason::UpstreamService, Some(502), "ANTIGRAVITY_ERROR")
            }
        };
        Self::external(
            ExternalClient::Antigravity,
            &format!("antigravity-event:{key}"),
            timestamp,
            model,
            reason,
            status,
            Details {
                upstream_code: Some(code_label.into()),
                message: raw_log_message(raw_error),
                ..Default::default()
            },
        )
    }
    /// An error Claude Code recorded in a session file, classified from the
    /// structured fields of that line. `None` for any other line.
    pub fn claude_session_error(line: &serde_json::Value) -> Option<Self> {
        if line["isApiErrorMessage"] != true {
            return None;
        }
        let text = |v: &serde_json::Value| v.as_str().filter(|s| !s.is_empty()).map(str::to_owned);
        let timestamp = line["timestamp"]
            .as_str()
            .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
            .and_then(|at| u64::try_from(at.timestamp()).ok())?;
        let key = format!(
            "claude-code-event:{}:{}",
            line["sessionId"].as_str()?,
            line["uuid"].as_str()?
        );
        let status = line["apiErrorStatus"]
            .as_u64()
            .and_then(|s| u16::try_from(s).ok())
            .filter(|s| (100..600).contains(s));
        let message = line["message"]["content"]
            .as_array()
            .and_then(|blocks| blocks.iter().find_map(|block| block["text"].as_str()))
            .and_then(raw_log_message);
        let mut details = Details {
            upstream_code: text(&line["error"]),
            upstream_type: text(&line["apiError"]),
            upstream_reason: text(&line["streamCutCause"]),
            message,
            ..Default::default()
        };
        let reason = claude_session_reason(status, &mut details);
        Some(Self::external(
            ExternalClient::ClaudeCode,
            &key,
            timestamp,
            None,
            reason,
            status,
            details,
        ))
    }
    /// An error pi recorded in a session file: an answer that ended in one,
    /// classified from its message, with the provider pi asked and how it
    /// reaches it as `routes` tell. `None` for any other entry.
    pub(crate) fn pi_session_error(
        line: &serde_json::Value,
        routes: &crate::usage::pi_sessions::Routes,
    ) -> Option<Self> {
        let message = &line["message"];
        if line["type"] != "message"
            || message["role"] != "assistant"
            || message["stopReason"] != "error"
        {
            return None;
        }
        let asked = message["timestamp"].as_i64()?;
        let key = format!("pi-event:{}:{asked}", line["id"].as_str()?);
        let timestamp = line["timestamp"]
            .as_str()
            .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
            .map_or(asked / 1000, |at| at.timestamp());
        let status = crate::usage::pi_sessions::failure_status(message);
        let code = crate::usage::pi_sessions::failure_code(message);
        let text = message["errorMessage"].as_str().unwrap_or_default();
        let provider = message["provider"].as_str().unwrap_or_default();
        let model = message["model"].as_str().filter(|m| !m.is_empty());
        let mut details = Details {
            upstream_code: code.clone(),
            message: raw_log_message(text),
            pi: Some(PiDetails {
                provider: provider.to_owned(),
                through_vela: routes.through(provider, model.unwrap_or_default(), asked),
                linked: crate::usage::pi_links::node_client(provider),
            }),
            ..Default::default()
        };
        let reason = pi_session_reason(status, code.as_deref(), text, &mut details);
        Some(Self::external(
            ExternalClient::Pi,
            &key,
            u64::try_from(timestamp).ok()?,
            model,
            reason,
            status,
            details,
        ))
    }
    /// What a failure pi is seen to have tried again becomes: no longer
    /// told back to it, but tried again on the same provider.
    fn retried_by_pi(&mut self) {
        self.action = Action::RetryingSame;
        self.level = Level::Warning;
    }
    /// Session errors stored before they were classified get the same
    /// classification when the journal is read, as do stored 429s that only
    /// said the service was unavailable.
    fn classify_stored(&mut self) {
        let vague = matches!(
            self.details.error_basis,
            None | Some(ErrorBasis::UnknownRateLimit)
        );
        if !vague {
            return;
        }
        if matches!(
            self.client_id,
            Some(JournalClient::External(ExternalClient::ClaudeCode))
        ) {
            self.reason = claude_session_reason(self.status, &mut self.details);
            self.level = external_level(self.reason);
        } else if self.details.error_basis.is_some() {
            crate::gateway::unavailable_429(self.status, &mut self.details);
            if self.details.error_basis != Some(ErrorBasis::Capacity)
                || self.reason != Reason::RateLimit
            {
                return;
            }
            self.reason = Reason::Capacity;
        } else {
            return;
        }
        self.error_code = self.reason.code();
    }
    /// A record read from another application's own files. The id derives
    /// from `key`, so reading the same line again does not add a second one.
    fn external(
        client: ExternalClient,
        key: &str,
        timestamp: u64,
        model: Option<&str>,
        reason: Reason,
        status: Option<u16>,
        details: Details,
    ) -> Self {
        let digest = storage::digest(key.as_bytes());
        let mut bytes = [0u8; 16];
        for (i, slot) in bytes.iter_mut().enumerate() {
            *slot = u8::from_str_radix(&digest[i * 2..i * 2 + 2], 16).unwrap_or(0);
        }
        bytes[6] = (bytes[6] & 0x0f) | 0x40;
        bytes[8] = (bytes[8] & 0x3f) | 0x80;
        let t = timestamp.min(now());
        Self {
            notification_message: None,
            notification_provider: None,
            id: uuid::Uuid::from_bytes(bytes).to_string(),
            first_at: t,
            last_at: t,
            count: 1,
            client_id: Some(JournalClient::External(client)),
            provider_id: None,
            model: model.and_then(safe_model),
            reason,
            action: Action::Returned,
            level: external_level(reason),
            status,
            attempt: Some(1),
            error_code: reason.code(),
            notified_at: 0,
            details: details.sanitized(),
        }
    }
    fn merge_seconds(&self) -> u64 {
        if self.reason == Reason::RequestInterrupted {
            60
        } else {
            MERGE
        }
    }
    pub fn new(
        client_id: Option<ClientId>,
        provider_id: Option<&str>,
        model: Option<&str>,
        reason: Reason,
        action: Action,
        status: Option<u16>,
        attempt: Option<u32>,
    ) -> Self {
        let t = now();
        Self {
            notification_message: None,
            notification_provider: None,
            id: uuid::Uuid::new_v4().to_string(),
            first_at: t,
            last_at: t,
            count: 1,
            client_id: client_id.map(Into::into),
            provider_id: provider_id.and_then(safe_id),
            model: model.and_then(safe_model),
            reason,
            action,
            level: if matches!(
                reason,
                Reason::Failover
                    | Reason::ThreadHandoff
                    | Reason::ThreadRouting
                    | Reason::NetworkRestored
            ) {
                Level::Info
            } else if matches!(
                reason,
                Reason::ModelUnavailable
                    | Reason::RateLimit
                    | Reason::Capacity
                    | Reason::NetworkHold
            ) {
                Level::Warning
            } else {
                Level::Error
            },
            status,
            attempt,
            error_code: reason.code(),
            notified_at: 0,
            details: Details::default(),
        }
    }
    #[cfg(any(feature = "desktop", test))]
    pub fn notification(&self) -> String {
        self.notification_at(now())
    }
    #[cfg(any(feature = "desktop", test))]
    fn notification_at(&self, timestamp: u64) -> String {
        if self.reason == Reason::CircuitOpen {
            let provider = self
                .notification_provider
                .as_deref()
                .filter(|s| s.chars().count() <= 120)
                .and_then(safe_message)
                .unwrap_or_else(|| {
                    format!(
                        "供应商 {}",
                        self.provider_id
                            .as_deref()
                            .map(|s| &s[..s.len().min(8)])
                            .unwrap_or("未记录")
                    )
                });
            let scope = match self.details.health_scope {
                Some(HealthScope::Model) => format!(
                    "模型熔断 · {}",
                    self.model.as_deref().unwrap_or("模型未记录")
                ),
                Some(HealthScope::Provider) => "供应商熔断 · 全部模型".into(),
                _ => "熔断 · 影响范围未记录".into(),
            };
            let evidence = self.details.circuit.as_ref();
            let cause = self
                .details
                .upstream_code
                .as_deref()
                .or(self.details.local_code.as_deref());
            let mut direct = Vec::new();
            if let Some(status) = self.status {
                direct.push(format!("HTTP {status}"));
            }
            if let Some(code) = cause {
                direct.push(code.to_owned());
            }
            if let Some(message) = self.details.message.as_deref().and_then(safe_message) {
                direct.push(message.chars().take(120).collect());
            } else if let Some(reason) = evidence.and_then(|c| c.cause_reason) {
                direct.push(reason.text().into());
            }
            if direct.is_empty() {
                direct.push("原因未记录".into());
            }
            let trigger = evidence
                .map(|c| match c.trigger.as_str() {
                    "consecutive_failures" | "transient_failures" => {
                        format!("连续失败 {}/{}", c.failures, c.failure_threshold)
                    }
                    "probe_failed" => "恢复探测失败".into(),
                    _ => "触发条件未记录".into(),
                })
                .unwrap_or_else(|| "触发条件未记录".into());
            let wait = match evidence.and_then(|c| c.retry_at) {
                Some(at) if at > timestamp => {
                    format!("等待 {} 秒后可探测", at - timestamp)
                }
                Some(_) => "待请求探测".into(),
                None => "等待时间未记录".into(),
            };
            return format!(
                "{} · {provider}：{scope}；{}；{trigger}；{wait}",
                self.client_id.map(JournalClient::name).unwrap_or("应用"),
                direct.join(" · ")
            );
        }
        if let Some(message) = &self.notification_message {
            return message.clone();
        }
        format!(
            "{} · {}{}：{}；{}",
            self.client_id.map(JournalClient::name).unwrap_or("应用"),
            self.provider_id
                .as_deref()
                .map(|s| &s[..s.len().min(8)])
                .unwrap_or("系统"),
            self.model
                .as_ref()
                .map(|s| format!(" · {s}"))
                .unwrap_or_default(),
            self.reason.text(),
            self.action.text()
        )
    }
    fn same(&self, other: &Self) -> bool {
        self.client_id == other.client_id
            && self.provider_id == other.provider_id
            && self.model == other.model
            && self.reason == other.reason
            && self.status == other.status
            && self.action == other.action
            && self.details.same_for_merge(&other.details)
    }
}
fn safe_id(s: &str) -> Option<String> {
    uuid::Uuid::parse_str(s).ok().map(|v| v.to_string())
}
fn external_level(reason: Reason) -> Level {
    if matches!(
        reason,
        Reason::ModelUnavailable | Reason::RateLimit | Reason::Capacity
    ) {
        Level::Warning
    } else {
        Level::Error
    }
}
/// Classifies a Claude Code session error with the gateway's rules and fills
/// in the basis; errors without one fall back to how the request ended.
fn claude_session_reason(status: Option<u16>, details: &mut Details) -> Reason {
    let text = details.message.as_deref().unwrap_or_default();
    let vague = |basis: Option<ErrorBasis>| basis.is_none_or(|b| b == ErrorBasis::UnknownRateLimit);
    let mut found = crate::gateway::external_details(
        status,
        details.upstream_code.as_deref().unwrap_or_default(),
        text,
    );
    // Claude Code names the class of an error, `rate_limit`, and of some
    // also the API's own code, such as `usage_limit_reached` for a used-up
    // allowance, which says more where the class and the text do not.
    if vague(found.0) {
        if let Some(code) = details.upstream_type.as_deref() {
            let typed = crate::gateway::external_details(status, code, text);
            if !vague(typed.0) {
                found = typed;
            }
        }
    }
    let (basis, scope, reason) = found;
    details.error_basis = basis;
    details.health_scope = scope;
    if let Some(reason) = reason {
        reason
    } else if details.upstream_reason.is_some() {
        Reason::RequestInterrupted
    } else if details.upstream_type.as_deref() == Some("connection_failed") {
        Reason::Network
    } else {
        Reason::UpstreamService
    }
}
/// Classifies a pi session error with the gateway's rules, its message read
/// without the status pi begins it with; one they cannot tell falls back to
/// what `code`, the failure's code as its usage record keeps it, says.
fn pi_session_reason(
    status: Option<u16>,
    code: Option<&str>,
    text: &str,
    details: &mut Details,
) -> Reason {
    let body = text.trim_start();
    let body = match status {
        Some(status) => body
            .strip_prefix(&*status.to_string())
            .map_or(body, |rest| rest.trim_start_matches(':').trim_start()),
        None => body,
    };
    let (basis, scope, reason) =
        crate::gateway::external_details(status, code.unwrap_or_default(), body);
    details.error_basis = basis;
    details.health_scope = scope;
    // A used-up allowance is no limit that passes, as the gateway tells it.
    if code == Some("quota_exhausted")
        && details
            .error_basis
            .is_none_or(|basis| basis == ErrorBasis::UnknownRateLimit)
    {
        details.error_basis = Some(ErrorBasis::QuotaExhausted);
        details.health_scope = Some(HealthScope::Provider);
        return Reason::UpstreamService;
    }
    match (reason, code) {
        (Some(reason), _) => reason,
        (None, Some("connection_error" | "timeout")) => Reason::Network,
        _ => Reason::UpstreamService,
    }
}
fn raw_log_message(value: &str) -> Option<String> {
    let text = value.split_whitespace().collect::<Vec<_>>().join(" ");
    (!text.is_empty()).then(|| text.chars().take(4096).collect())
}
/// Feeds `on_line` the complete lines appended to `path` since the last scan.
/// The first scan of a file starts at most `backlog` bytes before its end.
#[cfg(unix)]
type SourceStamp = (u64, u64);
#[cfg(not(unix))]
type SourceStamp = Option<SystemTime>;

fn source_stamp(meta: &std::fs::Metadata) -> SourceStamp {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        (meta.dev(), meta.ino())
    }
    #[cfg(not(unix))]
    {
        meta.created().ok()
    }
}

fn source_identity(path: &Path, meta: &std::fs::Metadata) -> String {
    #[cfg(unix)]
    let id = {
        let (dev, ino) = source_stamp(meta);
        format!("{dev}:{ino}")
    };
    #[cfg(not(unix))]
    let id = format!("{:?}", source_stamp(meta));
    storage::digest(format!("{}:{id}", path.to_string_lossy()).as_bytes())
}

fn scan_new_lines(
    path: &Path,
    meta: &std::fs::Metadata,
    (backlog, line_limit): (u64, usize),
    cursors: &mut FileCursors,
    cleared: Option<&ClearMark>,
    mut on_line: impl FnMut(u64, &[u8]),
) {
    use std::io::{Read, Seek, SeekFrom};
    if cursors.get(path).is_some_and(|c| {
        c.stamp == source_stamp(meta)
            && c.len == meta.len()
            && c.modified == meta.modified().ok()
            && c.offset == meta.len()
    }) {
        return;
    }
    let Ok(mut file) = std::fs::File::open(path) else {
        return;
    };
    let Ok(meta) = file.metadata() else {
        return;
    };
    let stamp = source_stamp(&meta);
    let identity = source_identity(path, &meta);
    let file_len = meta.len();
    let modified = meta.modified().ok();
    let previous = cursors
        .get(path)
        .filter(|c| c.identity == identity && file_len >= c.offset);
    // On Windows the identity is the time the file was created, which passes
    // to a file that replaces it under the same name; the open file says
    // whether it is still the one that was read.
    #[cfg(windows)]
    let opened = storage::file_id(&file);
    #[cfg(windows)]
    let previous = previous.filter(|c| c.file == opened);
    let mut offset = previous.map_or_else(
        || {
            cleared
                .and_then(|c| c.files.get(&identity))
                .copied()
                .filter(|n| *n <= file_len)
                .unwrap_or(0)
        },
        |c| c.offset,
    );
    let mut discarding = previous.is_some_and(|c| c.discarding);
    let mut positioned = false;
    if previous.is_none() && offset > 0 {
        // A clear can occur while a source is halfway through writing a line.
        let mut last = [0];
        if file.seek(SeekFrom::Start(offset - 1)).is_err() || file.read_exact(&mut last).is_err() {
            return;
        }
        discarding = last[0] != b'\n';
        positioned = true;
    }
    if offset == 0 && file_len > backlog {
        offset = file_len - backlog;
        discarding = true;
    }
    if offset > 0 && !positioned && file.seek(SeekFrom::Start(offset)).is_err() {
        return;
    }
    let mut reader = BufReader::new(file.take(file_len - offset));
    let mut line = Vec::new();
    let mut line_offset = offset;
    while let Ok(bytes) = reader.fill_buf() {
        if bytes.is_empty() {
            break;
        }
        let end = memchr::memchr(b'\n', bytes);
        let count = end.map_or(bytes.len(), |i| i + 1);
        if !discarding {
            if line.len() + count <= line_limit {
                line.extend_from_slice(&bytes[..count]);
            } else {
                line.clear();
                discarding = true;
            }
        }
        reader.consume(count);
        offset += count as u64;
        if end.is_some() {
            if !discarding {
                on_line(line_offset, &line);
            }
            discarding = false;
            line.clear();
            line_offset = offset;
        }
    }
    // Short partial lines are reread after completion. Oversized lines keep
    // their discard position so neither allocation nor scanning repeats.
    if !discarding && !line.is_empty() {
        offset = line_offset;
    }
    cursors.insert(
        path.to_path_buf(),
        FileCursor {
            len: file_len,
            modified,
            offset,
            discarding,
            stamp,
            identity,
            #[cfg(windows)]
            file: opened,
        },
    );
}
/// What marks a line of a Claude Code session file as an API error written
/// down in place of an answer: only such lines are parsed.
pub(crate) const CLAUDE_API_ERROR: &[u8] = br#""isApiErrorMessage":true"#;
/// Session files under `dir` modified since `cutoff`, retaining enumeration metadata.
/// Claude Code nests subagent sessions a few directories deep.
pub(crate) fn session_files(dir: &Path, depth: usize, cutoff: u64, out: &mut Vec<SourceFile>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        let path = entry.path();
        if kind.is_dir() {
            if depth < 6 {
                session_files(&path, depth + 1, cutoff, out);
            }
        } else if kind.is_file() && path.extension().is_some_and(|e| e == "jsonl") {
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            let secs = meta
                .modified()
                .ok()
                .and_then(|m| m.duration_since(UNIX_EPOCH).ok())
                .map_or(0, |d| d.as_secs());
            if secs >= cutoff {
                out.push((secs, meta, path));
            }
        }
    }
}
pub(crate) type SourceFile = (u64, std::fs::Metadata, std::path::PathBuf);
/// pi's session files in `pi_home` written to since `cutoff`.
fn pi_files(pi_home: &Path, cutoff: u64) -> Vec<SourceFile> {
    crate::usage::pi_sessions::session_files(pi_home)
        .into_iter()
        .filter_map(|path| recent_file(path, cutoff))
        .collect()
}
fn recent_file(path: std::path::PathBuf, cutoff: u64) -> Option<SourceFile> {
    let meta = std::fs::metadata(&path).ok()?;
    let secs = meta
        .modified()
        .ok()?
        .duration_since(UNIX_EPOCH)
        .ok()?
        .as_secs();
    (meta.is_file() && secs >= cutoff).then_some((secs, meta, path))
}
/// The step files and the logs Antigravity wrote since `cutoff`: the app's,
/// and those `agy` keeps in a directory of its own.
fn antigravity_files(home: &Path, cutoff: u64) -> (Vec<SourceFile>, [Vec<SourceFile>; 3]) {
    let mut transcripts = Vec::new();
    for (brain, steps) in [
        (".gemini/antigravity/brain", "transcript.jsonl"),
        (".gemini/antigravity-cli/brain", "transcript_full.jsonl"),
    ] {
        let Ok(entries) = std::fs::read_dir(home.join(brain)) else {
            continue;
        };
        for entry in entries.flatten() {
            let steps = entry.path().join(".system_generated/logs").join(steps);
            transcripts.extend(recent_file(steps, cutoff));
        }
    }
    let mut logs = [Vec::new(), Vec::new(), Vec::new()];
    let roots = [
        #[cfg(any(target_os = "macos", test))]
        Some(home.join("Library/Logs/Antigravity")),
        #[cfg(not(any(target_os = "macos", test)))]
        None,
        Some(home.join(".gemini/antigravity/logs")),
        Some(home.join(".gemini/antigravity-cli/log")),
    ];
    for (logs, root) in logs.iter_mut().zip(roots) {
        let Some(root) = root else {
            continue;
        };
        if let Ok(entries) = std::fs::read_dir(root) {
            logs.extend(
                entries
                    .flatten()
                    .filter_map(|entry| recent_file(entry.path(), cutoff)),
            );
        }
    }
    (transcripts, logs)
}
use crate::antigravity::has_status_token;
fn is_actionable_antigravity_log_error(body: &str) -> bool {
    let lower = body.to_ascii_lowercase();
    lower.contains("[error]")
        || lower.contains("level=error")
        || lower.contains("unauthenticated")
        || lower.contains("resource_exhausted")
        || lower.contains("permission_denied")
        || lower.contains("deadline_exceeded")
        || lower.contains("context deadline exceeded")
        || lower.contains("stream was interrupted")
        || lower.contains("5m0s")
        || lower.contains("quota")
        || lower.contains("rate limit")
        || lower.contains("too many requests")
        || lower.contains("invalid_grant")
        || has_status_token(&lower, "401")
        || has_status_token(&lower, "403")
        || has_status_token(&lower, "429")
        || has_status_token(&lower, "500")
        || has_status_token(&lower, "502")
        || has_status_token(&lower, "503")
        || has_status_token(&lower, "504")
}
fn parse_antigravity_log_line(line: &str, fallback_secs: u64) -> Option<(u64, &str)> {
    use chrono::{Datelike, TimeZone};
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Some(after_bracket) = trimmed.strip_prefix('[') {
        if let Some((ts_part, rest)) = after_bracket.split_once(']') {
            if let Some(ndt) = ts_part
                .get(..19)
                .and_then(|s| chrono::NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M:%S").ok())
            {
                let ts = chrono::Local
                    .from_local_datetime(&ndt)
                    .single()
                    .and_then(|dt| u64::try_from(dt.timestamp()).ok())
                    .unwrap_or(fallback_secs);
                let rest_trimmed = rest.trim();
                let lower = rest_trimmed.to_ascii_lowercase();
                if lower.contains("[error]") || lower.contains("level=error") {
                    let body = rest_trimmed
                        .strip_prefix("[error]")
                        .or_else(|| rest_trimmed.strip_prefix("[ERROR]"))
                        .unwrap_or(rest_trimmed)
                        .trim();
                    return (!body.is_empty()).then_some((ts, body));
                }
                return None;
            }
        }
    }
    let glog = trimmed
        .strip_prefix("ERROR: logging before google.Init: ")
        .unwrap_or(trimmed);
    if let Some(epoch_part) = glog.strip_prefix("E0000 00:00:") {
        let (sec_str, _) = epoch_part.split_once('.')?;
        let ts = sec_str.parse::<u64>().unwrap_or(fallback_secs);
        let body = glog.split_once(']').map(|(_, b)| b.trim()).unwrap_or(glog);
        return is_actionable_antigravity_log_error(body).then_some((ts, body));
    }
    if glog.starts_with('E')
        && glog.len() > 14
        && glog.as_bytes()[1..5].iter().all(u8::is_ascii_digit)
        && glog.as_bytes()[5] == b' '
    {
        let mm = glog[1..3].parse::<u32>().ok()?;
        let dd = glog[3..5].parse::<u32>().ok()?;
        let hms = glog.get(6..14)?;
        let year = chrono::DateTime::from_timestamp(fallback_secs as i64, 0)
            .map(|dt| dt.with_timezone(&chrono::Local).year())
            .unwrap_or(2026);
        let written = |year| {
            let day = chrono::NaiveDate::from_ymd_opt(year, mm, dd)?;
            let time = chrono::NaiveTime::parse_from_str(hms, "%H:%M:%S").ok()?;
            let at = chrono::Local.from_local_datetime(&day.and_time(time));
            u64::try_from(at.single()?.timestamp()).ok()
        };
        // The line names no year. One the file's last change would come
        // before is of the year that ended since.
        let ts = match written(year) {
            Some(ts) if ts > fallback_secs.saturating_add(86400) => written(year - 1),
            ts => ts,
        }
        .unwrap_or(fallback_secs);
        let body = glog.split_once(']').map(|(_, b)| b.trim()).unwrap_or(glog);
        return is_actionable_antigravity_log_error(body).then_some((ts, body));
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower.starts_with("[error]") || lower.contains("level=error") {
        let body = trimmed
            .strip_prefix("[error]")
            .or_else(|| trimmed.strip_prefix("[ERROR]"))
            .unwrap_or(trimmed)
            .trim();
        return (!body.is_empty()).then_some((fallback_secs, body));
    }
    None
}
pub fn safe_model(s: &str) -> Option<String> {
    let lower = s.to_ascii_lowercase();
    (!s.is_empty()
        && s.len() <= 120
        && ![
            "sk-", "bearer", "eyj", "http", "token", "secret", "password", "cookie", "users/",
            "home/", ".com", ".net", ".org", ".xyz",
        ]
        .iter()
        .any(|v| lower.contains(v))
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || "._-:/".contains(c))
        && !s.contains("://")
        && !s.starts_with('/')
        && s.parse::<std::net::IpAddr>().is_err()
        && !s
            .as_bytes()
            .windows(32)
            .any(|w| w.iter().all(u8::is_ascii_hexdigit)))
    .then(|| s.to_owned())
}
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Change {
    pub record: Option<Record>,
    pub error: Option<String>,
    /// Whether the desktop app should raise a system notification for it.
    #[cfg_attr(not(feature = "desktop"), allow(dead_code))]
    #[serde(skip)]
    pub notify: bool,
}
#[derive(Clone, Serialize, Deserialize)]
struct ClearMark {
    at: u64,
    files: std::collections::BTreeMap<String, u64>,
}
struct JournalSnapshot {
    cleared: Option<Arc<ClearMark>>,
    records: Vec<Arc<Record>>,
}
#[derive(Deserialize)]
struct JournalHeader {
    cleared: ClearMark,
}
/// Lines replaced by a later one of the same row that the file may carry
/// before it is rewritten, or as many as there are rows when that is more.
const SUPERSEDED_LINES: usize = 256;
/// How long a row past retention may wait for the rewrite that removes it
/// while rows are still being added; the idle timer runs as often.
const EXPIRY_BATCH: u64 = 3600;
#[derive(Default)]
struct Journal {
    cleared: Option<Arc<ClearMark>>,
    records: VecDeque<Arc<Record>>,
    known_ids: HashSet<String>,
    /// Lines in the file that a later line with the same id replaces.
    superseded: usize,
    // Runtime health can refer to a just-merged event. Keep bounded aliases for
    // those links; persisted terminal events use the canonical row ID.
    aliases: VecDeque<(String, String)>,
    error: Option<String>,
    dirty: bool,
    sync_times: SyncTimes,
}
impl Journal {
    fn push_record(&mut self, record: Arc<Record>) {
        self.known_ids.insert(record.id.clone());
        self.records.push_back(record);
    }
    fn has_older_than(&self, cutoff: u64) -> bool {
        self.records.iter().any(|r| r.last_at < cutoff)
    }
    fn needs_write(&self, path: &Path) -> bool {
        self.dirty
            || !path.exists()
            || self.records.len() > MAX_ROWS
            || self.has_older_than(now().saturating_sub(RETENTION))
    }
    /// Whether changed rows can no longer be added to the end of the file.
    /// Rows past retention or too many leave in batches, so a steady stream of
    /// events does not rewrite the file for each row that has to go.
    fn needs_rewrite(&self, path: &Path) -> bool {
        self.dirty
            || !path.exists()
            || self.superseded > self.records.len().max(SUPERSEDED_LINES)
            || self.records.len() > MAX_ROWS + ROW_BATCH
            || self.has_older_than(now().saturating_sub(RETENTION + EXPIRY_BATCH))
    }
    fn retain_since_evicted(&mut self, cutoff: u64) -> (bool, Vec<String>) {
        let mut evicted_raw = Vec::new();
        let before = self.records.len();
        // Beyond the most rows kept, those that ended longest ago go; of those
        // that ended together, the ones that came first.
        let last_out = before.checked_sub(MAX_ROWS + 1).map(|last| {
            let ends = self.records.iter().enumerate();
            let mut ends: Vec<_> = ends.map(|(at, r)| (r.last_at, at)).collect();
            *ends.select_nth_unstable(last).1
        });
        let mut at = 0;
        self.records.retain(|r| {
            let row = (r.last_at, at);
            at += 1;
            let keep = r.last_at >= cutoff && last_out.is_none_or(|last| row > last);
            if !keep {
                self.known_ids.remove(&r.id);
                if let Some(raw) = &r.details.raw_error {
                    evicted_raw.push(raw.id.clone());
                }
            }
            keep
        });
        let pruned = self.records.len() != before;
        let known = &self.known_ids;
        self.aliases.retain(|(_, target)| known.contains(target));
        (pruned, evicted_raw)
    }
    /// A journal that has reached its most rows may have let go of any that
    /// ended before the oldest it holds, and at the same second. One that has
    /// fewer let go only of rows that are past retention by now: they were
    /// older than each it kept, and one of those has aged out since.
    fn full_since(&self) -> u64 {
        if self.records.len() < MAX_ROWS {
            return 0;
        }
        let oldest = self.records.iter().map(|r| r.last_at).min();
        oldest.map_or(0, |at| at.saturating_add(1))
    }
    fn retain_since(&mut self, cutoff: u64) -> bool {
        self.retain_since_evicted(cutoff).0
    }
    fn prepare_rewrite_evicted(
        &mut self,
        path: &Path,
        force: bool,
    ) -> Option<(JournalSnapshot, Vec<String>)> {
        if !force && !self.needs_write(path) {
            return None;
        }
        let (_, evicted_raw) = self.retain_since_evicted(now().saturating_sub(RETENTION));
        self.dirty = false;
        self.superseded = 0;
        Some((
            JournalSnapshot {
                cleared: self.cleared.clone(),
                records: self.records.iter().cloned().collect(),
            },
            evicted_raw,
        ))
    }
    fn prepare_rewrite(&mut self, path: &Path, force: bool) -> Option<JournalSnapshot> {
        self.prepare_rewrite_evicted(path, force).map(|(s, _)| s)
    }
    fn finish_write(&mut self, written: Result<()>, pruned: Result<()>) {
        // A source import can mark the journal dirty while this snapshot is written.
        if written.is_err() {
            self.dirty = true;
            self.error = Some("日志写入失败，请检查文件权限与空间".into());
        } else if pruned.is_err() {
            self.error = Some("日志原文清理失败，请重试".into());
        }
    }
    fn retained_raw_ids(&self) -> HashSet<String> {
        self.records
            .iter()
            .filter_map(|r| r.details.raw_error.as_ref().map(|r| r.id.clone()))
            .collect()
    }
}
/// The homes of the applications whose own files the log reads, where a
/// clear leaves what they already hold unread.
#[derive(Default)]
pub struct ClearSources {
    pub home: Option<std::path::PathBuf>,
    pub claude_home: Option<std::path::PathBuf>,
    pub pi_home: Option<std::path::PathBuf>,
}
enum Job {
    Append(Box<Record>),
    Clear(Box<ClearSources>, oneshot::Sender<Result<()>>),
    Prune,
    IdlePrune,
    #[cfg(any(feature = "desktop", test))]
    NotificationAccepted(String),
}
struct FileCursor {
    len: u64,
    modified: Option<SystemTime>,
    offset: u64,
    discarding: bool,
    stamp: SourceStamp,
    identity: String,
    #[cfg(windows)]
    file: Option<(u64, u64)>,
}
type FileCursors = std::collections::HashMap<std::path::PathBuf, FileCursor>;
type SyncTimes = std::collections::HashMap<(u8, std::path::PathBuf), std::time::Instant>;
const ANTIGRAVITY_BACKLOG: u64 = 4 * 1024 * 1024;
const EXTERNAL_SYNC_THROTTLE: std::time::Duration = std::time::Duration::from_secs(3);

#[derive(Clone)]
pub struct Service {
    sender: mpsc::SyncSender<Job>,
    journal: Arc<Mutex<Journal>>,
    events: broadcast::Sender<Change>,
    raw_store: Arc<std::path::PathBuf>,
    file_cursors: Arc<Mutex<FileCursors>>,
    /// Where Vela keeps its data, which tells the port pi reaches it on.
    data: Arc<std::path::PathBuf>,
    /// For each pi session file read, the failure last read in it that pi
    /// may yet be seen to try again, by the id of its row.
    pi_retries: Arc<Mutex<PiRetries>>,
}
type PiRetries = HashMap<std::path::PathBuf, crate::usage::pi_sessions::Retries<String>>;
#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Filter {
    pub origin: Option<Origin>,
    pub from: Option<u64>,
    pub to: Option<u64>,
    pub client_id: Option<JournalClient>,
    pub provider_id: Option<String>,
    pub level: Option<Level>,
    pub category: Option<Category>,
    pub reason: Option<Reason>,
    pub status_group: Option<StatusGroup>,
    pub page: Option<usize>,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Page {
    pub items: Vec<ClassifiedRecord>,
    pub total: usize,
    pub page: usize,
    pub error: Option<String>,
}
/// One upstream error status a group of providers has answered with.
#[derive(Serialize, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SeenStatus {
    pub status: u16,
    pub count: u32,
    /// The classification of the most recent record that carries one.
    pub basis: Option<ErrorBasis>,
    pub last_at: u64,
}
/// Upstream 4xx and 5xx statuses of the given providers, most frequent first.
fn seen_statuses<'a>(
    records: impl Iterator<Item = &'a Record>,
    client: ClientId,
    providers: &[String],
    cutoff: u64,
) -> Vec<SeenStatus> {
    let mut seen: Vec<(SeenStatus, u64)> = Vec::new();
    for r in records {
        let Some(status) = r.status.filter(|s| (400..600).contains(s)) else {
            continue;
        };
        if r.last_at < cutoff
            || r.client_id != Some(JournalClient::Active(client))
            || r.origin() != Origin::Upstream
            || !r
                .provider_id
                .as_ref()
                .is_some_and(|id| providers.contains(id))
        {
            continue;
        }
        let index = seen
            .iter()
            .position(|(s, _)| s.status == status)
            .unwrap_or_else(|| {
                seen.push((
                    SeenStatus {
                        status,
                        count: 0,
                        basis: None,
                        last_at: 0,
                    },
                    0,
                ));
                seen.len() - 1
            });
        let (entry, basis_at) = &mut seen[index];
        entry.count = entry.count.saturating_add(r.count);
        entry.last_at = entry.last_at.max(r.last_at);
        if r.details.error_basis.is_some() && (entry.basis.is_none() || r.last_at >= *basis_at) {
            entry.basis = r.details.error_basis;
            *basis_at = r.last_at;
        }
    }
    let mut seen: Vec<_> = seen.into_iter().map(|(s, _)| s).collect();
    seen.sort_by_key(|s| (std::cmp::Reverse(s.count), s.status));
    seen
}
/// How a provider's failed attempt ended, as its row's reason and status say.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FailureKind {
    /// It would take no more for now: a 429, or a rate limit or a shortage of
    /// capacity told where there is no error status to tell it by, within a
    /// stream that began with 200 or in a frame of a WebSocket.
    Limited,
    /// Any other 4xx.
    Rejected,
    /// 5xx.
    Server,
    /// Neither a limit nor an error status: it could not be reached, did not
    /// answer in time, or began a response and did not finish it.
    Broken,
}
impl FailureKind {
    fn of(reason: Reason, status: Option<u16>) -> Self {
        let refused = status.filter(|status| (400..600).contains(status));
        match (reason, refused) {
            (_, Some(429)) | (Reason::RateLimit, _) | (Reason::Capacity, None) => Self::Limited,
            (_, Some(400..=499)) => Self::Rejected,
            (_, Some(_)) => Self::Server,
            (_, None) => Self::Broken,
        }
    }
}
/// The attempts one journal row says a provider failed: whose they were, over
/// what time, how many and how they ended. Nothing of what was answered.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UpstreamFailure {
    pub client: ClientId,
    pub provider: String,
    pub first_at: u64,
    pub last_at: u64,
    pub count: u32,
    pub kind: FailureKind,
}
/// The failed attempts among `records` whose rows reach into `from..=to`. A
/// gateway tells each attempt a provider failed once, under one of these
/// reasons; a wait before asking and what a quota check found are told at
/// admission, about a failure already counted.
fn upstream_failures<'a>(
    records: impl Iterator<Item = &'a Record>,
    from: u64,
    to: u64,
) -> Vec<UpstreamFailure> {
    records
        .filter(|r| {
            r.last_at >= from
                && r.first_at <= to
                && r.level != Level::Info
                && r.details.phase != Some(Phase::Admission)
                && matches!(
                    r.reason,
                    Reason::ModelUnavailable
                        | Reason::Authentication
                        | Reason::UpstreamService
                        | Reason::Network
                        | Reason::RateLimit
                        | Reason::Capacity
                        | Reason::ProtocolError
                )
        })
        .filter_map(|r| {
            Some(UpstreamFailure {
                client: r.client_id?.active()?,
                provider: r.provider_id.clone()?,
                first_at: r.first_at.min(r.last_at),
                last_at: r.last_at,
                count: r.count,
                kind: FailureKind::of(r.reason, r.status),
            })
        })
        .collect()
}
impl Journal {
    fn circuit_causes(&self, cutoff: u64) -> HashSet<&str> {
        self.records
            .iter()
            .filter(|r| r.reason == Reason::CircuitOpen && r.last_at >= cutoff)
            .filter_map(|r| r.details.cause_id.as_deref())
            .collect()
    }
}
fn classify(record: &Record, causes: &HashSet<&str>) -> Category {
    if record.reason == Reason::CircuitOpen || causes.contains(record.id.as_str()) {
        Category::CircuitError
    } else if (record.details.quota_check.is_some() && record.level == Level::Info)
        || matches!(
            record.reason,
            Reason::Failover | Reason::ThreadHandoff | Reason::NetworkRestored
        )
        || (matches!(
            record.reason,
            Reason::RequestInterrupted | Reason::ThreadRouting | Reason::InstanceLink
        ) && record.level == Level::Info)
    {
        Category::Status
    } else {
        Category::OrdinaryError
    }
}
fn load(path: &Path) -> Journal {
    let mut j = Journal::default();
    let file = match std::fs::File::open(path) {
        Ok(file) => Ok(Some(file)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    };
    match file {
        Ok(Some(file)) => {
            let mut reader = BufReader::new(file);
            let mut line = Vec::new();
            let mut first_line = true;
            // A row written again after a change replaces its earlier line
            // where that one stood, so the order is the one kept in memory.
            let mut rows: HashMap<String, usize> = HashMap::new();
            loop {
                line.clear();
                match reader.read_until(b'\n', &mut line) {
                    Ok(0) => break,
                    Ok(_) => (),
                    Err(_) => {
                        j.error = Some("日志读取失败，请检查文件权限与空间".into());
                        break;
                    }
                }
                if line == b"\n" {
                    continue;
                }
                if std::mem::take(&mut first_line) {
                    if let Ok(header) = serde_json::from_slice::<JournalHeader>(&line) {
                        j.cleared = Some(Arc::new(header.cleared));
                        continue;
                    }
                }
                // Only an interrupted write leaves the last line without its end.
                let complete = line.ends_with(b"\n");
                match serde_json::from_slice::<Record>(&line) {
                    Ok(mut r) => {
                        r.classify_stored();
                        // The next write must not continue an unfinished line.
                        j.dirty |= !complete;
                        match rows.entry(r.id.clone()) {
                            Entry::Occupied(row) => {
                                j.records[*row.get()] = Arc::new(r);
                                j.superseded += 1;
                            }
                            Entry::Vacant(row) => {
                                row.insert(j.records.len());
                                j.push_record(Arc::new(r));
                            }
                        }
                    }
                    // The row of an interrupted write is lost; the rewrite drops its
                    // remains. Such a write leaves the beginning of a row, and an
                    // unfinished line that is not one is damage like any other.
                    Err(_) if !complete && line.first() == Some(&b'{') => j.dirty = true,
                    Err(_) => {
                        j.dirty = true;
                        j.error = Some("日志包含损坏记录，已跳过；其余记录仍可查看".into());
                    }
                }
            }
            j.dirty |= j.retain_since(now().saturating_sub(RETENTION));
        }
        Ok(None) => (),
        Err(_) => j.error = Some("日志读取失败，请检查文件权限与空间".into()),
    }
    j
}
fn append_lines<'a>(path: &Path, rows: impl Iterator<Item = &'a Record>) -> Result<()> {
    use std::io::Write;
    let mut buf = Vec::new();
    for record in rows {
        serde_json::to_writer(&mut buf, record)
            .map_err(|_| AppError::new(code::LOG_WRITE, "日志写入失败，请检查文件权限与空间"))?;
        buf.push(b'\n');
    }
    if buf.is_empty() {
        return Ok(());
    }
    let mut file = std::fs::OpenOptions::new()
        .append(true)
        .open(path)
        .map_err(storage::io_error)?;
    file.write_all(&buf).map_err(storage::io_error)?;
    Ok(())
}
fn resolve_cause_id<'a, I>(r: &mut Record, aliases: &VecDeque<(String, String)>, records: I)
where
    I: DoubleEndedIterator<Item = &'a Record> + Clone,
{
    if let Some((_, target)) = aliases
        .iter()
        .rev()
        .find(|(id, _)| r.details.cause_id.as_ref() == Some(id))
    {
        r.details.cause_id = Some(target.clone());
    }
    if matches!(r.reason, Reason::CircuitOpen | Reason::FailoverExhausted)
        && r.details
            .cause_id
            .as_ref()
            .is_none_or(|id| !records.clone().any(|old| &old.id == id))
    {
        // A repeated cause may already have been merged into an earlier row.
        r.details.cause_id = records
            .rev()
            .find(|old| {
                !matches!(old.reason, Reason::CircuitOpen | Reason::FailoverExhausted)
                    && (r.reason != Reason::CircuitOpen
                        || old.details.counted_failure == Some(true))
                    && old.client_id == r.client_id
                    && old.provider_id == r.provider_id
                    && old.model == r.model
                    && old.status == r.status
                    && old.details.upstream_code == r.details.upstream_code
                    && old.details.upstream_reason == r.details.upstream_reason
                    && old.details.error_basis == r.details.error_basis
                    && old.details.quota_check == r.details.quota_check
                    && old.details.rpm_wait_reason == r.details.rpm_wait_reason
                    && old.details.local_code == r.details.local_code
                    && old.details.message == r.details.message
                    && old.details.phase == r.details.phase
            })
            .map(|cause| cause.id.clone());
    }
}
fn write_records_stream(path: &Path, snapshot: &JournalSnapshot) -> Result<()> {
    storage::atomic_write_stream(path, |writer| {
        if let Some(cleared) = &snapshot.cleared {
            serde_json::to_writer(
                &mut *writer,
                &serde_json::json!({"cleared": cleared.as_ref()}),
            )?;
            writer.write_all(b"\n")?;
        }
        for record in &snapshot.records {
            serde_json::to_writer(&mut *writer, record.as_ref())?;
            writer.write_all(b"\n")?;
        }
        Ok(())
    })
}
impl Service {
    pub fn new(data: &Path) -> Self {
        let path = data.join("diagnostics.jsonl");
        crate::event_raw::set_spill_dir(data);
        let raw_store = Arc::new(data.join("diagnostic-errors.sqlite"));
        let raw_path = raw_store.clone();
        let raw_files = data.join("diagnostic-errors");
        let journal = Arc::new(Mutex::new(load(&path)));
        let (events, _) = broadcast::channel(128);
        let (sender, receiver) = mpsc::sync_channel(256);
        let j = journal.clone();
        let events_copy = events.clone();
        let file_cursors = Arc::new(Mutex::new(FileCursors::new()));
        let writer_cursors = file_cursors.clone();
        std::thread::spawn(move || {
            // Errors an earlier version kept as files move into the store
            // first, so the retention below covers them too.
            let adopted = crate::event_raw::adopt(&raw_path, &raw_files);
            let mut raw_writer = crate::event_raw::StoreWriter::new((*raw_path).clone());
            let mut raw_dirty = true;
            // Retention also runs after restart, before processing queued writes.
            {
                let startup = {
                    let mut initial = j.lock();
                    (initial.error.is_none() && path.exists()).then(|| {
                        let snapshot = initial.prepare_rewrite(&path, false);
                        let retained = initial.retained_raw_ids();
                        (snapshot, retained)
                    })
                };
                if let Some((snapshot, retained)) = startup {
                    let written = match &snapshot {
                        Some(records) => write_records_stream(&path, records),
                        None => Ok(()),
                    };
                    let pruned = if written.is_ok() {
                        let res = raw_writer.retain(&retained);
                        if res.is_ok() {
                            raw_dirty = false;
                        }
                        res
                    } else {
                        Ok(())
                    };
                    raw_writer.close();
                    j.lock().finish_write(written, pruned);
                }
            }
            if adopted.is_err() {
                j.lock().error = Some("错误原文保存失败，请检查文件权限与空间".into());
            }
            let mut pending = None;
            loop {
                let job = match pending.take() {
                    Some(job) => job,
                    None => match receiver.recv_timeout(std::time::Duration::from_secs(3600)) {
                        Ok(v) => v,
                        Err(mpsc::RecvTimeoutError::Timeout) => Job::IdlePrune,
                        Err(_) => break,
                    },
                };
                if matches!(&job, Job::Prune | Job::IdlePrune) {
                    let idle = matches!(&job, Job::IdlePrune);
                    let mut current = j.lock();
                    if !current.needs_write(&path) {
                        let had_error = current.error.is_some();
                        if raw_dirty || had_error {
                            if raw_writer.retain(&current.retained_raw_ids()).is_err() {
                                current.error = Some("日志原文清理失败，请重试".into());
                            } else {
                                raw_dirty = false;
                                // The file needs no write and the raw errors
                                // match it, so the failure is over.
                                current.error = None;
                            }
                        }
                        raw_writer.close();
                        if !idle || had_error || current.error.is_some() {
                            let _ = events_copy.send(Change {
                                record: None,
                                error: current.error.clone(),
                                notify: false,
                            });
                        }
                        continue;
                    }
                }
                if let Job::Clear(sources_of, tx) = job {
                    let ClearSources {
                        home,
                        claude_home,
                        pi_home,
                    } = *sources_of;
                    // Scans keep this lock until their discovered rows are added.
                    // Clear therefore cannot race with an in-flight import.
                    let mut cursors = writer_cursors.lock();
                    let mut sources: Vec<_> = cursors.keys().cloned().collect();
                    let cutoff = now().saturating_sub(RETENTION);
                    if let Some(home) = home {
                        let (transcripts, logs) = antigravity_files(&home, cutoff);
                        sources.extend(
                            transcripts
                                .into_iter()
                                .chain(logs.into_iter().flatten())
                                .map(|(_, _, path)| path),
                        );
                    }
                    if let Some(home) = claude_home {
                        let mut sessions = Vec::new();
                        session_files(&home.join("projects"), 0, cutoff, &mut sessions);
                        sources.extend(sessions.into_iter().map(|(_, _, path)| path));
                    }
                    if let Some(home) = pi_home {
                        sources.extend(pi_files(&home, cutoff).into_iter().map(|(_, _, p)| p));
                    }
                    let cleared = ClearMark {
                        at: now(),
                        files: sources
                            .into_iter()
                            .filter_map(|path| {
                                let meta = std::fs::metadata(&path).ok()?;
                                meta.is_file()
                                    .then(|| (source_identity(&path, &meta), meta.len()))
                            })
                            .collect(),
                    };
                    let snapshot = JournalSnapshot {
                        cleared: Some(Arc::new(cleared)),
                        records: Vec::new(),
                    };
                    let result = write_records_stream(&path, &snapshot);
                    let raw_pruned = if result.is_ok() {
                        let res = raw_writer.retain(&HashSet::new());
                        raw_dirty = res.is_err();
                        res
                    } else {
                        Ok(())
                    };
                    raw_writer.close();
                    let error = {
                        let mut current = j.lock();
                        if result.is_ok() {
                            current.cleared = snapshot.cleared;
                            cursors.clear();
                            current.sync_times.clear();
                            current.records.clear();
                            current.known_ids.clear();
                            current.aliases.clear();
                            current.dirty = false;
                            current.superseded = 0;
                            current.error =
                                raw_pruned.err().map(|_| "日志原文清理失败，请重试".into());
                        } else {
                            current.dirty = true;
                            current.error = Some("日志写入失败，请检查文件权限与空间".into());
                        }
                        current.error.clone()
                    };
                    let _ = events_copy.send(Change {
                        record: None,
                        error,
                        notify: false,
                    });
                    let _ = tx.send(result);
                    continue;
                }
                let cleanup = matches!(&job, Job::Prune | Job::IdlePrune);
                let prune_only = matches!(&job, Job::Prune | Job::IdlePrune);
                let append = matches!(&job, Job::Append(_));
                let mut jobs = vec![job];
                if append {
                    while jobs.len() < 64 {
                        match receiver.try_recv() {
                            Ok(job @ Job::Append(_)) => jobs.push(job),
                            Ok(barrier) => {
                                pending = Some(barrier);
                                break;
                            }
                            Err(_) => break,
                        }
                    }
                }
                // Lines of this batch that replace one already in the file.
                let mut superseded = 0;
                let mut changes = Vec::with_capacity(jobs.len());
                let mut saved_raw_ids = Vec::new();
                let mut batch_raw_failed = false;
                let mark_raw_incomplete =
                    |ids: &[String],
                     changes: &mut Vec<(Option<Record>, bool)>,
                     j: &Mutex<Journal>| {
                        let failed_set: HashSet<&str> = ids.iter().map(String::as_str).collect();
                        let mut journal = j.lock();
                        journal.error = Some("错误原文保存失败，请检查文件权限与空间".into());
                        for rec in &mut journal.records {
                            if failed_set.contains(rec.id.as_str()) {
                                let r = Arc::make_mut(rec);
                                if let Some(reference) = &mut r.details.raw_error {
                                    reference.incomplete = Some("错误原文保存失败".into());
                                }
                            }
                        }
                        for (changed, _) in changes.iter_mut() {
                            if let Some(r) = changed {
                                if failed_set.contains(r.id.as_str()) {
                                    if let Some(reference) = &mut r.details.raw_error {
                                        reference.incomplete = Some("错误原文保存失败".into());
                                    }
                                }
                            }
                        }
                    };
                for job in jobs {
                    let mut changed = None;
                    let mut notify = false;
                    match job {
                        Job::Append(r) => {
                            let mut r = *r;
                            let raw = r.details.raw.take();
                            if let Some(raw) = &raw {
                                r.details.raw_error = Some(raw.reference(&r.id));
                                // Only the list preview is shortened. Matching and the drawer read the attachment.
                                for value in [
                                    &mut r.details.message,
                                    &mut r.details.upstream_code,
                                    &mut r.details.upstream_reason,
                                    &mut r.details.upstream_type,
                                    &mut r.details.parameter,
                                ]
                                .into_iter()
                                .flatten()
                                {
                                    *value = value.chars().take(512).collect();
                                }
                            }
                            notify = r.reason.notifiable(r.action);
                            let outcome = {
                                let mut journal = j.lock();
                                resolve_cause_id(
                                    &mut r,
                                    &journal.aliases,
                                    journal.records.iter().map(Arc::as_ref),
                                );
                                let merge_window = r.merge_seconds();
                                let mut matched = None;
                                for old in journal.records.iter_mut().rev() {
                                    if old.same(&r)
                                        && r.last_at.saturating_sub(old.first_at) < merge_window
                                    {
                                        matched = Some(old);
                                        break;
                                    }
                                    if old.client_id.is_none_or(|c| c.active().is_some())
                                        && r.last_at.saturating_sub(old.last_at) >= merge_window
                                        && r.last_at.saturating_sub(old.first_at) >= merge_window
                                    {
                                        break;
                                    }
                                }
                                if let Some(old_arc) = matched {
                                    superseded += 1;
                                    let old = Arc::make_mut(old_arc);
                                    old.last_at = r.last_at;
                                    old.count = old.count.saturating_add(1);
                                    old.status = r.status;
                                    old.action = r.action;
                                    old.attempt = r.attempt;
                                    if r.reason == Reason::RequestInterrupted {
                                        old.details.delivery = r.details.delivery;
                                        old.details.last_progress_ms = r.details.last_progress_ms;
                                    }
                                    let snapshot = old.clone();
                                    let target = snapshot.id.clone();
                                    journal.aliases.push_back((r.id, target));
                                    while journal.aliases.len() > 4096 {
                                        journal.aliases.pop_front();
                                    }
                                    Ok(snapshot)
                                } else if raw.is_none() {
                                    let snapshot = r.clone();
                                    journal.push_record(Arc::new(r));
                                    Ok(snapshot)
                                } else {
                                    Err(r)
                                }
                            };
                            match outcome {
                                Ok(snapshot) => {
                                    changed = Some(snapshot);
                                }
                                Err(mut r) => {
                                    let raw_failed = raw.as_ref().is_some_and(|raw| {
                                        raw_writer.save_in_batch(raw, &r.id).is_err()
                                    });
                                    if !raw_failed && raw.is_some() {
                                        saved_raw_ids.push(r.id.clone());
                                    }
                                    if raw_failed {
                                        batch_raw_failed = true;
                                        if !raw_writer.in_transaction() && !saved_raw_ids.is_empty()
                                        {
                                            let rolled_back = std::mem::take(&mut saved_raw_ids);
                                            mark_raw_incomplete(&rolled_back, &mut changes, &j);
                                        }
                                        if let Some(reference) = &mut r.details.raw_error {
                                            reference.incomplete = Some("错误原文保存失败".into());
                                        }
                                    }
                                    let mut journal = j.lock();
                                    if raw_failed {
                                        journal.error =
                                            Some("错误原文保存失败，请检查文件权限与空间".into());
                                    }
                                    changed = Some(r.clone());
                                    journal.push_record(Arc::new(r));
                                }
                            }
                        }
                        #[cfg(any(feature = "desktop", test))]
                        Job::NotificationAccepted(id) => {
                            let mut journal = j.lock();
                            if let Some(r_arc) = journal.records.iter_mut().find(|r| r.id == id) {
                                let r = Arc::make_mut(r_arc);
                                r.notified_at = now();
                                changed = Some(r.clone());
                                superseded += 1;
                            }
                        }
                        Job::Clear(..) | Job::Prune | Job::IdlePrune => (),
                    }
                    changes.push((changed, notify));
                }
                if !saved_raw_ids.is_empty() && raw_writer.commit().is_err() {
                    batch_raw_failed = true;
                    let uncommitted = std::mem::take(&mut saved_raw_ids);
                    mark_raw_incomplete(&uncommitted, &mut changes, &j);
                }
                let (snapshot, evicted_raw_ids, retained_raw_ids) = {
                    let mut journal = j.lock();
                    journal.superseded += superseded;
                    let rewrite = if prune_only {
                        journal.prepare_rewrite_evicted(&path, false)
                    } else if journal.needs_rewrite(&path) {
                        journal.prepare_rewrite_evicted(&path, true)
                    } else {
                        None
                    };
                    let (snapshot, evicted_raw) = match rewrite {
                        Some((s, evicted)) => (Some(s), evicted),
                        None => (None, Vec::new()),
                    };
                    let retained_raw =
                        (!batch_raw_failed && raw_dirty && (snapshot.is_some() || cleanup))
                            .then(|| journal.retained_raw_ids());
                    (snapshot, evicted_raw, retained_raw)
                };
                // A merged or acknowledged row is written again at the end;
                // reading keeps the last line of each id.
                let result = match &snapshot {
                    Some(records) => write_records_stream(&path, records),
                    None if prune_only => Ok(()),
                    None => append_lines(
                        &path,
                        changes.iter().filter_map(|(record, _)| record.as_ref()),
                    ),
                };
                let raw_pruned = if result.is_ok() {
                    if let Some(retained) = &retained_raw_ids {
                        let res = raw_writer.retain(retained);
                        if res.is_ok() {
                            raw_dirty = false;
                        }
                        res
                    } else if !evicted_raw_ids.is_empty() {
                        let res = raw_writer.delete_ids(&evicted_raw_ids);
                        if res.is_err() {
                            raw_dirty = true;
                        }
                        res
                    } else {
                        Ok(())
                    }
                } else {
                    if !saved_raw_ids.is_empty() || !evicted_raw_ids.is_empty() {
                        raw_dirty = true;
                    }
                    Ok(())
                };
                raw_writer.close();
                // The whole file written and the raw errors kept being those of
                // its rows leaves nothing an earlier failure described. A raw
                // error this batch could not save is news, not settled.
                let settled = snapshot.is_some()
                    && result.is_ok()
                    && raw_pruned.is_ok()
                    && !raw_dirty
                    && !batch_raw_failed;
                let error = {
                    let mut journal = j.lock();
                    journal.finish_write(result, raw_pruned);
                    if settled {
                        journal.error = None;
                    }
                    journal.error.clone()
                };
                for (record, notify) in changes {
                    let _ = events_copy.send(Change {
                        record,
                        error: error.clone(),
                        notify,
                    });
                }
            }
        });
        Self {
            sender,
            journal,
            events,
            raw_store,
            file_cursors,
            data: Arc::new(data.to_path_buf()),
            pi_retries: Arc::default(),
        }
    }
    pub fn subscribe(&self) -> broadcast::Receiver<Change> {
        self.events.subscribe()
    }
    pub fn emit(&self, r: Record) {
        self.emit_checked(r);
    }
    /// Queue acceptance, not a durability acknowledgment. Gateway diagnostics
    /// use this receipt only to avoid a second description of the same fault.
    pub(crate) fn emit_checked(&self, mut r: Record) -> bool {
        if !r.visible() {
            return false;
        }
        r.details = r.details.sanitized();
        if self.sender.try_send(Job::Append(Box::new(r))).is_err() {
            let mut j = self.journal.lock();
            j.error = Some("日志队列已满，部分事件未记录".into());
            let _ = self.events.send(Change {
                record: None,
                error: j.error.clone(),
                notify: false,
            });
            return false;
        }
        true
    }
    #[cfg(feature = "desktop")]
    pub fn notification_accepted(&self, id: String) {
        // Failure to persist acknowledgment never blocks gateway delivery.
        let _ = self.sender.try_send(Job::NotificationAccepted(id));
    }
    pub fn seen_statuses(&self, client: ClientId, providers: &[String]) -> Vec<SeenStatus> {
        let j = self.journal.lock();
        seen_statuses(
            j.records.iter().map(|r| &**r),
            client,
            providers,
            now().saturating_sub(RETENTION),
        )
    }
    /// The time from which the journal holds every failed upstream attempt,
    /// what is older having been removed by its age, by clearing the journal
    /// or to make room; those of the rows that reach into `from..=to`; and
    /// what the journal says went wrong with it, if anything. Rows it could
    /// not read and events it could not take are not among them.
    pub fn upstream_failures(
        &self,
        from: u64,
        to: u64,
    ) -> (u64, Vec<UpstreamFailure>, Option<String>) {
        let j = self.journal.lock();
        let since = now()
            .saturating_sub(RETENTION)
            .max(j.cleared.as_ref().map_or(0, |cleared| cleared.at))
            .max(j.full_since());
        (
            since,
            upstream_failures(j.records.iter().map(|r| &**r), from.max(since), to),
            j.error.clone(),
        )
    }
    pub fn query(&self, f: Filter) -> Page {
        let j = self.journal.lock();
        let cutoff = now().saturating_sub(RETENTION);
        let causes = j.circuit_causes(cutoff);
        let mut rows: Vec<_> = j
            .records
            .iter()
            .filter(|r| {
                r.visible()
                    && f.origin.is_none_or(|v| r.origin() == v)
                    && r.last_at >= cutoff
                    && f.from.is_none_or(|t| r.last_at >= t)
                    && f.to.is_none_or(|t| r.first_at <= t)
                    && f.client_id.is_none_or(|v| r.client_id == Some(v))
                    && f.provider_id
                        .as_ref()
                        .is_none_or(|v| r.provider_id.as_ref() == Some(v))
                    && f.level.is_none_or(|v| r.level == v)
                    && f.category.is_none_or(|v| classify(r, &causes) == v)
                    && f.reason.is_none_or(|v| r.reason == v)
                    && f.status_group.is_none_or(|v| v.matches(r.status))
            })
            .collect();
        rows.sort_by_key(|r| std::cmp::Reverse(r.last_at));
        let total = rows.len();
        let page = f.page.unwrap_or(1).max(1).min(total.div_ceil(50).max(1));
        Page {
            items: rows
                .into_iter()
                .skip((page - 1) * 50)
                .take(50)
                .map(|r| ClassifiedRecord {
                    origin: r.origin(),
                    record: (**r).clone(),
                    category: classify(r, &causes),
                })
                .collect(),
            total,
            page,
            error: j.error.clone(),
        }
    }
    fn should_sync_external(&self, source: u8, home: &Path) -> bool {
        let now_inst = std::time::Instant::now();
        let mut journal = self.journal.lock();
        let key = (source, home.to_path_buf());
        if let Some(prev) = journal.sync_times.get(&key) {
            if now_inst.duration_since(*prev) < EXTERNAL_SYNC_THROTTLE {
                return false;
            }
        }
        if journal.sync_times.len() >= 64 && !journal.sync_times.contains_key(&key) {
            journal.sync_times.clear();
        }
        journal.sync_times.insert(key, now_inst);
        true
    }
    pub fn sync_antigravity_logs_throttled(&self, home: &Path) {
        if self.should_sync_external(1, home) {
            self.sync_antigravity_logs(home);
        }
    }
    pub fn sync_claude_logs_throttled(&self, claude_home: &Path) {
        if self.should_sync_external(2, claude_home) {
            self.sync_claude_logs(claude_home);
        }
    }
    pub fn sync_pi_logs_throttled(&self, pi_home: &Path) {
        if self.should_sync_external(3, pi_home) {
            self.sync_pi_logs(pi_home);
        }
    }
    pub fn sync_antigravity_logs(&self, home: &Path) {
        let cutoff = now().saturating_sub(RETENTION);
        let mut cursors = self.file_cursors.lock();
        let mut discovered = Vec::new();
        let cleared = self.journal.lock().cleared.clone();
        let cutoff = cutoff.max(cleared.as_ref().map_or(0, |c| c.at));
        let (transcripts, logs) = antigravity_files(home, cutoff);
        let mut active =
            HashSet::with_capacity(transcripts.len() + logs.iter().map(Vec::len).sum::<usize>());
        for (file_secs, meta, path) in transcripts {
            active.insert(path.clone());
            let conv = path
                .parent()
                .and_then(Path::parent)
                .and_then(Path::parent)
                .and_then(Path::file_name)
                .unwrap_or_default()
                .to_string_lossy();
            scan_new_lines(
                &path,
                &meta,
                (ANTIGRAVITY_BACKLOG, 512 * 1024),
                &mut cursors,
                cleared.as_deref(),
                |line_offset, line| {
                    if let Ok(v) = serde_json::from_slice::<serde_json::Value>(line) {
                        let step_type = v["type"].as_str().unwrap_or("");
                        let raw_err = v["errorMessage"]
                            .as_str()
                            .or_else(|| v["error"]["message"].as_str())
                            .or_else(|| v["error"].as_str())
                            .map(str::trim)
                            .filter(|s| !s.is_empty());
                        let is_err =
                            !matches!(step_type, "GENERIC" | "TOOL_RESPONSE" | "USER_INPUT")
                                && (step_type.eq_ignore_ascii_case("ERROR_MESSAGE")
                                    || raw_err.is_some());
                        if is_err {
                            let step_key = v["step_index"]
                                .as_u64()
                                .map(|n| n.to_string())
                                .unwrap_or_else(|| {
                                    format!("off:{line_offset}:{}", &storage::digest(line)[..12])
                                });
                            let ts = v["created_at"]
                                .as_str()
                                .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
                                .and_then(|dt| u64::try_from(dt.timestamp()).ok())
                                .unwrap_or(file_secs);
                            if ts >= cutoff {
                                let raw = raw_err.unwrap_or("Antigravity step error");
                                let model =
                                    v["model"].as_str().or_else(|| v["response_model"].as_str());
                                let r = Record::antigravity_error(
                                    &format!("transcript:{conv}:{step_key}"),
                                    ts,
                                    model,
                                    raw,
                                );
                                discovered.push(r);
                            }
                        }
                    }
                },
            );
        }
        for (file_secs, meta, path) in logs.into_iter().flatten() {
            active.insert(path.clone());
            let fname = path.file_name().unwrap_or_default().to_string_lossy();
            scan_new_lines(
                &path,
                &meta,
                (ANTIGRAVITY_BACKLOG, 64 * 1024),
                &mut cursors,
                cleared.as_deref(),
                |line_offset, line| {
                    let line_str = String::from_utf8_lossy(line);
                    if let Some((line_ts, body)) = parse_antigravity_log_line(&line_str, file_secs)
                    {
                        if line_ts >= cutoff {
                            let key = format!(
                                "logfile:{fname}:{line_offset}:{}",
                                &storage::digest(body.as_bytes())[..16]
                            );
                            let r = Record::antigravity_error(&key, line_ts, None, body);
                            discovered.push(r);
                        }
                    }
                },
            );
        }
        let roots = [
            home.join(".gemini/antigravity/brain"),
            home.join(".gemini/antigravity-cli/brain"),
            home.join("Library/Logs/Antigravity"),
            home.join(".gemini/antigravity/logs"),
            home.join(".gemini/antigravity-cli/log"),
        ];
        cursors
            .retain(|path, _| !roots.iter().any(|r| path.starts_with(r)) || active.contains(path));
        self.add_external(discovered);
        drop(cursors);
    }
    /// Reads the API errors Claude Code wrote to its session files in the
    /// last week. Only lines marked as an API error are parsed.
    pub fn sync_claude_logs(&self, claude_home: &Path) {
        const MARK: &[u8] = CLAUDE_API_ERROR;
        let cutoff = now().saturating_sub(RETENTION);
        let mut cursors = self.file_cursors.lock();
        let cleared = self.journal.lock().cleared.clone();
        let cutoff = cutoff.max(cleared.as_ref().map_or(0, |c| c.at));
        let projects = claude_home.join("projects");
        let mut sessions = Vec::new();
        session_files(&projects, 0, cutoff, &mut sessions);
        let mut active = HashSet::with_capacity(sessions.len());
        let mut discovered = Vec::new();
        for (_, meta, path) in sessions {
            active.insert(path.clone());
            // The whole week is wanted and a session file can be large, so
            // the first scan reads all of it; later scans read what was added.
            scan_new_lines(
                &path,
                &meta,
                (u64::MAX, 64 * 1024),
                &mut cursors,
                cleared.as_deref(),
                |_, line| {
                    if memchr::memmem::find(line, MARK).is_none() {
                        return;
                    }
                    let record = serde_json::from_slice(line)
                        .ok()
                        .and_then(|line| Record::claude_session_error(&line));
                    discovered.extend(record.filter(|r| r.last_at >= cutoff));
                },
            );
        }
        cursors.retain(|path, _| !path.starts_with(&projects) || active.contains(path));
        self.add_external(discovered);
        drop(cursors);
    }
    /// Reads the errors pi wrote to its session files in the last week: the
    /// answers that ended in one. A failure pi is seen to try again, by the
    /// answer to the try, is told so, whenever that answer is read.
    pub fn sync_pi_logs(&self, pi_home: &Path) {
        const ERROR: &[u8] = br#""stopReason":"error""#;
        const ASSISTANT: &[u8] = br#""role":"assistant""#;
        const OMITTED: [&[u8]; 2] = [br#""type":"context_edit""#, br#""type":"compaction""#];
        let cutoff = now().saturating_sub(RETENTION);
        let mut cursors = self.file_cursors.lock();
        let cleared = self.journal.lock().cleared.clone();
        let cutoff = cutoff.max(cleared.as_ref().map_or(0, |c| c.at));
        let routes = crate::usage::pi_sessions::Routes::load(pi_home, Some(&self.data));
        let sessions = pi_files(pi_home, cutoff);
        let mut retries = self.pi_retries.lock();
        let mut discovered: Vec<Record> = Vec::new();
        let mut retried = Vec::new();
        for (_, meta, path) in &sessions {
            let tracked = retries.entry(path.clone()).or_default();
            scan_new_lines(
                path,
                meta,
                (u64::MAX, 512 * 1024),
                &mut cursors,
                cleared.as_deref(),
                |_, line| {
                    let find = |mark| memchr::memmem::find(line, mark).is_some();
                    let error = find(ERROR);
                    // Only an answer or an entry that leaves one out tells
                    // of a try again, and only after a failure.
                    let wanted = error
                        || (!tracked.is_empty()
                            && (find(ASSISTANT) || OMITTED.iter().any(|m| find(m))));
                    if !wanted {
                        return;
                    }
                    let Ok(v) = serde_json::from_slice::<serde_json::Value>(line) else {
                        return;
                    };
                    if let Some(id) = tracked.read(&v) {
                        // The failure may be read in this scan and kept
                        // already, as the first scan after Vela starts reads
                        // a file again from its start: the row read is not
                        // added then, and the kept one is told.
                        if let Some(record) = discovered.iter_mut().find(|r| r.id == id) {
                            record.retried_by_pi();
                        }
                        retried.push(id);
                    }
                    if let Some(record) = error
                        .then(|| Record::pi_session_error(&v, &routes))
                        .flatten()
                    {
                        tracked.fail(v["id"].as_str().unwrap_or_default(), record.id.clone());
                        if record.last_at >= cutoff {
                            discovered.push(record);
                        }
                    }
                },
            );
        }
        // Files no longer read are forgotten, with where they were read to.
        let active: HashSet<_> = sessions.into_iter().map(|(_, _, path)| path).collect();
        retries.retain(|path, _| {
            let keep = active.contains(path);
            if !keep {
                cursors.remove(path);
            }
            keep
        });
        self.add_external(discovered);
        self.retry_external(&retried);
        drop(retries);
        drop(cursors);
    }
    fn add_external(&self, discovered: Vec<Record>) {
        if discovered.is_empty() {
            return;
        }
        let mut guard = self.journal.lock();
        let before = guard.records.len();
        for record in discovered {
            if guard.known_ids.insert(record.id.clone()) {
                guard.records.push_back(Arc::new(record));
            }
        }
        if guard.records.len() != before {
            guard.dirty = true;
            let _ = self.sender.try_send(Job::Prune);
        }
    }
    /// Tells the rows `ids` of failures pi was seen to try again so.
    fn retry_external(&self, ids: &[String]) {
        if ids.is_empty() {
            return;
        }
        let mut guard = self.journal.lock();
        let mut changed = false;
        for record in guard.records.iter_mut() {
            if ids.contains(&record.id) && record.action != Action::RetryingSame {
                Arc::make_mut(record).retried_by_pi();
                changed = true;
            }
        }
        if changed {
            guard.dirty = true;
            let _ = self.sender.try_send(Job::Prune);
        }
    }
    pub fn detail(&self, id: &str) -> Option<ClassifiedRecord> {
        let journal = self.journal.lock();
        let cutoff = now().saturating_sub(RETENTION);
        let causes = journal.circuit_causes(cutoff);
        let target = journal
            .aliases
            .iter()
            .rev()
            .find(|(alias, _)| alias == id)
            .map(|(_, target)| target.as_str())
            .unwrap_or(id);
        journal
            .records
            .iter()
            .find(|r| r.visible() && r.id == target && r.last_at >= cutoff)
            .map(|r| ClassifiedRecord {
                origin: r.origin(),
                record: (**r).clone(),
                category: classify(r, &causes),
            })
    }
    pub fn raw(&self, id: &str) -> Result<Option<crate::event_raw::View>> {
        let reference = self
            .detail(id)
            .and_then(|record| record.record.details.raw_error);
        reference
            .map(|reference| crate::event_raw::read(&self.raw_store, &reference.id))
            .transpose()
    }
    pub async fn clear(&self, sources: ClearSources) -> Result<()> {
        let (tx, rx) = oneshot::channel();
        self.sender
            .try_send(Job::Clear(Box::new(sources), tx))
            .map_err(|_| AppError::new(code::LOG_BUSY, "日志繁忙，请重试"))?;
        rx.await
            .map_err(|_| AppError::new(code::LOG_WRITE, "日志清空失败"))?
    }
}

#[cfg(test)]
#[path = "events_categories_tests.rs"]
mod categories_tests;

#[cfg(test)]
mod diagnostic_record_tests {
    use super::*;
    #[test]
    fn a_log_line_of_last_december_read_in_january_is_not_of_this_december() {
        use chrono::TimeZone;
        let local = |year, month, day, hour| {
            chrono::Local
                .with_ymd_and_hms(year, month, day, hour, 0, 0)
                .unwrap()
                .timestamp() as u64
        };
        let read =
            |line: &str, modified: u64| parse_antigravity_log_line(line, modified).unwrap().0;
        let line = "E1231 12:00:00.000000 1 fixture.go:1] rpc error: quota exceeded";
        assert_eq!(
            read(line, local(2027, 1, 2, 9)),
            local(2026, 12, 31, 12),
            "the line was written before the file was last"
        );
        // The file may be a moment behind the line, and is no reason to go back.
        assert_eq!(read(line, local(2026, 12, 31, 11)), local(2026, 12, 31, 12));
    }
    #[test]
    fn external_journal_identity_is_readable_but_not_executable() {
        let client: JournalClient = serde_json::from_str(r#""antigravity""#).unwrap();
        assert_eq!(client.active(), None);
        assert_eq!(serde_json::to_string(&client).unwrap(), r#""antigravity""#);
        assert!(serde_json::from_str::<ClientId>(r#""antigravity""#).is_err());
        // The gateway's Antigravity client is a different identity: the app's
        // own log lines never read as traffic of the gateway.
        let gateway: JournalClient = serde_json::from_str(r#""agy""#).unwrap();
        assert_eq!(gateway.active(), Some(ClientId::Agy));
        assert_eq!(serde_json::to_string(&gateway).unwrap(), r#""agy""#);
    }
    #[test]
    fn claude_code_session_identity_never_reads_as_the_gateway_client() {
        let external = JournalClient::External(ExternalClient::ClaudeCode);
        let wire = serde_json::to_string(&external).unwrap();
        assert_eq!(wire, r#""claude_code""#);
        let read: JournalClient = serde_json::from_str(&wire).unwrap();
        assert_eq!(read, external);
        assert_eq!(read.active(), None);
        // The gateway client keeps its own name and stays executable.
        let gateway: JournalClient = serde_json::from_str(r#""claude""#).unwrap();
        assert_eq!(gateway.active(), Some(ClientId::Claude));
        assert!(serde_json::from_str::<ClientId>(&wire).is_err());
    }
    #[test]
    fn claude_session_errors_are_classified_from_structured_fields() {
        let line = |extra: serde_json::Value| {
            let mut line = serde_json::json!({
                "type": "assistant",
                "isApiErrorMessage": true,
                "uuid": "00000000-0000-4000-8000-000000000001",
                "sessionId": "00000000-0000-4000-8000-000000000002",
                "timestamp": "2026-01-01T00:00:00Z",
                "cwd": "/fixture/private/path",
                "message": {"model": "<synthetic>", "content": [{"type": "text", "text": "API Error: fixture"}]},
            });
            line.as_object_mut()
                .unwrap()
                .extend(extra.as_object().unwrap().clone());
            line
        };
        for (extra, reason, status) in [
            (
                serde_json::json!({"error": "rate_limit", "apiErrorStatus": 429}),
                Reason::RateLimit,
                Some(429),
            ),
            (
                serde_json::json!({"error": "authentication_failed", "apiErrorStatus": 401}),
                Reason::Authentication,
                Some(401),
            ),
            (
                serde_json::json!({"error": "server_error", "apiError": "connection_failed"}),
                Reason::Network,
                None,
            ),
            (
                serde_json::json!({"error": "server_error", "apiError": "connection_failed", "streamCutCause": "stream_truncated"}),
                Reason::RequestInterrupted,
                None,
            ),
            (
                serde_json::json!({"error": "server_error", "apiErrorStatus": 529}),
                Reason::Capacity,
                Some(529),
            ),
            (
                serde_json::json!({"error": "billing_error", "apiErrorStatus": 403}),
                Reason::UpstreamService,
                Some(403),
            ),
            (
                serde_json::json!({"error": "server_error", "apiErrorStatus": 500}),
                Reason::UpstreamService,
                Some(500),
            ),
        ] {
            let record = Record::claude_session_error(&line(extra.clone())).unwrap();
            assert_eq!((record.reason, record.status), (reason, status), "{extra}");
            assert_eq!(record.origin(), Origin::ClaudeCode);
            assert_eq!(record.action, Action::Returned);
            assert_eq!(
                record.details.message.as_deref(),
                Some("API Error: fixture")
            );
            assert_eq!(
                record.details.upstream_code.as_deref(),
                extra["error"].as_str()
            );
            // Only the listed fields are kept; the working directory is not.
            assert!(!serde_json::to_string(&record)
                .unwrap()
                .contains("fixture/private"));
            // The same line always yields the same record.
            let again = Record::claude_session_error(&line(extra)).unwrap();
            assert_eq!(again.id, record.id);
        }
        let basis = |extra: serde_json::Value, text: &str| {
            let mut line = line(extra);
            line["message"]["content"][0]["text"] = text.into();
            let record = Record::claude_session_error(&line).unwrap();
            (record.reason, record.details.error_basis)
        };
        let limited = serde_json::json!({"error": "rate_limit", "apiErrorStatus": 429});
        assert_eq!(
            basis(
                limited.clone(),
                "API Error: Request rejected (429) · Service Unavailable"
            ),
            (Reason::Capacity, Some(ErrorBasis::Capacity))
        );
        assert_eq!(
            basis(
                limited.clone(),
                r#"API Error: 429 {"type":"error","error":{"type":"rate_limit_error","message":"This request would exceed your organization's rate limit of 50 requests per minute"}}"#
            ),
            (Reason::RateLimit, Some(ErrorBasis::Rpm))
        );
        assert_eq!(
            basis(limited.clone(), "API Error: fixture"),
            (Reason::RateLimit, Some(ErrorBasis::UnknownRateLimit))
        );
        // A used-up allowance names the API's code apart from the class.
        let mut used_up = limited;
        used_up["apiError"] = "usage_limit_reached".into();
        used_up["apiErrorParams"] = serde_json::json!({
            "plan_limit_line": "You've hit your fixture limit · resets Dec 19, 6am (UTC)"});
        assert_eq!(
            basis(
                used_up.clone(),
                "You've hit your weekly limit · resets 6am (UTC)"
            ),
            (Reason::RateLimit, Some(ErrorBasis::UsageLimit))
        );
        // A code that tells nothing leaves what the class tells.
        used_up["apiError"] = "fixture_code".into();
        assert_eq!(
            basis(used_up, "API Error: fixture"),
            (Reason::RateLimit, Some(ErrorBasis::UnknownRateLimit))
        );
        assert_eq!(
            basis(
                serde_json::json!({"error": "billing_error", "apiErrorStatus": 403}),
                "API Error: fixture"
            ),
            (Reason::UpstreamService, Some(ErrorBasis::Billing))
        );
        assert_eq!(
            basis(
                serde_json::json!({"error": "invalid_request", "apiErrorStatus": 400}),
                r#"API Error: 400 {"type":"error","error":{"type":"invalid_request_error","message":"prompt is too long: 250000 tokens > 200000 maximum"}}"#
            ),
            (Reason::ProtocolError, Some(ErrorBasis::RequestTooLarge))
        );
        // A record stored before classification gains it when read back.
        let mut stored = Record::claude_session_error(&{
            let mut line = line(serde_json::json!({"error": "rate_limit", "apiErrorStatus": 429}));
            line["message"]["content"][0]["text"] =
                "API Error: Request rejected (429) · Service Unavailable".into();
            line
        })
        .unwrap();
        for old in [None, Some(ErrorBasis::UnknownRateLimit)] {
            stored.details.error_basis = old;
            stored.reason = Reason::RateLimit;
            stored.classify_stored();
            assert_eq!(
                (stored.reason, stored.details.error_basis),
                (Reason::Capacity, Some(ErrorBasis::Capacity))
            );
        }
        // So does a used-up allowance stored as a limit of no known kind.
        let mut stored = Record::claude_session_error(&line(serde_json::json!({
            "error": "rate_limit", "apiErrorStatus": 429, "apiError": "usage_limit_reached"})))
        .unwrap();
        stored.details.error_basis = Some(ErrorBasis::UnknownRateLimit);
        stored.classify_stored();
        assert_eq!(stored.details.error_basis, Some(ErrorBasis::UsageLimit));
        let mut ordinary = line(serde_json::json!({}));
        ordinary["isApiErrorMessage"] = false.into();
        assert!(Record::claude_session_error(&ordinary).is_none());
    }
    #[test]
    fn configuration_diagnostics_preserve_actual_codes_and_safe_causes() {
        for code in [code::CONFLICT, code::RESUME_CONFLICT] {
            let error = AppError::new(
                code,
                "受管字段被外部修改 settings.json https://example.invalid/v1 \"model\"",
            );
            let record = Record::configuration_failure(ClientId::Dsh, &error, true).unwrap();
            assert_eq!(record.reason, Reason::ConfigConflict);
            assert_eq!(record.details.local_code.as_deref(), Some(code));
            let message = record.details.message.unwrap();
            assert_eq!(
                message,
                "受管字段被外部修改 settings.json https://example.invalid/v1 \"model\""
            );
        }
        for code in [code::RECOVERY, "GUARDED", "GATEWAY_ACTIVE", "IO"] {
            let error = AppError::new(code, "恢复未完成");
            assert!(Record::configuration_failure(ClientId::Dsh, &error, false).is_none());
            let record = Record::configuration_failure(ClientId::Dsh, &error, true).unwrap();
            assert_eq!(record.reason, Reason::StartupRecovery);
            assert_eq!(record.details.local_code.as_deref(), Some(code));
            assert_eq!(record.details.message.as_deref(), Some("恢复未完成"));
        }
    }
    #[test]
    fn seen_statuses_sum_upstream_errors_of_the_given_providers() {
        let record = |provider: &str, client, status, count, last_at, basis| {
            let mut r = Record::new(
                Some(client),
                Some(provider),
                Some("fixture-model"),
                Reason::RateLimit,
                Action::TryingNext,
                Some(status),
                Some(1),
            );
            r.count = count;
            r.last_at = last_at;
            r.details.error_basis = basis;
            r
        };
        let records = [
            record(
                "00000000-0000-4000-8000-000000000001",
                ClientId::Claude,
                429,
                2,
                100,
                Some(ErrorBasis::Rpm),
            ),
            record(
                "00000000-0000-4000-8000-000000000002",
                ClientId::Claude,
                429,
                3,
                200,
                Some(ErrorBasis::Tpm),
            ),
            record(
                "00000000-0000-4000-8000-000000000002",
                ClientId::Claude,
                429,
                1,
                300,
                None,
            ),
            record(
                "00000000-0000-4000-8000-000000000001",
                ClientId::Claude,
                503,
                9,
                150,
                None,
            ),
            // Another provider, another client, a success and an expired record.
            record(
                "00000000-0000-4000-8000-000000000003",
                ClientId::Claude,
                500,
                7,
                100,
                None,
            ),
            record(
                "00000000-0000-4000-8000-000000000001",
                ClientId::Codex,
                502,
                7,
                100,
                None,
            ),
            record(
                "00000000-0000-4000-8000-000000000001",
                ClientId::Claude,
                200,
                7,
                100,
                None,
            ),
            record(
                "00000000-0000-4000-8000-000000000001",
                ClientId::Claude,
                529,
                7,
                10,
                None,
            ),
        ];
        let providers = [
            "00000000-0000-4000-8000-000000000001".to_owned(),
            "00000000-0000-4000-8000-000000000002".to_owned(),
        ];
        assert_eq!(
            seen_statuses(records.iter(), ClientId::Claude, &providers, 50),
            [
                SeenStatus {
                    status: 503,
                    count: 9,
                    basis: None,
                    last_at: 150
                },
                SeenStatus {
                    status: 429,
                    count: 6,
                    basis: Some(ErrorBasis::Tpm),
                    last_at: 300
                },
            ]
        );
    }
    #[test]
    fn upstream_failures_are_the_attempts_a_provider_failed() {
        const PROVIDER: &str = "00000000-0000-4000-8000-000000000001";
        let record = |reason, status: Option<u16>, first_at, last_at, count| {
            let mut r = Record::new(
                Some(ClientId::Claude),
                Some(PROVIDER),
                Some("fixture-model"),
                reason,
                Action::RetryingSame,
                status,
                Some(1),
            );
            r.first_at = first_at;
            r.last_at = last_at;
            r.count = count;
            r.details.phase = Some(Phase::Response);
            r
        };
        let failure = |kind, first_at, last_at, count| UpstreamFailure {
            client: ClientId::Claude,
            provider: PROVIDER.into(),
            first_at,
            last_at,
            count,
            kind,
        };
        // A wait at admission and what a quota check found repeat a failure.
        let mut waited = record(Reason::RateLimit, Some(429), 150, 150, 4);
        waited.details.phase = Some(Phase::Admission);
        let mut checked = record(Reason::Capacity, Some(429), 150, 150, 4);
        checked.level = Level::Info;
        // The session files of Claude Code name no provider.
        let mut session = record(Reason::RateLimit, Some(429), 150, 150, 4);
        session.client_id = Some(JournalClient::External(ExternalClient::ClaudeCode));
        session.provider_id = None;
        let records = [
            record(Reason::Capacity, Some(429), 100, 380, 9),
            record(Reason::Network, None, 200, 200, 1),
            // A response that began and was then cut short.
            record(Reason::Network, Some(200), 300, 300, 2),
            waited,
            checked,
            session,
            // What a gateway did about a failure is not another failure.
            record(Reason::CircuitOpen, Some(429), 150, 150, 1),
            record(Reason::FailoverExhausted, Some(429), 150, 150, 1),
            record(Reason::RequestInterrupted, Some(200), 150, 150, 1),
            // Before and after the time asked about.
            record(Reason::RateLimit, Some(429), 10, 99, 5),
            record(Reason::UpstreamService, Some(503), 401, 420, 5),
        ];
        assert_eq!(
            upstream_failures(records.iter(), 100, 400),
            [
                failure(FailureKind::Limited, 100, 380, 9),
                failure(FailureKind::Broken, 200, 200, 1),
                failure(FailureKind::Broken, 300, 300, 2),
            ]
        );
        // A row counts where any of its time is asked about.
        assert_eq!(
            upstream_failures(records.iter(), 99, 100),
            [
                failure(FailureKind::Limited, 100, 380, 9),
                failure(FailureKind::Limited, 10, 99, 5)
            ]
        );
    }
    #[test]
    fn a_failure_is_a_limit_wherever_the_provider_said_so() {
        use FailureKind::*;
        for (reason, status, kind) in [
            (Reason::Capacity, Some(429), Limited),
            (Reason::RateLimit, Some(429), Limited),
            // Whatever else a 429 was taken for.
            (Reason::UpstreamService, Some(429), Limited),
            // Told within a stream that began with 200, in a frame of a
            // WebSocket opened with 101, or with no status at all.
            (Reason::RateLimit, Some(200), Limited),
            (Reason::RateLimit, Some(101), Limited),
            (Reason::RateLimit, None, Limited),
            (Reason::Capacity, Some(200), Limited),
            (Reason::Capacity, Some(101), Limited),
            (Reason::Capacity, None, Limited),
            // A shortage answered with an error status of its own is that error.
            (Reason::Capacity, Some(529), Server),
            (Reason::Capacity, Some(503), Server),
            (Reason::Capacity, Some(400), Rejected),
            (Reason::Authentication, Some(401), Rejected),
            (Reason::ModelUnavailable, Some(404), Rejected),
            (Reason::UpstreamService, Some(500), Server),
            (Reason::ProtocolError, Some(502), Server),
            // A response that began and went wrong for another reason, or
            // one that never came.
            (Reason::UpstreamService, Some(200), Broken),
            (Reason::Network, Some(200), Broken),
            (Reason::Network, Some(101), Broken),
            (Reason::Network, None, Broken),
        ] {
            assert_eq!(
                FailureKind::of(reason, status),
                kind,
                "{reason:?} {status:?}"
            );
        }
    }
    #[test]
    fn upstream_failures_come_with_where_the_journal_begins_and_what_it_says_went_wrong() {
        let dir = tempfile::tempdir().unwrap();
        let service = Service::new(dir.path());
        let week = now().saturating_sub(RETENTION);
        let (since, failures, error) = service.upstream_failures(0, u64::MAX);
        assert!((week..=week + 5).contains(&since));
        assert!(failures.is_empty());
        assert_eq!(error, None);
        // Cleared an hour ago, and since then too full to take an event.
        let cleared = now() - 3600;
        {
            let mut journal = service.journal.lock();
            journal.cleared = Some(Arc::new(ClearMark {
                at: cleared,
                files: Default::default(),
            }));
            journal.error = Some("日志队列已满，部分事件未记录".into());
        }
        let (since, _, error) = service.upstream_failures(0, u64::MAX);
        assert_eq!(since, cleared);
        assert_eq!(error.as_deref(), Some("日志队列已满，部分事件未记录"));
    }
    #[test]
    fn distinct_error_codes_statuses_and_actions_do_not_merge() {
        let mut a = Record::new(
            None,
            None,
            Some("fixture-model"),
            Reason::ModelUnavailable,
            Action::TryingNext,
            Some(404),
            Some(1),
        );
        a.details.upstream_code = Some("model_not_found".into());
        a.details.counted_failure = Some(false);
        let mut b = a.clone();
        assert!(a.same(&b));
        b.status = Some(403);
        assert!(!a.same(&b));
        b = a.clone();
        b.details.upstream_code = Some("unsupported_model".into());
        assert!(!a.same(&b));
        b = a.clone();
        b.action = Action::Returned;
        assert!(!a.same(&b));
        b = a.clone();
        b.details.ws_close_code = Some(1013);
        assert!(!a.same(&b));
    }
}
#[cfg(test)]
#[path = "events_durability_tests.rs"]
mod durability_tests;

#[cfg(test)]
mod routing_visibility_tests {
    use super::*;
    use crate::usage::model::{RoutingDecision, RoutingEvidence};

    fn persist(j: &mut Journal, path: &Path, changed: bool) -> Result<()> {
        if let Some(snapshot) = j.prepare_rewrite(path, changed) {
            let written = write_records_stream(path, &snapshot);
            j.finish_write(written.clone(), Ok(()));
            written?;
        }
        Ok(())
    }

    #[test]
    fn loaded_retention_remains_dirty_until_persisted() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("diagnostics.jsonl");
        let keep = Record::new(
            None,
            None,
            None,
            Reason::AccountSync,
            Action::Stopped,
            None,
            None,
        );
        let mut expired = keep.clone();
        expired.id = uuid::Uuid::new_v4().to_string();
        expired.last_at = now() - RETENTION - 1;
        let lines = format!(
            "{}\n{}\n",
            serde_json::to_string(&keep).unwrap(),
            serde_json::to_string(&expired).unwrap()
        );
        std::fs::write(&path, lines).unwrap();
        let mut journal = load(&path);
        assert!(journal.error.is_none());
        assert_eq!(journal.records.len(), 1);
        assert!(journal.needs_write(&path));
        persist(&mut journal, &path, false).unwrap();
        assert!(!journal.needs_write(&path));
        assert!(!load(&path).dirty);
        std::fs::write(&path, "invalid fixture\n").unwrap();
        let mut damaged = load(&path);
        assert!(damaged.error.is_some());
        assert!(damaged.needs_write(&path));
        persist(&mut damaged, &path, false).unwrap();
        assert!(damaged.error.is_some());
        assert!(!damaged.needs_write(&path));
        assert!(std::fs::read(&path).unwrap().is_empty());
    }

    #[test]
    fn unchanged_retention_keeps_file_and_expired_records_are_removed() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("diagnostics.jsonl");
        let mut journal = Journal::default();
        journal.records.push_back(Arc::new(Record::new(
            None,
            None,
            None,
            Reason::AccountSync,
            Action::Stopped,
            None,
            None,
        )));
        persist(&mut journal, &path, true).unwrap();
        let old_time = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1);
        std::fs::File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(old_time)
            .unwrap();
        persist(&mut journal, &path, false).unwrap();
        assert_eq!(
            std::fs::metadata(&path).unwrap().modified().unwrap(),
            old_time
        );
        Arc::make_mut(&mut journal.records[0]).last_at = now() - RETENTION - 1;
        persist(&mut journal, &path, false).unwrap();
        assert!(journal.records.is_empty());
        assert_eq!(std::fs::read(&path).unwrap(), b"");
    }

    /// `count` rows a second apart, the last of them now.
    fn storm(count: usize) -> Vec<Record> {
        let began = now() - count as u64;
        (1..=count as u64)
            .map(|n| {
                let mut record = Record::new(
                    Some(ClientId::Codex),
                    None,
                    None,
                    Reason::ProtocolError,
                    Action::Returned,
                    Some(502),
                    None,
                );
                (record.first_at, record.last_at) = (began + n, began + n);
                record
            })
            .collect()
    }

    #[test]
    fn a_storm_leaves_the_latest_rows_and_the_file_is_not_written_again_for_each() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("diagnostics.jsonl");
        let mut journal = Journal::default();
        let mut rows = storm(MAX_ROWS + ROW_BATCH + 1);
        // The first of all went on until now; the two after it ended together.
        rows[0].last_at = now();
        rows[2].last_at = rows[1].last_at;
        for row in &mut rows {
            row.details.raw_error = Some(
                crate::event_raw::Raw::bytes(b"fixture error", vec![], None).reference(&row.id),
            );
        }
        let ids: Vec<_> = rows.iter().map(|r| r.id.clone()).collect();
        let last = rows.pop().unwrap();
        for row in rows {
            journal.push_record(Arc::new(row));
        }
        journal.aliases = [(&ids[0], "kept"), (&ids[1], "gone")]
            .map(|(id, alias)| (alias.to_owned(), id.clone()))
            .into();
        std::fs::write(&path, "").unwrap();
        // The rows may go a batch over what is kept before they are removed.
        assert!(!journal.needs_rewrite(&path));
        journal.push_record(Arc::new(last));
        assert!(journal.needs_rewrite(&path));
        let (snapshot, evicted) = journal.prepare_rewrite_evicted(&path, true).unwrap();
        let gone = &ids[1..=ROW_BATCH + 1];
        assert_eq!(evicted, gone);
        let kept: Vec<_> = snapshot.records.iter().map(|r| r.id.as_str()).collect();
        assert_eq!(kept.len(), MAX_ROWS);
        assert_eq!(kept[0], ids[0]);
        assert_eq!(kept[1..], ids[ROW_BATCH + 2..]);
        assert!(!journal.known_ids.contains(&ids[1]) && journal.known_ids.contains(&ids[0]));
        assert_eq!(journal.known_ids.len(), MAX_ROWS);
        assert_eq!(journal.aliases, [("kept".to_owned(), ids[0].clone())]);
        // As many as are kept is not too many.
        assert!(!journal.needs_write(&path));
    }

    #[test]
    fn a_journal_with_too_many_rows_is_cut_when_opened_and_tells_from_when_it_is_whole() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("diagnostics.jsonl");
        let raw_store = dir.path().join("diagnostic-errors.sqlite");
        let mut rows = storm(MAX_ROWS + 2);
        for at in [0, 1, 2] {
            let raw = crate::event_raw::Raw::bytes(b"fixture error", vec![], None);
            raw.save(&raw_store, &rows[at].id).unwrap();
            rows[at].details.raw_error = Some(raw.reference(&rows[at].id));
        }
        let snapshot = JournalSnapshot {
            cleared: None,
            records: rows.iter().cloned().map(Arc::new).collect(),
        };
        write_records_stream(&path, &snapshot).unwrap();
        let service = Service::new(dir.path());
        assert_eq!(service.query(Filter::default()).total, MAX_ROWS);
        let (since, _, _) = service.upstream_failures(0, u64::MAX);
        assert_eq!(since, rows[2].last_at + 1);
        // The raw errors leave once the file is written without their rows.
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while crate::event_raw::stored(&raw_store) != 1 && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert_eq!(crate::event_raw::stored(&raw_store), 1);
        assert!(service.raw(&rows[2].id).unwrap().is_some());
        let written = std::fs::read_to_string(&path).unwrap();
        assert_eq!(written.lines().count(), MAX_ROWS);
        assert!(written.contains(&rows[2].id) && !written.contains(&rows[1].id));
    }

    #[test]
    fn routine_routing_is_hidden_on_emit_and_query_but_faults_remain() {
        let dir = tempfile::tempdir().unwrap();
        let service = Service::new(dir.path());
        let mut lines = Vec::new();
        for outcome in [
            RoutingOutcome::OwnerPreserved,
            RoutingOutcome::WindowConsumed,
            RoutingOutcome::BoundaryRegistered,
            RoutingOutcome::Failed,
            RoutingOutcome::OwnershipSaved,
        ] {
            let mut record = Record::new(
                None,
                None,
                None,
                Reason::ThreadRouting,
                Action::Returned,
                Some(200),
                None,
            );
            record.details.routing = Some(RoutingDetails {
                decision: RoutingDecision::BoundaryConsumed,
                evidence: RoutingEvidence::default(),
                outcome,
                attempt_id: None,
                failure: None,
            });
            assert!(!service.emit_checked(record.clone()));
            record.details.routing.as_mut().unwrap().failure =
                Some(crate::gateway::failover::Failure::Transport);
            assert!(record.visible());
            lines.push(serde_json::to_string(&record).unwrap());
        }
        assert_eq!(service.query(Filter::default()).total, 0);
        let path = dir.path().join("faults.jsonl");
        std::fs::write(&path, lines.join("\n")).unwrap();
        let loaded = load(&path);
        assert_eq!(loaded.records.len(), 5);
        assert!(loaded.records.iter().all(|r| r
            .details
            .routing
            .as_ref()
            .unwrap()
            .failure
            .is_some()));
        let service = Service::new(dir.path());
        *service.journal.lock() = loaded;
        assert_eq!(service.query(Filter::default()).total, 5);
        // Query/count also defend against routine records still held in memory.
        let mut routine = (*service.journal.lock().records[0]).clone();
        routine.id = uuid::Uuid::new_v4().to_string();
        routine.details.routing.as_mut().unwrap().failure = None;
        let id = routine.id.clone();
        service.journal.lock().records.push_back(Arc::new(routine));
        assert_eq!(
            service
                .query(Filter {
                    reason: Some(Reason::ThreadRouting),
                    ..Default::default()
                })
                .total,
            5
        );
        assert!(service.detail(&id).is_none());
    }

    #[tokio::test]
    async fn incremental_append_adds_new_lines_and_a_merge_adds_the_changed_row_again() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("diagnostics.jsonl");
        let service = Service::new(dir.path());
        let mut rx = service.subscribe();

        let first = Record::new(
            Some(ClientId::Codex),
            None,
            Some("fixture-model-a"),
            Reason::RateLimit,
            Action::TryingNext,
            Some(429),
            Some(1),
        );
        service.emit(first);
        rx.recv().await.unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap().lines().count(), 1);

        service.journal.lock().error = Some("fixture attachment warning".into());
        // Keep a handle to the old file: append updates it, atomic replacement does not.
        let mut original = std::fs::File::open(&path).unwrap();

        let second = Record::new(
            Some(ClientId::Codex),
            None,
            Some("fixture-model-b"),
            Reason::UpstreamService,
            Action::Returned,
            Some(502),
            Some(1),
        );
        service.emit(second.clone());
        rx.recv().await.unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap().lines().count(), 2);
        let mut appended = String::new();
        std::io::Read::read_to_string(&mut original, &mut appended).unwrap();
        assert_eq!(appended.lines().count(), 2);
        drop(original);
        assert!(service.query(Filter::default()).error.is_some());

        let mut repeated = second;
        repeated.id = uuid::Uuid::new_v4().to_string();
        service.emit(repeated);
        let merged = rx.recv().await.unwrap().record.unwrap();
        assert_eq!(merged.count, 2);
        assert_eq!(std::fs::read_to_string(&path).unwrap().lines().count(), 3);
        let reloaded = load(&path);
        assert!(reloaded.error.is_none());
        assert!(!reloaded.dirty);
        assert_eq!(reloaded.superseded, 1);
        assert_eq!(reloaded.records.len(), 2);
        assert_eq!(reloaded.records[1].id, merged.id);
        assert_eq!(reloaded.records[1].count, 2);
    }

    #[tokio::test]
    async fn cleared_claude_files_are_skipped_until_they_change() {
        use std::io::Write;
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("claude");
        let sessions = home.join("projects/fixture");
        std::fs::create_dir_all(&sessions).unwrap();
        let old = sessions.join("old.jsonl");
        let active = sessions.join("active.jsonl");
        for path in [&old, &active] {
            std::fs::write(path, b"{}\n").unwrap();
            std::fs::File::options()
                .write(true)
                .open(path)
                .unwrap()
                .set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(now() - 60))
                .unwrap();
        }
        let service = Service::new(&dir.path().join("data"));
        service
            .clear(ClearSources {
                claude_home: Some(home.clone()),
                ..Default::default()
            })
            .await
            .unwrap();
        service.sync_claude_logs(&home);
        assert!(service.file_cursors.lock().is_empty());

        let entry = serde_json::json!({
            "uuid":"fixture-after-clear", "sessionId":"fixture-session",
            "timestamp":chrono::Utc::now().to_rfc3339(), "isApiErrorMessage":true,
            "message":{"content":[{"type":"text","text":"API Error: 503 unavailable"}]}
        });
        writeln!(
            std::fs::OpenOptions::new()
                .append(true)
                .open(&active)
                .unwrap(),
            "{entry}"
        )
        .unwrap();
        service.sync_claude_logs(&home);
        assert_eq!(service.file_cursors.lock().len(), 1);
        assert_eq!(service.query(Filter::default()).total, 1);
    }

    #[tokio::test]
    async fn clear_write_failure_preserves_in_memory_records_and_merged_aliases() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("diagnostics.jsonl");
        let service = Service::new(dir.path());
        let mut rx = service.subscribe();

        let base = Record::new(
            Some(ClientId::Codex),
            None,
            Some("fixture-model"),
            Reason::UpstreamService,
            Action::Returned,
            Some(502),
            Some(1),
        );
        let canonical_id = base.id.clone();
        service.emit(base.clone());
        rx.recv().await.unwrap();

        let mut dup = base;
        let alias_id = uuid::Uuid::new_v4().to_string();
        dup.id = alias_id.clone();
        service.emit(dup);
        rx.recv().await.unwrap();
        assert_eq!(service.detail(&alias_id).unwrap().record.id, canonical_id);

        // Replace diagnostics.jsonl with a directory so atomic rename fails during Clear.
        std::fs::remove_file(&path).unwrap();
        std::fs::create_dir(&path).unwrap();
        std::fs::write(path.join("blocker"), b"x").unwrap();

        assert!(service.clear(ClearSources::default()).await.is_err());
        assert_eq!(service.query(Filter::default()).total, 1);
        assert_eq!(service.detail(&alias_id).unwrap().record.id, canonical_id);

        // Restore path and confirm normal clear empties records and aliases.
        std::fs::remove_dir_all(&path).unwrap();
        service.clear(ClearSources::default()).await.unwrap();
        assert_eq!(service.query(Filter::default()).total, 0);
        assert!(service.detail(&alias_id).is_none());
    }

    #[test]
    fn agy_errors_are_read_from_its_own_steps_and_logs_as_antigravity() {
        let dir = tempfile::tempdir().unwrap();
        let service = Service::new(dir.path());
        let cli = dir.path().join(".gemini/antigravity-cli");
        let steps = cli.join("brain/session-1/.system_generated/logs");
        std::fs::create_dir_all(&steps).unwrap();
        // A tool that failed is the session's own business; the model call
        // that failed and the step agy wrote about it are not.
        let lines = [
            r#"{"step_index":3,"type":"GENERIC","status":"ERROR","source":"MODEL","error":"file does not exist"}"#,
            r#"{"step_index":4,"type":"PLANNER_RESPONSE","status":"ERROR","source":"MODEL","model":"fixture-model","error":"stream reading error: unexpected EOF"}"#,
            r#"{"step_index":5,"type":"ERROR_MESSAGE","status":"DONE","source":"SYSTEM","error":"API error (attempt 1): RESOURCE_EXHAUSTED"}"#,
            r#"{"step_index":6,"type":"PLANNER_RESPONSE","status":"DONE","source":"MODEL","model":"fixture-model"}"#,
        ];
        std::fs::write(steps.join("transcript_full.jsonl"), lines.join("\n") + "\n").unwrap();
        std::fs::create_dir_all(cli.join("log")).unwrap();
        let stamp = (chrono::Local::now() - chrono::Duration::minutes(5))
            .format("%m%d %H:%M:%S")
            .to_string();
        std::fs::write(
            cli.join("log/cli-fixture_000000.log"),
            format!(
                "I{stamp}.000000      1 server.go:10] Started\n\
                 E{stamp}.000000      1 errorreport.go:282] error getting token source: not signed in\n\
                 E{stamp}.000000      1 errorreport.go:282] transport error (ResourceExhausted): RESOURCE_EXHAUSTED\n"
            ),
        )
        .unwrap();

        service.sync_antigravity_logs(dir.path());
        let page = service.query(Filter::default());
        let mut found: Vec<_> = page
            .items
            .iter()
            .map(|r| {
                assert_eq!(r.client_id.unwrap().name(), "Antigravity");
                (r.details.upstream_code.clone().unwrap(), r.model.clone())
            })
            .collect();
        found.sort();
        let model = Some("fixture-model".to_string());
        assert_eq!(
            found,
            [
                ("RESOURCE_EXHAUSTED".to_string(), None),
                ("RESOURCE_EXHAUSTED".to_string(), None),
                ("STREAM_INTERRUPTED".to_string(), model),
            ]
        );
        // Read once: the same files give nothing more.
        service.sync_antigravity_logs(dir.path());
        assert_eq!(service.query(Filter::default()).total, 3);
    }

    #[test]
    fn antigravity_log_scan_preserves_unfinished_half_line_and_seeks_tail_over_4mb() {
        use std::io::Write;
        let dir = tempfile::tempdir().unwrap();
        let service = Service::new(dir.path());
        let log_dir = dir
            .path()
            .join(".gemini/antigravity/brain/conv-1/.system_generated/logs");
        std::fs::create_dir_all(&log_dir).unwrap();
        let transcript = log_dir.join("transcript.jsonl");

        // 1) Half-written line should not advance offset or lose the event once completed.
        let part1 = br#"{"step_index":1,"type":"ERROR_MESSAGE","errorMessage":"429 Too Many "#;
        let part2 = b"Requests from upstream\"}\n";
        std::fs::write(&transcript, part1).unwrap();
        service.sync_antigravity_logs(dir.path());
        assert_eq!(service.query(Filter::default()).total, 0);

        let mut f = std::fs::OpenOptions::new()
            .append(true)
            .open(&transcript)
            .unwrap();
        f.write_all(part2).unwrap();
        drop(f);
        service.sync_antigravity_logs(dir.path());
        assert_eq!(service.query(Filter::default()).total, 1);

        // 2) Initial scan of >4MB file seeks to tail (file_len - 4MB) and skips early errors.
        let log_dir2 = dir.path().join(".gemini/antigravity/logs");
        std::fs::create_dir_all(&log_dir2).unwrap();
        let big_log = log_dir2.join("language_server.log");
        let mut big = std::fs::File::create(&big_log).unwrap();
        writeln!(big, "[ERROR] 401 Unauthorized early error").unwrap();
        let filler = vec![b'x'; 1024];
        for _ in 0..(4 * 1024 + 64) {
            big.write_all(&filler).unwrap();
            big.write_all(b"\n").unwrap();
        }
        writeln!(big, "[ERROR] 503 Service Unavailable tail error").unwrap();
        drop(big);

        service.sync_antigravity_logs(dir.path());
        let page = service.query(Filter::default());
        assert_eq!(page.total, 2);
        assert!(page
            .items
            .iter()
            .any(|r| r.reason == Reason::UpstreamService));
        assert!(!page
            .items
            .iter()
            .any(|r| r.reason == Reason::Authentication));
    }

    #[test]
    fn load_journal_retains_antigravity_log_events() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("diagnostics.jsonl");
        let log_record = Record::antigravity_error(
            "transcript:conv-1:1",
            now(),
            Some("gemini-2.5-pro"),
            "429 Too Many Requests for \"gemini-2.5-pro\" at https://example.invalid/v1/models",
        );
        assert!(log_record.details.upstream_type.is_none());
        assert_eq!(
            log_record.details.message.as_deref(),
            Some(
                "429 Too Many Requests for \"gemini-2.5-pro\" at https://example.invalid/v1/models"
            )
        );
        let timeout_record = Record::antigravity_error(
            "transcript:conv-1:3",
            now(),
            Some("gemini-2.5-pro"),
            "Error: stream was interrupted after 5m0s",
        );
        assert_eq!(
            timeout_record.details.upstream_code.as_deref(),
            Some("STREAM_TIMEOUT")
        );
        let interrupted_record = Record::antigravity_error(
            "transcript:conv-1:5",
            now(),
            Some("gemini-2.5-pro"),
            "stream reading error: unexpected EOF",
        );
        assert_eq!(interrupted_record.reason, Reason::RequestInterrupted);
        assert_eq!(
            interrupted_record.details.upstream_code.as_deref(),
            Some("STREAM_INTERRUPTED")
        );
        let content = format!(
            "{}\n{}\n{}\n",
            serde_json::to_string(&log_record).unwrap(),
            serde_json::to_string(&timeout_record).unwrap(),
            serde_json::to_string(&interrupted_record).unwrap()
        );
        std::fs::write(&path, content).unwrap();

        let loaded = load(&path);
        assert!(!loaded.dirty);
        assert_eq!(loaded.records.len(), 3);
        assert_eq!(loaded.records[0].id, log_record.id);
        assert_eq!(loaded.records[1].id, timeout_record.id);
        assert_eq!(loaded.records[2].id, interrupted_record.id);
        assert!(loaded.records[0].details.upstream_type.is_none());
    }
}

#[cfg(test)]
mod external_scan_tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn oversized_partial_lines_are_skipped_until_newline_then_normal_lines_resume() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("session.jsonl");
        let limit = 64 * 1024;
        std::fs::write(&path, vec![b'x'; limit + 1]).unwrap();
        let mut cursors = FileCursors::new();
        let mut lines = Vec::new();
        let mut scan = |cursors: &mut FileCursors| {
            let meta = std::fs::metadata(&path).unwrap();
            scan_new_lines(
                &path,
                &meta,
                (u64::MAX, limit),
                cursors,
                None,
                |offset, line| lines.push((offset, line.to_vec())),
            );
        };
        scan(&mut cursors);
        assert!(cursors[&path].discarding);
        assert_eq!(cursors[&path].offset, (limit + 1) as u64);
        let mut file = std::fs::OpenOptions::new()
            .append(true)
            .open(&path)
            .unwrap();
        file.write_all(b"still oversized").unwrap();
        scan(&mut cursors);
        assert_eq!(
            cursors[&path].offset,
            std::fs::metadata(&path).unwrap().len()
        );
        file.write_all(b"\nnormal\npartial").unwrap();
        scan(&mut cursors);
        assert!(!cursors[&path].discarding);
        file.write_all(b" completed\n").unwrap();
        scan(&mut cursors);
        assert_eq!(
            lines
                .iter()
                .map(|(_, line)| line.as_slice())
                .collect::<Vec<_>>(),
            [b"normal\n".as_slice(), b"partial completed\n"]
        );
        // Truncation and file rotation restart the cursor.
        std::fs::write(&path, b"short\n").unwrap();
        scan_new_lines(
            &path,
            &std::fs::metadata(&path).unwrap(),
            (u64::MAX, limit),
            &mut cursors,
            None,
            |_, line| assert_eq!(line, b"short\n"),
        );
        let replacement = dir.path().join("replacement");
        std::fs::write(&replacement, b"other\n").unwrap();
        // A time of its own: unopened, Windows tells a file of the same
        // length from the one it replaced only by when it was written.
        let written = std::fs::metadata(&path).unwrap().modified().unwrap();
        std::fs::OpenOptions::new()
            .write(true)
            .open(&replacement)
            .unwrap()
            .set_modified(written + std::time::Duration::from_secs(5))
            .unwrap();
        std::fs::rename(replacement, &path).unwrap();
        let mut rotated = Vec::new();
        scan_new_lines(
            &path,
            &std::fs::metadata(&path).unwrap(),
            (u64::MAX, limit),
            &mut cursors,
            None,
            |_, line| rotated.extend_from_slice(line),
        );
        assert_eq!(rotated, b"other\n");
    }
}
