//! The quotas of pi's logins, for the usage page and the tray. Each is asked
//! with the access token pi's `auth.json` holds now, as it is. Nothing here
//! renews a login: a refresh token is taken once, and renewing it here would
//! end the login pi holds. A token past its end waits for pi to renew it.
//! Vela knows how to ask ChatGPT's and Claude's logins; pi's other logins
//! are listed without a quota.
use super::{
    claude_local::KeptWindow,
    claude_quota::{self, Window},
    codex_quota,
    model::{failure, now},
};
use crate::{
    core::QuotaLogin,
    gateway::ClientId,
    pi_auth::{self, identity::Credential},
    runtime::{Event, Runtime},
    storage::{self, Result},
    tray_quota_rpc::{
        claude_periods, codex_track, TrayQuotaAccount, TrayQuotaResponse, TrayQuotaTrack,
    },
};
use parking_lot::Mutex;
use serde::Serialize;
use serde_json::Value;
use std::{
    collections::HashMap,
    path::Path,
    sync::{Arc, LazyLock},
    time::{Duration, Instant},
};

/// How long what was read stays the answer to whoever does not ask anew.
const HELD: Duration = Duration::from_secs(300);
/// The providers whose logins' quota Vela asks, in the order they are
/// listed, and what pi calls them.
const ASKED: [(&str, &str); 2] = [
    ("anthropic", "Anthropic (Claude Pro/Max)"),
    ("openai-codex", "ChatGPT Plus/Pro (Codex)"),
];
pub(crate) const NO_QUOTA: &str = "此登录暂无额度查询";
/// What is said of a login whose access token has run out: pi renews it
/// when it next uses it.
pub(crate) const AWAITING: &str = "等待 pi 续期";
/// What is said of a login its provider no longer takes.
pub(crate) const REVOKED: &str = "登录已失效，请在 pi 重新登录";
/// The name of a login Vela keeps no account of.
const UNNAMED: &str = "当前登录";

/// One login's quota, with the pi provider it belongs to.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PiQuotaAccount {
    #[serde(flatten)]
    pub account: TrayQuotaAccount,
    pub provider: String,
    pub provider_label: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PiUsageQuota {
    pub accounts: Vec<PiQuotaAccount>,
}

/// The quota of every login pi holds now, or of the one of the saved
/// account `account` where it is one of them.
pub async fn get_pi_usage_quota(
    r: &Runtime,
    refresh: bool,
    account: Option<String>,
) -> Result<PiUsageQuota> {
    let home = r.home(ClientId::Pi)?;
    let asked = Asked {
        refresh,
        asking: true,
        only: account.as_deref(),
        quota_only: false,
    };
    let (accounts, changed) = quotas(&Live(&r.usage), &r.usage, &home, &r.data, asked).await;
    if let Some(changed) = changed {
        r.emit(Event::PiQuota { changed });
    }
    Ok(PiUsageQuota { accounts })
}

/// pi's logins with a quota for the tray menu, each named `<provider> ·
/// <account>`.
pub(crate) async fn tray(
    runtime: &Arc<Runtime>,
    ask: bool,
    account_key: Option<String>,
) -> Result<TrayQuotaResponse> {
    let home = runtime.home(ClientId::Pi)?;
    let asked = Asked {
        refresh: false,
        asking: ask,
        only: account_key.as_deref(),
        quota_only: true,
    };
    let (accounts, changed) = quotas(
        &Live(&runtime.usage),
        &runtime.usage,
        &home,
        &runtime.data,
        asked,
    )
    .await;
    if let Some(changed) = changed {
        runtime.emit(Event::PiQuota { changed });
    }
    Ok(TrayQuotaResponse {
        accounts: accounts.into_iter().map(tray_named).collect(),
        partial: account_key.is_some(),
    })
}
fn tray_named(account: PiQuotaAccount) -> TrayQuotaAccount {
    let name = account.account.name.as_deref().unwrap_or(UNNAMED);
    TrayQuotaAccount {
        name: Some(format!("{} · {name}", account.provider_label)),
        ..account.account
    }
}

/// A login pi holds now: one of `auth.json`'s.
struct Login {
    provider: String,
    oauth: bool,
    access: Option<String>,
    /// When the access token ends, in Unix milliseconds.
    expires: Option<i64>,
    /// The ChatGPT account the login is of, where pi keeps it.
    account_id: Option<String>,
    /// The member as Vela's saved accounts hold it, where it is a login pi
    /// takes.
    credential: Option<Credential>,
}
/// The logins of pi in `home`, those with a quota first. A file that cannot
/// be read, as pi may be writing it, holds none.
fn logins(home: &Path) -> Vec<Login> {
    let document: Value = std::fs::read(home.join("auth.json"))
        .ok()
        .and_then(|raw| serde_json::from_slice(&raw).ok())
        .unwrap_or_default();
    let text = |v: &Value| v.as_str().filter(|s| !s.is_empty()).map(str::to_owned);
    let mut logins: Vec<_> = document
        .as_object()
        .into_iter()
        .flatten()
        .map(|(provider, login)| Login {
            provider: provider.clone(),
            oauth: login["type"] == "oauth",
            access: text(&login["access"]),
            expires: login["expires"]
                .as_i64()
                .or_else(|| login["expires"].as_f64().map(|at| at as i64)),
            account_id: text(&login["accountId"]),
            credential: Credential::parse(login.clone()),
        })
        .collect();
    logins.sort_by_key(|login| {
        let order = ASKED
            .iter()
            .position(|(provider, _)| *provider == login.provider);
        (order.unwrap_or(ASKED.len()), login.provider.clone())
    });
    logins
}

/// How a login's quota is asked: of ChatGPT and of Claude, or in a test.
trait Ask {
    async fn chatgpt(&self, login: &QuotaLogin) -> Result<codex_quota::Quota>;
    async fn claude(
        &self,
        token: &str,
    ) -> std::result::Result<claude_quota::Answer, claude_quota::Unanswered>;
}
struct Live<'a>(&'a super::Service);
impl Ask for Live<'_> {
    async fn chatgpt(&self, login: &QuotaLogin) -> Result<codex_quota::Quota> {
        codex_quota::quota(login).await
    }
    async fn claude(
        &self,
        token: &str,
    ) -> std::result::Result<claude_quota::Answer, claude_quota::Unanswered> {
        self.0
             .0
            .claude_quota
            .ask(claude_quota::ENDPOINT, token)
            .await
    }
}

/// What was read last of each account, by its key, and with which token.
struct Held {
    at: Instant,
    token: String,
    account: TrayQuotaAccount,
}
static READ: LazyLock<Mutex<HashMap<String, Held>>> = LazyLock::new(Mutex::default);

#[derive(Clone, Copy)]
struct Asked<'a> {
    /// Asks anew whatever was read within five minutes.
    refresh: bool,
    /// Asks at all: otherwise what was read last is told, or nothing.
    asking: bool,
    /// The one account asked for.
    only: Option<&'a str>,
    /// Leaves out the logins without a quota.
    quota_only: bool,
}
/// pi's logins in `home` with their quotas, under the accounts Vela keeps
/// in `data` that hold them; and, where any was asked of its provider,
/// whether what was read is not what had been.
async fn quotas(
    asker: &impl Ask,
    usage: &super::Service,
    home: &Path,
    data: &Path,
    asked: Asked<'_>,
) -> (Vec<PiQuotaAccount>, Option<bool>) {
    let mut accounts = Vec::new();
    let mut changed = None;
    for login in logins(home) {
        let label = ASKED
            .iter()
            .find(|(provider, _)| *provider == login.provider)
            .map(|(_, label)| *label);
        let quota = label.is_some() && login.oauth;
        if asked.quota_only && !quota {
            continue;
        }
        // The account that holds this very login, not the one the accounts
        // last named for the provider: pi may have taken another since.
        let saved = login
            .credential
            .as_ref()
            .and_then(|credential| pi_auth::holder(data, &login.provider, credential));
        let key = saved
            .as_ref()
            .map_or_else(|| format!("pi:{}", login.provider), |(id, _)| id.clone());
        if asked.only.is_some_and(|only| only != key) {
            continue;
        }
        let named = TrayQuotaAccount {
            id: key.clone(),
            name: Some(saved.as_ref().map_or(UNNAMED, |(_, name)| name).to_owned()),
            current: true,
            note: (!quota).then(|| NO_QUOTA.to_owned()),
            ..TrayQuotaAccount::default()
        };
        let mut account = PiQuotaAccount {
            account: named.clone(),
            provider: login.provider.clone(),
            provider_label: label.unwrap_or(&login.provider).to_owned(),
        };
        if quota {
            let token = storage::digest(login.access.as_deref().unwrap_or_default().as_bytes());
            let held = READ
                .lock()
                .get(&key)
                .filter(|held| held.token == token)
                .map(|held| (held.at, held.account.clone()));
            let read = match held {
                Some((at, read)) if !asked.asking || (!asked.refresh && at.elapsed() < HELD) => {
                    Some(read)
                }
                _ if !asked.asking => None,
                _ => {
                    let read = fetch(asker, usage, &login, &key, saved.is_some()).await;
                    let new = held.as_ref().is_none_or(|(_, old)| {
                        (&old.tracks, &old.note) != (&read.tracks, &read.note)
                    });
                    changed = Some(changed.unwrap_or(false) || new);
                    READ.lock().insert(
                        key.clone(),
                        Held {
                            at: Instant::now(),
                            token,
                            account: read.clone(),
                        },
                    );
                    Some(read)
                }
            };
            if let Some(read) = read {
                account.account = TrayQuotaAccount {
                    id: named.id,
                    name: named.name,
                    current: true,
                    ..read
                };
            }
        }
        accounts.push(account);
    }
    (accounts, changed)
}

/// What asking `login`'s provider for its quota comes to: the periods, the
/// plan, or why there are none. `key` is the account the login is of, a
/// saved one where `saved`.
async fn fetch(
    asker: &impl Ask,
    usage: &super::Service,
    login: &Login,
    key: &str,
    saved: bool,
) -> TrayQuotaAccount {
    let mut account = TrayQuotaAccount::default();
    let token = login
        .access
        .as_deref()
        .filter(|_| login.expires.is_none_or(|end| end > now()));
    match login.provider.as_str() {
        "anthropic" => {
            // Only a saved account's periods are kept and read against: a
            // login no account is known to hold yet is told on its own.
            let kept = if saved { kept(usage, key) } else { None };
            let answer = match token {
                Some(token) => asker.claude(token).await.map_err(|unanswered| {
                    let message = unanswered.error.message;
                    if message == claude_quota::REVOKED {
                        (REVOKED.to_owned(), true)
                    } else {
                        (message, false)
                    }
                }),
                None => Err((AWAITING.to_owned(), false)),
            };
            match answer {
                Ok(answer) => {
                    let at = now();
                    let mut windows = answer.windows;
                    // A period reset ahead of its time since the read before
                    // is told so, and counts from then.
                    claude_quota::resets_since(
                        kept.as_ref().map(|(told, then)| (told.as_slice(), *then)),
                        &mut windows,
                        at,
                    );
                    if let Some(Err(error)) = saved.then(|| keep(usage, key, &windows, at)) {
                        account.note = Some(error.message);
                    }
                    account.tracks = vec![track(claude_periods(&windows))];
                    account.refreshed_at = Some(at);
                }
                Err((note, revoked)) => {
                    // The periods last read stand until they end, but not
                    // for a login that is gone.
                    if let Some((windows, at)) = kept.filter(|_| !revoked) {
                        let windows: Vec<_> = windows
                            .into_iter()
                            .filter(|window| window.resets_at.is_none_or(|end| end > now()))
                            .collect();
                        let periods = claude_periods(&windows);
                        if !periods.is_empty() {
                            account.tracks = vec![track(periods)];
                            account.refreshed_at = Some(at);
                        }
                    }
                    account.note = Some(note);
                    account.expired = revoked;
                }
            }
        }
        _ => {
            let Some(token) = token else {
                account.note = Some(AWAITING.into());
                return account;
            };
            let workspace = login
                .account_id
                .clone()
                .or_else(|| {
                    crate::core::claims(token)?["https://api.openai.com/auth"]["chatgpt_account_id"]
                        .as_str()
                        .map(str::to_owned)
                })
                .unwrap_or_default();
            let asked = QuotaLogin {
                key: key.to_owned(),
                name: String::new(),
                current: true,
                plan: None,
                access_token: token.to_owned(),
                workspace,
                expires_at: None,
            };
            match asker.chatgpt(&asked).await {
                Ok(quota) => {
                    account.plan = quota.plan;
                    account.tracks = vec![codex_track(quota.periods)];
                    account.refreshed_at = Some(now());
                }
                Err(error) if error.message == codex_quota::OVER => {
                    account.note = Some(REVOKED.into());
                    account.expired = true;
                }
                Err(error) => account.note = Some(error.message),
            }
        }
    }
    account
}
fn track(periods: Vec<crate::tray_quota_rpc::TrayQuotaPeriod>) -> TrayQuotaTrack {
    TrayQuotaTrack {
        name: None,
        periods,
    }
}

// The periods last read of a Claude login are kept as Claude's own are,
// under the account's key, for telling a reset ahead of its time.

/// The periods last read of the account `key` and when.
fn kept(usage: &super::Service, key: &str) -> Option<(Vec<Window>, i64)> {
    let (body, at) = usage
        .read(|db| {
            Ok((
                db.metadata_value(&format!("pi_quota:{key}"))?,
                db.metadata_value(&format!("pi_quota_refreshed:{key}"))?,
            ))
        })
        .ok()?;
    let windows: Vec<KeptWindow> = serde_json::from_str(&body?).ok()?;
    Some((
        windows.into_iter().filter_map(KeptWindow::window).collect(),
        at?.parse().ok()?,
    ))
}
fn keep(usage: &super::Service, key: &str, windows: &[Window], at: i64) -> Result<()> {
    let kept: Vec<_> = windows
        .iter()
        .filter(|window| !window.idle)
        .map(KeptWindow::of)
        .collect();
    let body = serde_json::to_string(&kept).map_err(|_| failure("pi 额度无法保存"))?;
    usage.query(|db| {
        db.save_metadata_value(&format!("pi_quota:{key}"), &body)?;
        db.save_metadata_value(&format!("pi_quota_refreshed:{key}"), &at.to_string())?;
        Ok(())
    })
}

#[cfg(test)]
#[path = "pi_quota_tests.rs"]
mod tests;
