//! Account providers: a provider that is an account the user signed in to
//! elsewhere rather than an address and a key. A ChatGPT account provider is
//! bound to a login of Vela's account list and sends what Codex sends with
//! such a login to ChatGPT's Codex backend; a DeepSeek account provider sends
//! DeepSeek Harness's own login to DeepSeek's tools.
//!
//! Every request reads the login as it stands on disk then, and Vela never
//! renews or makes one: a login that ended leaves its provider to no request
//! until the user signs in again where the login is kept.
use super::dsh::official::{self, ApiKey};
use super::english::{english, English};
use super::model::{Provider, ProviderKind};
use crate::core::SavedLogin;
use hyper::header::{self, HeaderMap, HeaderValue};
use parking_lot::Mutex;
use serde::Serialize;
use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant, SystemTime},
};
type PathState = crate::auth_cache::PathState;

/// Where ChatGPT's Codex backend answers what Codex sends with a ChatGPT login.
pub(super) const CHATGPT_BASE: &str = "https://chatgpt.com/backend-api/codex";
/// DeepSeek's own API, its tools among it.
pub(super) const DEEPSEEK_BASE: &str = "https://api.deepseek.com";
/// What Codex names itself to the backend as, where the client named nothing.
const ORIGINATOR: &str = "codex_cli_rs";
pub(super) const CHATGPT_EXPIRED: &str =
    "ChatGPT 登录已过期，请在 Codex 官方模式下使用一次或重新登录该账号";
pub(super) const CHATGPT_MISSING: &str = "绑定的 ChatGPT 账号已不在账号列表中，请重新选择";
pub(super) const DEEPSEEK_SIGNED_OUT: &str = "请在 DeepSeek Harness 中重新登录";
/// Why a provider that follows DSH's key is sent none where its address is not
/// DeepSeek's own.
pub(super) const FOLLOWED_AWAY: &str =
    "使用 DeepSeek Harness 的 Key 的供应商只能连接 https://api.deepseek.com";
/// What an agent is told of a login that cannot be sent, by the message the
/// provider's page shows of it.
pub(super) fn told(reason: &str) -> English {
    match reason {
        CHATGPT_EXPIRED => english!(
            "The ChatGPT login of this provider has expired; use the account in Codex once or sign in to it again."
        ),
        CHATGPT_MISSING => english!(
            "The ChatGPT account of this provider is no longer in Vela's list; choose another."
        ),
        DEEPSEEK_SIGNED_OUT => english!("Sign in again in DeepSeek Harness."),
        FOLLOWED_AWAY => english!(
            "A provider that uses DeepSeek Harness's key may only be at https://api.deepseek.com."
        ),
        official::NO_KEY => {
            english!("DeepSeek Harness has no DeepSeek key yet; enter one there.")
        }
        _ => english!("This provider's login cannot be used; check it in Vela."),
    }
}
/// How long the DSH version found installed is taken to stand.
const VERSION_FOR: Duration = Duration::from_secs(10 * 60);

/// What of a ChatGPT login's path Codex's backend serves under its own
/// address: the paths Codex itself sends there, with or without `/v1`.
fn chatgpt_path(path: &str) -> Option<&str> {
    let path = path.trim_end_matches('/');
    let rest = path
        .strip_prefix("/v1")
        .filter(|rest| rest.starts_with('/'))
        .unwrap_or(path);
    matches!(
        rest,
        "/responses"
            | "/responses/compact"
            | "/alpha/search"
            | "/images/generations"
            | "/images/edits"
            | "/memories/trace_summarize"
            | "/models"
    )
    .then_some(rest)
}
/// Whether `path` is one of DeepSeek Harness's tools an account serves:
/// search, fetch, speech to text and text to speech.
fn deepseek_path(path: &str) -> bool {
    matches!(
        path,
        "/v1/tools/search" | "/v1/tools/fetch" | "/v1/tools/asr" | "/v1/tools/tts"
    )
}

/// The login an account provider sends as, read for one request.
#[derive(Clone)]
pub(super) struct Login {
    secret: Secret,
    /// Whose the login is: a connection opened as one goes on only as it.
    identity: String,
}
#[derive(Clone)]
enum Secret {
    Chatgpt {
        access_token: String,
        account_id: String,
    },
    Deepseek {
        token: String,
        version: Option<String>,
    },
}
impl Login {
    pub(super) fn identity(&self) -> &str {
        &self.identity
    }
    /// Puts the login on a request to its vendor, in the place of the
    /// credential the client sent the gateway. The client's other headers,
    /// Codex's `x-codex-*` among them, go on as they came.
    pub(super) fn authenticate(&self, headers: &mut HeaderMap) -> Result<(), ()> {
        headers.remove(header::AUTHORIZATION);
        headers.remove("x-api-key");
        headers.remove("x-goog-api-key");
        let value = |text: &str| HeaderValue::from_str(text).map_err(|_| ());
        match &self.secret {
            Secret::Chatgpt {
                access_token,
                account_id,
            } => {
                let mut bearer = value(&format!("Bearer {access_token}"))?;
                bearer.set_sensitive(true);
                headers.insert(header::AUTHORIZATION, bearer);
                if account_id.is_empty() {
                    headers.remove("chatgpt-account-id");
                } else {
                    headers.insert("chatgpt-account-id", value(account_id)?);
                }
                if !headers.contains_key("originator") {
                    headers.insert("originator", HeaderValue::from_static(ORIGINATOR));
                }
            }
            Secret::Deepseek { token, version } => {
                let mut token = value(token)?;
                token.set_sensitive(true);
                headers.insert("x-dsh-auth-token", token);
                headers.insert("x-client-platform", HeaderValue::from_static(platform()));
                match version {
                    Some(version) => {
                        headers.insert("x-client-version", value(version)?);
                    }
                    None => {
                        headers.remove("x-client-version");
                    }
                }
            }
        }
        Ok(())
    }
}
/// The platform DeepSeek Harness names itself on: its desktop app's where
/// Vela runs on the desktop, the web's elsewhere.
pub(super) fn platform() -> &'static str {
    if cfg!(target_os = "macos") {
        "desktop-mac"
    } else if cfg!(windows) {
        "desktop-win"
    } else {
        "web"
    }
}

/// The logins a gateway's account providers are read from, each file read
/// again whenever it changed, and the DeepSeek logins DeepSeek turned away.
#[derive(Default)]
pub(super) struct Logins {
    vault: Mutex<Option<Vault>>,
    dsh: Mutex<crate::auth_cache::Cache<Option<String>>>,
    /// Digests of the DeepSeek tokens answered as no longer valid.
    rejected: Mutex<HashSet<String>>,
    version: Mutex<Option<(PathBuf, Instant, Option<String>)>>,
    key: Mutex<Option<HeldKey>>,
    /// Held while a gateway's providers are brought to the key DSH holds.
    pub(super) look: Mutex<()>,
    /// Where tests have both vendors answer, in place of their own addresses.
    #[cfg(test)]
    pub(super) base: Mutex<Option<String>>,
}
#[derive(Clone, Copy, PartialEq, Eq)]
struct Stamp(u64, Option<SystemTime>);
/// DeepSeek's own key as DSH at `home` last held it, with how the files that
/// say so stood then. A file that could not be looked at is read every time.
struct HeldKey {
    home: PathBuf,
    stood: Option<Vec<PathState>>,
    key: Result<ApiKey, &'static str>,
}
/// The account list as last read: where, as it stood then, and its logins.
type Vault = (PathBuf, Stamp, Arc<Vec<SavedLogin>>);
impl Logins {
    /// Where the vendor of `kind` answers.
    fn base(&self, kind: ProviderKind) -> String {
        #[cfg(test)]
        if let Some(base) = self.base.lock().clone() {
            return base;
        }
        match kind {
            ProviderKind::ChatgptAccount => CHATGPT_BASE.into(),
            ProviderKind::DeepseekAccount => DEEPSEEK_BASE.into(),
        }
    }
    /// The ChatGPT logins the account list at `vault` holds now.
    pub(super) fn chatgpt(&self, vault: &Path) -> Arc<Vec<SavedLogin>> {
        let stamp = std::fs::metadata(vault)
            .ok()
            .map(|m| Stamp(m.len(), m.modified().ok()));
        let Some(stamp) = stamp else {
            *self.vault.lock() = None;
            return Arc::default();
        };
        if let Some((path, saved, logins)) = &*self.vault.lock() {
            if path == vault && *saved == stamp {
                return logins.clone();
            }
        }
        let logins = Arc::new(crate::core::saved_chatgpt_logins(vault));
        let after = std::fs::metadata(vault)
            .ok()
            .map(|m| Stamp(m.len(), m.modified().ok()));
        // A list written while it was read is read again next time.
        *self.vault.lock() =
            (after == Some(stamp)).then(|| (vault.to_owned(), stamp, logins.clone()));
        logins
    }
    /// The token of the DeepSeek account DSH at `home` is signed in to,
    /// unless DeepSeek turned it away.
    fn deepseek(&self, home: &Path) -> Result<String, &'static str> {
        let token = self
            .dsh
            .lock()
            .read_user(&super::dsh::official::credentials_path(home), |bytes| {
                let raw = bytes.and_then(|bytes| String::from_utf8(bytes).ok());
                super::dsh::official::account_token_in(raw.as_deref()).ok()
            })
            .ok()
            .and_then(|token| (*token).clone())
            .ok_or(DEEPSEEK_SIGNED_OUT)?;
        if self
            .rejected
            .lock()
            .contains(&crate::storage::digest(token.as_bytes()))
        {
            return Err(DEEPSEEK_SIGNED_OUT);
        }
        Ok(token)
    }
    /// DeepSeek's own key as DSH at `home` holds it now, or why there is none
    /// to send (`official::api_key`).
    pub(super) fn api_key(&self, home: &Path) -> Result<ApiKey, &'static str> {
        let stand = || -> Option<Vec<PathState>> {
            let files = official::key_files(home);
            files
                .iter()
                .map(|path| crate::auth_cache::user_path_state(path))
                .collect()
        };
        let stood = stand();
        if let Some(held) = &*self.key.lock() {
            if stood.is_some() && held.home == home && held.stood == stood {
                return held.key.clone();
            }
        }
        let key = official::api_key(home);
        // Files written while they were read are read again next time.
        let stood = stood.filter(|stood| stand().as_ref() == Some(stood));
        *self.key.lock() = Some(HeldKey {
            home: home.to_owned(),
            stood,
            key: key.clone(),
        });
        key
    }
    /// The key `api_key` last answered with. Nothing is read.
    pub(super) fn held_key(&self) -> Option<String> {
        let held = self.key.lock();
        held.as_ref()?
            .key
            .as_ref()
            .ok()
            .map(|held| held.key.clone())
    }
    /// The version of DSH installed for `home`, looked for at most every
    /// few minutes: finding it reads files all over.
    fn dsh_version(&self, home: &Path) -> Option<String> {
        if let Some((path, at, version)) = &*self.version.lock() {
            if path == home && at.elapsed() < VERSION_FOR {
                return version.clone();
            }
        }
        let version =
            super::dsh::official::installed_version(home).map(|version| version.to_string());
        *self.version.lock() = Some((home.to_owned(), Instant::now(), version.clone()));
        version
    }
}

/// Whether a ChatGPT login ended by `now`, in Unix seconds. One that says
/// nothing of its end is taken to stand: the backend has the last word.
fn expired(login: &SavedLogin, now: u64) -> bool {
    login.expires_at.is_some_and(|exp| exp <= now)
}

/// How a provider's login stands, as its view shows it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountStatus {
    /// The login of the account list a ChatGPT account is bound to, or may be.
    pub id: Option<String>,
    /// The account as the user knows it: its name, with its address or the
    /// workspace where those tell it apart. Empty for DeepSeek's login.
    pub label: String,
    pub email: Option<String>,
    pub available: bool,
    /// Why it is not, and what the user can do.
    pub message: Option<String>,
    /// When the access token ends, in Unix seconds.
    pub expires_at: Option<u64>,
}
impl AccountStatus {
    fn of(login: &SavedLogin, now: u64) -> Self {
        let expired = expired(login, now);
        let detail = login
            .email
            .clone()
            .or_else(|| (!login.account_id.is_empty()).then(|| login.account_id.clone()));
        Self {
            id: Some(login.id.clone()),
            label: match detail {
                Some(detail) if detail != login.name => format!("{}（{detail}）", login.name),
                _ => login.name.clone(),
            },
            email: login.email.clone(),
            available: !expired,
            message: expired.then(|| CHATGPT_EXPIRED.into()),
            expires_at: login.expires_at,
        }
    }
    fn unavailable(id: Option<String>, message: &str) -> Self {
        Self {
            id,
            label: String::new(),
            email: None,
            available: false,
            message: Some(message.into()),
            expires_at: None,
        }
    }
}

/// What the dialog of a client's providers offers to add as an account:
/// only Codex's and DSH's have one.
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountsView {
    /// The kinds of account provider this client may have.
    pub kinds: Vec<ProviderKind>,
    /// The ChatGPT logins of the account list one may be bound to.
    pub chatgpt: Vec<AccountStatus>,
    /// DeepSeek Harness's own login.
    pub deepseek: Option<AccountStatus>,
}

/// Where an account provider finds the login it sends: one of a route's.
#[derive(Clone)]
pub(super) struct Source {
    kind: ProviderKind,
    /// The ChatGPT login of the account list it is bound to.
    profile: Option<String>,
    /// The account list, or DSH's home; `None` where DSH's is not known.
    place: Option<PathBuf>,
    /// Whose login the request of this route went out as, once one did.
    sent: Option<String>,
    logins: Arc<Logins>,
}
impl Source {
    /// The source of `provider`'s login, where it is an account: a
    /// ChatGPT login in the account list under `data`, DSH's at `home`.
    pub(super) fn of(
        provider: &Provider,
        data: &Path,
        home: Option<&Path>,
        logins: &Arc<Logins>,
    ) -> Option<Self> {
        let kind = provider.kind?;
        Some(Self {
            kind,
            profile: provider.account.clone(),
            place: match kind {
                ProviderKind::ChatgptAccount => Some(crate::core::vault_path(data)),
                ProviderKind::DeepseekAccount => home.map(Path::to_owned),
            },
            sent: None,
            logins: logins.clone(),
        })
    }
    pub(super) fn kind(&self) -> ProviderKind {
        self.kind
    }
    /// Whether the account serves `path` at all.
    pub(super) fn accepts(&self, path: &str) -> bool {
        match self.kind {
            ProviderKind::ChatgptAccount => chatgpt_path(path).is_some(),
            ProviderKind::DeepseekAccount => deepseek_path(path),
        }
    }
    /// Where a request for `incoming` goes: its vendor's own address.
    pub(super) fn target(&self, incoming: &hyper::Uri) -> Result<hyper::Uri, String> {
        let base = self.logins.base(self.kind);
        let path = match self.kind {
            ProviderKind::ChatgptAccount => format!(
                "{base}{}",
                chatgpt_path(incoming.path()).ok_or("账号不支持此路径")?
            ),
            ProviderKind::DeepseekAccount if deepseek_path(incoming.path()) => {
                format!("{base}{}", incoming.path())
            }
            ProviderKind::DeepseekAccount => return Err("账号不支持此路径".into()),
        };
        let query = incoming
            .query()
            .map(|q| format!("?{q}"))
            .unwrap_or_default();
        format!("{path}{query}")
            .parse()
            .map_err(|_| "地址无效".into())
    }
    /// The login as it stands now, or why there is none to send.
    pub(super) fn login(&self) -> Result<Login, &'static str> {
        match self.kind {
            ProviderKind::ChatgptAccount => {
                let profile = self.profile.as_deref().ok_or(CHATGPT_MISSING)?;
                let vault = self.place.as_deref().ok_or(CHATGPT_MISSING)?;
                let logins = self.logins.chatgpt(vault);
                let login = logins
                    .iter()
                    .find(|login| login.id == profile)
                    .ok_or(CHATGPT_MISSING)?;
                if expired(login, crate::storage::now_secs()) {
                    return Err(CHATGPT_EXPIRED);
                }
                Ok(Login {
                    identity: format!("{profile}\n{}", login.account_id),
                    secret: Secret::Chatgpt {
                        access_token: login.access_token.clone(),
                        account_id: login.account_id.clone(),
                    },
                })
            }
            ProviderKind::DeepseekAccount => {
                let home = self.place.as_deref().ok_or(DEEPSEEK_SIGNED_OUT)?;
                let token = self.logins.deepseek(home)?;
                Ok(Login {
                    identity: crate::storage::digest(token.as_bytes()),
                    secret: Secret::Deepseek {
                        token,
                        version: self.logins.dsh_version(home),
                    },
                })
            }
        }
    }
    /// The request of this route goes out as `login`.
    pub(super) fn sent(&mut self, login: &Login) {
        self.sent = Some(login.identity.clone());
    }
    /// The vendor answered a request sent as the login with `status` and, in
    /// its body, `code`. DeepSeek's 401 and its code 40003 say the login is
    /// no longer valid, and it is not sent again until DSH holds another;
    /// ChatGPT's login ends only with its time. The login turned away is the
    /// one the request went out as: DSH may hold another by then.
    pub(super) fn answered(&self, status: u16, code: Option<&str>) {
        if self.kind == ProviderKind::DeepseekAccount && (status == 401 || code == Some("40003")) {
            // Of a DeepSeek login, the identity is the digest of its token.
            if let Some(login) = &self.sent {
                self.logins.rejected.lock().insert(login.clone());
            }
        }
    }
}

/// What the dialog of `client`'s providers offers to add as an account,
/// with the logins of the account list under `data` and of DSH at `home`.
pub(super) fn view(
    client: super::ClientId,
    logins: &Logins,
    data: &Path,
    home: Option<&Path>,
) -> Option<AccountsView> {
    let now = crate::storage::now_secs();
    match client {
        super::ClientId::Codex => Some(AccountsView {
            kinds: vec![ProviderKind::ChatgptAccount],
            chatgpt: logins
                .chatgpt(&crate::core::vault_path(data))
                .iter()
                .map(|login| AccountStatus::of(login, now))
                .collect(),
            deepseek: None,
        }),
        super::ClientId::Dsh => Some(AccountsView {
            kinds: vec![ProviderKind::DeepseekAccount],
            chatgpt: vec![],
            deepseek: Some(deepseek_status(logins, home)),
        }),
        _ => None,
    }
}
fn deepseek_status(logins: &Logins, home: Option<&Path>) -> AccountStatus {
    match home
        .ok_or(DEEPSEEK_SIGNED_OUT)
        .and_then(|home| logins.deepseek(home))
    {
        Ok(_) => AccountStatus {
            id: None,
            label: String::new(),
            email: None,
            available: true,
            message: None,
            expires_at: None,
        },
        Err(message) => AccountStatus::unavailable(None, message),
    }
}
/// How the key of DSH's that `provider` follows stands, `key` being the one
/// DSH holds now.
pub(super) fn followed(provider: &Provider, key: Result<ApiKey, &'static str>) -> AccountStatus {
    if provider.token.is_empty() {
        return AccountStatus::unavailable(None, key.err().unwrap_or(FOLLOWED_AWAY));
    }
    AccountStatus {
        id: None,
        label: format!("…{}", official::tail(&provider.token).unwrap_or_default()),
        email: None,
        available: true,
        message: None,
        expires_at: None,
    }
}
/// How `provider`'s login stands, where it is an account.
pub(super) fn status(
    provider: &Provider,
    logins: &Logins,
    data: &Path,
    home: Option<&Path>,
) -> Option<AccountStatus> {
    match provider.kind? {
        ProviderKind::ChatgptAccount => {
            let now = crate::storage::now_secs();
            let id = provider.account.clone();
            Some(
                logins
                    .chatgpt(&crate::core::vault_path(data))
                    .iter()
                    .find(|login| Some(&login.id) == id.as_ref())
                    .map(|login| AccountStatus::of(login, now))
                    .unwrap_or_else(|| AccountStatus::unavailable(id, CHATGPT_MISSING)),
            )
        }
        ProviderKind::DeepseekAccount => Some(deepseek_status(logins, home)),
    }
}
/// Whether the account list under `data` holds a ChatGPT login `id`, as one
/// a provider may be bound to.
pub(super) fn saved(logins: &Logins, data: &Path, id: &str) -> bool {
    logins
        .chatgpt(&crate::core::vault_path(data))
        .iter()
        .any(|login| login.id == id)
}

#[cfg(test)]
#[path = "account_tests.rs"]
pub(super) mod tests;
