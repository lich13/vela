//! Desensitized official account quota reads shared by the desktop tray menu
//! and remote Vela instances (`vela-server` or remote Mac app). Credentials
//! never leave the machine that holds them.
use crate::{
    core::QuotaLogin,
    gateway::ClientId,
    runtime::Runtime,
    storage::Result,
    usage::{
        antigravity::quota::{Periods, Without},
        claude_quota, codex_quota, commands, grok_quota,
        model::{failure, now as now_ms},
        Remaining,
    },
};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use std::sync::Arc;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum TrayQuotaClient {
    Codex,
    Claude,
    Antigravity,
    Grok,
    Pi,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub(crate) enum TrayQuotaBounds {
    Range { start: i64, end: i64 },
    Until { end: i64 },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TrayQuotaPeriod {
    pub label: String,
    pub remaining: Option<Decimal>,
    pub bounds: Option<TrayQuotaBounds>,
    /// When the period was reset ahead of its time, where it was; its
    /// bounds then start there.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub restarted_at: Option<i64>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TrayQuotaTrack {
    pub name: Option<String>,
    pub periods: Vec<TrayQuotaPeriod>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TrayQuotaAccount {
    pub id: String,
    pub name: Option<String>,
    pub plan: Option<String>,
    pub current: bool,
    pub refreshed_at: Option<i64>,
    pub tracks: Vec<TrayQuotaTrack>,
    pub note: Option<String>,
    pub expired: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TrayQuotaResponse {
    pub accounts: Vec<TrayQuotaAccount>,
    pub partial: bool,
}

/// Masks an email-shaped display name (such as an auto-imported Antigravity
/// default account name) before it crosses RPC while preserving custom names.
pub(crate) fn mask_email_display_name(name: &str) -> String {
    let trimmed = name.trim();
    if !trimmed.chars().any(char::is_whitespace) {
        if let Some((local, domain)) = trimmed.split_once('@') {
            if !local.is_empty()
                && !domain.is_empty()
                && !domain.contains('@')
                && domain.contains('.')
                && !domain.starts_with('.')
                && !domain.ends_with('.')
            {
                if let Some(masked) = claude_quota::masked(trimmed) {
                    return masked;
                }
            }
        }
    }
    name.to_owned()
}

/// A plan as Claude Code's login names it, the way the other plans are written.
pub(crate) fn capitalized(plan: &str) -> String {
    let mut letters = plan.chars();
    letters
        .next()
        .map(|first| first.to_uppercase().chain(letters).collect())
        .unwrap_or_default()
}

pub(crate) fn codex_track(periods: Vec<Remaining>) -> TrayQuotaTrack {
    TrayQuotaTrack {
        name: None,
        periods: periods
            .into_iter()
            .map(|period| TrayQuotaPeriod {
                label: period.label,
                remaining: Some(period.remaining),
                bounds: period
                    .window
                    .map(|(start, end)| TrayQuotaBounds::Range { start, end }),
                restarted_at: None,
            })
            .collect(),
    }
}

/// The two periods of the whole account, then each model's own week under
/// the model's name, in the order the windows came in. The tray of this
/// machine lists the same periods as one that asks another.
pub(crate) fn claude_periods(windows: &[claude_quota::Window]) -> Vec<TrayQuotaPeriod> {
    const WEEK_MS: i64 = 7 * 86_400_000;
    let whole = [
        ("five_hour", "5H", 5 * 3_600_000),
        ("seven_day", "7D", WEEK_MS),
    ]
    .into_iter()
    .filter_map(|(id, label, length_ms)| {
        // A period that is not under way has nothing left to tell.
        let window = windows
            .iter()
            .find(|window| window.id == id && !window.idle)?;
        claude_period(window, label, length_ms)
    });
    let models = windows
        .iter()
        .filter(|window| !window.idle)
        .filter_map(|window| claude_period(window, window.weekly_model.as_deref()?, WEEK_MS));
    whole.chain(models).collect()
}

fn claude_period(
    window: &claude_quota::Window,
    label: &str,
    length_ms: i64,
) -> Option<TrayQuotaPeriod> {
    let remaining = if window.used_decimal <= Decimal::ZERO {
        Decimal::ONE_HUNDRED
    } else if window.used_decimal >= Decimal::ONE_HUNDRED {
        Decimal::ZERO
    } else {
        Decimal::ONE_HUNDRED
            .checked_sub(window.used_decimal)?
            .clamp(Decimal::ZERO, Decimal::ONE_HUNDRED)
            .normalize()
    };
    let bounds = window
        .resets_at
        .filter(|end| *end > 0)
        .map(|end| TrayQuotaBounds::Range {
            // Where the window says when it began, that is when; its length
            // tells otherwise.
            start: window
                .starts_at
                .filter(|start| *start < end)
                .unwrap_or_else(|| end.saturating_sub(length_ms)),
            end,
        });
    Some(TrayQuotaPeriod {
        label: label.to_owned(),
        remaining: Some(remaining),
        bounds,
        restarted_at: window.restarted_at,
    })
}

/// The tracks of an Antigravity account. A quota the account does not have is
/// left out.
pub(crate) fn antigravity_tracks(periods: &Periods) -> Vec<TrayQuotaTrack> {
    [
        ("Gemini", "gemini-5h", "gemini-weekly"),
        ("Claude / GPT", "3p-5h", "3p-weekly"),
    ]
    .into_iter()
    .map(|(name, burst, weekly)| TrayQuotaTrack {
        name: Some(name.to_owned()),
        periods: [("5H", burst), ("7D", weekly)]
            .into_iter()
            .filter_map(|(label, key)| {
                let period = periods
                    .get(key)
                    .filter(|period| period.without != Some(Without::Disabled))?;
                let remaining = period.remaining_decimal();
                let bounds = (period.without.is_none()
                    && remaining.is_some()
                    && period.start < period.end
                    && period.end >= 60_000)
                    .then_some(TrayQuotaBounds::Range {
                        start: period.start,
                        end: period.end,
                    });
                Some(TrayQuotaPeriod {
                    label: label.to_owned(),
                    remaining,
                    bounds,
                    restarted_at: None,
                })
            })
            .collect(),
    })
    .collect()
}

/// What another machine's tray is told of `client`'s accounts here: what the
/// tray of this machine reads of them, with an address that names an
/// Antigravity account masked, as it is told nowhere else.
pub(crate) async fn get_tray_quota(
    runtime: &Arc<Runtime>,
    client: TrayQuotaClient,
    ask: bool,
    account_key: Option<String>,
) -> Result<TrayQuotaResponse> {
    let mut told = read(runtime, client, ask, account_key).await?;
    if client == TrayQuotaClient::Antigravity {
        for account in &mut told.accounts {
            account.name = account.name.as_deref().map(mask_email_display_name);
        }
    }
    Ok(told)
}

/// `client`'s accounts on this machine as its own tray shows them, with `ask`
/// each asked for its quota, and with `account_key` only that one.
pub(crate) async fn read(
    runtime: &Arc<Runtime>,
    client: TrayQuotaClient,
    ask: bool,
    account_key: Option<String>,
) -> Result<TrayQuotaResponse> {
    match client {
        TrayQuotaClient::Codex => codex(runtime, ask, account_key).await,
        TrayQuotaClient::Claude => claude(runtime, ask).await,
        TrayQuotaClient::Antigravity => antigravity(runtime, ask).await,
        TrayQuotaClient::Grok => grok(runtime, ask).await,
        TrayQuotaClient::Pi => crate::usage::pi_quota::tray(runtime, ask, account_key).await,
    }
}

/// The Codex logins of this machine a quota can be asked with.
pub(crate) async fn codex_logins(runtime: &Arc<Runtime>) -> Result<Vec<QuotaLogin>> {
    let rt = runtime.clone();
    tokio::task::spawn_blocking(move || rt.core.lock().quota_logins())
        .await
        .map_err(|_| failure("Codex 账号列表读取中断"))
}

/// A Codex account as it is listed before its quota is asked for.
pub(crate) fn codex_listed(login: &QuotaLogin) -> TrayQuotaAccount {
    TrayQuotaAccount {
        id: login.key.clone(),
        name: Some(login.name.clone()),
        plan: login.plan.clone(),
        current: login.current,
        ..TrayQuotaAccount::default()
    }
}

async fn codex(
    runtime: &Arc<Runtime>,
    ask: bool,
    account_key: Option<String>,
) -> Result<TrayQuotaResponse> {
    let logins = codex_logins(runtime).await?;
    if !ask {
        return Ok(TrayQuotaResponse {
            accounts: logins.iter().map(codex_listed).collect(),
            partial: false,
        });
    }
    if let Some(key) = account_key {
        let Some(login) = logins.into_iter().find(|login| login.key == key) else {
            return Ok(TrayQuotaResponse {
                accounts: Vec::new(),
                partial: true,
            });
        };
        let account = ask_codex_login(&login).await;
        return Ok(TrayQuotaResponse {
            accounts: vec![account],
            partial: true,
        });
    }
    let accounts = futures_util::future::join_all(logins.iter().map(ask_codex_login)).await;
    Ok(TrayQuotaResponse {
        accounts,
        partial: false,
    })
}

pub(crate) async fn ask_codex_login(login: &QuotaLogin) -> TrayQuotaAccount {
    let answer = codex_quota::quota(login).await;
    let fetched_at = now_ms();
    match answer {
        Ok(quota) => TrayQuotaAccount {
            id: login.key.clone(),
            name: Some(login.name.clone()),
            plan: quota.plan.or_else(|| login.plan.clone()),
            current: login.current,
            refreshed_at: Some(fetched_at),
            tracks: vec![codex_track(quota.periods)],
            note: None,
            expired: false,
        },
        Err(error) => {
            let expired = error.message == codex_quota::OVER;
            TrayQuotaAccount {
                id: login.key.clone(),
                name: Some(login.name.clone()),
                plan: login.plan.clone(),
                current: login.current,
                refreshed_at: None,
                tracks: Vec::new(),
                note: Some(error.message),
                expired,
            }
        }
    }
}

async fn claude(runtime: &Arc<Runtime>, ask: bool) -> Result<TrayQuotaResponse> {
    if !ask {
        return Ok(TrayQuotaResponse::default());
    }
    let view = commands::claude_quota_for_tray(runtime).await?;
    if view.error.as_deref() == Some(claude_quota::SIGNED_OUT) {
        return Ok(TrayQuotaResponse::default());
    }
    let periods = claude_periods(&view.windows);
    // The name is masked on its way to a window, and one address may have a
    // login in several organizations: only the ID tells which account it is.
    let saved = view
        .account_key
        .and_then(|key| crate::claude_auth::current_id(&runtime.data, &key));
    Ok(TrayQuotaResponse {
        accounts: vec![TrayQuotaAccount {
            // Empty where that login is not known for a saved one.
            id: saved.unwrap_or_default(),
            name: view.account,
            plan: view.plan.as_deref().map(capitalized),
            current: false,
            refreshed_at: view.updated_at,
            tracks: vec![TrayQuotaTrack {
                name: None,
                periods,
            }],
            note: view.error,
            expired: false,
        }],
        partial: false,
    })
}

async fn antigravity(runtime: &Arc<Runtime>, ask: bool) -> Result<TrayQuotaResponse> {
    let round = if ask {
        Some(
            runtime
                .usage
                .refresh_antigravity_quota()
                .await
                .map_err(|error| error.message),
        )
    } else {
        None
    };
    let usage = runtime.usage.clone();
    let saved = tokio::task::spawn_blocking(move || usage.antigravity_quotas())
        .await
        .map_err(|_| failure("Antigravity 额度读取中断"))??;
    let accounts = saved
        .into_iter()
        .map(|(account, periods, refreshed_at)| {
            let tracks = antigravity_tracks(&periods);
            let current = matches!(
                &round,
                Some(Ok(round)) if round.current.as_deref() == Some(account.id.as_str())
            );
            let note = match &round {
                None => None,
                Some(Ok(round)) => round.failed.get(&account.id).cloned(),
                Some(Err(error)) => Some(error.clone()),
            };
            TrayQuotaAccount {
                id: account.id,
                name: Some(account.name),
                plan: None,
                current,
                refreshed_at,
                tracks,
                note,
                expired: false,
            }
        })
        .collect();
    Ok(TrayQuotaResponse {
        accounts,
        partial: false,
    })
}

async fn grok(runtime: &Arc<Runtime>, ask: bool) -> Result<TrayQuotaResponse> {
    if !ask {
        return Ok(TrayQuotaResponse::default());
    }
    let home = runtime.home(ClientId::Grok)?;
    let Some(quota) = grok_quota::quota(&home).await else {
        return Ok(TrayQuotaResponse::default());
    };
    Ok(TrayQuotaResponse {
        accounts: vec![grok_account(quota, now_ms())],
        partial: false,
    })
}

/// The account Grok Build is signed in to, as its service answered at
/// `fetched_at`.
pub(crate) fn grok_account(quota: grok_quota::Quota, fetched_at: i64) -> TrayQuotaAccount {
    let week_rem = quota.week_remaining;
    let month_rem = quota.month_remaining;
    let expired = quota.failed.as_deref() == Some(grok_quota::OVER);
    let refreshed_at = (!expired
        && (week_rem.is_some() || month_rem.is_some() || quota.failed.is_none()))
    .then_some(fetched_at);
    let mut periods = Vec::new();
    if let Some(remaining) = week_rem {
        periods.push(TrayQuotaPeriod {
            label: "周".to_owned(),
            remaining: Some(remaining),
            bounds: quota
                .week_period
                .map(|(start, end)| TrayQuotaBounds::Range { start, end }),
            restarted_at: None,
        });
    }
    if let Some(remaining) = month_rem {
        periods.push(TrayQuotaPeriod {
            label: "月".to_owned(),
            remaining: Some(remaining),
            bounds: quota.month_end.map(|end| TrayQuotaBounds::Until { end }),
            restarted_at: None,
        });
    }
    TrayQuotaAccount {
        id: quota.login,
        name: None,
        plan: None,
        current: false,
        refreshed_at,
        tracks: vec![TrayQuotaTrack {
            name: None,
            periods,
        }],
        note: quota.failed,
        expired,
    }
}
