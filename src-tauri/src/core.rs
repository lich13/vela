use crate::errors::code;
use crate::storage::{self, AppError, Result};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

#[path = "account_identity.rs"]
mod account_identity;
#[path = "account_exchange.rs"]
pub mod exchange;

#[cfg(test)]
#[path = "account_exchange_tests.rs"]
mod account_exchange_tests;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Preferences {
    pub codex_home: String,
    #[serde(default = "crate::gateway::claude_home")]
    pub claude_home: String,
    #[serde(default = "crate::gateway::grok_home")]
    pub grok_home: String,
    #[serde(default = "crate::gateway::dsh_home")]
    pub dsh_home: String,
    #[serde(default = "crate::gateway::pi_home")]
    pub pi_home: String,
    pub cli_path: String,
    pub theme: String,
    #[serde(default = "default_quota_refresh")]
    pub quota_refresh_seconds: u64,
    #[serde(default = "default_notifications")]
    pub system_notifications: bool,
    /// Whether the app on a Mac lets another machine control it over SSH.
    #[serde(default)]
    pub remote_control: bool,
    /// Whether the desktop app looks for a newer Vela on its own, once
    /// after it starts and then daily.
    #[serde(default = "default_auto_check_updates")]
    pub auto_check_updates: bool,
    /// What the desktop app is shown in: one of `LANGUAGES`.
    #[serde(default = "default_language")]
    pub language: String,
    #[serde(default)]
    pub notices: NoticePreferences,
}
/// Which of what happens the desktop app tells of, on every instance it has.
/// `system_notifications` turns all of it off.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct NoticePreferences {
    /// A provider, a gateway, a key or a client's settings needs a look.
    pub faults: bool,
    /// Quotas and balances running low, and logins no longer valid.
    pub quota: bool,
    /// What was told of is well again.
    pub recovery: bool,
    /// A server can no longer be reached.
    pub instances: bool,
    pub updates: bool,
    /// Threads taken over and providers switched.
    pub routing: bool,
    /// A quota is low with less than this much of it left, in percent.
    pub quota_percent: u8,
    /// A balance is low with less than this much left, in dollars.
    pub balance_usd: u32,
}
impl Default for NoticePreferences {
    fn default() -> Self {
        Self {
            faults: true,
            quota: true,
            recovery: true,
            instances: true,
            updates: true,
            routing: false,
            quota_percent: 20,
            balance_usd: 5,
        }
    }
}
pub const LANGUAGES: [&str; 4] = ["system", "zh-Hans", "zh-Hant", "en"];
pub fn default_language() -> String {
    LANGUAGES[0].into()
}
pub fn default_quota_refresh() -> u64 {
    60
}
pub fn default_notifications() -> bool {
    true
}
pub fn default_auto_check_updates() -> bool {
    true
}
#[derive(Clone)]
struct ProfileCache {
    credential_revision: String,
    info: Result<AuthInfo>,
    times: CredentialTimes,
    subscription: Option<(Option<String>, String, Option<u64>)>,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Profile {
    id: String,
    name: String,
    identity: String,
    kind: String,
    email: Option<String>,
    auth: String,
    updated_at: u64,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    exchange: BTreeMap<String, exchange::Source>,
    #[serde(flatten)]
    extensions: BTreeMap<String, Value>,
    #[serde(skip)]
    cache: std::sync::OnceLock<ProfileCache>,
}
impl Profile {
    fn cached(&self) -> &ProfileCache {
        self.cache.get_or_init(|| ProfileCache {
            credential_revision: storage::digest(self.auth.as_bytes()),
            info: auth_info(&self.auth),
            times: CredentialTimes::parse(&self.auth),
            subscription: (self.kind == "chatgpt")
                .then(|| parse_account_subscription(&self.auth))
                .flatten(),
        })
    }
    fn subscription(&self, at: u64) -> Option<AccountSubscription> {
        let (plan_type, label, exp) = self.cached().subscription.as_ref()?;
        Some(AccountSubscription {
            plan_type: plan_type.clone(),
            label: label.clone(),
            stale: exp.is_some_and(|exp| exp <= at),
        })
    }
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Store {
    schema: u32,
    profiles: Vec<Profile>,
    preferences: Preferences,
    #[serde(default)]
    observed_auth_revisions: BTreeMap<String, String>,
    #[serde(flatten)]
    extensions: BTreeMap<String, Value>,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Account {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub email: Option<String>,
    pub current: bool,
    pub updated_at: u64,
    pub credential_revision: String,
    pub subscription: Option<AccountSubscription>,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AccountSubscription {
    pub plan_type: Option<String>,
    pub label: String,
    pub stale: bool,
}
/// How a ChatGPT plan is shown.
pub(crate) fn plan_label(plan: &str) -> &str {
    match plan {
        "free" => "Free",
        "plus" => "Plus",
        "pro" => "Pro",
        "team" => "Team",
        "business" => "Business",
        "enterprise" => "Enterprise",
        "edu" => "Edu",
        other => other,
    }
}
// Display metadata only: never used to authenticate an account or select a route.
fn parse_account_subscription(raw: &str) -> Option<(Option<String>, String, Option<u64>)> {
    let doc: Value = serde_json::from_str(raw).ok()?;
    if doc["auth_mode"] == "apikey"
        || (doc.get("auth_mode").is_none()
            && doc["OPENAI_API_KEY"]
                .as_str()
                .is_some_and(|k| !k.is_empty()))
    {
        return None;
    }
    let token = doc["tokens"]["id_token"].as_str().and_then(claims);
    let auth = token
        .as_ref()
        .and_then(|v| v.get("https://api.openai.com/auth"));
    let workspace = doc["tokens"]["account_id"]
        .as_str()
        .filter(|v| !v.is_empty());
    let matches_workspace = workspace.is_none_or(|workspace| {
        auth.and_then(|v| v["chatgpt_account_id"].as_str()) == Some(workspace)
    });
    let plan_type = auth
        .filter(|_| matches_workspace)
        .and_then(|v| v["chatgpt_plan_type"].as_str())
        .and_then(crate::events::safe_model)
        .filter(|v| v.len() <= 64);
    let label = plan_type.as_deref().map_or("未识别", plan_label).to_owned();
    let exp = token.as_ref().and_then(|v| v["exp"].as_u64());
    Some((plan_type, label, exp))
}
fn account_subscription(raw: &str) -> Option<AccountSubscription> {
    let (plan_type, label, exp) = parse_account_subscription(raw)?;
    Some(AccountSubscription {
        plan_type,
        label,
        stale: exp.is_some_and(|exp| exp <= now()),
    })
}
/// What asking ChatGPT for an account's quota takes. It never leaves Rust.
pub(crate) struct QuotaLogin {
    /// What tells the account from every other for as long as Vela runs: the
    /// saved account's ID, or the digest of whose a login is and in which
    /// workspace where Codex holds one that is not saved. It is never shown.
    pub key: String,
    pub name: String,
    /// The account Codex is signed in to.
    pub current: bool,
    /// The plan the login names, as it is shown.
    pub plan: Option<String>,
    pub access_token: String,
    /// The workspace the quota is asked for; empty where the login names none.
    pub workspace: String,
    /// When the access token ends, in Unix seconds.
    pub expires_at: Option<u64>,
}
fn quota_login(id: Option<&str>, name: &str, current: bool, raw: &str) -> Option<QuotaLogin> {
    let document: Value = serde_json::from_str(raw).ok()?;
    let info = auth_info_value(&document)
        .ok()
        .filter(|info| info.kind == "chatgpt")?;
    let access_token = document["tokens"]["access_token"].as_str()?;
    Some(QuotaLogin {
        key: id.map_or_else(|| info.identity.clone(), str::to_owned),
        name: name.to_owned(),
        current,
        plan: account_subscription(raw)
            .filter(|subscription| subscription.plan_type.is_some())
            .map(|subscription| subscription.label),
        access_token: access_token.to_owned(),
        workspace: info.workspace,
        expires_at: claims(access_token).and_then(|claims| claims["exp"].as_u64()),
    })
}
#[cfg(any(feature = "desktop", test))]
/// A login may only replace the account and disk version explicitly selected
/// when it started. This guard never crosses IPC or contains credentials.
pub struct LoginTarget {
    id: String,
    credential_revision: String,
    home: PathBuf,
    auth_revision: String,
    current: bool,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ViewState {
    pub accounts: Vec<Account>,
    pub auth_revision: String,
    pub config_revision: String,
    pub current_state: String,
    pub preferences: Preferences,
    pub error: Option<String>,
    pub auth_sync: Option<AuthSync>,
    #[serde(default)]
    pub official_mode: crate::official::OfficialModeView,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AuthSync {
    pub state: String,
    pub account_id: Option<String>,
    pub message: String,
    pub at: u64,
}
#[derive(Clone, PartialEq)]
struct ViewCacheKey {
    revision: u64,
    auth_revision: String,
    config_revision: String,
    managed: bool,
    matched: Option<usize>,
    official_mode: crate::official::OfficialModeView,
    stale_mask: u64,
}
pub struct Core {
    data_dir: PathBuf,
    store: Store,
    revision: u64,
    auth_sync: Option<AuthSync>,
    auth_cache: crate::auth_cache::Cache<PolledAuth>,
    config_cache: crate::auth_cache::Cache<PolledConfig>,
    official_cache: crate::official::ViewCache,
    view_cache: Option<(ViewCacheKey, ViewState)>,
    exchange: exchange::Service,
}
struct PolledConfig {
    revision: String,
    inline_token: bool,
}
impl PolledConfig {
    fn parse(bytes: Option<Vec<u8>>) -> Self {
        Self {
            revision: storage::revision(bytes.as_deref()),
            inline_token: has_inline_token(bytes.as_deref()),
        }
    }
}
#[derive(Clone)]
pub(crate) struct AuthInfo {
    identity: String,
    kind: String,
    email: Option<String>,
    principal: Option<LoginPrincipal>,
    workspace: String,
}
struct PolledAuth {
    bytes: Option<Vec<u8>>,
    revision: String,
    info: Option<Result<AuthInfo>>,
    times: CredentialTimes,
}
impl PolledAuth {
    fn parse(bytes: Option<Vec<u8>>) -> Self {
        let raw = bytes.as_deref().and_then(|b| std::str::from_utf8(b).ok());
        Self {
            revision: storage::revision(bytes.as_deref()),
            info: raw.map(auth_info),
            times: raw.map(CredentialTimes::parse).unwrap_or_default(),
            bytes,
        }
    }
}
use crate::storage::now_secs as now;
/// The claims a JWT carries, read without checking who signed it.
pub(crate) fn claims(token: &str) -> Option<Value> {
    serde_json::from_slice(&URL_SAFE_NO_PAD.decode(token.split('.').nth(1)?).ok()?).ok()
}
fn auth_info(raw: &str) -> Result<AuthInfo> {
    if raw.len() > 2 * 1024 * 1024 {
        return Err(AppError::new(code::AUTH, "凭据文件超过 2 MiB"));
    }
    let d: Value =
        serde_json::from_str(raw).map_err(|_| AppError::new(code::AUTH, "凭据不是有效的 JSON"))?;
    auth_info_value(&d)
}
pub(crate) fn auth_info_value(d: &Value) -> Result<AuthInfo> {
    let mode = d.get("auth_mode").and_then(Value::as_str);
    if mode == Some("apikey")
        || (mode.is_none()
            && d.get("OPENAI_API_KEY")
                .and_then(Value::as_str)
                .is_some_and(|s| !s.trim().is_empty()))
    {
        let key = d
            .get("OPENAI_API_KEY")
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .ok_or_else(|| AppError::new(code::AUTH, "缺少有效的 OPENAI_API_KEY"))?;
        return Ok(AuthInfo {
            identity: storage::digest(format!("api:{key}").as_bytes()),
            kind: "apiKey".into(),
            email: None,
            principal: None,
            workspace: String::new(),
        });
    }
    if mode.is_some_and(|m| m != "chatgpt") {
        return Err(AppError::new(
            code::AUTH,
            "此认证格式暂不支持，请导入 Codex 的 ChatGPT 或 API Key 凭据",
        ));
    }
    let tokens = d
        .get("tokens")
        .and_then(Value::as_object)
        .ok_or_else(|| AppError::new(code::AUTH, "缺少 ChatGPT tokens 或 OPENAI_API_KEY"))?;
    for field in ["access_token", "refresh_token", "id_token"] {
        if tokens
            .get(field)
            .and_then(Value::as_str)
            .is_none_or(|v| v.is_empty())
        {
            return Err(AppError::new(
                code::AUTH,
                "ChatGPT 凭据缺少必要的 Token 字段",
            ));
        }
    }
    let id_claims = tokens["id_token"].as_str().and_then(claims);
    let access_claims = tokens["access_token"].as_str().and_then(claims);
    let parsed_claims: Vec<&Value> = [id_claims.as_ref(), access_claims.as_ref()]
        .into_iter()
        .flatten()
        .collect();
    let account_id = tokens.get("account_id").and_then(Value::as_str);
    let ChatgptIdentity {
        identity,
        principal,
        workspace,
    } = chatgpt_identity(&parsed_claims, account_id)?;
    let email = id_claims
        .as_ref()
        .and_then(|id| id.get("email"))
        .and_then(Value::as_str)
        .map(str::to_owned);
    Ok(AuthInfo {
        identity,
        kind: "chatgpt".into(),
        email,
        principal: Some(principal),
        workspace,
    })
}
/// Whose a ChatGPT login is, as the claims of its tokens tell.
pub(crate) struct ChatgptIdentity {
    /// What the account is known by: one key for a person in a workspace,
    /// whichever of the login's tokens were read.
    pub(crate) identity: String,
    pub(crate) principal: LoginPrincipal,
    /// The workspace the login is for; empty where none is named.
    pub(crate) workspace: String,
}
/// Tells whose login the tokens with these `claims` are. The claims are
/// given in the order they are trusted in, the id token's before the access
/// token's, and those of one token are enough. `account_id` is the workspace
/// the login names beside its tokens, where it names one.
pub(crate) fn chatgpt_identity(
    claims: &[&Value],
    account_id: Option<&str>,
) -> Result<ChatgptIdentity> {
    let subject = claims
        .iter()
        .find_map(|c| c.get("sub"))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| {
            AppError::new(
                code::AUTH,
                "无法识别 ChatGPT 账号身份，请重新登录或导入完整凭据",
            )
        })?;
    let principal = login_principal_claims(claims)?;
    let mut workspaces: Vec<_> = claims
        .iter()
        .filter_map(|c| c["https://api.openai.com/auth"].get("chatgpt_account_id"))
        .filter_map(Value::as_str)
        .chain(account_id)
        .filter(|s| !s.is_empty())
        .collect();
    workspaces.sort_unstable();
    workspaces.dedup();
    if workspaces.len() > 1 {
        return Err(AppError::new(
            code::LOGIN_IDENTITY,
            "凭据工作区不一致，未覆盖账号",
        ));
    }
    let workspace = workspaces.first().copied().unwrap_or_default();
    let identity = match &principal.user {
        Some(user) => storage::digest(
            serde_json::to_vec(&("chatgpt-user", user, workspace))
                .unwrap()
                .as_slice(),
        ),
        None => storage::digest(format!("chatgpt:{subject}:{workspace}").as_bytes()),
    };
    Ok(ChatgptIdentity {
        identity,
        principal,
        workspace: workspace.into(),
    })
}
// A login refresh follows the person, not the workspace selected by OAuth.
#[derive(Clone)]
pub(crate) struct LoginPrincipal {
    user: Option<String>,
    subject: Option<String>,
}
#[cfg(any(feature = "desktop", test))]
fn login_principal(raw: &str) -> Result<LoginPrincipal> {
    let value: Value =
        serde_json::from_str(raw).map_err(|_| AppError::new(code::AUTH, "凭据不是有效的 JSON"))?;
    login_principal_tokens(&value["tokens"])
}
pub(crate) fn login_principal_tokens(tokens: &Value) -> Result<LoginPrincipal> {
    let decoded: Vec<_> = ["id_token", "access_token"]
        .iter()
        .filter_map(|field| tokens[field].as_str().and_then(claims))
        .collect();
    let refs: Vec<&Value> = decoded.iter().collect();
    login_principal_claims(&refs)
}
fn login_principal_claims(claims: &[&Value]) -> Result<LoginPrincipal> {
    let text = |value: &Value| {
        value
            .as_str()
            .filter(|s| !s.is_empty() && s.len() <= 512 && !s.chars().any(char::is_control))
            .map(|s| storage::digest(s.as_bytes()))
    };
    let mut users: Vec<_> = claims
        .iter()
        .flat_map(|c| {
            let auth = &c["https://api.openai.com/auth"];
            [text(&auth["chatgpt_user_id"]), text(&auth["user_id"])]
                .into_iter()
                .flatten()
        })
        .collect();
    let mut subjects: Vec<_> = claims.iter().filter_map(|c| text(&c["sub"])).collect();
    users.sort();
    users.dedup();
    subjects.sort();
    subjects.dedup();
    let every_token_has_user = claims.iter().all(|claim| {
        let auth = &claim["https://api.openai.com/auth"];
        text(&auth["chatgpt_user_id"])
            .or_else(|| text(&auth["user_id"]))
            .is_some()
    });
    if users.len() > 1 || (subjects.len() > 1 && (users.is_empty() || !every_token_has_user)) {
        return Err(AppError::new(
            code::LOGIN_IDENTITY,
            "登录凭据身份不一致，请重新登录",
        ));
    }
    let principal = LoginPrincipal {
        user: users.into_iter().next(),
        subject: (subjects.len() == 1).then(|| subjects.remove(0)),
    };
    if principal.user.is_none() && principal.subject.is_none() {
        return Err(AppError::new(
            code::LOGIN_IDENTITY_UNKNOWN,
            "无法确认登录账号，请重新登录",
        ));
    }
    Ok(principal)
}
impl LoginPrincipal {
    fn matches(&self, other: &Self) -> bool {
        match (&self.user, &other.user) {
            (Some(left), Some(right)) => left == right,
            _ => self.subject.is_some() && self.subject == other.subject,
        }
    }
}
#[derive(Clone, Default)]
struct CredentialTimes {
    refresh: Option<i64>,
    issued: Vec<i64>,
}
impl CredentialTimes {
    fn parse(raw: &str) -> Self {
        let Ok(value) = serde_json::from_str::<Value>(raw) else {
            return Self::default();
        };
        let refresh = value.get("last_refresh").and_then(|v| {
            v.as_i64()
                .and_then(|n| {
                    // Older CLI versions and imports may use seconds or milliseconds.
                    if n >= 1_000_000_000_000 {
                        n.checked_mul(1_000)
                    } else {
                        n.checked_mul(1_000_000)
                    }
                })
                .or_else(|| {
                    v.as_str().and_then(|s| {
                        chrono::DateTime::parse_from_rfc3339(s)
                            .ok()
                            .map(|d| d.timestamp_micros())
                    })
                })
        });
        let issued = ["access_token", "id_token"]
            .iter()
            .filter_map(|key| {
                value
                    .get("tokens")?
                    .get(key)?
                    .as_str()
                    .and_then(claims)?
                    .get("iat")?
                    .as_i64()
            })
            .collect();
        Self { refresh, issued }
    }
    fn current(&self) -> (Option<i64>, Option<i64>) {
        // Time validity remains dynamic even when the auth bytes are unchanged.
        let limit = (now() as i64 + 300).saturating_mul(1_000_000);
        let refresh = self.refresh.filter(|t| *t > 0 && *t <= limit);
        let issued = self
            .issued
            .iter()
            .copied()
            .filter(|t| *t > 0 && *t <= now() as i64 + 300)
            .max();
        (refresh, issued)
    }
}
fn credential_times(raw: &str) -> (Option<i64>, Option<i64>) {
    CredentialTimes::parse(raw).current()
}
fn older(incoming: &str, stored: &str) -> bool {
    older_times(credential_times(incoming), credential_times(stored))
}
fn older_times((a, ai): (Option<i64>, Option<i64>), (b, bi): (Option<i64>, Option<i64>)) -> bool {
    // A rotated token is stronger evidence than the local refresh clock.
    if let (Some(a), Some(b)) = (ai, bi) {
        if a != b {
            return a < b;
        }
    }
    matches!((a, b), (Some(a), Some(b)) if a < b)
}
pub fn validate_config(text: &str) -> Result<()> {
    if text.len() > 2 * 1024 * 1024 {
        return Err(AppError::new(code::CONFIG, "配置文件超过 2 MiB"));
    }
    text.parse::<toml_edit::DocumentMut>()
        .map(|_| ())
        .map_err(|e| {
            let offset = e.span().map(|s| s.start).unwrap_or(0).min(text.len());
            let prefix = text.get(..offset).unwrap_or_default();
            AppError {
                code: code::TOML.into(),
                message: "TOML 语法错误，请检查标记位置附近的引号、括号或重复字段".into(),
                line: Some(prefix.bytes().filter(|b| *b == b'\n').count() + 1),
                column: Some(
                    prefix
                        .rsplit('\n')
                        .next()
                        .unwrap_or_default()
                        .chars()
                        .count()
                        + 1,
                ),
            }
        })
}
fn has_inline_token(bytes: Option<&[u8]>) -> bool {
    let Some(d) = bytes
        .and_then(|b| std::str::from_utf8(b).ok())
        .and_then(|text| text.parse::<toml_edit::DocumentMut>().ok())
    else {
        return false;
    };
    let provider = d
        .get("model_provider")
        .and_then(toml_edit::Item::as_str)
        .unwrap_or("openai");
    d.get("model_providers")
        .and_then(|p| p.get(provider))
        .and_then(|p| p.get("experimental_bearer_token"))
        .and_then(toml_edit::Item::as_str)
        .is_some_and(|s| !s.is_empty())
}
impl Core {
    pub fn new(data_dir: PathBuf, default_home: PathBuf) -> Result<Self> {
        storage::private_dir(&data_dir)?;
        let path = data_dir.join("accounts.json");
        let loaded = storage::read_bounded(&path, exchange::VAULT_LIMIT)?;
        let store = match loaded {
            Some(bytes) => serde_json::from_slice::<Store>(&bytes)
                .map_err(|_| AppError::new(code::STORE, "账号库无法读取，原文件已保留"))?,
            None => Store {
                schema: 1,
                profiles: vec![],
                preferences: Preferences {
                    codex_home: default_home.to_string_lossy().into(),
                    claude_home: crate::gateway::claude_home(),
                    grok_home: crate::gateway::grok_home(),
                    dsh_home: crate::gateway::dsh_home(),
                    pi_home: crate::gateway::pi_home(),
                    cli_path: String::new(),
                    theme: "system".into(),
                    quota_refresh_seconds: default_quota_refresh(),
                    system_notifications: true,
                    remote_control: false,
                    auto_check_updates: true,
                    language: default_language(),
                    notices: NoticePreferences::default(),
                },
                observed_auth_revisions: BTreeMap::new(),
                extensions: BTreeMap::new(),
            },
        };
        if store.schema != 1 {
            return Err(AppError::new(
                code::STORE_VERSION,
                "账号库版本较新，请更新 Vela",
            ));
        }
        let mut core = Self {
            data_dir,
            store,
            revision: 1,
            auth_sync: None,
            auth_cache: Default::default(),
            config_cache: Default::default(),
            official_cache: Default::default(),
            view_cache: None,
            exchange: exchange::Service::default(),
        };
        // Scan on every startup; revisions suppress duplicate imports and re-adding a deletion.
        let _ = core.state();
        Ok(core)
    }
    fn persist(&mut self) -> Result<()> {
        let bytes = serde_json::to_vec_pretty(&self.store)
            .map_err(|_| AppError::new(code::STORE, "无法保存账号库"))?;
        storage::atomic_write_bounded(
            &self.data_dir.join("accounts.json"),
            &bytes,
            None,
            exchange::VAULT_LIMIT,
        )?;
        self.revision = self.revision.wrapping_add(1);
        Ok(())
    }
    pub fn home(&self) -> PathBuf {
        PathBuf::from(&self.store.preferences.codex_home)
    }
    pub fn preferences(&self) -> Preferences {
        self.store.preferences.clone()
    }
    pub fn import_raw(&mut self, raw: &str, name: Option<String>) -> Result<String> {
        let info = auth_info(raw)?;
        let matched = self.matching_profile(&info)?;
        let replacement = matched
            .map(|index| {
                let mut profile = self.store.profiles[index].clone();
                account_identity::replace_profile(&mut profile, raw)?;
                Ok(profile)
            })
            .transpose()?;
        let old = self.store.clone();
        if let Ok(Some(bytes)) = storage::read_user_optional(&self.home().join("auth.json")) {
            if std::str::from_utf8(&bytes)
                .ok()
                .and_then(|raw| auth_info(raw).ok())
                .is_some_and(|disk| disk.matches(&info))
            {
                if crate::gateway::manages_auth(&self.data_dir, &self.home()) {
                    return Err(AppError::new(code::MANAGED, "网关临时凭据不能保存为账号"));
                }
                self.store.observed_auth_revisions.insert(
                    self.store.preferences.codex_home.clone(),
                    storage::digest(&bytes),
                );
            }
        }
        let id = if let Some(index) = matched {
            self.store.profiles[index] = replacement.expect("matched profile replacement");
            self.store.profiles[index].id.clone()
        } else {
            let id = uuid::Uuid::new_v4().to_string();
            let label = name
                .filter(|s| !s.trim().is_empty())
                .or(info.email.clone())
                .unwrap_or_else(|| {
                    if info.kind == "chatgpt" {
                        "ChatGPT 账号"
                    } else {
                        "API Key"
                    }
                    .into()
                });
            self.store.profiles.push(Profile {
                id: id.clone(),
                name: clean_name(&label)?,
                identity: info.identity,
                kind: info.kind,
                email: info.email,
                auth: raw.into(),
                updated_at: now(),
                exchange: BTreeMap::new(),
                extensions: BTreeMap::new(),
                cache: std::sync::OnceLock::new(),
            });
            id
        };
        if let Err(e) = self.persist() {
            self.store = old;
            return Err(e);
        }
        Ok(id)
    }
    #[cfg(any(feature = "desktop", test))]
    /// Only called after our isolated official CLI reports a completed login.
    /// Refresh the active identity in place; signing in another identity only saves it.
    pub fn complete_login(&mut self, raw: &str) -> Result<bool> {
        let info = auth_info(raw)?;
        if info.kind != "chatgpt" {
            return Err(AppError::new(
                code::LOGIN_AUTH,
                "官方登录未生成完整 ChatGPT 凭据",
            ));
        }
        let path = self.home().join("auth.json");
        let previous = storage::read_user_optional(&path)?;
        let expected = storage::revision(previous.as_deref());
        let active = previous
            .as_deref()
            .and_then(|b| std::str::from_utf8(b).ok())
            .and_then(|raw| auth_info(raw).ok())
            .is_some_and(|current| current.matches(&info));
        let id = self.import_raw(raw, None)?;
        if active {
            storage::atomic_write_user(&path, raw.as_bytes(), Some(&expected)).map_err(
                |error| {
                    AppError::new(
                        &error.code,
                        "新凭据已保存，当前账号文件未能更新，请重新选择该账号",
                    )
                },
            )?;
            self.store.observed_auth_revisions.insert(
                self.store.preferences.codex_home.clone(),
                storage::digest(raw.as_bytes()),
            );
            self.persist()?;
            self.set_sync("updated", Some(id), "当前账号凭据已更新");
        }
        Ok(active)
    }
    #[cfg(any(feature = "desktop", test))]
    pub fn login_target(&self, id: &str, expected: &str) -> Result<LoginTarget> {
        let profile = self
            .store
            .profiles
            .iter()
            .find(|p| p.id == id)
            .ok_or_else(|| AppError::new(code::ACCOUNT, "账号已被删除"))?;
        if profile.kind != "chatgpt" {
            return Err(AppError::new(
                code::LOGIN_AUTH,
                "仅 ChatGPT 账号支持设备码刷新",
            ));
        }
        let revision = storage::digest(profile.auth.as_bytes());
        if revision != expected {
            return Err(AppError::new(
                code::CONFLICT,
                "该账号凭据已更新，请刷新列表后重试",
            ));
        }
        let disk = storage::read_user_optional(&self.home().join("auth.json"))?;
        let current = disk
            .as_deref()
            .and_then(|b| std::str::from_utf8(b).ok())
            .and_then(|raw| auth_info(raw).ok())
            .is_some_and(|info| auth_info(&profile.auth).is_ok_and(|p| p.matches(&info)));
        Ok(LoginTarget {
            id: id.into(),
            credential_revision: revision,
            home: self.home(),
            auth_revision: storage::revision(disk.as_deref()),
            current,
        })
    }
    #[cfg(any(feature = "desktop", test))]
    pub fn complete_target_login(&mut self, raw: &str, target: &LoginTarget) -> Result<bool> {
        let info = auth_info(raw)?;
        if info.kind != "chatgpt" {
            return Err(AppError::new(
                code::LOGIN_IDENTITY,
                "请使用指定 ChatGPT 账号登录",
            ));
        }
        let index = self
            .store
            .profiles
            .iter()
            .position(|p| p.id == target.id)
            .ok_or_else(|| AppError::new(code::ACCOUNT, "登录期间账号已被删除，未保存新凭据"))?;
        if storage::digest(self.store.profiles[index].auth.as_bytes()) != target.credential_revision
            || self.home() != target.home
        {
            return Err(AppError::new(
                code::CONFLICT,
                "登录期间账号凭据或配置目录已变化，未覆盖",
            ));
        }
        let principal = login_principal(raw)?;
        if !principal.matches(&login_principal(&self.store.profiles[index].auth)?) {
            return Err(AppError::new(
                code::LOGIN_IDENTITY,
                "登录的不是指定账号，未替换凭据",
            ));
        }
        if self.store.profiles.iter().any(|p| {
            p.id != target.id && auth_info(&p.auth).is_ok_and(|other| other.matches(&info))
        }) {
            return Err(AppError::new(
                code::LOGIN_DUPLICATE,
                "新凭据已属于另一个已保存账号，未覆盖",
            ));
        }
        let path = target.home.join("auth.json");
        let before = storage::read_user_optional(&path)?;
        if storage::revision(before.as_deref()) != target.auth_revision {
            return Err(AppError::new(
                code::CONFLICT,
                "登录期间当前账号文件已变化，未覆盖",
            ));
        }
        let mut replacement = self.store.profiles[index].clone();
        account_identity::replace_profile(&mut replacement, raw)?;
        let merged = replacement.auth.clone();
        let old = self.store.clone();
        if target.current {
            storage::atomic_write_user(&path, merged.as_bytes(), Some(&target.auth_revision))?;
            self.store.observed_auth_revisions.insert(
                self.store.preferences.codex_home.clone(),
                storage::digest(merged.as_bytes()),
            );
        }
        self.store.profiles[index] = replacement;
        if let Err(error) = self.persist() {
            self.store = old;
            if target.current {
                let revision = storage::digest(merged.as_bytes());
                let before = before.as_deref().unwrap_or_default();
                storage::atomic_write_user(&path, before, Some(&revision)).map_err(|error| {
                    if error.code == code::CONFLICT {
                        return AppError::new(
                            code::CONFLICT,
                            "账号库保存失败；登录文件随后又被其他程序修改，未还原为登录前的内容",
                        );
                    }
                    AppError::new(
                        &error.code,
                        &format!("账号库保存失败，登录文件未能还原：{}", error.message),
                    )
                })?;
            }
            return Err(error);
        }
        self.set_sync("updated", Some(target.id.clone()), "指定账号凭据已更新");
        Ok(target.current)
    }
    pub fn import_file(&mut self, path: &Path, name: Option<String>) -> Result<String> {
        let bytes = storage::read_optional(path)?
            .ok_or_else(|| AppError::new(code::MISSING, "所选文件不存在"))?;
        let raw = String::from_utf8(bytes)
            .map_err(|_| AppError::new(code::UTF8, "凭据文件必须使用 UTF-8 编码"))?;
        self.import_raw(&raw, name)
    }
    pub fn rename(&mut self, id: &str, name: &str) -> Result<()> {
        let label = clean_name(name)?;
        let old = self.store.clone();
        self.store
            .profiles
            .iter_mut()
            .find(|p| p.id == id)
            .ok_or_else(|| AppError::new(code::ACCOUNT, "账号不存在"))?
            .name = label;
        if let Err(e) = self.persist() {
            self.store = old;
            return Err(e);
        }
        Ok(())
    }
    pub fn delete(&mut self, id: &str) -> Result<()> {
        let target = self
            .store
            .profiles
            .iter()
            .find(|p| p.id == id)
            .cloned()
            .ok_or_else(|| AppError::new(code::ACCOUNT, "账号不存在"))?;
        if self.official_view().account_id.as_deref() == Some(id) {
            return Err(AppError::new(
                code::OFFICIAL_MODE,
                "请先关闭官方账号连接，再删除该账号",
            ));
        }
        let home = self.home();
        if crate::gateway::manages_auth(&self.data_dir, &home) {
            return Err(AppError::new(
                code::GATEWAY_ACTIVE,
                "请先在网关页停用网关（或点“恢复配置”），再删除账号",
            ));
        }
        let auth_path = home.join("auth.json");
        let old = self.store.clone();
        if let Some(bytes) = storage::read_user_optional(&auth_path)? {
            let matches_disk = bytes == target.auth.as_bytes()
                || std::str::from_utf8(&bytes)
                    .ok()
                    .and_then(|raw| auth_info(raw).ok())
                    .is_some_and(|disk| auth_info(&target.auth).is_ok_and(|p| p.matches(&disk)));
            if matches_disk {
                if storage::managed_user_uid(&auth_path)?.is_some() {
                    storage::remove_user_file(&auth_path).map_err(|e| {
                        if e.code == code::SYMLINK || e.code == code::PERMISSIONS {
                            e
                        } else {
                            AppError::new(
                                code::IO,
                                &format!("无法删除登录凭据文件 auth.json ({e})，账号库未修改"),
                            )
                        }
                    })?;
                } else {
                    let meta = std::fs::symlink_metadata(&auth_path).map_err(storage::io_error)?;
                    if meta.file_type().is_symlink() || !meta.is_file() {
                        return Err(AppError::new(
                            code::SYMLINK,
                            "拒绝删除非普通文件或符号链接的 auth.json",
                        ));
                    }
                    std::fs::remove_file(&auth_path).map_err(|e| {
                        AppError::new(
                            code::IO,
                            &format!("无法删除登录凭据文件 auth.json ({e})，账号库未修改"),
                        )
                    })?;
                    #[cfg(unix)]
                    if let Some(parent) = auth_path.parent() {
                        let _ = std::fs::File::open(parent).and_then(|f| f.sync_all());
                    }
                }
                self.auth_cache.clear();
                self.store.observed_auth_revisions.insert(
                    self.store.preferences.codex_home.clone(),
                    storage::revision(None),
                );
            }
        }
        self.store.profiles.retain(|p| p.id != id);
        if let Err(e) = self.persist() {
            self.store = old;
            return Err(e);
        }
        Ok(())
    }
    pub fn state(&mut self) -> Result<ViewState> {
        let polled = self
            .auth_cache
            .read_user(&self.home().join("auth.json"), PolledAuth::parse)?;
        let auth = &polled.bytes;
        let polled_config = self
            .config_cache
            .read_user(&self.home().join("config.toml"), PolledConfig::parse)?;
        let optional_auth = auth.is_none() && polled_config.inline_token;
        if optional_auth && self.auth_sync.is_some() {
            self.auth_sync = None;
            self.revision = self.revision.wrapping_add(1);
        }
        let managed = crate::gateway::manages_auth(&self.data_dir, &self.home());
        let info = if managed { None } else { polled.info.clone() };
        let mut matched = info
            .as_ref()
            .and_then(|i| i.as_ref().ok())
            .map(|info| self.matching_profile(info))
            .transpose()?
            .flatten();
        let identity = info
            .as_ref()
            .and_then(|i| i.as_ref().ok())
            .map(|i| i.identity.as_str());
        let auth_revision = polled.revision.clone();
        let incoming_times = polled.times.current();
        let root = self.store.preferences.codex_home.clone();
        // Reconsider a previously rejected revision when its token is provably newer.
        // Deleted identities remain suppressed, and explicit imports are not undone.
        let newer_token = auth
            .as_deref()
            .and_then(|b| std::str::from_utf8(b).ok())
            .is_some_and(|_| {
                matched.and_then(|index| self.store.profiles.get(index))
                    .is_some_and(|p| matches!((incoming_times.1, p.cached().times.current().1), (Some(a), Some(b)) if a > b))
            });
        let changed = !managed
            && !optional_auth
            && (self.store.observed_auth_revisions.get(&root) != Some(&auth_revision)
                || newer_token);
        if changed {
            if let (Some(Ok(info)), Some(raw)) = (
                &info,
                auth.as_deref().and_then(|b| std::str::from_utf8(b).ok()),
            ) {
                let old = self.store.clone();
                let (kind, id, message) = if let Some(index) = matched {
                    let profile = &mut self.store.profiles[index];
                    if older_times(incoming_times, profile.cached().times.current()) {
                        (
                            "older",
                            Some(profile.id.clone()),
                            "检测到旧凭据，已保留已保存版本",
                        )
                    } else if raw != profile.auth {
                        account_identity::replace_profile(profile, raw)?;
                        ("updated", Some(profile.id.clone()), "账号凭据已更新")
                    } else {
                        ("synced", Some(profile.id.clone()), "")
                    }
                } else {
                    let id = uuid::Uuid::new_v4().to_string();
                    let label = info.email.clone().unwrap_or_else(|| {
                        if info.kind == "chatgpt" {
                            "ChatGPT 账号".into()
                        } else {
                            "API Key".into()
                        }
                    });
                    self.store.profiles.push(Profile {
                        id: id.clone(),
                        name: label.chars().filter(|c| !c.is_control()).take(80).collect(),
                        identity: info.identity.clone(),
                        kind: info.kind.clone(),
                        email: info.email.clone(),
                        auth: raw.into(),
                        updated_at: now(),
                        exchange: BTreeMap::new(),
                        extensions: BTreeMap::new(),
                        cache: std::sync::OnceLock::new(),
                    });
                    matched = Some(self.store.profiles.len() - 1);
                    ("added", Some(id), "新账号已自动加入切换列表")
                };
                self.store
                    .observed_auth_revisions
                    .insert(root, auth_revision.clone());
                if let Err(e) = self.persist() {
                    self.store = old;
                    return Err(e);
                }
                // This is a distinct stable version, even when the action and
                // account match the previous update. Unchanged polls skip here.
                self.auth_sync = None;
                self.set_sync(kind, id, message);
            } else {
                self.set_sync(
                    if auth.is_none() { "missing" } else { "invalid" },
                    None,
                    if auth.is_none() {
                        "未找到 auth.json，已有账号已保留"
                    } else {
                        "auth.json 暂时无效，已有账号已保留"
                    },
                );
            }
        }
        if !changed {
            // A temporary invalid/missing file may recover to the already observed
            // bytes, so clear its error without importing or touching timestamps.
            if identity.is_some()
                && self
                    .auth_sync
                    .as_ref()
                    .is_some_and(|s| ["missing", "invalid"].contains(&s.state.as_str()))
            {
                self.set_sync("synced", None, "");
            }
            if let Some(profile) = matched.and_then(|index| self.store.profiles.get(index)) {
                if auth
                    .as_deref()
                    .and_then(|b| std::str::from_utf8(b).ok())
                    .is_some_and(|_| older_times(incoming_times, profile.cached().times.current()))
                {
                    self.set_sync(
                        "older",
                        Some(profile.id.clone()),
                        "检测到旧凭据，已保留已保存版本",
                    );
                } else if self.auth_sync.as_ref().is_some_and(|s| s.state == "older") {
                    self.set_sync("synced", None, "");
                }
            }
        }
        let at = now();
        let stale_mask =
            self.store
                .profiles
                .iter()
                .take(64)
                .enumerate()
                .fold(0u64, |acc, (idx, p)| {
                    let is_stale = p
                        .cached()
                        .subscription
                        .as_ref()
                        .and_then(|(_, _, exp)| *exp)
                        .is_some_and(|exp| exp <= at);
                    acc | (u64::from(is_stale) << idx)
                });
        let official_mode = self.official_view();
        let cache_key = ViewCacheKey {
            revision: self.revision,
            auth_revision: auth_revision.clone(),
            config_revision: polled_config.revision.clone(),
            managed,
            matched,
            official_mode: official_mode.clone(),
            stale_mask,
        };
        if let Some((saved_key, saved_view)) = &self.view_cache {
            if saved_key == &cache_key && self.store.profiles.len() <= 64 {
                return Ok(saved_view.clone());
            }
        }
        let accounts: Vec<_> = self
            .store
            .profiles
            .iter()
            .enumerate()
            .map(|(index, p)| Account {
                id: p.id.clone(),
                name: p.name.clone(),
                kind: p.kind.clone(),
                email: p.email.clone(),
                current: matched == Some(index),
                updated_at: p.updated_at,
                credential_revision: p.cached().credential_revision.clone(),
                subscription: p.subscription(at),
            })
            .collect();
        let status = if managed {
            "gateway"
        } else if auth.is_none() {
            "missing"
        } else if info.as_ref().is_none_or(|i| i.is_err()) {
            "invalid"
        } else if accounts.iter().any(|p| p.current) {
            "saved"
        } else {
            "unsaved"
        };
        let view = ViewState {
            accounts,
            auth_revision,
            config_revision: polled_config.revision.clone(),
            current_state: status.into(),
            preferences: self.preferences(),
            error: None,
            auth_sync: if managed {
                None
            } else {
                self.auth_sync.clone()
            },
            official_mode,
        };
        self.view_cache = Some((cache_key, view.clone()));
        Ok(view)
    }
    /// The ChatGPT logins a quota can be asked with: the saved accounts in
    /// their order under the names they were given, then the login Codex
    /// holds where it is not one of them, under its address with all but the
    /// first letter left out. Nothing is imported or written. The signed-in
    /// account comes with the login as it is on disk, which Codex renews in
    /// place; a file that cannot be read leaves the saved accounts as they
    /// were saved.
    pub(crate) fn quota_logins(&mut self) -> Vec<QuotaLogin> {
        let home = self.home();
        // Under the gateway the file holds its key, not a login.
        let polled = if crate::gateway::manages_auth(&self.data_dir, &home) {
            None
        } else {
            self.auth_cache
                .read_user(&home.join("auth.json"), PolledAuth::parse)
                .ok()
        };
        let live = polled.and_then(|polled| {
            let raw = std::str::from_utf8(polled.bytes.as_deref()?).ok()?;
            let info = polled.info.as_ref()?.as_ref().ok()?;
            Some((raw.to_owned(), info.clone()))
        });
        let signed_in = live
            .as_ref()
            .and_then(|(_, info)| self.matching_profile(info).ok().flatten());
        let mut logins: Vec<_> = self
            .store
            .profiles
            .iter()
            .enumerate()
            .filter_map(|(index, profile)| {
                let current = signed_in == Some(index);
                let raw = live
                    .as_ref()
                    .filter(|_| current)
                    .map(|(raw, _)| raw.as_str());
                quota_login(
                    Some(&profile.id),
                    &profile.name,
                    current,
                    raw.unwrap_or(&profile.auth),
                )
            })
            .collect();
        if let (None, Some((raw, info))) = (signed_in, &live) {
            // Nobody named this login, so its address is not shown whole.
            let name = info
                .email
                .as_deref()
                .and_then(crate::usage::claude_quota::masked)
                .unwrap_or_else(|| "ChatGPT 账号".to_owned());
            logins.extend(quota_login(None, &name, true, raw));
        }
        logins
    }
    pub fn official_view(&mut self) -> crate::official::OfficialModeView {
        let home = self.home();
        self.official_cache.view(&self.data_dir, &home)
    }
    fn set_sync(&mut self, state: &str, account_id: Option<String>, message: &str) {
        if self
            .auth_sync
            .as_ref()
            .is_some_and(|s| s.state == state && s.account_id == account_id && s.message == message)
        {
            return;
        }
        self.auth_sync = Some(AuthSync {
            state: state.into(),
            account_id,
            message: message.into(),
            at: now(),
        });
        self.revision = self.revision.wrapping_add(1);
    }
    /// The login of the saved account `id`, to be written over an auth.json
    /// at the revision `expected`.
    fn login_to_switch(&mut self, id: &str, expected: &str) -> Result<String> {
        let state = self.state()?;
        if state.auth_revision != expected {
            return Err(AppError::new(
                code::CONFLICT,
                "账号文件已变化，列表已刷新，请重新选择",
            ));
        }
        let profile = self
            .store
            .profiles
            .iter()
            .find(|p| p.id == id)
            .ok_or_else(|| AppError::new(code::ACCOUNT, "账号不存在"))?;
        auth_info(&profile.auth)?;
        Ok(profile.auth.clone())
    }
    /// Whether `switch_account` could switch now, were no gateway managing
    /// auth.json.
    pub fn check_switch(&mut self, id: &str, expected: &str) -> Result<()> {
        self.login_to_switch(id, expected).map(|_| ())
    }
    pub fn switch_account(&mut self, id: &str, expected: &str) -> Result<ViewState> {
        self.write_login(id, expected)?;
        self.state()
    }
    /// Writes the login of the saved account `id` over the auth.json at the
    /// revision `expected`; what it wrote, and what was there before.
    fn write_login(&mut self, id: &str, expected: &str) -> Result<(String, Option<Vec<u8>>)> {
        if crate::gateway::manages_auth(&self.data_dir, &self.home()) {
            return Err(AppError::new(
                code::GATEWAY_ACTIVE,
                "请先在网关页停用网关（或点“恢复配置”），再切换账号",
            ));
        }
        let raw = self.login_to_switch(id, expected)?;
        let path = self.home().join("auth.json");
        let previous = storage::read_user_optional(&path)?;
        if storage::revision(previous.as_deref()) != expected {
            return Err(AppError::new(code::CONFLICT, "账号文件已变化，请重新选择"));
        }
        storage::atomic_write_user(&path, raw.as_bytes(), Some(expected))?;
        Ok((raw, previous))
    }
    /// Switches to the saved ChatGPT account `id` while the official
    /// connection is on, which is that account's from then on.
    pub fn switch_official(&mut self, id: &str, expected: &str) -> Result<ViewState> {
        let (data, home) = (self.data_dir.clone(), self.home());
        self.switch_official_by(id, expected, |connected| {
            connected.hand_over(&data, &home, id)
        })
    }
    /// `hand_over` records whose the connection is. Where it cannot, the
    /// login that was there before is put back.
    fn switch_official_by(
        &mut self,
        id: &str,
        expected: &str,
        hand_over: impl FnOnce(crate::official::Connected) -> Result<()>,
    ) -> Result<ViewState> {
        let home = self.home();
        let connected =
            crate::official::Connected::read(&self.data_dir, &home)?.ok_or_else(|| {
                AppError::new(code::OFFICIAL_MODE, "请先关闭官方账号连接，再切换其他账号")
            })?;
        let account = self.state()?.accounts.into_iter().find(|a| a.id == id);
        if account.is_some_and(|account| account.kind != "chatgpt") {
            return Err(AppError::new(
                code::OFFICIAL_MODE,
                "API Key 账号不能用于官方连接，请先关闭官方连接再切换",
            ));
        }
        let (raw, previous) = self.write_login(id, expected)?;
        if let Err(error) = hand_over(connected) {
            put_back(&home.join("auth.json"), &raw, previous.as_deref())?;
            return Err(error);
        }
        self.state()
    }
    pub fn set_quota_refresh(&mut self, seconds: u64, expected: u64) -> Result<ViewState> {
        if seconds != 0 && !(10..=86400).contains(&seconds) {
            return Err(AppError::new(code::PREFERENCES, "刷新间隔需为 10–86400 秒"));
        }
        if self.store.preferences.quota_refresh_seconds != expected {
            return Err(AppError::new(code::CONFLICT, "额度刷新设置已变化，请重试"));
        }
        self.store.preferences.quota_refresh_seconds = seconds;
        if let Err(e) = self.persist() {
            self.store.preferences.quota_refresh_seconds = expected;
            return Err(e);
        }
        self.state()
    }
    pub fn set_preferences(&mut self, prefs: Preferences) -> Result<ViewState> {
        if prefs.quota_refresh_seconds != 0 && !(10..=86400).contains(&prefs.quota_refresh_seconds)
        {
            return Err(AppError::new(code::PREFERENCES, "刷新间隔需为 10–86400 秒"));
        }
        if !["system", "dark", "light"].contains(&prefs.theme.as_str()) {
            return Err(AppError::new(code::THEME, "主题无效"));
        }
        if !LANGUAGES.contains(&prefs.language.as_str()) {
            return Err(AppError::new(code::PREFERENCES, "语言无效"));
        }
        if !(1..=99).contains(&prefs.notices.quota_percent) {
            return Err(AppError::new(code::PREFERENCES, "额度提醒需为 1–99%"));
        }
        // Only the folders this save changes are checked: one that is missing
        // or was removed since must not keep the switches from being saved.
        let current = &self.store.preferences;
        for (chosen, kept, name) in [
            (&prefs.dsh_home, &current.dsh_home, "DSH 目录"),
            (&prefs.pi_home, &current.pi_home, "pi 目录"),
            (&prefs.grok_home, &current.grok_home, "Grok Build 目录"),
            (&prefs.claude_home, &current.claude_home, "Claude 配置目录"),
        ] {
            if chosen == kept {
                continue;
            }
            let path = Path::new(chosen);
            if !path.is_absolute() {
                return Err(AppError::new(code::PATH, &format!("{name}必须是绝对路径")));
            }
            storage::resolve_user_path(path)?;
        }
        let codex_home = if prefs.codex_home == current.codex_home {
            current.codex_home.clone()
        } else {
            let root = PathBuf::from(&prefs.codex_home);
            if !root.is_absolute() {
                return Err(AppError::new(code::PATH, "请选择已存在的 Codex 配置目录"));
            }
            let codex_managed = storage::managed_user_uid(&root)?.is_some();
            let resolved_root = storage::resolve_user_path(&root)?;
            if !storage::is_existing_user_dir(&resolved_root)? {
                return Err(AppError::new(code::PATH, "请选择已存在的 Codex 配置目录"));
            }
            let normalized: PathBuf = if codex_managed {
                resolved_root.components().collect()
            } else {
                std::fs::canonicalize(&resolved_root).map_err(storage::io_error)?
            };
            normalized.to_string_lossy().into()
        };
        if prefs.cli_path != current.cli_path
            && !prefs.cli_path.is_empty()
            && (!Path::new(&prefs.cli_path).is_absolute() || !Path::new(&prefs.cli_path).is_file())
        {
            return Err(AppError::new(
                code::CLI,
                "请选择 Codex CLI 可执行文件的绝对路径",
            ));
        }
        let old = self.store.clone();
        self.store.preferences = prefs;
        self.store.preferences.codex_home = codex_home;
        if let Err(e) = self.persist() {
            self.store = old;
            return Err(e);
        }
        self.state()
    }
}
/// Puts `previous` back at `path`, or nothing where there was nothing, as long
/// as the file still is what was `written` there: a login somebody else has
/// put in place since is not written over.
fn put_back(path: &Path, written: &str, previous: Option<&[u8]>) -> Result<()> {
    let ours = storage::revision(Some(written.as_bytes()));
    let conflict = || {
        AppError::new(
            code::CONFLICT,
            "官方连接未能改为新账号，登录文件随后又被其他程序修改，未还原；请核对 Codex 当前的登录",
        )
    };
    match previous {
        Some(bytes) => storage::atomic_write_user(path, bytes, Some(&ours)),
        None if storage::revision(storage::read_user_optional(path)?.as_deref()) == ours => {
            storage::remove_user_file(path)
        }
        None => return Err(conflict()),
    }
    .map_err(|error| {
        if error.code == code::CONFLICT {
            return conflict();
        }
        AppError::new(
            &error.code,
            &format!(
                "官方连接未能改为新账号，登录文件未能还原：{}",
                error.message
            ),
        )
    })
}
fn clean_name(name: &str) -> Result<String> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > 100 || name.chars().any(char::is_control) {
        Err(AppError::new(
            code::NAME,
            "名称需为 1–100 个字符，不能包含换行",
        ))
    } else {
        Ok(name.into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    impl Core {
        pub(super) fn add_api_key(&mut self, name: &str, key: &str) -> Result<String> {
            let raw =
                serde_json::to_string_pretty(&json!({"auth_mode":"apikey","OPENAI_API_KEY":key}))
                    .unwrap();
            self.import_raw(&raw, Some(clean_name(name)?))
        }
        fn read_config(&self) -> Result<crate::configuration::Document> {
            crate::configuration::read(
                crate::gateway::ClientId::Codex,
                &self.home(),
                &self.data_dir,
                false,
            )
        }
        fn save_config(
            &self,
            text: &str,
            expected: &str,
        ) -> Result<crate::configuration::Document> {
            crate::configuration::save(
                crate::gateway::ClientId::Codex,
                &self.home(),
                &self.data_dir,
                text,
                expected,
                false,
            )
        }
    }
    fn setup() -> (tempfile::TempDir, Core) {
        let t = tempfile::tempdir().unwrap();
        let h = t.path().join("codex");
        std::fs::create_dir(&h).unwrap();
        let c = Core::new(t.path().join("app"), h).unwrap();
        (t, c)
    }
    fn jwt(subject: &str) -> String {
        format!(
            "e30.{}.test",
            URL_SAFE_NO_PAD
                .encode(json!({"sub":subject,"email":"test@example.invalid"}).to_string())
        )
    }
    fn oauth(subject: &str, refresh: &str) -> String {
        json!({"auth_mode":"chatgpt","tokens":{"account_id":"workspace","id_token":jwt(subject),"access_token":jwt(subject),"refresh_token":refresh},"future":{"keep":true}}).to_string()
    }
    #[test]
    fn a_vault_as_large_as_an_import_may_leave_can_still_be_written() {
        let t = tempfile::tempdir().unwrap();
        let home = t.path().join("codex");
        std::fs::create_dir(&home).unwrap();
        let data = t.path().join("data");
        let mut core = Core::new(data.clone(), home.clone()).unwrap();
        let id = core.add_api_key("fixture", "sk-test").unwrap();
        core.store
            .extensions
            .insert("fixture".into(), "x".repeat(17 * 1024 * 1024).into());
        core.rename(&id, "renamed").unwrap();
        let reopened = Core::new(data, home).unwrap();
        assert_eq!(reopened.store.profiles[0].name, "renamed");
    }
    #[test]
    fn one_saved_account_that_makes_no_sense_leaves_the_others_and_the_login_readable() {
        let t = tempfile::tempdir().unwrap();
        let home = t.path().join("codex");
        std::fs::create_dir(&home).unwrap();
        let data = t.path().join("data");
        let mut core = Core::new(data.clone(), home.clone()).unwrap();
        let broken = core.add_api_key("broken", "sk-broken").unwrap();
        let kept = core.add_api_key("kept", "sk-kept").unwrap();
        core.store.profiles[0].auth = "{}".into();
        core.persist().unwrap();
        std::fs::write(
            home.join("auth.json"),
            json!({"auth_mode": "apikey", "OPENAI_API_KEY": "sk-kept"}).to_string(),
        )
        .unwrap();
        let mut core = Core::new(data, home).unwrap();
        let state = core.state().unwrap();
        let listed: Vec<_> = state
            .accounts
            .iter()
            .map(|account| (account.id.as_str(), account.current))
            .collect();
        assert_eq!(listed, [(broken.as_str(), false), (kept.as_str(), true)]);
        // Choosing it says what is wrong with it.
        let error = core
            .switch_account(&broken, &state.auth_revision)
            .unwrap_err();
        assert_eq!(error.code, code::AUTH);
    }
    #[test]
    fn a_quota_is_asked_with_the_saved_logins_and_with_the_one_codex_holds_that_is_not_saved() {
        let (_t, mut c) = setup();
        let saved = c
            .import_raw(&oauth("a", "old"), Some("work".into()))
            .unwrap();
        // Codex holds no login: the saved account is asked with as it was saved.
        let logins = c.quota_logins();
        assert_eq!(logins.len(), 1);
        assert_eq!(
            (logins[0].key.as_str(), logins[0].current),
            (saved.as_str(), false)
        );
        assert_eq!(logins[0].name, "work");
        assert_eq!(logins[0].workspace, "workspace");

        // A login nobody saved comes last. It is known by whose it is, which
        // is not shown, and named by its address with most of it left out.
        std::fs::write(c.home().join("auth.json"), oauth("b", "other")).unwrap();
        let logins = c.quota_logins();
        let keys = |logins: &[QuotaLogin]| -> Vec<String> {
            logins.iter().map(|login| login.key.clone()).collect()
        };
        assert_eq!(logins.len(), 2);
        assert_eq!(logins[0].key, saved);
        assert!(logins[1].current && !logins[0].current);
        assert_eq!(logins[1].name, "t***@example.invalid");
        let unsaved = logins[1].key.clone();
        assert_eq!(unsaved.len(), 64);
        assert!(!unsaved.contains("example") && unsaved != saved);
        // The same login is known the same way the next time, and another
        // one that is not saved either is not taken for it. Each file is of
        // another length, which tells them apart within one tick of a clock.
        assert_eq!(keys(&c.quota_logins()), keys(&logins));
        std::fs::write(c.home().join("auth.json"), oauth("c", "another")).unwrap();
        let other = c.quota_logins();
        assert_eq!(other.len(), 2);
        assert_ne!(other[1].key, unsaved);

        // The saved account signed in to is the one marked, under its own ID.
        std::fs::write(c.home().join("auth.json"), oauth("a", "renewed-login")).unwrap();
        let logins = c.quota_logins();
        assert_eq!(keys(&logins), [saved]);
        assert!(logins[0].current);
        // Nothing was imported or written on the way.
        assert_eq!(c.store.profiles.len(), 1);
        assert_eq!(
            std::fs::read_to_string(c.home().join("auth.json")).unwrap(),
            oauth("a", "renewed-login")
        );
    }
    #[test]
    fn switches_preserve_config_and_unknown_auth_fields() {
        let (_t, mut c) = setup();
        let cfg = b"# keep\nmodel='test'\n[plugins.example]\nenabled=true\n";
        std::fs::write(c.home().join("config.toml"), cfg).unwrap();
        let a = c.import_raw(&oauth("a", "old"), Some("A".into())).unwrap();
        let b = c.add_api_key("B", "test-key").unwrap();
        for id in [&a, &b, &a] {
            let rev = c.state().unwrap().auth_revision;
            assert!(c
                .switch_account(id, &rev)
                .unwrap()
                .accounts
                .iter()
                .any(|p| p.current && p.id == *id));
            assert_eq!(std::fs::read(c.home().join("config.toml")).unwrap(), cfg);
        }
        let v: Value =
            serde_json::from_slice(&std::fs::read(c.home().join("auth.json")).unwrap()).unwrap();
        assert_eq!(v["future"]["keep"], true);
    }
    #[test]
    fn a_connection_that_is_not_handed_over_leaves_the_login_it_was_for() {
        let (t, mut c) = setup();
        let (data, home) = (t.path().join("app"), c.home());
        let config = home.join("config.toml");
        let auth = home.join("auth.json");
        std::fs::write(
            &config,
            "model_provider='custom'\n[model_providers.custom]\nbase_url='https://api.example.invalid/v1'\n",
        )
        .unwrap();
        let a = c.import_raw(&oauth("a", "one"), None).unwrap();
        let b = c.import_raw(&oauth("b", "another"), None).unwrap();
        let revision = storage::revision(Some(&std::fs::read(&config).unwrap()));
        crate::official::enable_with_switch(&data, &c.home(), &a, &revision, || {
            c.switch_account(&a, "missing").map(|_| ())
        })
        .unwrap();
        let record = std::fs::read(data.join("official-mode.json")).unwrap();
        let refuse = || Err(AppError::new(code::IO, "写入失败"));
        let current = std::fs::read(&auth).unwrap();
        let revision = storage::revision(Some(&current));
        let error = c
            .switch_official_by(&b, &revision, |_| refuse())
            .unwrap_err();
        assert_eq!(error.message, "写入失败");
        assert_eq!(std::fs::read(&auth).unwrap(), current);

        // Codex wrote its file meanwhile: that is not written over.
        let error = c
            .switch_official_by(&b, &revision, |_| {
                std::fs::write(&auth, oauth("b", "renewed meanwhile")).unwrap();
                refuse()
            })
            .unwrap_err();
        assert_eq!(error.code, code::CONFLICT);
        assert_eq!(
            std::fs::read_to_string(&auth).unwrap(),
            oauth("b", "renewed meanwhile")
        );

        // Nor is it said to have been where the file could not be put back
        // for another reason.
        std::fs::write(&auth, &current).unwrap();
        let error = c
            .switch_official_by(&b, &revision, |_| {
                std::fs::remove_file(&auth).unwrap();
                std::fs::create_dir(&auth).unwrap();
                refuse()
            })
            .unwrap_err();
        assert_ne!(error.code, code::CONFLICT);
        assert!(error
            .message
            .starts_with("官方连接未能改为新账号，登录文件未能还原："));
        std::fs::remove_dir(&auth).unwrap();
        std::fs::write(&auth, &current).unwrap();

        // Codex's configuration was changed while the login was written: the
        // connection is not what it was, and stays the account's it was.
        let connected = std::fs::read(&config).unwrap();
        let error = c
            .switch_official_by(&b, &revision, |connected| {
                std::fs::write(&config, "model_provider = 'custom'\n").unwrap();
                connected.hand_over(&data, &home, &b)
            })
            .unwrap_err();
        assert_eq!(error.message, "官方账号配置已被外部修改");
        assert_eq!(std::fs::read(&auth).unwrap(), current);
        std::fs::write(&config, connected).unwrap();

        // There was no login before, and there is none again.
        std::fs::remove_file(&auth).unwrap();
        c.switch_official_by(&b, "missing", |_| refuse())
            .unwrap_err();
        assert!(!auth.exists());
        assert_eq!(
            std::fs::read(data.join("official-mode.json")).unwrap(),
            record
        );

        // A record somebody else wrote since it was looked at stays as it is.
        let error = c
            .switch_official_by(&b, "missing", |connected| {
                std::fs::write(data.join("official-mode.json"), b"{}").unwrap();
                connected.hand_over(&data, &home, &b)
            })
            .unwrap_err();
        assert_eq!(error.code, code::CONFLICT);
        assert!(!auth.exists());
    }
    #[test]
    fn refreshed_tokens_survive_roundtrip_and_different_identity_is_not_overwritten() {
        let (_t, mut c) = setup();
        let a = c.import_raw(&oauth("a", "old"), None).unwrap();
        c.switch_account(&a, "missing").unwrap();
        // Another length: rewritten in place within one tick of a coarse clock,
        // only the length tells the two apart.
        std::fs::write(c.home().join("auth.json"), oauth("a", "newer")).unwrap();
        c.state().unwrap();
        std::fs::write(c.home().join("auth.json"), oauth("b", "other")).unwrap();
        let s = c.state().unwrap();
        assert_eq!(s.current_state, "saved");
        assert_eq!(s.accounts.len(), 2);
        c.switch_account(&a, &s.auth_revision).unwrap();
        assert!(std::fs::read_to_string(c.home().join("auth.json"))
            .unwrap()
            .contains("new"));
    }
    #[test]
    fn explicit_new_login_is_not_replaced_by_unchanged_disk_credentials() {
        let (t, mut c) = setup();
        let a = c.import_raw(&oauth("a", "old"), None).unwrap();
        c.switch_account(&a, "missing").unwrap();
        let before = std::fs::read(c.home().join("auth.json")).unwrap();
        c.import_raw(&oauth("a", "new-login"), None).unwrap();
        c.state().unwrap();
        assert_eq!(std::fs::read(c.home().join("auth.json")).unwrap(), before);
        let mut reopened = Core::new(t.path().join("app"), c.home()).unwrap();
        let revision = reopened.state().unwrap().auth_revision;
        reopened.switch_account(&a, &revision).unwrap();
        assert_eq!(
            std::fs::read_to_string(c.home().join("auth.json")).unwrap(),
            oauth("a", "new-login")
        );
        std::fs::write(c.home().join("auth.json"), oauth("a", "external-refresh")).unwrap();
        reopened.state().unwrap();
        assert!(reopened.store.profiles[0].auth.contains("external-refresh"));
    }
    #[test]
    fn conflicts_do_not_overwrite_external_files() {
        let (_t, mut c) = setup();
        let a = c.add_api_key("A", "test").unwrap();
        std::fs::write(c.home().join("auth.json"), "external").unwrap();
        assert_eq!(
            c.switch_account(&a, "missing").unwrap_err().code,
            code::CONFLICT
        );
        assert_eq!(
            std::fs::read_to_string(c.home().join("auth.json")).unwrap(),
            "external"
        );
        let d = c.read_config().unwrap();
        std::fs::write(c.home().join("config.toml"), "model='external'").unwrap();
        assert!(c.save_config("model='draft'", &d.revision).is_err());
    }
    #[test]
    fn config_roundtrip_keeps_exact_text_and_auth() {
        let (_t, mut c) = setup();
        let a = c.add_api_key("A", "test").unwrap();
        c.switch_account(&a, "missing").unwrap();
        let before = c.state().unwrap().auth_revision;
        let text = "# comment\r\nmodel = 'gpt-example'\r\n[future]\r\nvalue = [1, 2]\r\n";
        let d = c.save_config(text, "missing").unwrap();
        assert_eq!(d.text, text);
        assert_eq!(before, c.state().unwrap().auth_revision);
        assert!(c.save_config("x=[", &d.revision).is_err());
        assert_eq!(c.read_config().unwrap().text, text);
    }
    #[test]
    fn import_validation_dedup_and_no_tokens_in_state() {
        let (_t, mut c) = setup();
        assert!(c.import_raw("{}", None).is_err());
        let a = c.add_api_key("A", "SENSITIVE_TEST_ONLY").unwrap();
        let b = c.add_api_key("B", "SENSITIVE_TEST_ONLY").unwrap();
        assert_eq!(a, b);
        assert_eq!(c.state().unwrap().accounts.len(), 1);
        assert!(!serde_json::to_string(&c.state().unwrap())
            .unwrap()
            .contains("SENSITIVE_TEST_ONLY"));
    }
    #[test]
    fn first_launch_only_imports_once() {
        let (t, mut c) = setup();
        let a = c.add_api_key("A", "test").unwrap();
        c.switch_account(&a, "missing").unwrap();
        assert!(!c.data_dir.join("previous-auth.json").exists());
        assert_eq!(c.delete("nonexistent").unwrap_err().code, code::ACCOUNT);
        c.delete(&a).unwrap();
        assert!(!c.home().join("auth.json").exists());
        let mut reopened = Core::new(t.path().join("app"), c.home()).unwrap();
        assert!(reopened.state().unwrap().accounts.is_empty());
        assert_eq!(reopened.state().unwrap().current_state, "missing");

        // Deleting a non-current account preserves the active auth.json of another account.
        let b = reopened.add_api_key("B", "key-b").unwrap();
        let c_id = reopened.add_api_key("C", "key-c").unwrap();
        reopened.switch_account(&b, "missing").unwrap();
        reopened.delete(&c_id).unwrap();
        assert!(reopened.home().join("auth.json").exists());
        assert_eq!(reopened.state().unwrap().accounts.len(), 1);

        // Gateway-active and official-mode busy states reject deletion and preserve accounts.json.
        let official_marker = reopened.data_dir.join("official-mode.json");
        std::fs::write(
            &official_marker,
            serde_json::to_vec(&json!({
                "version": 1,
                "enabled": true,
                "path": reopened.home().join("config.toml"),
                "stage": "enabled",
                "fields": [
                    { "key": "base_url", "original": null, "managed": null },
                    { "key": "experimental_bearer_token", "original": null, "managed": null },
                    { "key": "supports_websockets", "original": null, "managed": null }
                ],
                "accountId": b
            }))
            .unwrap(),
        )
        .unwrap();
        assert_eq!(reopened.delete(&b).unwrap_err().code, code::OFFICIAL_MODE);
        std::fs::remove_file(&official_marker).unwrap();

        // Symlink / file removal failure aborts deletion and preserves accounts.json.
        #[cfg(unix)]
        {
            let auth_file = reopened.home().join("auth.json");
            let target_file = reopened.home().join("auth-target.json");
            std::fs::rename(&auth_file, &target_file).unwrap();
            std::os::unix::fs::symlink(&target_file, &auth_file).unwrap();
            assert_eq!(reopened.delete(&b).unwrap_err().code, code::SYMLINK);
            std::fs::remove_file(&auth_file).unwrap();
            std::fs::rename(&target_file, &auth_file).unwrap();
            let verify_reopened = Core::new(t.path().join("app"), reopened.home()).unwrap();
            assert_eq!(verify_reopened.store.profiles.len(), 1);
        }
    }
    #[test]
    fn bearer_provider_without_account_does_not_report_missing_auth() {
        let (_t, mut core) = setup();
        assert_eq!(core.state().unwrap().auth_sync.unwrap().state, "missing");
        let config = "model_provider='custom'\n[model_providers.custom]\nexperimental_bearer_token='fixture-token'\nrequires_openai_auth=true\n";
        std::fs::write(core.home().join("config.toml"), config).unwrap();
        for _ in 0..2 {
            let state = core.state().unwrap();
            assert!(state.auth_sync.is_none());
            assert!(state.accounts.is_empty());
        }
        assert!(!core.home().join("auth.json").exists());
        std::fs::write(core.home().join("auth.json"), "broken").unwrap();
        assert_eq!(core.state().unwrap().auth_sync.unwrap().state, "invalid");
        std::fs::remove_file(core.home().join("auth.json")).unwrap();
        assert!(core.state().unwrap().auth_sync.is_none());
        std::fs::write(core.home().join("config.toml"), "").unwrap();
        assert_eq!(core.state().unwrap().auth_sync.unwrap().state, "missing");
    }
    #[test]
    fn monitor_adds_and_updates_preserving_identity_name_and_unknown_fields() {
        let (_t, mut c) = setup();
        let path = c.home().join("auth.json");
        let cfg = b"# never change\nmodel='fixture'\n";
        std::fs::write(c.home().join("config.toml"), cfg).unwrap();
        std::fs::write(&path, oauth("a", "first")).unwrap();
        let first = c.state().unwrap();
        let id = first.accounts[0].id.clone();
        assert_eq!(first.auth_sync.unwrap().state, "added");
        c.rename(&id, "Personal name").unwrap();
        let raw = oauth("a", "refreshed");
        std::fs::write(&path, &raw).unwrap();
        let next = c.state().unwrap();
        assert_eq!(next.accounts[0].name, "Personal name");
        assert_eq!(next.accounts[0].id, id);
        assert_eq!(c.store.profiles[0].auth, raw);
        let stored = std::fs::read(c.data_dir.join("accounts.json")).unwrap();
        assert_eq!(c.state().unwrap(), next);
        assert_eq!(
            std::fs::read(c.data_dir.join("accounts.json")).unwrap(),
            stored
        );
        assert_eq!(std::fs::read(c.home().join("config.toml")).unwrap(), cfg);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), raw);
        let mut other: Value = serde_json::from_str(&oauth("a", "workspace2")).unwrap();
        other["tokens"]["account_id"] = json!("other-workspace");
        std::fs::write(&path, other.to_string()).unwrap();
        assert_eq!(c.state().unwrap().accounts.len(), 2);
    }
    #[test]
    fn old_credentials_are_retained_across_restart_and_can_be_explicitly_applied() {
        let (t, mut c) = setup();
        let path = c.home().join("auth.json");
        let version = |time: &str, token: &str| {
            let mut v: Value = serde_json::from_str(&oauth("a", token)).unwrap();
            v["last_refresh"] = json!(time);
            v.to_string()
        };
        let newer = version("2026-09-28T10:00:00Z", "newer");
        let old = version("2026-09-27T10:00:00Z", "old");
        std::fs::write(&path, &newer).unwrap();
        let id = c.state().unwrap().accounts[0].id.clone();
        std::fs::write(&path, &old).unwrap();
        assert_eq!(c.state().unwrap().auth_sync.unwrap().state, "older");
        assert_eq!(c.store.profiles[0].auth, newer);
        let mut c = Core::new(t.path().join("app"), c.home()).unwrap();
        let state = c.state().unwrap();
        assert_eq!(state.auth_sync.unwrap().state, "older");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), old);
        c.switch_account(&id, &state.auth_revision).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), newer);
        let issued = |n| {
            let token = format!(
                "e30.{}.test",
                URL_SAFE_NO_PAD.encode(json!({"sub":"a","iat":n}).to_string())
            );
            json!({"tokens":{"access_token":token}}).to_string()
        };
        assert!(older(&issued(100), &issued(200)));
        assert!(!older(&issued(300), &issued(200)));
        assert!(!older(&oauth("a", "no-time"), &newer));
        assert!(older(
            r#"{"last_refresh":"2026-09-28T01:00:00.001Z"}"#,
            r#"{"last_refresh":"2026-09-28T01:00:00.002Z"}"#,
        ));
    }
    #[test]
    fn invalid_files_deletion_and_failed_persistence_preserve_the_vault() {
        let (_t, mut c) = setup();
        let path = c.home().join("auth.json");
        std::fs::write(&path, oauth("a", "original")).unwrap();
        let first = c.state().unwrap();
        let id = first.accounts[0].id.clone();
        std::fs::write(&path, "{").unwrap();
        assert_eq!(c.state().unwrap().accounts.len(), 1);
        std::fs::remove_file(&path).unwrap();
        assert_eq!(c.state().unwrap().accounts.len(), 1);
        std::fs::write(&path, oauth("a", "original")).unwrap();
        let recovered = c.state().unwrap();
        assert_eq!(recovered.auth_sync.unwrap().state, "synced");
        assert_eq!(
            recovered.accounts[0].updated_at,
            first.accounts[0].updated_at
        );
        c.delete(&id).unwrap();
        assert!(c.state().unwrap().accounts.is_empty());
        std::fs::write(&path, oauth("a", "new-version")).unwrap();
        assert_eq!(c.state().unwrap().accounts.len(), 1);
        let stored = c.store.clone();
        let vault = c.data_dir.join("accounts.json");
        std::fs::remove_file(&vault).unwrap();
        std::fs::create_dir(&vault).unwrap();
        std::fs::write(&path, oauth("b", "second")).unwrap();
        assert!(c.state().is_err());
        assert_eq!(c.store.profiles.len(), stored.profiles.len());
        assert_eq!(
            c.store.observed_auth_revisions,
            stored.observed_auth_revisions
        );
        std::fs::remove_dir(&vault).unwrap();
        c.persist().unwrap();
        assert_eq!(c.state().unwrap().accounts.len(), 2);
    }
    #[test]
    fn source_reports_independent_auth() {
        assert!(has_inline_token(Some(
            b"model_provider='custom'\n[model_providers.custom]\nrequires_openai_auth=true\nexperimental_bearer_token='secret'"
        )));
        assert!(!has_inline_token(Some(
            b"cli_auth_credentials_store='keyring'"
        )));
    }
    #[test]
    fn writes_fail_without_changing_current() {
        let (_t, mut c) = setup();
        let a = c.add_api_key("A", "test").unwrap();
        std::fs::create_dir(c.home().join("auth.json")).unwrap();
        assert!(c.switch_account(&a, "missing").is_err());
        assert!(c.home().join("auth.json").is_dir());
    }
    #[test]
    fn invalid_toml_error_has_location_without_source() {
        let err = validate_config("model = 'secret\n").unwrap_err();
        assert!(err.line.is_some());
        assert!(!err.message.contains("secret"));
    }
    #[cfg(unix)]
    #[test]
    fn private_modes_and_symlink_protection() {
        use std::os::unix::fs::{symlink, PermissionsExt};
        let (t, mut c) = setup();
        let a = c.add_api_key("A", "test").unwrap();
        c.switch_account(&a, "missing").unwrap();
        assert_eq!(
            std::fs::metadata(c.home().join("auth.json"))
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o600
        );
        assert_eq!(
            std::fs::metadata(t.path().join("app"))
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o700
        );
        std::fs::remove_file(c.home().join("auth.json")).unwrap();
        symlink(t.path().join("victim"), c.home().join("auth.json")).unwrap();
        assert!(c.state().is_err());
        assert!(!t.path().join("victim").exists());
    }
    #[cfg(unix)]
    #[test]
    fn set_preferences_rejects_symlinks_in_managed_user_homes_before_canonicalize() {
        use std::os::unix::fs::symlink;
        let (t, mut c) = setup();
        let alice = t.path().join("alice");
        let real_codex = alice.join("real-codex");
        let root_target = t.path().join("root-secret");
        std::fs::create_dir_all(&real_codex).unwrap();
        std::fs::create_dir_all(&root_target).unwrap();
        let linked_codex = alice.join("linked-codex");
        symlink(&root_target, &linked_codex).unwrap();
        let linked_claude = alice.join("linked-claude");
        symlink(&root_target, &linked_claude).unwrap();

        let mut base = c.preferences();
        base.pi_home = alice.join(".pi").join("agent").to_string_lossy().into();
        storage::with_simulated_euid(
            0,
            &[(&alice, 1000, 1000), (&real_codex, 1000, 1000)],
            || {
                let mut bad_codex = base.clone();
                bad_codex.codex_home = linked_codex.to_string_lossy().into();
                assert_eq!(
                    c.set_preferences(bad_codex).unwrap_err().code,
                    code::SYMLINK
                );

                let mut bad_claude = base.clone();
                bad_claude.codex_home = real_codex.to_string_lossy().into();
                bad_claude.claude_home = linked_claude.to_string_lossy().into();
                assert_eq!(
                    c.set_preferences(bad_claude).unwrap_err().code,
                    code::SYMLINK
                );

                let mut bad_grok = base.clone();
                bad_grok.codex_home = real_codex.to_string_lossy().into();
                bad_grok.grok_home = linked_claude.join("grok").to_string_lossy().into();
                assert_eq!(c.set_preferences(bad_grok).unwrap_err().code, code::SYMLINK);

                let mut bad_dsh = base.clone();
                bad_dsh.codex_home = real_codex.to_string_lossy().into();
                bad_dsh.dsh_home = linked_claude.join("dsh").to_string_lossy().into();
                assert_eq!(c.set_preferences(bad_dsh).unwrap_err().code, code::SYMLINK);

                let mut bad_pi = base.clone();
                bad_pi.codex_home = real_codex.to_string_lossy().into();
                bad_pi.pi_home = linked_claude.join("pi").to_string_lossy().into();
                assert_eq!(c.set_preferences(bad_pi).unwrap_err().code, code::SYMLINK);

                let mut valid = base.clone();
                valid.codex_home = real_codex.to_string_lossy().into();
                valid.claude_home = alice.join(".claude").to_string_lossy().into();
                valid.grok_home = alice.join(".grok").to_string_lossy().into();
                valid.dsh_home = alice.join(".dsh").to_string_lossy().into();
                let updated = c.set_preferences(valid).unwrap();
                assert_eq!(
                    updated.preferences.codex_home,
                    real_codex.to_string_lossy().as_ref()
                );

                // Deleting a profile whose auth.json lives in a managed user tree unlinks via
                // `remove_user_file` and rejects foreign-owned or symlinked `auth.json`.
                let key_id = c.add_api_key("alice-key", "sk-fixture-alice").unwrap();
                c.switch_account(&key_id, "missing").unwrap();
                assert!(real_codex.join("auth.json").is_file());
                c.delete(&key_id).unwrap();
                assert!(!real_codex.join("auth.json").exists());
            },
        );
    }
    #[test]
    fn preferences_saved_before_pi_take_its_default_directory() {
        let saved = serde_json::json!({
            "codexHome": "/fixture/.codex",
            "claudeHome": "/fixture/.claude",
            "grokHome": "/fixture/.grok",
            "dshHome": "/fixture/.dsh",
            "cliPath": "",
            "theme": "system",
        });
        let prefs: Preferences = serde_json::from_value(saved.clone()).unwrap();
        assert_eq!(prefs.pi_home, crate::gateway::pi_home());
        let mut chosen = saved;
        chosen["piHome"] = "/fixture/.pi/agent".into();
        let prefs: Preferences = serde_json::from_value(chosen).unwrap();
        assert_eq!(prefs.pi_home, "/fixture/.pi/agent");
        assert_eq!(
            serde_json::to_value(&prefs).unwrap()["piHome"],
            "/fixture/.pi/agent"
        );
    }
    #[test]
    fn a_relative_pi_directory_is_refused() {
        let (_t, mut c) = setup();
        let mut prefs = c.preferences();
        prefs.pi_home = "relative/agent".into();
        assert_eq!(c.set_preferences(prefs).unwrap_err().code, code::PATH);
    }
    #[test]
    fn switches_save_without_a_codex_directory_and_a_new_one_is_still_checked() {
        let t = tempfile::tempdir().unwrap();
        // A first launch on a machine where Codex never ran.
        let mut c = Core::new(t.path().join("app"), t.path().join("missing-codex")).unwrap();
        let mut prefs = c.preferences();
        prefs.auto_check_updates = false;
        prefs.system_notifications = false;
        prefs.theme = "dark".into();
        let saved = c.set_preferences(prefs).unwrap().preferences;
        assert!(!saved.auto_check_updates && !saved.system_notifications);
        assert_eq!(saved.codex_home, c.preferences().codex_home);

        let mut moved = c.preferences();
        moved.codex_home = t.path().join("still-missing").to_string_lossy().into();
        assert_eq!(c.set_preferences(moved).unwrap_err().code, code::PATH);
        let mut cli = c.preferences();
        cli.cli_path = "relative/codex".into();
        assert_eq!(c.set_preferences(cli).unwrap_err().code, code::CLI);
        let mut theme = c.preferences();
        theme.theme = "sepia".into();
        assert_eq!(c.set_preferences(theme).unwrap_err().code, code::THEME);
    }
}

#[cfg(test)]
#[path = "core_token_order_tests.rs"]
mod token_order_tests;

#[cfg(test)]
#[path = "auth_refresh_identity_tests.rs"]
mod auth_refresh_identity_tests;

#[cfg(test)]
#[path = "core_api_gateway_tests.rs"]
mod api_gateway_tests;

#[cfg(test)]
#[path = "core_subscription_tests.rs"]
mod subscription_tests;
