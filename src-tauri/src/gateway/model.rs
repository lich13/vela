use crate::errors::code;
use crate::storage::{self, AppError, Result};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

/// Written and read by the impls below, which keep a key that is not the
/// provider's own out of everything written.
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", remote = "Self")]
pub struct Provider {
    pub id: String,
    pub name: String,
    /// Empty for an account provider, which is reached at its vendor's own
    /// address (`super::account`).
    #[serde(default)]
    pub base_url: String,
    /// Empty for an account provider, which sends the login it is bound to.
    /// With `key_from` it is what that program holds as of the last look, and
    /// empty while it holds none.
    #[serde(default)]
    pub token: String,
    pub queued: bool,
    pub version: String,
    #[serde(default)]
    pub max_concurrency: u32,
    #[serde(default)]
    pub max_rpm: u32,
    #[serde(default)]
    pub allowed_models: Option<Vec<String>>,
    #[serde(default)]
    pub handoff_after_compaction: bool,
    #[serde(default)]
    pub take_new_threads: bool,
    #[serde(default)]
    pub end_on_message_stop: bool,
    #[serde(default)]
    pub filter_count_tokens: bool,
    #[serde(default)]
    pub buffer_complete_response: bool,
    #[serde(default)]
    pub endless_mode: bool,
    /// Endless-mode base wait after a risk-control rejection (a status in `risk_codes`).
    #[serde(default = "default_upstream_retry_seconds")]
    pub upstream_retry_seconds: u64,
    /// Endless-mode wait after any other retried failure.
    #[serde(default = "default_normal_retry_seconds")]
    pub normal_retry_seconds: u64,
    /// Upstream statuses endless mode treats as risk control. `None` uses the
    /// client's defaults; an empty list is a deliberate "none".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub risk_codes: Option<Vec<u16>>,
    /// How strongly the risk-control and rate-limit waits follow the
    /// provider's load, 0–10. `None` is the default; 0 keeps them fixed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retry_intensity: Option<u8>,
    /// Endless-mode wait after a rate limit. `None` follows the risk-control
    /// wait, which covered rate limits before the two were told apart.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit_retry_seconds: Option<u64>,
    /// Seconds an endless provider is sent nothing after it rate-limits a
    /// request. `None` is the default; 0 sends on as before.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit_rest_seconds: Option<u64>,
    /// How the provider stands toward each special endpoint or hosted tool;
    /// one it does not name is `Auto`.
    #[serde(
        default,
        skip_serializing_if = "BTreeMap::is_empty",
        deserialize_with = "abilities"
    )]
    pub abilities: BTreeMap<Ability, AbilityMode>,
    /// What the provider is where it is no address and key of its own: an
    /// account the user signed in to elsewhere. `None` is an ordinary one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<ProviderKind>,
    /// The id of the login in Vela's account list a ChatGPT account provider
    /// sends as; it names nothing else.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account: Option<String>,
    /// The provider takes no ordinary request: it is sent only what it takes
    /// over from the others (`Delegate`).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub special_only: bool,
    /// Its quota is neither asked for nor refreshed.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub quota_off: bool,
    /// The program whose key the provider sends, whichever it holds at the
    /// time. `None` is a key of the provider's own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key_from: Option<KeySource>,
}
impl Serialize for Provider {
    /// A key followed elsewhere is never written: not to `gateway.json`, nor
    /// into a copy for another instance. Nor is what its version says of it:
    /// with another key the provider is saved as it was.
    fn serialize<S: serde::Serializer>(
        &self,
        serializer: S,
    ) -> std::result::Result<S::Ok, S::Error> {
        if self.key_from.is_none() || self.token.is_empty() {
            return Self::serialize(self, serializer);
        }
        let kept = Self {
            token: String::new(),
            version: self.own_version().to_owned(),
            ..self.clone()
        };
        Self::serialize(&kept, serializer)
    }
}
impl<'de> Deserialize<'de> for Provider {
    fn deserialize<D: serde::Deserializer<'de>>(
        deserializer: D,
    ) -> std::result::Result<Self, D::Error> {
        let mut provider = Self::deserialize(deserializer)?;
        if provider.key_from.is_some() {
            provider.token.clear();
        }
        Ok(provider)
    }
}
/// A program on this machine whose own key a provider sends.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KeySource {
    /// DeepSeek Harness: the key of DeepSeek's own API it is set up with.
    Dsh,
}
/// A provider that is an account the user signed in to elsewhere, sent as it
/// stands signed in there and never renewed by Vela (`super::account`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProviderKind {
    /// A ChatGPT login of Vela's account list, for Codex.
    ChatgptAccount,
    /// The DeepSeek account DeepSeek Harness is signed in to, for DSH.
    DeepseekAccount,
}
impl ProviderKind {
    /// The one client whose gateway may have a provider of this kind.
    pub(super) fn client(self) -> super::ClientId {
        match self {
            Self::ChatgptAccount => super::ClientId::Codex,
            Self::DeepseekAccount => super::ClientId::Dsh,
        }
    }
    /// The name a provider of this kind goes by where it is given none.
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::ChatgptAccount => "ChatGPT 账号",
            Self::DeepseekAccount => "DeepSeek 账号",
        }
    }
    /// Whether a provider of this kind serves `ability` at all. Its mode
    /// decides only among these; every other it never serves.
    pub(super) fn serves(self, ability: Ability) -> bool {
        match self {
            Self::ChatgptAccount => matches!(
                ability,
                Ability::AlphaSearch | Ability::HostedSearch | Ability::Images
            ),
            Self::DeepseekAccount => matches!(
                ability,
                Ability::ToolSearch | Ability::ToolFetch | Ability::ToolAsr | Ability::ToolTts
            ),
        }
    }
}
/// A special endpoint or hosted tool a provider may serve beside its
/// conversations. A request that needs one goes only to a provider that may
/// have it (`super::ability`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Ability {
    /// OpenAI's `/v1/alpha/search`.
    AlphaSearch,
    /// A search tool the provider runs itself inside a conversation:
    /// `web_search`, Gemini's `google_search`.
    HostedSearch,
    /// xAI's search of X (`x_search`).
    XSearch,
    /// Image generation and edits (`/v1/images/*`).
    Images,
    /// DeepSeek's tools: search, fetch, OCR, speech to text and text to speech.
    ToolSearch,
    ToolFetch,
    ToolOcr,
    ToolAsr,
    ToolTts,
    /// Uploaded files (`/v1/files`, Gemini's `files`).
    Files,
    /// Embeddings (Gemini's `embedContent`).
    Embeddings,
    /// Gemini's cached contents.
    CachedContents,
}
impl Ability {
    pub const ALL: [Self; 12] = [
        Self::AlphaSearch,
        Self::HostedSearch,
        Self::XSearch,
        Self::Images,
        Self::ToolSearch,
        Self::ToolFetch,
        Self::ToolOcr,
        Self::ToolAsr,
        Self::ToolTts,
        Self::Files,
        Self::Embeddings,
        Self::CachedContents,
    ];
}
/// Whether a provider is taken to serve an ability: as its address and what
/// it answered tell (`Auto`), always (`On`) or never (`Off`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AbilityMode {
    #[default]
    Auto,
    On,
    Off,
}
/// The modes a provider was set to, without those `Auto` already gives.
pub(super) fn ability_modes(
    modes: BTreeMap<Ability, AbilityMode>,
) -> BTreeMap<Ability, AbilityMode> {
    modes
        .into_iter()
        .filter(|(_, mode)| *mode != AbilityMode::Auto)
        .collect()
}
/// A provider's abilities as saved, an ability or a mode a later version
/// added left out, so that its store still opens.
fn abilities<'de, D>(
    deserializer: D,
) -> std::result::Result<BTreeMap<Ability, AbilityMode>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let saved = BTreeMap::<String, serde_json::Value>::deserialize(deserializer)?;
    Ok(saved
        .into_iter()
        .filter_map(|(ability, mode)| {
            Some((
                serde_json::from_value(serde_json::Value::String(ability)).ok()?,
                serde_json::from_value(mode).ok()?,
            ))
        })
        .collect())
}
pub(crate) const DEFAULT_UPSTREAM_RETRY_SECONDS: u64 = 33;
pub(crate) const DEFAULT_NORMAL_RETRY_SECONDS: u64 = 3;
pub(crate) const DEFAULT_RETRY_INTENSITY: u8 = 5;
pub(crate) const DEFAULT_LIMIT_REST_SECONDS: u64 = 8;
const MAX_RETRY_INTENSITY: u8 = 10;
const MAX_RISK_CODES: usize = 16;
fn default_upstream_retry_seconds() -> u64 {
    DEFAULT_UPSTREAM_RETRY_SECONDS
}
fn default_normal_retry_seconds() -> u64 {
    DEFAULT_NORMAL_RETRY_SECONDS
}
impl Provider {
    /// Whether the provider is an address and a key Vela keeps: the only
    /// kind a client's own file can be pointed at. An account has neither,
    /// and a key followed elsewhere is not Vela's to write down.
    pub(super) fn stored(&self) -> bool {
        self.kind.is_none() && self.key_from.is_none()
    }
    /// The version its edits gave the provider. One that follows a key goes by
    /// another with each: its own, then what the key makes of it.
    fn own_version(&self) -> &str {
        match self.key_from {
            Some(_) => self.version.split('+').next().unwrap_or_default(),
            None => &self.version,
        }
    }
    /// It follows a key of another program's, which holds none it can send.
    pub(super) fn keyless(&self) -> bool {
        self.key_from.is_some() && self.token.is_empty()
    }
    /// One of the ordinary queue: it takes part, and not only in what it
    /// takes over from the others.
    pub(super) fn ordinary(&self) -> bool {
        self.queued && !self.special_only
    }
    /// It takes part only in what it takes over from the others.
    pub(super) fn special(&self) -> bool {
        self.queued && self.special_only
    }
    pub(super) fn retry_intensity(&self) -> u8 {
        self.retry_intensity
            .unwrap_or(DEFAULT_RETRY_INTENSITY)
            .min(MAX_RETRY_INTENSITY)
    }
    pub(super) fn limit_retry_seconds(&self) -> u64 {
        self.limit_retry_seconds
            .unwrap_or(self.upstream_retry_seconds)
    }
    pub(super) fn limit_rest_seconds(&self) -> u64 {
        self.limit_rest_seconds
            .unwrap_or(DEFAULT_LIMIT_REST_SECONDS)
    }
}
/// Which of endless mode's three waits a retried failure gets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum RetryClass {
    /// A status on the provider's risk-control list.
    Risk,
    /// A rate limit: a 429, or a refusal classified as one.
    Limit,
    Normal,
}
/// Sorts a failure endless mode retries. A real error status decides alone:
/// on the risk-control list, a 429, or anything else. A refusal inside a
/// successful response is sorted by the code and type it carries. Content the
/// gateway classified as a rate limit counts as one under any status, and so
/// does a quota that comes back with its day, week or month; an overloaded
/// upstream is not a rate limit.
pub(super) fn retry_class(
    codes: &[u16],
    status: Option<u16>,
    details: &crate::events::Details,
) -> RetryClass {
    use crate::events::ErrorBasis;
    let limited = match details.error_basis {
        Some(ErrorBasis::Capacity) => false,
        Some(ErrorBasis::QuotaExhausted) => true,
        _ => super::failure_policy::temporary(details),
    };
    if let Some(status) = status.filter(|status| *status >= 400) {
        return if codes.contains(&status) {
            RetryClass::Risk
        } else if status == 429 || limited {
            RetryClass::Limit
        } else {
            RetryClass::Normal
        };
    }
    let embedded = details
        .upstream_code
        .as_deref()
        .and_then(|code| code.parse::<u16>().ok());
    if embedded.is_some_and(|code| codes.contains(&code)) {
        RetryClass::Risk
    } else if embedded == Some(429)
        || details.upstream_type.as_deref() == Some("rate_limit_error")
        || limited
    {
        RetryClass::Limit
    } else {
        RetryClass::Normal
    }
}
/// Sorted, deduplicated risk-control statuses.
fn risk_codes(mut codes: Vec<u16>) -> Result<Vec<u16>> {
    codes.sort_unstable();
    codes.dedup();
    if codes.len() > MAX_RISK_CODES || codes.iter().any(|code| !(400..=599).contains(code)) {
        return Err(AppError::new(
            code::SETTINGS,
            "风控代码应为 400–599 的状态码，最多 16 个",
        ));
    }
    Ok(codes)
}
/// The requests a provider serves in place of the rest of the queue.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Delegated {
    /// A client's request to compact its conversation.
    Compaction,
    /// Work a client does beside the conversation: approving a command,
    /// naming a thread, summarising, writing memories.
    Auxiliary,
    /// A search of the web that a client's own tool has the provider run.
    /// Not every provider can.
    WebSearch,
    /// A web page that a client's own tool has the provider read. Not every
    /// provider can.
    WebFetch,
}
/// The effort that runs a request a provider takes over without thinking:
/// thinking is turned off where the request's protocol sets it.
pub(super) const EFFORT_NONE: &str = "none";
/// What one provider takes from the others, and the model and reasoning
/// effort it runs it on. Either one set here replaces whatever the client
/// asked for.
#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Delegate {
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub compaction: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub compaction_model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub compaction_effort: Option<String>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub auxiliary: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub auxiliary_model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub auxiliary_effort: Option<String>,
    /// Of the auxiliary requests, Codex's review of a command it is about to
    /// run is left to the others.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub auxiliary_skips_review: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub web_search: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub web_search_model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub web_search_effort: Option<String>,
    /// A page is read by no model, so a fetch has neither of the two.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub web_fetch: bool,
}
impl Delegate {
    /// The model and the reasoning effort this provider runs `kind` on, each
    /// when it names one, if it takes that kind at all.
    pub(super) fn takes(&self, kind: Delegated) -> Option<(Option<&str>, Option<&str>)> {
        const UNNAMED: &Option<String> = &None;
        let (taken, model, effort) = match kind {
            Delegated::Compaction => (
                self.compaction,
                &self.compaction_model,
                &self.compaction_effort,
            ),
            Delegated::Auxiliary => (
                self.auxiliary,
                &self.auxiliary_model,
                &self.auxiliary_effort,
            ),
            Delegated::WebSearch => (
                self.web_search,
                &self.web_search_model,
                &self.web_search_effort,
            ),
            Delegated::WebFetch => (self.web_fetch, UNNAMED, UNNAMED),
        };
        taken.then_some((model.as_deref(), effort.as_deref()))
    }
    /// Refuses to leave a provider that takes no ordinary request with
    /// nothing to take over either: it would be sent nothing at all. A store
    /// already left so is read as it is.
    fn of_use(&self, special_only: bool) -> Result<()> {
        if special_only && !(self.compaction || self.auxiliary || self.web_search || self.web_fetch)
        {
            return Err(AppError::new(
                code::SETTINGS,
                "不处理普通请求时，请至少勾选一项接管请求",
            ));
        }
        Ok(())
    }
}
/// The delegation fields of a provider form, and its abilities. An absent
/// field stays as it is; an empty model or effort clears the one that was set.
#[derive(Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
pub struct DelegateEdit {
    pub take_compaction: Option<bool>,
    pub compaction_model: Option<String>,
    pub compaction_effort: Option<String>,
    pub take_auxiliary: Option<bool>,
    pub auxiliary_model: Option<String>,
    pub auxiliary_effort: Option<String>,
    pub auxiliary_skips_review: Option<bool>,
    pub take_web_search: Option<bool>,
    pub web_search_model: Option<String>,
    pub web_search_effort: Option<String>,
    pub take_web_fetch: Option<bool>,
    /// The provider's abilities, all of them: one left out is `Auto`. Absent
    /// keeps them as they are.
    pub abilities: Option<BTreeMap<Ability, AbilityMode>>,
    /// As `Provider::special_only`.
    pub special_only: Option<bool>,
}
impl DelegateEdit {
    /// The form of a new provider that says nothing of what it takes over:
    /// the provider takes every kind `client` has, each on the model and
    /// effort the request names. DeepSeek Harness's two web tools are asked
    /// of endpoints only DeepSeek is known to have, and a profile that sends
    /// them to the gateway finds them nowhere else: there a provider takes
    /// them only where it is `deepseek`, reached at DeepSeek's own API or
    /// with the DeepSeek account.
    pub(super) fn or_everything(mut self, client: super::ClientId, deepseek: bool) -> Self {
        if self.take_compaction.is_some()
            || self.take_auxiliary.is_some()
            || self.take_web_search.is_some()
            || self.take_web_fetch.is_some()
        {
            return self;
        }
        let able = client != super::ClientId::Dsh || deepseek;
        let takes = |kind| (able && client.delegates(kind)).then_some(true);
        self.take_compaction = takes(Delegated::Compaction);
        self.take_auxiliary = takes(Delegated::Auxiliary);
        self.take_web_search = takes(Delegated::WebSearch);
        self.take_web_fetch = takes(Delegated::WebFetch);
        self
    }
    /// The form asks this provider to take requests of `kind` over.
    pub(super) fn enables(&self, kind: Delegated) -> bool {
        let taken = match kind {
            Delegated::Compaction => self.take_compaction,
            Delegated::Auxiliary => self.take_auxiliary,
            Delegated::WebSearch => self.take_web_search,
            Delegated::WebFetch => self.take_web_fetch,
        };
        taken == Some(true)
    }
    fn applied(self, mut delegate: Delegate) -> Result<Delegate> {
        let model = |value: String| {
            let value = value.trim();
            if value.is_empty() {
                Ok(None)
            } else if model_id(value) {
                Ok(Some(value.to_owned()))
            } else {
                Err(AppError::new(
                    code::MODELS,
                    "指定模型应为 1–256 字节的完整模型 ID，不能包含控制字符或通配符",
                ))
            }
        };
        // An effort is the name the client's API gives a level: `low`, `xhigh`.
        let effort = |value: String| {
            let value = value.trim();
            if value.is_empty() {
                Ok(None)
            } else if value.len() <= 32
                && value
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-')
            {
                Ok(Some(value.to_owned()))
            } else {
                Err(AppError::new(
                    code::SETTINGS,
                    "思考强度应为 1–32 个小写字母、数字、下划线或连字符",
                ))
            }
        };
        if let Some(value) = self.take_compaction {
            delegate.compaction = value;
        }
        if let Some(value) = self.compaction_model {
            delegate.compaction_model = model(value)?;
        }
        if let Some(value) = self.compaction_effort {
            delegate.compaction_effort = effort(value)?;
        }
        if let Some(value) = self.take_auxiliary {
            delegate.auxiliary = value;
        }
        if let Some(value) = self.auxiliary_model {
            delegate.auxiliary_model = model(value)?;
        }
        if let Some(value) = self.auxiliary_effort {
            delegate.auxiliary_effort = effort(value)?;
        }
        if let Some(value) = self.auxiliary_skips_review {
            delegate.auxiliary_skips_review = value;
        }
        if let Some(value) = self.take_web_search {
            delegate.web_search = value;
        }
        if let Some(value) = self.web_search_model {
            delegate.web_search_model = model(value)?;
        }
        if let Some(value) = self.web_search_effort {
            delegate.web_search_effort = effort(value)?;
        }
        if let Some(value) = self.take_web_fetch {
            delegate.web_fetch = value;
        }
        Ok(delegate)
    }
}
/// A complete model ID: no wildcard, nothing a header or a log line chokes on.
fn model_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 256 && !id.chars().any(char::is_control) && !id.contains('*')
}
const MAX_MODEL_MAPPINGS: usize = 512;
/// The Claude model families a mapping can name as `family:<name>` instead of
/// a complete model ID.
pub const MODEL_FAMILIES: [&str; 4] = ["fable", "opus", "sonnet", "haiku"];
const FAMILY_PREFIX: &str = "family:";
/// The family of a model a Claude client asks for: an alias (`opus`,
/// `opusplan`), or a Claude model ID carrying the family word in either naming
/// (`claude-opus-4-1-20250805`, `claude-3-5-sonnet-20241022`), with or without
/// a vendor prefix or a `[1m]` suffix. Anything else has none.
pub fn model_family(model: &str) -> Option<&'static str> {
    let lower = model.trim().to_ascii_lowercase();
    let id = match lower.find('[') {
        Some(at) if lower.ends_with(']') => &lower[..at],
        _ => lower.as_str(),
    };
    if id == "opusplan" {
        return Some("opus");
    }
    if let Some(family) = MODEL_FAMILIES.into_iter().find(|family| *family == id) {
        return Some(family);
    }
    let at = id.match_indices("claude-").map(|(at, _)| at).find(|at| {
        id[..*at]
            .chars()
            .next_back()
            .is_none_or(|before| !before.is_ascii_alphanumeric())
    })?;
    id[at..]
        .split(|c: char| !c.is_ascii_alphanumeric())
        .find_map(|word| MODEL_FAMILIES.into_iter().find(|family| *family == word))
}
/// The upstream model a mapping sends in place of the requested one: the
/// model's own entry first, then its family's.
pub fn mapped_model<'a>(mapping: &'a BTreeMap<String, String>, model: &str) -> Option<&'a str> {
    if mapping.is_empty() {
        return None;
    }
    mapping
        .get(model)
        .or_else(|| mapping.get(&format!("{FAMILY_PREFIX}{}", model_family(model)?)))
        .map(String::as_str)
}
/// A provider's model mapping with its IDs trimmed: a complete model ID or a
/// `family:<name>` key on the requested side, a complete model ID upstream,
/// each requested model once, none mapped to itself.
pub(super) fn model_map(mapping: BTreeMap<String, String>) -> Result<BTreeMap<String, String>> {
    let invalid = || {
        AppError::new(
            code::MODELS,
            "模型映射应为 1–256 字节的完整模型 ID，不能包含控制字符或通配符，且请求模型与上游模型不能相同或重复",
        )
    };
    if mapping.len() > MAX_MODEL_MAPPINGS {
        return Err(AppError::new(code::MODELS, "模型映射最多 512 条"));
    }
    let mut result = BTreeMap::new();
    for (from, to) in mapping {
        let (from, to) = (from.trim(), to.trim());
        if !model_id(from)
            || !model_id(to)
            || from
                .strip_prefix(FAMILY_PREFIX)
                .is_some_and(|family| !MODEL_FAMILIES.contains(&family))
            || from == to
            || result.insert(from.to_owned(), to.to_owned()).is_some()
        {
            return Err(invalid());
        }
    }
    Ok(result)
}
fn retry_intensity(value: u8) -> Result<u8> {
    if value > MAX_RETRY_INTENSITY {
        return Err(AppError::new(code::SETTINGS, "动态强度应为 0–10"));
    }
    Ok(value)
}
// Existing defaults: three retries allow four total upstream attempts.
const DEFAULT_MAX_RETRIES: usize = 3;
const DEFAULT_FAILURE_THRESHOLD: u32 = 4;
const DEFAULT_SUCCESS_THRESHOLD: u32 = 2;
const DEFAULT_COOLDOWN_SECONDS: u64 = 60;
// These phase limits have different meanings even where the values match.
const DEFAULT_FIRST_BYTE_SECONDS: u64 = 300;
const DEFAULT_IDLE_SECONDS: u64 = 300;
const DEFAULT_RETRY_BUDGET_SECONDS: u64 = 300;
const DEFAULT_CONNECT_SECONDS: u64 = 300;
pub(super) const USAGE_TAIL_DEADLINE: std::time::Duration = std::time::Duration::from_millis(1500);

/// A field the saved settings lack takes its default, so that a store whose
/// settings another tool rewrote still loads.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    pub custom_failure_rules: Vec<super::failure_rules::Rule>,
    pub port: u16,
    pub max_retries: usize,
    pub failure_threshold: u32,
    pub transient_failure_threshold: u32,
    pub success_threshold: u32,
    pub cooldown_seconds: u64,
    pub rate_limit_seconds: u64,
    pub hard_failure_cooldown_seconds: u64,
    pub capacity_retry_seconds: u64,
    pub websocket_retry_seconds: u64,
    pub endpoint_probe_seconds: u64,
    pub first_byte_seconds: u64,
    /// How long a dispatched compaction may stay without output.
    pub compaction_seconds: u64,
    pub idle_seconds: u64,
    pub retry_budget_seconds: u64,
    pub connect_seconds: u64,
    pub queue_seconds: u64,
    pub max_waiting: usize,
    /// After a failed connection, probe the provider's model list before the
    /// request is sent again, and hold the request while the network is down.
    pub network_probe: bool,
    /// Failed probes in a row that mean the network is down.
    pub network_probe_attempts: u32,
    /// How long a Claude stream may go without upstream data once the model
    /// has started writing. The other clients keep to `idle_seconds`.
    pub stall_seconds: u64,
    /// How long a started response may go without upstream data while its
    /// endpoint is held for a network outage.
    pub hold_idle_seconds: u64,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            custom_failure_rules: Vec::new(),
            port: super::client::DEFAULT_SHARED_PORT,
            max_retries: DEFAULT_MAX_RETRIES,
            failure_threshold: DEFAULT_FAILURE_THRESHOLD,
            transient_failure_threshold: 6,
            success_threshold: DEFAULT_SUCCESS_THRESHOLD,
            cooldown_seconds: DEFAULT_COOLDOWN_SECONDS,
            rate_limit_seconds: 5,
            hard_failure_cooldown_seconds: 300,
            capacity_retry_seconds: 60,
            websocket_retry_seconds: 300,
            endpoint_probe_seconds: 300,
            first_byte_seconds: DEFAULT_FIRST_BYTE_SECONDS,
            compaction_seconds: 400,
            idle_seconds: DEFAULT_IDLE_SECONDS,
            retry_budget_seconds: DEFAULT_RETRY_BUDGET_SECONDS,
            connect_seconds: DEFAULT_CONNECT_SECONDS,
            queue_seconds: 300,
            max_waiting: 100,
            network_probe: true,
            network_probe_attempts: 3,
            stall_seconds: 300,
            hold_idle_seconds: 60,
        }
    }
}
impl Settings {
    pub fn validate(&self) -> Result<()> {
        super::failure_rules::validate(&self.custom_failure_rules)?;
        if self.port == 0
            || self.max_retries > 15
            || self.failure_threshold == 0
            || !(1..=1000).contains(&self.transient_failure_threshold)
            || self.success_threshold == 0
            || self.max_waiting == 0
            || self.max_waiting > 10000
            || !(10..=86400).contains(&self.endpoint_probe_seconds)
            || !(1..=20).contains(&self.network_probe_attempts)
            || [
                self.cooldown_seconds,
                self.rate_limit_seconds,
                self.hard_failure_cooldown_seconds,
                self.capacity_retry_seconds,
                self.websocket_retry_seconds,
                self.first_byte_seconds,
                self.compaction_seconds,
                self.idle_seconds,
                self.retry_budget_seconds,
                self.connect_seconds,
                self.queue_seconds,
                self.stall_seconds,
                self.hold_idle_seconds,
            ]
            .iter()
            .any(|s| *s == 0 || *s > 86400)
        {
            return Err(AppError::new(code::SETTINGS, "端口、阈值和超时参数无效"));
        }
        Ok(())
    }
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Store {
    pub schema: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub successful_user_agent: Option<Vec<u8>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub successful_codex_identity: Option<super::testing::CodexIdentity>,
    #[serde(default)]
    pub initialized: bool,
    #[serde(default)]
    pub connection: super::codex_api::Connection,
    pub providers: Vec<Provider>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub quota_access_tokens: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub provider_endpoints: BTreeMap<String, Vec<String>>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub grok_connections: BTreeMap<String, super::grok_config::Connection>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub dsh_models: BTreeMap<String, super::dsh::ModelMapping>,
    /// Per provider, the upstream model each requested model is sent as.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub model_maps: BTreeMap<String, BTreeMap<String, String>>,
    /// Per provider, the kinds of request it takes over from the others.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub delegates: BTreeMap<String, Delegate>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub dsh_catalog: Vec<serde_json::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub grok_resume: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub grok_api_model: Option<String>,
    /// Vela publishes the queue's models to the client's own model picker.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub model_catalog: bool,
    /// Codex's picker lists OpenAI's own catalog instead of the queue's models.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub model_catalog_official: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dsh: Option<super::dsh::Snapshot>,
    /// What pi's gateway wrote into pi's own files.
    #[serde(default, skip_serializing_if = "super::pi::Snapshot::is_empty")]
    pub pi: super::pi::Snapshot,
    /// pi's links to other platforms' gateways, and every key they were handed.
    #[serde(default, skip_serializing_if = "super::pi::Links::is_empty")]
    pub pi_links: super::pi::Links,
    /// pi's web search sent through the links, and the model of each provider.
    #[serde(default, skip_serializing_if = "super::pi::WebWish::is_empty")]
    pub pi_web: super::pi::WebWish,
    pub settings: Settings,
    pub mode: String,
    pub selected: Option<String>,
    pub local_token: String,
    /// The keys handed out besides `local_token`, which stays the client's own.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub entry_keys: Vec<EntryKey>,
    #[serde(default)]
    pub resume: Option<Resume>,
    /// The gateway runs for pi alone: it takes nothing of the client's own
    /// over and serves only the keys of pi's links. Kept through a quit, so
    /// that the gateway comes back the same way.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub pi_only: bool,
    /// Claude Code is left signed in to Anthropic wherever the gateway does
    /// not hold it: no provider's address and key are written back.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub official_login: bool,
}
/// A key requests may come in with besides the client's own: it has a name
/// to tell it by, and what comes in with it is counted apart.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EntryKey {
    pub id: String,
    pub name: String,
    pub token: String,
    /// The client whose requests the key carries, where that is another's:
    /// pi's, for the key a link of pi's to this gateway was handed. Such a
    /// key is the link's own, made and taken back with it alone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin: Option<super::ClientId>,
}
/// What the client's own key is called wherever keys are listed.
pub const OWN_KEY_NAME: &str = "本机 Key";
/// What the key a link of pi's is handed is called, with a number after it
/// where the name is taken.
pub const PI_LINK_KEY_NAME: &str = "pi 接入";
fn linked_key() -> AppError {
    AppError::new(
        code::CONFLICT,
        "该 Key 由 pi 接入管理，请在 pi 网关页断开接入",
    )
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Resume {
    pub home: PathBuf,
    pub desired: bool,
    pub pair_hash: String,
}
pub(super) fn new_local_token() -> String {
    format!(
        "gs_{}{}",
        uuid::Uuid::new_v4().simple(),
        uuid::Uuid::new_v4().simple()
    )
}
impl Store {
    pub(super) fn view_skeleton(
        connection: super::codex_api::Connection,
        providers: Vec<Provider>,
        local_token: String,
        settings: Settings,
    ) -> Self {
        Self {
            schema: 2,
            successful_user_agent: None,
            successful_codex_identity: None,
            initialized: false,
            connection,
            providers,
            quota_access_tokens: BTreeMap::new(),
            provider_endpoints: BTreeMap::new(),
            grok_connections: BTreeMap::new(),
            dsh_models: BTreeMap::new(),
            model_maps: BTreeMap::new(),
            delegates: BTreeMap::new(),
            dsh_catalog: vec![],
            grok_resume: None,
            grok_api_model: None,
            model_catalog: false,
            model_catalog_official: false,
            dsh: None,
            pi: Default::default(),
            pi_links: Default::default(),
            pi_web: Default::default(),
            settings,
            mode: "manual".into(),
            selected: None,
            resume: None,
            pi_only: false,
            official_login: false,
            local_token,
            entry_keys: vec![],
        }
    }
}
impl Default for Store {
    fn default() -> Self {
        Self::view_skeleton(
            Default::default(),
            vec![],
            new_local_token(),
            Settings::default(),
        )
    }
}
#[derive(Deserialize, Serialize)]
#[serde(tag = "op", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum Edit {
    /// Made from a link opened on the desktop, never from a request.
    #[cfg_attr(not(feature = "desktop"), allow(dead_code))]
    #[serde(skip)]
    ImportLink {
        base_url: String,
        token: String,
        display_name: String,
        protocol: super::provider_protocol::Protocol,
        /// What the provider takes over from the others.
        delegate: DelegateEdit,
    },
    SaveProvider {
        #[serde(default)]
        end_on_message_stop: Option<bool>,
        #[serde(default)]
        filter_count_tokens: Option<bool>,
        #[serde(default)]
        buffer_complete_response: Option<bool>,
        #[serde(default)]
        endless_mode: Option<bool>,
        #[serde(default)]
        upstream_retry_seconds: Option<u64>,
        #[serde(default)]
        normal_retry_seconds: Option<u64>,
        #[serde(default)]
        risk_codes: Option<Vec<u16>>,
        #[serde(default)]
        retry_intensity: Option<u8>,
        #[serde(default)]
        limit_retry_seconds: Option<u64>,
        #[serde(default)]
        limit_rest_seconds: Option<u64>,
        #[serde(flatten)]
        delegate: DelegateEdit,
        id: Option<String>,
        #[serde(default)]
        base_url: String,
        #[serde(default)]
        token: String,
        #[serde(default)]
        quota_access_token: Option<String>,
        #[serde(default)]
        name: Option<String>,
        /// What a new provider is; one saved keeps what it was made.
        #[serde(default)]
        kind: Option<ProviderKind>,
        /// The login of Vela's account list a ChatGPT account provider is
        /// bound to.
        #[serde(default)]
        account: Option<String>,
        /// As `Provider::quota_off`; absent keeps it.
        #[serde(default)]
        quota_off: Option<bool>,
    },
    SaveGrokProvider {
        #[serde(default)]
        buffer_complete_response: Option<bool>,
        /// Of these a Grok provider may take web searches only.
        #[serde(flatten)]
        delegate: DelegateEdit,
        id: Option<String>,
        base_url: String,
        token: String,
        #[serde(default)]
        quota_access_token: Option<String>,
        #[serde(default)]
        name: Option<String>,
        protocol: super::grok_config::Protocol,
        #[serde(default)]
        quota_off: Option<bool>,
    },
    SaveDshProvider {
        #[serde(default)]
        buffer_complete_response: Option<bool>,
        #[serde(default)]
        endless_mode: Option<bool>,
        #[serde(default)]
        upstream_retry_seconds: Option<u64>,
        #[serde(default)]
        normal_retry_seconds: Option<u64>,
        #[serde(default)]
        risk_codes: Option<Vec<u16>>,
        #[serde(default)]
        retry_intensity: Option<u8>,
        #[serde(default)]
        limit_retry_seconds: Option<u64>,
        #[serde(default)]
        limit_rest_seconds: Option<u64>,
        /// Of what a provider may take over, one of DeepSeek Harness has the
        /// two tools of the web, and runs neither on a model it names.
        #[serde(default)]
        take_web_search: Option<bool>,
        #[serde(default)]
        take_web_fetch: Option<bool>,
        /// As `DelegateEdit::abilities`.
        #[serde(default)]
        abilities: Option<BTreeMap<Ability, AbilityMode>>,
        id: Option<String>,
        #[serde(default)]
        base_url: String,
        #[serde(default)]
        token: String,
        #[serde(default)]
        quota_access_token: Option<String>,
        #[serde(default)]
        name: Option<String>,
        protocol: super::grok_config::Protocol,
        /// As `SaveProvider::kind`.
        #[serde(default)]
        kind: Option<ProviderKind>,
        /// As `Provider::special_only`.
        #[serde(default)]
        special_only: Option<bool>,
        #[serde(default)]
        quota_off: Option<bool>,
    },
    /// A provider of pi's: its connection is kept as Grok's are, its endless
    /// mode as DeepSeek Harness's. pi has no search of its own to take over.
    SavePiProvider {
        #[serde(default)]
        buffer_complete_response: Option<bool>,
        #[serde(default)]
        endless_mode: Option<bool>,
        #[serde(default)]
        upstream_retry_seconds: Option<u64>,
        #[serde(default)]
        normal_retry_seconds: Option<u64>,
        #[serde(default)]
        risk_codes: Option<Vec<u16>>,
        #[serde(default)]
        retry_intensity: Option<u8>,
        #[serde(default)]
        limit_retry_seconds: Option<u64>,
        #[serde(default)]
        limit_rest_seconds: Option<u64>,
        /// Absent keeps how the key is sent; null goes back to the
        /// protocol's way. Only a Messages provider keeps one.
        #[serde(
            default,
            deserialize_with = "present",
            skip_serializing_if = "Option::is_none"
        )]
        messages_auth: Option<Option<super::provider_protocol::MessagesAuth>>,
        /// Never for a provider of Gemini's protocol.
        #[serde(default)]
        take_new_threads: Option<bool>,
        /// As `DelegateEdit::abilities`.
        #[serde(default)]
        abilities: Option<BTreeMap<Ability, AbilityMode>>,
        id: Option<String>,
        base_url: String,
        token: String,
        #[serde(default)]
        quota_access_token: Option<String>,
        #[serde(default)]
        name: Option<String>,
        protocol: super::grok_config::Protocol,
        #[serde(default)]
        quota_off: Option<bool>,
    },
    /// Writes the default model of pi's settings, or with none takes it out.
    /// The model is one of the node `provider`'s; `vela` where none is named.
    SetPiDefault {
        model: Option<String>,
        #[serde(default)]
        provider: Option<String>,
    },
    /// Writes pi's nodes, and `web-search.json`, again after they were
    /// changed outside: `nodes` those the user confirmed, `models` the
    /// revision of `models.json` as the view read it, and `web` that of
    /// `web-search.json` where the user confirmed it too. Without `nodes`,
    /// as from a page before them, every one changed outside is.
    RewritePiNode {
        #[serde(default)]
        nodes: Option<Vec<String>>,
        #[serde(default)]
        models: Option<String>,
        #[serde(default)]
        web: Option<String>,
    },
    /// Sends pi's web search through the gateways pi is linked to, each
    /// provider with the model chosen, or with `enabled` off puts back what
    /// was there.
    SetPiWeb {
        enabled: bool,
        #[serde(default)]
        models: BTreeMap<super::pi::web::Backend, String>,
    },
    DuplicateProvider {
        id: String,
    },
    /// Made by this app's Rust from what another instance handed over, never
    /// from a request.
    #[serde(skip)]
    ImportCopy {
        copy: Box<ProviderCopy>,
    },
    /// Made by this app's Rust from what pi's import took in, never from a
    /// request: each copy is added last, as a provider of its own.
    #[serde(skip)]
    ImportCopies {
        copies: Vec<ProviderCopy>,
    },
    DshModelsProvider {
        id: String,
        mapping: super::dsh::ModelMapping,
    },
    ModelMapProvider {
        id: String,
        mapping: BTreeMap<String, String>,
    },
    RenameProvider {
        id: String,
        name: String,
    },
    EndpointsProvider {
        id: String,
        base_urls: Vec<String>,
    },
    SwapEndpoint {
        id: String,
        base_url: String,
    },
    DeleteProvider {
        id: String,
    },
    QueueProvider {
        id: String,
        queued: bool,
    },
    ConcurrencyProvider {
        id: String,
        max_concurrency: u32,
    },
    RpmProvider {
        id: String,
        max_rpm: u32,
    },
    ModelsProvider {
        id: String,
        allowed_models: Option<Vec<String>>,
    },
    PolicyProvider {
        id: String,
        allowed_models: Option<Vec<String>>,
        #[serde(default)]
        handoff_after_compaction: Option<bool>,
        #[serde(default)]
        take_new_threads: Option<bool>,
    },
    TakeoverProvider {
        id: String,
        #[serde(default)]
        handoff_after_compaction: Option<bool>,
        #[serde(default)]
        take_new_threads: Option<bool>,
    },
    Reorder {
        ids: Vec<String>,
    },
    Select {
        id: String,
    },
    Mode {
        mode: String,
    },
    UpsertFailureRule {
        rule: super::failure_rules::Rule,
    },
    DeleteFailureRule {
        id: String,
    },
    /// Hands out a key under a name, or renames the one that has the id.
    SaveEntryKey {
        #[serde(default)]
        id: Option<String>,
        name: String,
    },
    DeleteEntryKey {
        id: String,
    },
    Settings {
        settings: Settings,
    },
    Reset {
        id: String,
    },
    Connection {
        mode: String,
    },
    ModelCatalog {
        enabled: bool,
    },
    ModelCatalogSource {
        official: bool,
    },
    /// As `Store::official_login`. Claude's gateway alone has it.
    OfficialLogin {
        enabled: bool,
    },
    Import,
}
impl Edit {
    /// The form of a new provider that says only how it is reached and,
    /// maybe, its name: everything else is as a form that leaves it out.
    pub(super) fn new_provider(
        base_url: String,
        token: String,
        name: Option<String>,
        delegate: DelegateEdit,
    ) -> Self {
        Self::SaveProvider {
            delegate,
            end_on_message_stop: None,
            filter_count_tokens: None,
            buffer_complete_response: None,
            endless_mode: None,
            upstream_retry_seconds: None,
            normal_retry_seconds: None,
            risk_codes: None,
            retry_intensity: None,
            limit_retry_seconds: None,
            limit_rest_seconds: None,
            id: None,
            base_url,
            token,
            quota_access_token: None,
            name,
            kind: None,
            account: None,
            quota_off: None,
        }
    }
}
/// A field that was given, as null or as a value; with `default`, one left
/// out is `None`.
fn present<'de, D, T>(deserializer: D) -> std::result::Result<Option<Option<T>>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    Option::<T>::deserialize(deserializer).map(Some)
}
pub fn name(value: &str) -> Result<String> {
    let value = value.trim();
    if value.is_empty() || value.chars().count() > 120 || value.chars().any(char::is_control) {
        Err(AppError::new(code::NAME, "名称应为 1–120 个可见字符"))
    } else {
        Ok(value.to_owned())
    }
}
/// A provider with everything kept beside it, as a copy of it is made here
/// or handed to another instance. It holds the provider's tokens, so it goes
/// from one Rust to the other and is never shown.
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderCopy {
    pub(super) provider: Provider,
    #[serde(default)]
    pub(super) quota_access_token: Option<String>,
    #[serde(default)]
    pub(super) endpoints: Option<Vec<String>>,
    #[serde(default)]
    pub(super) grok_connection: Option<super::grok_config::Connection>,
    #[serde(default)]
    pub(super) dsh_models: Option<super::dsh::ModelMapping>,
    #[serde(default)]
    pub(super) model_map: Option<BTreeMap<String, String>>,
    #[serde(default)]
    pub(super) delegate: Option<Delegate>,
}
impl ProviderCopy {
    /// Holds the copy's address to this instance's `port`, as the instance
    /// it came from held it to its own. An account provider has none: it
    /// comes with nothing it does not keep.
    fn held_to(&mut self, port: u16) -> Result<()> {
        if self.provider.kind.is_some() {
            self.provider.base_url.clear();
            self.provider.token.clear();
            self.provider.key_from = None;
            self.quota_access_token = None;
            self.endpoints = None;
            return Ok(());
        }
        self.provider.base_url = base_url(&self.provider.base_url, port)?.into();
        let endpoints = self.endpoints.iter().flatten().map(String::as_str);
        held_to_deepseek(&self.provider, endpoints)
    }
    /// Whether the copy may be one of `client`'s: an account is only of the
    /// client it is for.
    pub(super) fn of_client(&self, client: super::ClientId) -> bool {
        let kind = self.provider.kind;
        kind.is_none_or(|kind| kind.client() == client)
    }
    /// As `Delegate::of_use`, for one that comes from elsewhere.
    fn of_use(&self) -> Result<()> {
        let delegate = self.delegate.clone().unwrap_or_default();
        delegate.of_use(self.provider.special_only)
    }
    /// A provider found outside Vela, in pi's own `models.json` or in CC
    /// Switch, as pi's gateway takes it in.
    pub(super) fn external(
        name: String,
        base_url: String,
        token: String,
        connection: super::grok_config::Connection,
        allowed_models: Option<Vec<String>>,
    ) -> Self {
        Self {
            provider: Provider {
                id: String::new(),
                name,
                base_url,
                token,
                queued: true,
                version: String::new(),
                max_concurrency: 0,
                max_rpm: 0,
                allowed_models,
                handoff_after_compaction: false,
                take_new_threads: false,
                end_on_message_stop: false,
                filter_count_tokens: false,
                buffer_complete_response: false,
                endless_mode: false,
                upstream_retry_seconds: DEFAULT_UPSTREAM_RETRY_SECONDS,
                normal_retry_seconds: DEFAULT_NORMAL_RETRY_SECONDS,
                risk_codes: None,
                retry_intensity: None,
                limit_retry_seconds: None,
                limit_rest_seconds: None,
                abilities: BTreeMap::new(),
                kind: None,
                account: None,
                special_only: false,
                quota_off: false,
                key_from: None,
            },
            quota_access_token: None,
            endpoints: None,
            grok_connection: Some(connection),
            dsh_models: None,
            model_map: None,
            delegate: None,
        }
    }
    /// A provider made of DeepSeek's own `key` for `client`, set as
    /// `deepseek::defaults` has it, but that with `ordinary` it takes the
    /// client's ordinary requests too. One of DeepSeek Harness serves each of
    /// its models as the model of that name.
    pub(super) fn deepseek(
        client: super::ClientId,
        name: String,
        key: &super::deepseek::Key,
        ordinary: bool,
    ) -> Result<Self> {
        let defaults = super::deepseek::defaults(client)
            .ok_or_else(|| AppError::new(code::PROVIDER, "该客户端不支持添加 DeepSeek 官方 Key"))?;
        let models = defaults.models.iter().map(|model| (*model).to_owned());
        let (token, key_from) = match key {
            super::deepseek::Key::Typed(key) => (key.clone(), None),
            super::deepseek::Key::Dsh => (String::new(), Some(KeySource::Dsh)),
        };
        let mut copy = Self::external(
            name,
            defaults.base_url.to_owned(),
            token,
            defaults.connection,
            Some(models.collect()),
        );
        copy.provider.key_from = key_from;
        copy.provider.queued = defaults.queued;
        copy.provider.special_only = defaults.special_only && !ordinary;
        copy.provider.max_concurrency = defaults.max_concurrency;
        copy.provider.max_rpm = defaults.max_rpm;
        copy.delegate = Some(defaults.delegate);
        copy.dsh_models = (client == super::ClientId::Dsh).then(super::deepseek::own_models);
        Ok(copy)
    }
}
/// Refuses `provider`, where it follows DSH's key, any of `endpoints` that is
/// not DeepSeek's own API: the key goes nowhere else.
fn held_to_deepseek<'a>(
    provider: &'a Provider,
    endpoints: impl Iterator<Item = &'a str>,
) -> Result<()> {
    let mut all = std::iter::once(provider.base_url.as_str()).chain(endpoints);
    if provider.key_from.is_some() && !all.all(super::deepseek::own_origin) {
        return Err(AppError::new(code::ENDPOINT, super::account::FOLLOWED_AWAY));
    }
    Ok(())
}
/// Whether a provider on `connection` is sent its key as a bearer token
/// where its protocol, Messages, would send `x-api-key`. Every other
/// protocol has one way of its own, and so does a provider with none.
pub(super) fn sends_bearer(connection: Option<&super::provider_protocol::Connection>) -> bool {
    use super::provider_protocol::{MessagesAuth, Protocol};
    connection.is_some_and(|c| {
        c.protocol == Protocol::Messages && c.messages_auth == Some(MessagesAuth::Bearer)
    })
}
impl Store {
    /// Whether ordinary requests may go to `provider` as the mode stands:
    /// one of the ordinary queue, or in manual mode the one chosen. One that
    /// only takes requests over is neither.
    pub(super) fn routes_to(&self, provider: &Provider) -> bool {
        if self.mode == "auto" {
            provider.ordinary()
        } else {
            self.selected.as_deref() == Some(provider.id.as_str()) && !provider.special_only
        }
    }
    /// The ordinary queue, in its order.
    pub(super) fn queue(&self) -> Vec<&Provider> {
        self.providers.iter().filter(|p| p.ordinary()).collect()
    }
    /// Whether `provider` is sent anything as the mode stands: ordinary
    /// requests, or those it takes over. One that only takes requests over
    /// does so in either mode.
    pub(super) fn serves(&self, provider: &Provider) -> bool {
        provider.special() || self.routes_to(provider)
    }
    /// The providers a request may be handed to as the mode stands, in the
    /// order they are asked: those that only take requests over, then those
    /// ordinary requests go to, each in list order.
    pub(super) fn takers(&self) -> Vec<&Provider> {
        self.providers
            .iter()
            .filter(|p| p.special())
            .chain(self.providers.iter().filter(|p| self.routes_to(p)))
            .collect()
    }
    /// The provider chosen in place of one that can be chosen no more: the
    /// first that takes ordinary requests, if any does.
    fn choice(&self) -> Option<String> {
        self.providers
            .iter()
            .find(|p| !p.special_only)
            .map(|p| p.id.clone())
    }
    /// The providers requests may go to as the mode stands, in queue order.
    pub(super) fn in_use(&self) -> Vec<&Provider> {
        self.providers
            .iter()
            .filter(|p| self.routes_to(p))
            .collect()
    }
    /// The connection the provider `id` of `client`'s keeps, `client`'s own
    /// protocol where it has saved none; none where `client`'s providers keep
    /// none.
    pub(super) fn connection(
        &self,
        client: super::ClientId,
        id: &str,
    ) -> Option<super::provider_protocol::Connection> {
        let saved = || self.grok_connections.get(id).cloned();
        client.keeps_connections().then(|| {
            saved().unwrap_or_else(|| super::provider_protocol::Connection {
                protocol: client.default_protocol(),
                ..Default::default()
            })
        })
    }
    /// Whether any provider follows DSH's key.
    pub(super) fn follows(&self) -> bool {
        self.providers.iter().any(|p| p.key_from.is_some())
    }
    /// The key a provider that follows DSH's sends while DSH holds `key`, and
    /// the version it goes by then: nowhere but here is a followed key given
    /// to a provider, and to none that would send it anywhere but to DeepSeek
    /// itself. The version is another for another key and the same for the
    /// same one, also once Vela starts again: whatever is known of the
    /// provider is known of it with that key.
    fn keyed<'a>(&self, provider: &Provider, key: Option<&'a str>) -> (&'a str, String) {
        let endpoints = self.provider_endpoints.get(&provider.id);
        let endpoints = endpoints.into_iter().flatten().map(String::as_str);
        let version = provider.own_version();
        match key.filter(|_| held_to_deepseek(provider, endpoints).is_ok()) {
            Some(key) => {
                let digest = storage::digest(format!("{}\n{key}", provider.id).as_bytes());
                (key, format!("{version}+{}", &digest[..16]))
            }
            None => ("", version.to_owned()),
        }
    }
    /// Whether a provider that follows DSH's key goes by another than `key`.
    pub(super) fn behind(&self, key: Option<&str>) -> bool {
        let mut following = self.providers.iter().filter(|p| p.key_from.is_some());
        following.any(|p| {
            let (key, version) = self.keyed(p, key);
            p.token != key || p.version != version
        })
    }
    /// Has each provider that follows DSH's key go by `key`, the one DSH holds.
    pub(super) fn follow(&mut self, key: Option<&str>) {
        for index in 0..self.providers.len() {
            if self.providers[index].key_from.is_some() {
                let (key, version) = self.keyed(&self.providers[index], key);
                let provider = &mut self.providers[index];
                provider.token = key.to_owned();
                provider.version = version;
            }
        }
    }
    /// The provider `id` as it is copied, and where it stands in the list.
    pub(super) fn provider_copy(&self, id: &str) -> Result<(usize, ProviderCopy)> {
        let index = self
            .providers
            .iter()
            .position(|p| p.id == id)
            .ok_or_else(|| AppError::new(code::PROVIDER, "供应商不存在"))?;
        let copy = ProviderCopy {
            provider: self.providers[index].clone(),
            quota_access_token: self.quota_access_tokens.get(id).cloned(),
            endpoints: self.provider_endpoints.get(id).cloned(),
            grok_connection: self.grok_connections.get(id).cloned(),
            dsh_models: self.dsh_models.get(id).cloned(),
            model_map: self.model_maps.get(id).cloned(),
            delegate: self.delegates.get(id).cloned(),
        };
        Ok((index, copy))
    }

    /// Whether a provider here already reaches `base` with `token` over
    /// `protocol`; one that keeps no protocol of its own matches any, and one
    /// whose key is another program's is reached with nothing of Vela's. Given
    /// `connection`, only one that sends just its headers, and its key the
    /// way it does, counts.
    pub(super) fn holds(
        &self,
        base: &str,
        token: &str,
        protocol: super::provider_protocol::Protocol,
        connection: Option<&super::provider_protocol::Connection>,
    ) -> bool {
        let Ok(url) = base_url(base, self.settings.port) else {
            return false;
        };
        self.providers.iter().any(|p| {
            let held = self.grok_connections.get(&p.id);
            p.stored()
                && p.token == token
                && held.is_none_or(|c| c.protocol == protocol)
                && connection.is_none_or(|wanted| {
                    held.map_or(wanted.headers.is_empty(), |c| c.headers == wanted.headers)
                        && sends_bearer(held) == sends_bearer(Some(wanted))
                })
                && base_url(&p.base_url, self.settings.port).is_ok_and(|u| {
                    u.as_str().trim_end_matches('/') == url.as_str().trim_end_matches('/')
                })
        })
    }

    /// Adds a copy at `index` as a provider of its own: a new id and version.
    fn add_copy(&mut self, copy: ProviderCopy, index: usize) {
        let mut provider = copy.provider;
        provider.id = uuid::Uuid::new_v4().to_string();
        provider.version = uuid::Uuid::new_v4().to_string();
        let id = &provider.id;
        if let Some(token) = copy.quota_access_token {
            self.quota_access_tokens.insert(id.clone(), token);
        }
        if let Some(urls) = copy.endpoints {
            self.provider_endpoints.insert(id.clone(), urls);
        }
        if let Some(connection) = copy.grok_connection {
            self.grok_connections.insert(id.clone(), connection);
        }
        if let Some(mapping) = copy.dsh_models {
            self.dsh_models.insert(id.clone(), mapping);
        }
        if let Some(mapping) = copy.model_map {
            self.model_maps.insert(id.clone(), mapping);
        }
        if let Some(delegate) = copy.delegate {
            self.delegates.insert(id.clone(), delegate);
        }
        self.providers.insert(index, provider);
    }
}
fn copy_name(original: &str) -> String {
    suffixed_name(original, " (copy)")
}
/// A name with `suffix` after it, the original shortened to stay within the
/// name limit.
pub(super) fn suffixed_name(original: &str, suffix: &str) -> String {
    let keep = 120usize.saturating_sub(suffix.chars().count());
    let base: String = original.chars().take(keep).collect();
    format!("{}{suffix}", base.trim_end())
}
pub(super) fn is_local_ip(ip: std::net::IpAddr) -> bool {
    let ip = match ip {
        std::net::IpAddr::V6(v6) => v6.to_ipv4_mapped().map_or(ip, std::net::IpAddr::V4),
        _ => ip,
    };
    ip.is_loopback() || ip.is_unspecified()
}
pub fn base_url(value: &str, port: u16) -> Result<url::Url> {
    let mut u = url::Url::parse(value.trim())
        .map_err(|_| AppError::new(code::URL, "请输入完整的 HTTP 或 HTTPS base_url"))?;
    if !["http", "https"].contains(&u.scheme())
        || u.host_str().is_none()
        || !u.username().is_empty()
        || u.password().is_some()
        || u.query().is_some()
        || u.fragment().is_some()
    {
        return Err(AppError::new(
            code::URL,
            "base_url 只接受不含认证、查询参数及片段的 HTTP(S) 地址",
        ));
    }
    let host = u.host_str().unwrap_or_default().trim_matches(['[', ']']);
    if (host.eq_ignore_ascii_case("localhost")
        || host.parse::<std::net::IpAddr>().is_ok_and(is_local_ip))
        && u.port_or_known_default() == Some(port)
    {
        return Err(AppError::new(code::LOOP, "上游不能指向本网关"));
    }
    normalize_api_path(&mut u);
    Ok(u)
}
pub(super) fn normalize_api_path(url: &mut url::Url) {
    let mut path = url.path().trim_end_matches('/').to_owned();
    for endpoint in [
        "/responses/compact",
        "/chat/completions",
        "/alpha/search",
        "/responses",
        "/messages",
        "/completions",
        "/embeddings",
        "/models",
    ] {
        if let Some(base) = path.strip_suffix(endpoint) {
            path = base.to_owned();
            break;
        }
    }
    let versioned = path.split('/').any(|segment| {
        segment
            .strip_prefix('v')
            .is_some_and(|version| version.as_bytes().first().is_some_and(u8::is_ascii_digit))
    });
    if !versioned {
        path.push_str("/v1");
    }
    url.set_path(&path);
}
fn quota_site(base: &str) -> String {
    base.trim_end_matches('/')
        .trim_end_matches("/v1")
        .to_owned()
}
impl Store {
    pub fn load(path: &Path) -> Result<(Self, String)> {
        let raw = storage::read_optional(path)?;
        let invalid = || AppError::new(code::STORE, "网关存储无法读取，请保留原文件");
        let mut store = match &raw {
            Some(raw) => {
                // Where the text stops being JSON, not what stands there: the
                // parser's own words may repeat a token.
                let mut value: serde_json::Value = serde_json::from_slice(raw).map_err(|e| {
                    AppError::new(
                        code::STORE,
                        &format!(
                            "网关存储无法读取，请保留原文件（第 {} 行第 {} 列）",
                            e.line(),
                            e.column()
                        ),
                    )
                })?;
                // A provider once kept for web searches alone now takes them
                // over, on the model and effort the request names.
                let searching: Vec<String> = value
                    .get_mut("providers")
                    .and_then(serde_json::Value::as_array_mut)
                    .into_iter()
                    .flatten()
                    .filter_map(serde_json::Value::as_object_mut)
                    .filter_map(|provider| {
                        let kept = provider.remove("searchOnly")?.as_bool()?;
                        let id = provider.get("id")?.as_str()?;
                        kept.then(|| id.to_owned())
                    })
                    .collect();
                let mut store: Self = serde_json::from_value(value).map_err(|_| invalid())?;
                for id in searching {
                    store.delegates.entry(id).or_default().web_search = true;
                }
                store
            }
            None => Self::default(),
        };
        if store.schema != 2 {
            return Err(AppError::new(code::STORE, "网关存储版本不受支持"));
        }
        store.settings.validate()?;
        // An account provider has neither a key of its own nor addresses.
        let addressed = |id: &String| {
            store
                .providers
                .iter()
                .any(|p| &p.id == id && p.kind.is_none())
        };
        store
            .quota_access_tokens
            .retain(|id, token| !token.is_empty() && addressed(id));
        store.provider_endpoints.retain(|id, _| addressed(id));
        store
            .grok_connections
            .retain(|id, _| store.providers.iter().any(|p| &p.id == id));
        store
            .dsh_models
            .retain(|id, _| store.providers.iter().any(|p| &p.id == id));
        store
            .model_maps
            .retain(|id, _| store.providers.iter().any(|p| &p.id == id));
        store
            .delegates
            .retain(|id, _| store.providers.iter().any(|p| &p.id == id));
        for p in &store.providers {
            if let Some(values) = store.provider_endpoints.get_mut(&p.id) {
                *values = endpoint_urls(&p.base_url, values, store.settings.port)?;
            }
        }
        Ok((store, storage::revision(raw.as_deref())))
    }
    pub fn persist(&self, path: &Path, expected: &str) -> Result<String> {
        let raw = serde_json::to_vec_pretty(self)
            .map_err(|_| AppError::new(code::STORE, "无法保存网关设置"))?;
        storage::atomic_write(path, &raw, Some(expected))?;
        Ok(storage::digest(&raw))
    }
    pub fn provider_mut(&mut self, id: &str) -> Result<&mut Provider> {
        self.providers
            .iter_mut()
            .find(|p| p.id == id)
            .ok_or_else(|| AppError::new(code::PROVIDER, "供应商不存在"))
    }
    /// The provider `id`, which has an address of its own: none of an
    /// account's.
    fn addressed(&mut self, id: &str) -> Result<&mut Provider> {
        let provider = self.provider_mut(id)?;
        if provider.kind.is_some() {
            return Err(AppError::new(
                code::ENDPOINT,
                "账号型供应商使用官方地址，不能添加端点",
            ));
        }
        Ok(provider)
    }
    fn entry_key_mut(&mut self, id: &str) -> Result<&mut EntryKey> {
        let key = self
            .entry_keys
            .iter_mut()
            .find(|key| key.id == id)
            .ok_or_else(|| AppError::new(code::MISSING, "Key 不存在，请刷新后重试"))?;
        // A link's key changes with the link alone.
        if key.origin.is_some() {
            return Err(linked_key());
        }
        Ok(key)
    }
    /// Hands out a key of `client`'s gateway for a link of `origin`'s: a new
    /// id each time, so that what held the last one is not let in again with it.
    pub(super) fn issue_linked_key(
        &mut self,
        client: super::ClientId,
        origin: super::ClientId,
    ) -> EntryKey {
        let taken =
            |name: &str| name == OWN_KEY_NAME || self.entry_keys.iter().any(|key| key.name == name);
        let name = std::iter::once(PI_LINK_KEY_NAME.to_owned())
            .chain((2..).map(|n| format!("{PI_LINK_KEY_NAME} {n}")))
            .find(|name| !taken(name))
            .expect("an untaken name");
        let key = EntryKey {
            id: format!("pi-link-{}-{}", client.wire_name(), uuid::Uuid::new_v4()),
            name,
            token: new_local_token(),
            origin: Some(origin),
        };
        self.entry_keys.push(key.clone());
        key
    }
    /// Takes back the keys of `origin`'s links that `keep` does not name;
    /// whether any was.
    pub(super) fn revoke_linked_keys(&mut self, origin: super::ClientId, keep: &[String]) -> bool {
        let before = self.entry_keys.len();
        self.entry_keys
            .retain(|key| key.origin != Some(origin) || keep.contains(&key.id));
        self.entry_keys.len() != before
    }
    /// Records the wire protocol of a Grok, DSH or pi provider that was just
    /// saved, and how a Messages one is sent its key: `messages_auth` absent
    /// keeps that as it is. `existing` is `None` for a new provider, which is
    /// the last one. Answers the provider's id.
    fn save_connection(
        &mut self,
        existing: Option<String>,
        replacing_token: bool,
        protocol: super::grok_config::Protocol,
        messages_auth: Option<Option<super::provider_protocol::MessagesAuth>>,
    ) -> Result<String> {
        let id = existing
            .or_else(|| self.providers.last().map(|p| p.id.clone()))
            .ok_or_else(|| AppError::new(code::PROVIDER, "供应商不存在"))?;
        let connection = self.grok_connections.entry(id.clone()).or_default();
        let mut connection_changed = false;
        if replacing_token {
            // An explicitly edited credential replaces imported auth
            // headers too; otherwise the old secret wins at dispatch.
            connection_changed |= connection.headers.remove("authorization").is_some();
            connection_changed |= connection.headers.remove("x-api-key").is_some();
        }
        if connection.protocol != protocol {
            connection.protocol = protocol;
            connection_changed = true;
        }
        // Only a Messages provider has a way of sending its key to keep.
        let messages_auth = (protocol == super::grok_config::Protocol::Messages)
            .then(|| messages_auth.unwrap_or(connection.messages_auth))
            .flatten();
        if connection.messages_auth != messages_auth {
            connection.messages_auth = messages_auth;
            connection_changed = true;
        }
        if connection_changed {
            self.provider_mut(&id)?.version = uuid::Uuid::new_v4().to_string();
        }
        Ok(id)
    }
    pub fn edit(&mut self, edit: Edit, running: bool) -> Result<()> {
        if let Edit::SaveGrokProvider {
            protocol: super::provider_protocol::Protocol::GeminiNative,
            ..
        } = &edit
        {
            return Err(AppError::new(
                code::PROVIDER,
                "Grok Build 不支持 Gemini Native",
            ));
        }
        if let Edit::SaveDshProvider { protocol, .. } = &edit {
            if *protocol != super::grok_config::Protocol::ChatCompletions {
                return Err(AppError::new(code::PROVIDER, "DSH 仅支持 Chat Completions"));
            }
        }
        match edit {
            Edit::DshModelsProvider { id, mut mapping } => {
                mapping.validate()?;
                let provider = self.provider_mut(&id)?;
                provider.allowed_models = Some(mapping.allowed());
                provider.version = uuid::Uuid::new_v4().to_string();
                self.dsh_models.insert(id, mapping);
            }
            Edit::ModelMapProvider { id, mapping } => {
                self.provider_mut(&id)?;
                let mapping = model_map(mapping)?;
                // Routing still judges the requested model, so the provider's
                // version and its conversations' affinity stay as they are.
                if mapping.is_empty() {
                    self.model_maps.remove(&id);
                } else {
                    self.model_maps.insert(id, mapping);
                }
            }
            Edit::SaveGrokProvider {
                buffer_complete_response,
                delegate,
                id,
                base_url,
                token,
                quota_access_token,
                name,
                protocol,
                quota_off,
            } => {
                let existing = id.clone();
                let replacing_token = !token.is_empty();
                self.edit(
                    Edit::SaveProvider {
                        delegate,
                        end_on_message_stop: None,
                        filter_count_tokens: None,
                        buffer_complete_response,
                        endless_mode: None,
                        upstream_retry_seconds: None,
                        normal_retry_seconds: None,
                        risk_codes: None,
                        retry_intensity: None,
                        limit_retry_seconds: None,
                        limit_rest_seconds: None,
                        id,
                        base_url,
                        token,
                        quota_access_token,
                        name,
                        kind: None,
                        account: None,
                        quota_off,
                    },
                    running,
                )?;
                self.save_connection(existing, replacing_token, protocol, None)?;
            }
            Edit::SaveDshProvider {
                buffer_complete_response,
                endless_mode,
                upstream_retry_seconds,
                normal_retry_seconds,
                risk_codes,
                retry_intensity,
                limit_retry_seconds,
                limit_rest_seconds,
                take_web_search,
                take_web_fetch,
                abilities,
                id,
                base_url,
                token,
                quota_access_token,
                name,
                protocol,
                kind,
                special_only,
                quota_off,
            } => {
                let existing = id.clone();
                let replacing_token = !token.is_empty();
                self.edit(
                    Edit::SaveProvider {
                        delegate: DelegateEdit {
                            take_web_search,
                            take_web_fetch,
                            abilities,
                            special_only,
                            ..Default::default()
                        },
                        end_on_message_stop: None,
                        filter_count_tokens: None,
                        buffer_complete_response,
                        endless_mode,
                        upstream_retry_seconds,
                        normal_retry_seconds,
                        risk_codes,
                        retry_intensity,
                        limit_retry_seconds,
                        limit_rest_seconds,
                        id,
                        base_url,
                        token,
                        quota_access_token,
                        name,
                        kind,
                        account: None,
                        quota_off,
                    },
                    running,
                )?;
                let new = existing.is_none();
                let id = self.save_connection(existing, replacing_token, protocol, None)?;
                // A new provider at DeepSeek's own API serves each of
                // DeepSeek Harness's models as the model of that name: it
                // has them. One saved before keeps the mapping it was given.
                let provider = self.provider_mut(&id)?;
                if new && provider.kind.is_none() && super::deepseek::official(&provider.base_url) {
                    let mapping = super::deepseek::own_models();
                    provider.allowed_models = Some(mapping.allowed());
                    self.dsh_models.insert(id, mapping);
                }
            }
            Edit::SavePiProvider {
                buffer_complete_response,
                endless_mode,
                upstream_retry_seconds,
                normal_retry_seconds,
                risk_codes,
                retry_intensity,
                limit_retry_seconds,
                limit_rest_seconds,
                messages_auth,
                take_new_threads,
                abilities,
                id,
                base_url,
                token,
                quota_access_token,
                name,
                protocol,
                quota_off,
            } => {
                let existing = id.clone();
                let replacing_token = !token.is_empty();
                self.edit(
                    Edit::SaveProvider {
                        delegate: DelegateEdit {
                            abilities,
                            ..Default::default()
                        },
                        end_on_message_stop: None,
                        filter_count_tokens: None,
                        buffer_complete_response,
                        endless_mode,
                        upstream_retry_seconds,
                        normal_retry_seconds,
                        risk_codes,
                        retry_intensity,
                        limit_retry_seconds,
                        limit_rest_seconds,
                        id,
                        base_url,
                        token,
                        quota_access_token,
                        name,
                        kind: None,
                        account: None,
                        quota_off,
                    },
                    running,
                )?;
                let id =
                    self.save_connection(existing, replacing_token, protocol, messages_auth)?;
                let provider = self.provider_mut(&id)?;
                // A Gemini request carries no conversation to tell a new
                // thread by.
                if protocol == super::grok_config::Protocol::GeminiNative {
                    provider.take_new_threads = false;
                } else if let Some(value) = take_new_threads {
                    provider.take_new_threads = value;
                }
            }
            // Written into pi's own files by the gateway, never into the store alone.
            Edit::SetPiDefault { .. } | Edit::RewritePiNode { .. } | Edit::SetPiWeb { .. } => {
                return Err(crate::rpc::unsupported());
            }
            Edit::DuplicateProvider { id } => {
                let (index, mut copy) = self.provider_copy(&id)?;
                // Next to the original, the name says which of the two is the copy.
                copy.provider.name = copy_name(&copy.provider.name);
                self.add_copy(copy, index + 1);
            }
            Edit::ImportCopy { mut copy } => {
                // On another instance the copy keeps the name it had.
                // The other instance held it to its own port.
                copy.held_to(self.settings.port)?;
                copy.of_use()?;
                self.add_copy(*copy, self.providers.len());
            }
            Edit::ImportCopies { copies } => {
                let first = self.providers.len();
                for mut copy in copies {
                    copy.held_to(self.settings.port)?;
                    copy.of_use()?;
                    self.add_copy(copy, self.providers.len());
                }
                // As a provider added by hand, the first one is chosen when
                // none was: the first that takes ordinary requests.
                if self.selected.is_none() {
                    self.selected = self.providers[first..]
                        .iter()
                        .find(|p| !p.special_only)
                        .map(|p| p.id.clone());
                }
            }
            Edit::ImportLink {
                base_url: raw,
                token,
                display_name,
                protocol,
                delegate,
            } => {
                base_url(&raw, self.settings.port)?;
                if self.holds(&raw, &token, protocol, None) {
                    return Err(AppError::new(code::DUPLICATE, "该供应商已存在"));
                }
                let selected = self.selected.clone();
                self.edit(
                    Edit::new_provider(raw.clone(), token, Some(display_name), delegate),
                    running,
                )?;
                if let Some(p) = self.providers.last_mut() {
                    p.base_url = raw;
                    self.grok_connections.insert(
                        p.id.clone(),
                        super::provider_protocol::Connection {
                            protocol,
                            ..Default::default()
                        },
                    );
                }
                self.selected = selected;
            }
            Edit::SaveProvider {
                end_on_message_stop,
                filter_count_tokens,
                buffer_complete_response,
                endless_mode,
                upstream_retry_seconds,
                normal_retry_seconds,
                risk_codes: codes,
                retry_intensity: intensity,
                limit_retry_seconds,
                limit_rest_seconds,
                delegate,
                id,
                base_url: raw,
                token,
                quota_access_token,
                name: display_name,
                kind,
                account,
                quota_off,
            } => {
                // A saved provider stays what it was made, and a form that
                // names no login keeps the one it is bound to.
                let (kind, saved_account) = match &id {
                    Some(id) => {
                        let p = self.provider_mut(id)?;
                        if kind.is_some_and(|kind| Some(kind) != p.kind) {
                            return Err(AppError::new(code::PROVIDER, "供应商类型创建后不能修改"));
                        }
                        (p.kind, p.account.clone())
                    }
                    None => (kind, None),
                };
                let account = bound_account(kind, account.or(saved_account))?;
                // An account provider keeps no address or key of its own.
                let (raw, token, quota_access_token) = match kind {
                    Some(_) => (String::new(), String::new(), Some(String::new())),
                    None => (raw, token, quota_access_token),
                };
                let u = match kind {
                    Some(_) => None,
                    None => Some(base_url(&raw, self.settings.port)?),
                };
                let codes = codes.map(risk_codes).transpose()?;
                let intensity = intensity.map(retry_intensity).transpose()?;
                let mut delegate = delegate;
                let abilities = delegate.abilities.take().map(ability_modes);
                let special_only = delegate.special_only.take();
                let delegate = delegate.applied(
                    id.as_ref()
                        .and_then(|id| self.delegates.get(id).cloned())
                        .unwrap_or_default(),
                )?;
                delegate.of_use(match (special_only, &id) {
                    (Some(value), _) => value,
                    (None, Some(id)) => self.provider_mut(id)?.special_only,
                    (None, None) => false,
                })?;
                if quota_access_token.as_ref().is_some_and(|value| {
                    value.len() > 16384
                        || value.chars().any(char::is_control)
                        || (!value.is_empty() && value.trim() != value)
                }) {
                    return Err(AppError::new(code::TOKEN, "账号访问令牌格式无效"));
                }
                let existing_id = id.clone();
                if let (Some(id), Some(u)) = (&id, &u) {
                    let mut provider = self.provider_mut(id)?.clone();
                    if provider.key_from.is_some() && !token.is_empty() {
                        return Err(AppError::new(
                            code::TOKEN,
                            "该供应商使用 DeepSeek Harness 的 Key，不能填写 Token；要用自己的 Key，请另外添加供应商",
                        ));
                    }
                    let old = std::mem::replace(&mut provider.base_url, u.as_str().into());
                    held_to_deepseek(&provider, std::iter::empty())?;
                    if quota_site(&old) != quota_site(u.as_str()) {
                        self.quota_access_tokens.remove(id);
                    }
                }
                if token.contains(['\r', '\n']) {
                    return Err(AppError::new(code::TOKEN, "Token 不得包含换行"));
                }
                let label = if let Some(value) = display_name
                    .as_deref()
                    .filter(|value| !value.trim().is_empty())
                {
                    name(value)?
                } else {
                    match (&u, kind) {
                        (_, Some(kind)) => kind.label().to_owned(),
                        (Some(u), None) => u.host_str().unwrap_or("Provider").to_owned(),
                        (None, None) => "Provider".to_owned(),
                    }
                };
                let base_url = u
                    .as_ref()
                    .map(|u| u.as_str().trim_end_matches('/').to_owned())
                    .unwrap_or_default();
                if let Some(id) = id {
                    let p = self.provider_mut(&id)?;
                    // The login an account provider sends as is its credential.
                    let credentials_changed = p.base_url != base_url
                        || (!token.is_empty() && p.token != token)
                        || p.account != account;
                    if let Some(value) = end_on_message_stop {
                        p.end_on_message_stop = value;
                    }
                    if let Some(value) = filter_count_tokens {
                        p.filter_count_tokens = value;
                    }
                    if let Some(value) = buffer_complete_response {
                        p.buffer_complete_response = value;
                    }
                    if let Some(value) = endless_mode {
                        p.endless_mode = value;
                    }
                    if let Some(value) = upstream_retry_seconds {
                        p.upstream_retry_seconds = value;
                    }
                    if let Some(value) = normal_retry_seconds {
                        p.normal_retry_seconds = value;
                    }
                    if codes.is_some() {
                        p.risk_codes = codes;
                    }
                    if intensity.is_some() {
                        p.retry_intensity = intensity;
                    }
                    if limit_retry_seconds.is_some() {
                        p.limit_retry_seconds = limit_retry_seconds;
                    }
                    if limit_rest_seconds.is_some() {
                        p.limit_rest_seconds = limit_rest_seconds;
                    }
                    // What it was learned not to serve is forgotten with the
                    // modes it was set to (`ability::Learned`), not with its
                    // version: its conversations stay where they are.
                    if let Some(abilities) = abilities {
                        p.abilities = abilities;
                    }
                    if let Some(value) = special_only {
                        p.special_only = value;
                    }
                    if let Some(value) = quota_off {
                        p.quota_off = value;
                    }
                    p.base_url = base_url;
                    if !token.is_empty() {
                        p.token = token;
                    }
                    p.account = account;
                    if display_name.is_some() {
                        p.name = label;
                    }
                    if credentials_changed {
                        p.version = uuid::Uuid::new_v4().to_string();
                    }
                    // The chosen provider takes ordinary requests: one that
                    // takes them no more leaves the choice to the next.
                    if p.special_only && self.selected.as_deref() == Some(id.as_str()) {
                        self.selected = self.choice();
                    }
                } else {
                    if kind.is_none() && token.trim().is_empty() {
                        return Err(AppError::new(code::TOKEN, "请输入供应商 Token"));
                    }
                    let id = uuid::Uuid::new_v4().to_string();
                    self.providers.push(Provider {
                        id: id.clone(),
                        name: label,
                        base_url,
                        token,
                        queued: true,
                        version: uuid::Uuid::new_v4().to_string(),
                        max_concurrency: 0,
                        max_rpm: 0,
                        allowed_models: None,
                        handoff_after_compaction: false,
                        take_new_threads: false,
                        end_on_message_stop: end_on_message_stop.unwrap_or(false),
                        filter_count_tokens: filter_count_tokens.unwrap_or(false),
                        buffer_complete_response: buffer_complete_response.unwrap_or(false),
                        endless_mode: endless_mode.unwrap_or(false),
                        upstream_retry_seconds: upstream_retry_seconds
                            .unwrap_or(DEFAULT_UPSTREAM_RETRY_SECONDS),
                        normal_retry_seconds: normal_retry_seconds
                            .unwrap_or(DEFAULT_NORMAL_RETRY_SECONDS),
                        risk_codes: codes,
                        retry_intensity: intensity,
                        limit_retry_seconds,
                        limit_rest_seconds,
                        abilities: abilities.unwrap_or_default(),
                        kind,
                        account,
                        special_only: special_only.unwrap_or(false),
                        quota_off: quota_off.unwrap_or(false),
                        key_from: None,
                    });
                    if self.selected.is_none() && special_only != Some(true) {
                        self.selected = Some(id);
                    }
                }
                let id = existing_id.unwrap_or_else(|| self.providers.last().unwrap().id.clone());
                if let Some(value) = quota_access_token {
                    if value.is_empty() {
                        self.quota_access_tokens.remove(&id);
                    } else {
                        self.quota_access_tokens.insert(id.clone(), value);
                    }
                }
                if delegate == Delegate::default() {
                    self.delegates.remove(&id);
                } else {
                    self.delegates.insert(id, delegate);
                }
            }
            Edit::RenameProvider { id, name: value } => {
                self.provider_mut(&id)?.name = name(&value)?
            }
            Edit::EndpointsProvider { id, base_urls } => {
                let port = self.settings.port;
                let provider = self.addressed(&id)?;
                let values = endpoint_urls(&provider.base_url, &base_urls, port)?;
                held_to_deepseek(provider, values.iter().map(String::as_str))?;
                if values.is_empty() {
                    self.provider_endpoints.remove(&id);
                } else {
                    self.provider_endpoints.insert(id, values);
                }
            }
            Edit::SwapEndpoint {
                id,
                base_url: selected,
            } => {
                let primary = self.addressed(&id)?.base_url.clone();
                let mut values = self
                    .provider_endpoints
                    .get(&id)
                    .cloned()
                    .unwrap_or_default();
                let index = values
                    .iter()
                    .position(|url| url == &selected)
                    .ok_or_else(|| AppError::new(code::ENDPOINT, "辅助端点已变化，请刷新后重试"))?;
                values[index] = primary;
                if quota_site(&values[index]) != quota_site(&selected) {
                    self.quota_access_tokens.remove(&id);
                }
                // Swapping roles does not change credentials or the endpoint set.
                // Keep the provider version so existing conversations retain affinity.
                self.provider_mut(&id)?.base_url = selected;
                self.provider_endpoints.insert(id, values);
            }
            Edit::DeleteProvider { id } => {
                self.quota_access_tokens.remove(&id);
                self.grok_connections.remove(&id);
                self.providers.retain(|p| p.id != id);
                self.dsh_models.remove(&id);
                self.model_maps.remove(&id);
                self.delegates.remove(&id);
                self.provider_endpoints.remove(&id);
                if self.selected.as_deref() == Some(&id) {
                    self.selected = self.choice();
                }
            }
            Edit::QueueProvider { id, queued } => self.provider_mut(&id)?.queued = queued,
            Edit::ConcurrencyProvider {
                id,
                max_concurrency,
            } => {
                if max_concurrency > 100000 {
                    return Err(AppError::new(
                        code::CONCURRENCY,
                        "并发上限应为 0–100000，0 表示不限",
                    ));
                }
                self.provider_mut(&id)?.max_concurrency = max_concurrency;
            }
            Edit::RpmProvider { id, max_rpm } => {
                if max_rpm > 100000 {
                    return Err(AppError::new(
                        code::RPM,
                        "RPM 上限应为 0–100000，0 表示不限",
                    ));
                }
                self.provider_mut(&id)?.max_rpm = max_rpm;
            }
            Edit::ModelsProvider { id, allowed_models } => {
                let allowed = allowed_models
                    .map(|models| {
                        let mut result = Vec::new();
                        for model in models {
                            let model = model.trim();
                            if model.is_empty()
                                || model.len() > 256
                                || model.chars().any(char::is_control)
                                || model.contains('*')
                            {
                                return Err(AppError::new(
                                    code::MODELS,
                                    "模型 ID 应为 1–256 字节，不能包含控制字符或通配符",
                                ));
                            }
                            if !result.iter().any(|m| m == model) {
                                result.push(model.to_owned());
                            }
                        }
                        if result.is_empty() || result.len() > 4096 {
                            return Err(AppError::new(code::MODELS, "白名单应包含 1–4096 个模型"));
                        }
                        Ok(result)
                    })
                    .transpose()?;
                self.provider_mut(&id)?.allowed_models = allowed;
            }
            Edit::PolicyProvider {
                id,
                allowed_models,
                handoff_after_compaction,
                take_new_threads,
            } => {
                self.edit(
                    Edit::ModelsProvider {
                        id: id.clone(),
                        allowed_models,
                    },
                    running,
                )?;
                let provider = self.provider_mut(&id)?;
                if let Some(value) = handoff_after_compaction {
                    provider.handoff_after_compaction = value;
                }
                if let Some(value) = take_new_threads {
                    provider.take_new_threads = value;
                }
            }
            Edit::TakeoverProvider {
                id,
                handoff_after_compaction,
                take_new_threads,
            } => {
                if handoff_after_compaction.is_none() && take_new_threads.is_none() {
                    return Err(AppError::new(code::SETTINGS, "请选择要修改的接管开关"));
                }
                let provider = self.provider_mut(&id)?;
                if let Some(value) = handoff_after_compaction {
                    provider.handoff_after_compaction = value;
                }
                if let Some(value) = take_new_threads {
                    provider.take_new_threads = value;
                }
            }
            Edit::Reorder { ids } => {
                let mut sorted = ids.clone();
                sorted.sort();
                sorted.dedup();
                if sorted.len() != self.providers.len()
                    || ids.len() != sorted.len()
                    || sorted
                        .iter()
                        .any(|id| !self.providers.iter().any(|p| &p.id == id))
                {
                    return Err(AppError::new(
                        code::QUEUE,
                        "排序必须包含每个供应商且不能重复",
                    ));
                }
                self.providers
                    .sort_by_key(|p| ids.iter().position(|id| id == &p.id).unwrap_or(usize::MAX));
            }
            Edit::Select { id } => {
                if self.provider_mut(&id)?.special_only {
                    return Err(AppError::new(
                        code::PROVIDER,
                        "该供应商仅处理特殊请求，不能选为当前供应商",
                    ));
                }
                self.selected = Some(id);
                self.mode = "manual".into();
            }
            Edit::Mode { mode } => {
                if !["manual", "auto"].contains(&mode.as_str()) {
                    return Err(AppError::new(code::MODE, "模式无效"));
                }
                self.mode = mode;
            }
            Edit::UpsertFailureRule { rule } => {
                let rules = &mut self.settings.custom_failure_rules;
                if let Some(existing) = rules.iter_mut().find(|r| r.id == rule.id) {
                    *existing = rule;
                } else {
                    rules.push(rule);
                }
                super::failure_rules::validate(rules)?;
            }
            Edit::DeleteFailureRule { id } => {
                self.settings.custom_failure_rules.retain(|r| r.id != id);
            }
            Edit::SaveEntryKey { id, name: given } => {
                let given = name(&given)?;
                if given == OWN_KEY_NAME
                    || self
                        .entry_keys
                        .iter()
                        .any(|key| key.name == given && Some(&key.id) != id.as_ref())
                {
                    return Err(AppError::new(code::NAME, "已有同名的 Key"));
                }
                match id {
                    // A rename leaves the key itself and what was counted under it alone.
                    Some(id) => self.entry_key_mut(&id)?.name = given,
                    None => self.entry_keys.push(EntryKey {
                        id: uuid::Uuid::new_v4().to_string(),
                        name: given,
                        token: new_local_token(),
                        origin: None,
                    }),
                }
            }
            Edit::DeleteEntryKey { id } => {
                self.entry_key_mut(&id)?;
                self.entry_keys.retain(|key| key.id != id);
            }
            Edit::Settings { settings } => {
                settings.validate()?;
                if running && settings.port != self.settings.port {
                    return Err(AppError::new(code::RUNNING, "修改端口前请先停用网关"));
                }
                for p in self.providers.iter().filter(|p| p.kind.is_none()) {
                    base_url(&p.base_url, settings.port)?;
                }
                self.settings = settings;
            }
            Edit::ModelCatalog { enabled } => self.model_catalog = enabled,
            Edit::ModelCatalogSource { official } => self.model_catalog_official = official,
            Edit::OfficialLogin { enabled } => self.official_login = enabled,
            Edit::Import | Edit::Reset { .. } | Edit::Connection { .. } => {
                unreachable!("handled by gateway")
            }
        }
        for provider in &self.providers {
            if let Some(urls) = self.provider_endpoints.get_mut(&provider.id) {
                *urls = endpoint_urls(&provider.base_url, urls, self.settings.port)?;
            }
        }
        Ok(())
    }
}

/// The login a provider of `kind` is bound to, as a form gave it: only a
/// ChatGPT account provider has one, and it must.
fn bound_account(kind: Option<ProviderKind>, account: Option<String>) -> Result<Option<String>> {
    let account = account.filter(|id| !id.is_empty());
    match kind {
        Some(ProviderKind::ChatgptAccount) => account
            .filter(|id| id.len() <= 128 && !id.chars().any(char::is_control))
            .map(Some)
            .ok_or_else(|| AppError::new(code::ACCOUNT, "请选择要绑定的 ChatGPT 账号")),
        _ if account.is_some() => Err(AppError::new(
            code::ACCOUNT,
            "只有 ChatGPT 账号供应商绑定账号",
        )),
        _ => Ok(None),
    }
}
pub fn endpoint_urls(primary: &str, values: &[String], port: u16) -> Result<Vec<String>> {
    if values.len() > 8 {
        return Err(AppError::new(code::ENDPOINT, "最多添加 8 个辅助端点"));
    }
    let canonical = |raw: &str| -> Result<String> {
        if raw.len() > 2048 || raw.chars().any(char::is_control) {
            return Err(AppError::new(code::ENDPOINT, "端点地址过长或含有无效字符"));
        }
        Ok(base_url(raw, port)?
            .as_str()
            .trim_end_matches('/')
            .to_owned())
    };
    let main = canonical(primary)?;
    let mut result = Vec::new();
    for value in values {
        let url = canonical(value)?;
        if url != main && !result.contains(&url) {
            result.push(url);
        }
    }
    Ok(result)
}
