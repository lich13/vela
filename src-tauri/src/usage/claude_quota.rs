use super::claude_cycles::{self, Subscription};
use crate::{
    claude_auth::live,
    storage::{self, AppError, Result},
};
use rust_decimal::{Decimal, RoundingStrategy};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    path::PathBuf,
    time::{Duration, Instant},
};

const MINUTE_MS: i64 = 60_000;
const HOUR_MS: i64 = 60 * MINUTE_MS;
const DAY_MS: i64 = 24 * HOUR_MS;
/// How long what was read stays the answer to whoever does not ask anew.
const HELD: Duration = Duration::from_secs(300);

#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Window {
    pub id: String,
    pub label: String,
    pub used_percent: f64,
    #[serde(skip_serializing)]
    pub used_decimal: Decimal,
    pub resets_at: Option<i64>,
    /// When the period began, where Claude says so or its length tells, or
    /// when it was reset where that is later: what is counted of it counts
    /// from then.
    pub starts_at: Option<i64>,
    /// When the period was seen to have been reset ahead of its time. It
    /// still ends when it was to end. See `resets_since`.
    pub restarted_at: Option<i64>,
    /// No period of this kind is under way: nothing was used in one yet.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub idle: bool,
    /// What Claude says of the period where that is not "normal".
    pub severity: Option<String>,
    pub locked_reason: Option<String>,
    /// What this machine's own sessions used within the period. It is not
    /// part of Claude's answer: whoever assembles the view counts it.
    pub usage: Option<WindowUsage>,
    /// The model whose weekly limit this is, for the tray, which lists those
    /// under the two periods of the whole account.
    #[serde(skip_serializing)]
    pub weekly_model: Option<String>,
}
/// The use of the sessions Claude Code ran on this machine without a
/// gateway, within one period. A session does not record whether it ran on
/// the official login or an API key, so this is no account's exact use.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WindowUsage {
    pub requests: u64,
    pub tokens: u64,
    pub reasoning_tokens: u64,
    /// Some session said how much of its output was thinking.
    pub reasoning_reported: bool,
    pub cost_usd: String,
    pub unpriced_requests: u64,
}
/// Use beyond the plan, where the account has it turned on. The amounts are
/// decimal numbers in `currency`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Extra {
    pub used: String,
    pub limit: Option<String>,
    pub currency: String,
    pub used_percent: Option<f64>,
}
/// How much of the seven days' use came from one place.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Share {
    pub key: String,
    pub name: String,
    /// Of what was used.
    pub percent: f64,
    /// Of the whole limit.
    pub percent_of_limit: f64,
}
/// A saved account the view can be asked for.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct AccountOption {
    pub key: String,
    pub name: String,
    /// Claude Code is signed in to it.
    pub current: bool,
}
/// Whose quota a view is of, for what is kept of an account between reads.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Identity {
    /// `live::account_key` of the account.
    pub key: String,
    /// When Claude Code recorded its subscription to have begun.
    pub subscription_created_at: Option<i64>,
}
#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct View {
    pub account: Option<String>,
    pub plan: Option<String>,
    pub windows: Vec<Window>,
    pub error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub updated_at: Option<i64>,
    /// The account the view is of, where it can be told.
    pub account_key: Option<String>,
    /// The saved accounts and the signed-in one. Whoever assembles the view
    /// lists them, as it tells `stale` and `subscription`.
    pub accounts: Vec<AccountOption>,
    /// The periods are the ones last read: they could not be read anew.
    pub stale: bool,
    pub extra: Option<Extra>,
    pub breakdown: Vec<Share>,
    /// Always told, null where Claude Code keeps no such time: a window
    /// takes its absence for an instance that tells of no subscription.
    pub subscription: Option<Subscription>,
    #[serde(skip)]
    pub(super) identity: Option<Identity>,
}
struct Credentials {
    token: String,
    subscription: Option<String>,
    rate_limit_tier: Option<String>,
    account_uuid: Option<String>,
    /// What of the login tells whose it is.
    who: Value,
}
/// A login the quota cannot be asked with.
struct Refused {
    error: AppError,
    /// Whose it is, where somebody is signed in and that login will not do:
    /// it still tells whose quota was last read.
    who: Option<Value>,
}
type Login = std::result::Result<Credentials, Refused>;
/// What Claude tells of the quota of a login.
#[derive(Debug)]
pub(crate) struct Answer {
    pub windows: Vec<Window>,
    pub extra: Option<Extra>,
    pub breakdown: Vec<Share>,
}
/// A quota Claude did not tell.
#[derive(Debug)]
pub(crate) struct Unanswered {
    pub error: AppError,
    /// From when Claude may be asked again, where it was asked too often.
    pub retry_at: Option<i64>,
}
struct Cached {
    home: PathBuf,
    fingerprint: String,
    at: Instant,
    view: View,
    retry_at: Option<i64>,
}
pub struct Service {
    cache: tokio::sync::Mutex<Option<Cached>>,
    /// Whose login a settings directory held when that was last looked up
    /// without asking Claude.
    signed_in: tokio::sync::Mutex<Option<(PathBuf, Instant, View)>>,
    client: reqwest::Client,
}
impl Default for Service {
    fn default() -> Self {
        Self {
            cache: Default::default(),
            signed_in: Default::default(),
            client: crate::download::direct_client(10, Some(10), "")
                .expect("Claude 额度连接初始化失败"),
        }
    }
}

/// Where Claude tells an official login its quota.
pub(crate) const ENDPOINT: &str = "https://api.anthropic.com/api/oauth/usage";
/// What is said where Claude Code holds no official login.
pub(crate) const SIGNED_OUT: &str = "请先在 Claude Code 登录官方账号";
/// What is said where the login has run out: Claude Code renews it only
/// while it runs.
pub(crate) const EXPIRED: &str = "Claude 登录已过期，请打开 Claude Code 刷新登录";
/// What Claude says of a login it no longer takes.
pub(crate) const REVOKED: &str = "Claude 登录已失效，请在 Claude Code 重新登录";
fn fail(message: &str) -> crate::storage::AppError {
    super::model::failure(message)
}
fn signed_out() -> Refused {
    Refused {
        error: fail(SIGNED_OUT),
        who: None,
    }
}
/// A login document reduced to what `live::identity` reads of it: no token.
fn who(document: &Value) -> Value {
    let oauth = &document["claudeAiOauth"];
    json!({
        "claudeAiOauth": {
            "accountUuid": oauth["accountUuid"],
            "organizationUuid": oauth["organizationUuid"],
        },
        "organizationUuid": document["organizationUuid"],
    })
}
fn credentials(value: Value) -> Result<Credentials> {
    let oauth = &value["claudeAiOauth"];
    let token = oauth["accessToken"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or_else(|| fail(SIGNED_OUT))?;
    if oauth["expiresAt"]
        .as_i64()
        .is_some_and(|at| at <= super::model::now())
    {
        return Err(fail(EXPIRED));
    }
    if oauth["scopes"]
        .as_array()
        .is_some_and(|scopes| !scopes.iter().any(|s| s == "user:profile"))
    {
        return Err(fail("Claude 登录缺少额度读取权限，请使用官方账号登录"));
    }
    let text = |key: &str| oauth[key].as_str().map(str::to_owned);
    Ok(Credentials {
        token: token.into(),
        subscription: text("subscriptionType"),
        rate_limit_tier: text("rateLimitTier"),
        account_uuid: text("accountUuid"),
        who: who(&value),
    })
}

fn parse_credentials(raw: &[u8]) -> Login {
    let value: Value = serde_json::from_slice(raw).map_err(|_| Refused {
        error: fail("Claude 登录凭据无法解析"),
        who: None,
    })?;
    let who = who(&value);
    credentials(value).map_err(|error| Refused {
        // Without a token nobody is signed in, whatever else is there.
        who: (error.message != SIGNED_OUT).then_some(who),
        error,
    })
}
/// The login Claude Code keeps for the settings directory `home`, wherever
/// it keeps one the quota can be asked with.
async fn login(home: PathBuf) -> Login {
    tokio::task::spawn_blocking(move || {
        // The login refused last is the one whose refusal is answered with.
        let mut refused = None;
        let read = live::read_login(&home, Duration::from_secs(10), |raw| {
            parse_credentials(raw).map_err(|refusal| {
                let error = refusal.error.clone();
                refused = Some(refusal);
                error
            })
        });
        match read {
            Ok(Some(auth)) => Ok(auth),
            Ok(None) => Err(signed_out()),
            // Anything else went wrong where no login was read at all.
            Err(error) => Err(refused
                .filter(|refusal| refusal.error.message == error.message)
                .unwrap_or(Refused { error, who: None })),
        }
    })
    .await
    .unwrap_or_else(|_| {
        Err(Refused {
            error: fail("无法读取 Claude 登录凭据"),
            who: None,
        })
    })
}

/// An account's address as it is shown where nobody named the account: its
/// first letter and its domain.
pub(crate) fn masked(email: &str) -> Option<String> {
    let (name, domain) = email.split_once('@')?;
    Some(format!("{}***@{domain}", name.chars().next()?))
}
/// The address the view shows: the whole one, as the account lists do.
fn account_label(account: &Value) -> Option<String> {
    text(&account["emailAddress"])
}
fn plan_name(auth: &Credentials, account: &Value) -> Option<String> {
    crate::claude_auth::live::plan_name(
        auth.subscription.as_deref(),
        auth.rate_limit_tier.as_deref(),
        auth.account_uuid.as_deref(),
        account,
    )
}
/// Whose quota the login `who` reads, with `account` what Claude Code
/// recorded in its global file. Where that still describes another account
/// than the login, as it does between a switch and Claude Code's next start,
/// nothing recorded there is this login's: neither the address the view
/// shows nor when a subscription began, so nothing is kept under its name.
fn identity(who: &Value, account: &Value, now: i64) -> Option<Identity> {
    let named = |value: &Value| value.as_str().filter(|s| !s.is_empty()).map(str::to_owned);
    let login = named(&who["claudeAiOauth"]["accountUuid"]);
    let recorded = named(&account["accountUuid"]);
    if matches!((&login, &recorded), (Some(login), Some(recorded)) if login != recorded) {
        return None;
    }
    Some(Identity {
        key: live::identity(who, account)?.key(),
        subscription_created_at: claude_cycles::created_at(account, now),
    })
}

fn text(value: &Value) -> Option<String> {
    value.as_str().filter(|s| !s.is_empty()).map(str::to_owned)
}
/// A period's bound as Claude gives it, to the nearest minute. Claude tells
/// the same bound up to a second apart from one read to the next, and a bound
/// that moved would be another period to whoever narrows the page to one.
fn reset(value: &Value) -> Option<i64> {
    value
        .as_str()
        .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
        .and_then(|d| nearest_minute(d.timestamp_millis()))
}
/// A time in milliseconds to the nearest minute.
fn nearest_minute(ms: i64) -> Option<i64> {
    Some(ms.checked_add(MINUTE_MS / 2)?.div_euclid(MINUTE_MS) * MINUTE_MS)
}
/// A used share as the exact decimal the tray reads and the float the page
/// shows.
fn used(value: &Value) -> Option<(Decimal, f64)> {
    if !value.is_number() {
        return None;
    }
    let decimal = super::model::json_decimal(value)?;
    let percent = decimal
        .to_string()
        .parse::<f64>()
        .ok()
        .filter(|v| v.is_finite())?;
    Some((decimal.normalize(), percent))
}
/// When the seven days ending at `resets_at` began: where Claude says in its
/// breakdown of them, and seven days earlier where it does not or what it
/// says cannot be the same period.
fn week_started(value: &Value, resets_at: i64) -> i64 {
    reset(&value["seven_day_breakdown"]["window_started_at"])
        .filter(|start| *start < resets_at && resets_at - *start <= 8 * DAY_MS)
        .unwrap_or(resets_at - 7 * DAY_MS)
}
/// What Claude says of a limit, where that is anything but "normal".
fn severity(limit: &Value) -> Option<String> {
    text(&limit["severity"]).filter(|said| said != "normal")
}
fn parse(value: &Value) -> Result<Vec<Window>> {
    let mut windows = Vec::new();
    for (id, label, weekly_model) in [
        ("five_hour", "当前 5h", None),
        ("seven_day", "当前 7d", None),
        ("seven_day_opus", "Opus · 当前 7d", Some("Opus")),
        ("seven_day_sonnet", "Sonnet · 当前 7d", Some("Sonnet")),
        ("seven_day_oauth_apps", "OAuth 应用 · 当前 7d", None),
    ] {
        let period = &value[id];
        // `utilization` is the precise figure rounded up to a whole percent.
        let Some((used_decimal, used_percent)) =
            used(&period["utilization_precise"]).or_else(|| used(&period["utilization"]))
        else {
            // Claude names the two periods of the whole account even where
            // none is under way; any other key is simply left out.
            if matches!(id, "five_hour" | "seven_day") && value.get(id).is_some_and(Value::is_null)
            {
                windows.push(Window {
                    id: id.into(),
                    label: label.into(),
                    idle: true,
                    ..Default::default()
                });
            }
            continue;
        };
        let resets_at = reset(&period["resets_at"]);
        let starts_at = resets_at.map(|end| match id {
            "five_hour" => end - 5 * HOUR_MS,
            "seven_day" => week_started(value, end),
            _ => end - 7 * DAY_MS,
        });
        windows.push(Window {
            id: id.into(),
            label: label.into(),
            used_percent,
            used_decimal,
            resets_at,
            starts_at,
            locked_reason: text(&period["locked_reason"]),
            weekly_model: weekly_model.map(str::to_owned),
            ..Default::default()
        });
    }
    // A limit scoped to a model or a surface is a window of its own; the
    // unscoped ones repeat the periods above.
    for limit in value["limits"].as_array().into_iter().flatten() {
        let scope = &limit["scope"];
        let weekly = limit["group"].as_str() == Some("weekly");
        let resets_at = reset(&limit["resets_at"]);
        if scope.is_null() {
            // All such a limit adds to its period is what Claude says of it.
            // The week is told by its group, the five hours by ending when
            // this limit does.
            let Some(said) = severity(limit) else {
                continue;
            };
            if let Some(window) = windows.iter_mut().find(|w| match w.id.as_str() {
                "seven_day" => weekly && !w.idle,
                "five_hour" => !weekly && resets_at.is_some() && w.resets_at == resets_at,
                _ => false,
            }) {
                window.severity = Some(said);
            }
            continue;
        }
        fn named(name: &Value) -> Option<&str> {
            name.as_str().filter(|s| !s.is_empty())
        }
        let model = named(&scope["model"]["display_name"]);
        let Some(name) = model
            .or_else(|| named(&scope["surface"]["display_name"]))
            .or_else(|| named(&scope["surface"]))
        else {
            continue;
        };
        let lower = name.to_lowercase();
        let id = format!("{}:{lower}", limit["kind"].as_str().unwrap_or_default());
        let named_period = format!("seven_day_{lower}");
        if windows.iter().any(|w| w.id == named_period || w.id == id) {
            continue;
        }
        let Some((used_decimal, used_percent)) =
            used(&limit["percent_precise"]).or_else(|| used(&limit["percent"]))
        else {
            continue;
        };
        let label = match limit["group"].as_str() {
            Some("weekly") => format!("{name} · 当前 7d"),
            Some(group) if !group.is_empty() => format!("{name} · {group}"),
            _ => name.to_owned(),
        };
        windows.push(Window {
            id,
            label,
            used_percent,
            used_decimal,
            resets_at,
            // Only a week's length is known: any other group tells none.
            starts_at: resets_at.filter(|_| weekly).map(|end| end - 7 * DAY_MS),
            severity: severity(limit),
            locked_reason: text(&limit["locked_reason"]),
            weekly_model: model.filter(|_| weekly).map(str::to_owned),
            ..Default::default()
        });
    }
    // Both periods of the whole account named and neither under way is an
    // answer: nothing was used yet. Anything less tells no quota.
    let both_named = ["five_hour", "seven_day"]
        .iter()
        .all(|id| windows.iter().any(|window| window.id == *id));
    if windows.iter().all(|window| window.idle) && !both_named {
        return Err(fail("Claude 未返回可用的周期额度"));
    }
    Ok(windows)
}

/// The least the used share of a period falls by where it was reset: less
/// is Claude rounding or correcting what it told.
const RESET_FALL: Decimal = Decimal::ONE;
/// A request Claude turned away because a limit was used up, as Claude Code
/// wrote it down in a session file. Whoever reads those files tells of it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Refusal {
    /// When the request was turned away.
    pub at: i64,
    /// The limit as Claude names it there: `five_hour`, `seven_day`, or
    /// `seven_day_` and what a week of its own is of.
    pub limit: String,
    /// When Claude said the limit resets, to the minute as a period's end.
    pub resets_at: i64,
}
impl Refusal {
    /// A request turned away at `at` for the limit `limit`, which Claude said
    /// resets `resets_at` seconds into the epoch.
    pub(crate) fn told(at: i64, limit: &str, resets_at: i64) -> Option<Self> {
        Some(Self {
            at,
            limit: limit.to_owned(),
            resets_at: nearest_minute(resets_at.checked_mul(1000)?)?,
        })
    }
    /// Whether it was the period `window` tells of that was used up: the one
    /// that ends when the limit resets and is of that limit. A limit under
    /// any other name is no window's.
    fn of(&self, window: &Window) -> bool {
        window.resets_at == Some(self.resets_at) && self.names(window)
    }
    /// Whether the limit goes by the name of the period `window` tells of,
    /// whenever that ends.
    fn names(&self, window: &Window) -> bool {
        match window.id.strip_prefix("weekly_scoped:") {
            Some(scope) => self.limit.strip_prefix("seven_day_") == Some(scope),
            None => self.limit == window.id,
        }
    }
}
/// Whether the window `id` is of a week: the whole account's, or the one of
/// a model or a surface.
fn weekly(id: &str) -> bool {
    id == "seven_day" || id.starts_with("seven_day_") || id.starts_with("weekly_scoped:")
}
/// The window among `told`, those of the read before, that `window` is set
/// against: the one of the same period, which ends when it does. With it,
/// whether less of the period is used now by what a reset takes.
fn set_against<'a>(told: &'a [Window], window: &Window) -> Option<(&'a Window, bool)> {
    let end = window.resets_at.filter(|_| !window.idle)?;
    let before = told
        .iter()
        .find(|before| before.id == window.id && before.resets_at == Some(end))?;
    let fell = before
        .used_decimal
        .checked_sub(window.used_decimal)
        .is_some_and(|fall| fall >= RESET_FALL);
    Some((before, fell))
}
/// Whether less is used of any of `windows`, read at `at`, than `last` told
/// of the same period. `resets_since` takes such a period to have been reset,
/// and tells when better from the requests Claude turned away in between:
/// those are worth reading the session files for then, and at no other time.
pub(crate) fn fell_since(last: Option<(&[Window], i64)>, windows: &[Window], at: i64) -> bool {
    last.is_some_and(|(told, then)| {
        then < at
            && windows
                .iter()
                .any(|window| set_against(told, window).is_some_and(|(_, fell)| fell))
    })
}
/// Tells which of `windows`, read at `at`, were reset ahead of their time
/// since `last`: the windows the read before told, as this left them, and
/// when that read was. A reset leaves a period to end when it was to end, so
/// a window is set against the one before that ends at the same time. It was
/// reset where it is told to have begun later than that one, or where less
/// of it is used, as within one period the use only grows. The reset was
/// when it is told to have begun, or else after the read before. A reset is
/// mostly asked for once a limit is reached, so where `refusals` tell of a
/// request Claude turned away since that read for the period being used up,
/// the reset came after the last such request: a moment after it, so that
/// the request itself is none the period counts. Weeks that end together and
/// fell together were given back together, and what tells when one was tells
/// when they all were. With no such request that read's time is taken, which
/// counts the whole of what was used since the reset. A reset seen before
/// stays with its period, the later of two is the one that counts, and the
/// period's use counts from it.
///
/// What `windows` come to, with `at`, is the read the next one is set
/// against. Nothing here reads whose quota it is or any file: whoever keeps
/// the reads keeps them under the account they are of, and tells the
/// requests that account was refused.
pub(crate) fn resets_since(
    last: Option<(&[Window], i64)>,
    windows: &mut [Window],
    at: i64,
    refusals: &[Refusal],
) {
    let Some((told, then)) = last else {
        return;
    };
    // When a request was last turned away for a window between the reads.
    let turned = |window: &Window| {
        refusals
            .iter()
            .filter(|refusal| then < refusal.at && refusal.at <= at && refusal.of(window))
            .map(|refusal| refusal.at)
            .max()
    };
    let fell = |window: &Window| set_against(told, window).is_some_and(|(_, fell)| fell);
    // The weeks that fell and tell so, by when they end.
    let mut weeks: Vec<(i64, i64)> = windows
        .iter()
        .filter(|window| weekly(&window.id) && fell(window))
        .filter_map(|window| Some((window.resets_at?, turned(window)?)))
        .collect();
    // A week turned away under a name none of `windows` goes by, as Claude
    // Code names the week of a model whose limit takes in extra usage
    // (`seven_day_overage_included`), was one of the weeks that end when it
    // resets. Where every one of those fell, whichever it was was given back
    // after it; where one did not, nothing tells which it was.
    weeks.extend(
        refusals
            .iter()
            .filter(|refusal| then < refusal.at && refusal.at <= at && weekly(&refusal.limit))
            .filter(|refusal| !windows.iter().any(|window| refusal.names(window)))
            .filter(|refusal| {
                let mut ending = windows
                    .iter()
                    .filter(|window| {
                        weekly(&window.id) && window.resets_at == Some(refusal.resets_at)
                    })
                    .peekable();
                ending.peek().is_some() && ending.all(&fell)
            })
            .map(|refusal| (refusal.resets_at, refusal.at)),
    );
    for window in windows.iter_mut() {
        let Some((before, fell)) = set_against(told, window) else {
            continue;
        };
        let Some(end) = window.resets_at else {
            continue;
        };
        let mut restarted = before.restarted_at;
        // The same read told again is no later one.
        if then < at {
            let begun = window
                .starts_at
                .filter(|start| *start < end && before.starts_at.is_some_and(|was| was < *start));
            let reset = fell.then(|| {
                let refused = if weekly(&window.id) {
                    weeks
                        .iter()
                        .filter(|(ends, _)| *ends == end)
                        .map(|(_, refused)| *refused)
                        .max()
                } else {
                    turned(window)
                };
                refused.map_or(then, |refused| refused + 1)
            });
            restarted = restarted.max(begun).max(reset);
        }
        if let Some(restarted) = restarted {
            window.restarted_at = Some(restarted);
            window.starts_at = window.starts_at.max(Some(restarted));
        }
    }
}

fn share(value: &Value) -> Option<f64> {
    value.as_f64().filter(|v| v.is_finite())
}
/// The most decimal places an amount of money is taken to have.
const MONEY_PLACES: u64 = 8;
/// An amount said in the smallest unit of its currency, as a decimal number
/// of that currency, and the currency.
fn minor(amount: &Value) -> Option<(String, String)> {
    let units = amount["amount_minor"].as_i64().filter(|n| *n >= 0)?;
    let places = amount["exponent"].as_u64().filter(|n| *n <= MONEY_PLACES)?;
    let currency = text(&amount["currency"])?;
    Some((Decimal::new(units, places as u32).to_string(), currency))
}
/// What was spent beyond the plan, as `spend` tells it.
fn spend(spend: &Value) -> Option<Extra> {
    if spend["enabled"].as_bool() != Some(true) {
        return None;
    }
    let (used, currency) = minor(&spend["used"])?;
    Some(Extra {
        used,
        // A limit in another currency is none this amount is set against.
        limit: minor(&spend["limit"])
            .filter(|(_, limit)| *limit == currency)
            .map(|(amount, _)| amount),
        currency,
        used_percent: share(&spend["percent"]),
    })
}
/// The same as the earlier `extra_usage` tells it. Its amounts are in the
/// smallest unit where it says how many decimal places that has, and are
/// taken as they are where it does not.
fn extra_usage(extra: &Value) -> Option<Extra> {
    if extra["is_enabled"].as_bool() != Some(true) {
        return None;
    }
    let places = match &extra["decimal_places"] {
        Value::Null => None,
        places => Some(places.as_u64().filter(|n| *n <= MONEY_PLACES)? as u32),
    };
    let amount = |value: &Value| {
        let reported = used(value)?.0;
        if reported.is_sign_negative() {
            return None;
        }
        Some(match places {
            Some(places) => {
                let mut whole = reported
                    .checked_div(Decimal::from(10u64.pow(places)))?
                    .round_dp_with_strategy(places, RoundingStrategy::MidpointAwayFromZero);
                whole.rescale(places);
                whole.to_string()
            }
            None => reported.to_string(),
        })
    };
    Some(Extra {
        used: amount(&extra["used_credits"])?,
        limit: amount(&extra["monthly_limit"]),
        currency: text(&extra["currency"]).unwrap_or_else(|| "USD".into()),
        used_percent: share(&extra["utilization"]),
    })
}
/// Use beyond the plan, where it is turned on and told in a shape that is
/// known: `spend` first, which says its unit itself.
fn parse_extra(value: &Value) -> Option<Extra> {
    spend(&value["spend"]).or_else(|| extra_usage(&value["extra_usage"]))
}
/// Where the seven days' use came from. A row that does not tell all of it
/// is left out.
fn parse_breakdown(value: &Value) -> Vec<Share> {
    value["seven_day_breakdown"]["rows"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|row| {
            Some(Share {
                key: text(&row["key"])?,
                name: text(&row["display_name"])?,
                percent: share(&row["percent"])?,
                percent_of_limit: share(&row["percent_of_limit"])?,
            })
        })
        .collect()
}

impl Service {
    pub async fn get(&self, home: PathBuf, refresh: bool) -> View {
        self.get_at(home.clone(), refresh, ENDPOINT, login(home))
            .await
    }
    /// Asks Claude at `endpoint` for the quota of the login whose access
    /// token is `token`. Nothing is read from a settings directory and
    /// nothing is kept: whose the login is, and for how long an answer or a
    /// refusal holds, is for the caller to know.
    pub(crate) async fn ask(
        &self,
        endpoint: &str,
        token: &str,
    ) -> std::result::Result<Answer, Unanswered> {
        let unanswered = |error: AppError| Unanswered {
            error,
            retry_at: None,
        };
        let response = self
            .client
            .get(endpoint)
            .bearer_auth(token)
            .header("anthropic-beta", "oauth-2025-04-20")
            .send()
            .await
            .map_err(|_| unanswered(fail("Claude 额度查询失败，请重试")))?;
        let status = response.status();
        if status.as_u16() == 429 {
            return Err(Unanswered {
                error: fail("Claude 额度查询受限，请稍后重试"),
                retry_at: Some(super::model::limited_until_with(
                    response.headers(),
                    300_000,
                    None,
                )),
            });
        }
        if !status.is_success() {
            return Err(unanswered(fail(match status.as_u16() {
                401 => REVOKED,
                403 => "Claude 登录没有额度读取权限",
                _ => "Claude 额度服务暂不可用，请重试",
            })));
        }
        let value: Value = response
            .json()
            .await
            .map_err(|_| unanswered(fail("Claude 额度响应无法解析")))?;
        Ok(Answer {
            windows: parse(&value).map_err(unanswered)?,
            extra: parse_extra(&value),
            breakdown: parse_breakdown(&value),
        })
    }
    /// Whose login Claude Code holds for `home`, as a view nothing was read
    /// for: Claude is not asked. It serves whoever asks about another
    /// account than this one, and like the quota it is looked up again only
    /// after five minutes or on `refresh`.
    pub(crate) async fn signed_in(&self, home: PathBuf, refresh: bool) -> View {
        self.signed_in_at(home.clone(), refresh, login(home)).await
    }
    /// Drops what is held in memory, so that the next read asks again
    /// however recent the last one was: the login it was read with is no
    /// longer the one in use.
    pub(crate) async fn forget(&self) {
        *self.cache.lock().await = None;
        *self.signed_in.lock().await = None;
    }
    async fn signed_in_at(
        &self,
        home: PathBuf,
        refresh: bool,
        auth: impl std::future::Future<Output = Login>,
    ) -> View {
        // The address Claude Code recorded is told only with the account it
        // is of.
        let told = |identity: Option<Identity>, label: Option<String>| {
            let mut view = View {
                account: label.filter(|_| identity.is_some()),
                ..Default::default()
            };
            view.name(identity);
            view
        };
        if !refresh {
            if let Some(read) = self
                .cache
                .lock()
                .await
                .as_ref()
                .filter(|c| c.home == home && c.at.elapsed() < HELD)
            {
                return told(read.view.identity.clone(), read.view.account.clone());
            }
            if let Some((_, _, view)) = self
                .signed_in
                .lock()
                .await
                .as_ref()
                .filter(|(of, at, _)| *of == home && at.elapsed() < HELD)
            {
                return view.clone();
            }
        }
        let who = match auth.await {
            Ok(auth) => Some(auth.who),
            Err(refused) => refused.who,
        };
        let view = match who {
            Some(who) => {
                let account =
                    live::oauth_account(&live::global_file(&home, dirs::home_dir().as_deref()));
                told(
                    identity(&who, &account, super::model::now()),
                    account_label(&account),
                )
            }
            None => View::default(),
        };
        *self.signed_in.lock().await = Some((home, Instant::now(), view.clone()));
        view
    }
    async fn get_at(
        &self,
        home: PathBuf,
        refresh: bool,
        endpoint: &str,
        auth: impl std::future::Future<Output = Login>,
    ) -> View {
        let mut cache = self.cache.lock().await;
        if let Some(saved) = cache
            .as_ref()
            .filter(|c| !refresh && c.home == home && c.at.elapsed() < HELD)
        {
            return saved.view.clone();
        }
        let global = || live::global_file(&home, dirs::home_dir().as_deref());
        let auth = match auth.await {
            Ok(auth) => auth,
            Err(refused) => {
                *cache = None;
                let mut view = View {
                    error: Some(refused.error.message),
                    ..Default::default()
                };
                if let Some(who) = refused.who {
                    let account = live::oauth_account(&global());
                    let identity = identity(&who, &account, super::model::now());
                    // The address goes only with the account it is of.
                    view.account = account_label(&account).filter(|_| identity.is_some());
                    view.name(identity);
                }
                return view;
            }
        };
        let now = super::model::now();
        let fingerprint = storage::digest(auth.token.as_bytes());
        if let Some(saved) = cache
            .as_ref()
            .filter(|c| c.home == home && c.fingerprint == fingerprint)
        {
            if saved.retry_at.is_some_and(|at| at > now) {
                return saved.view.clone();
            }
        }
        let mut view = cache
            .as_ref()
            .filter(|c| c.home == home && c.fingerprint == fingerprint)
            .map(|c| c.view.clone())
            .unwrap_or_default();
        let account = live::oauth_account(&global());
        view.account = account_label(&account);
        view.plan = plan_name(&auth, &account);
        view.name(identity(&auth.who, &account, now));
        view.error = None;
        let retry_at = match self.ask(endpoint, &auth.token).await {
            Ok(answer) => {
                view.windows = answer.windows;
                view.extra = answer.extra;
                view.breakdown = answer.breakdown;
                view.updated_at = Some(super::model::now());
                None
            }
            Err(unanswered) => {
                view.error = Some(unanswered.error.message);
                unanswered.retry_at
            }
        };
        *cache = Some(Cached {
            home,
            fingerprint,
            at: Instant::now(),
            view: view.clone(),
            retry_at,
        });
        view
    }
}
impl View {
    /// Says whose quota the view is of.
    fn name(&mut self, identity: Option<Identity>) {
        self.account_key = identity.as_ref().map(|who| who.key.clone());
        self.identity = identity;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::path::Path;
    /// The login as it is read where Claude Code keeps none in a keychain.
    fn file_credentials(home: &Path) -> Login {
        match live::file_login(home) {
            Ok(Some(raw)) => parse_credentials(&raw),
            Ok(None) => Err(signed_out()),
            Err(error) => Err(Refused { error, who: None }),
        }
    }
    #[test]
    fn parses_reported_windows_and_keeps_unknown_reset_empty() {
        let windows = parse(&json!({"five_hour":{"utilization":0,"resets_at":"2026-11-06T12:00:00Z"},"seven_day":{"utilization":42.5,"resets_at":null},"seven_day_opus":null})).unwrap();
        assert_eq!(windows.len(), 2);
        assert_eq!(windows[0].used_percent, 0.0);
        assert_eq!(windows[0].used_decimal, rust_decimal::Decimal::ZERO);
        assert_eq!(windows[1].resets_at, None);
        assert!(parse(&json!({})).is_err());

        let exact: Value = serde_json::from_str(
            r#"{"five_hour":{"utilization":0.0000000000000001,"resets_at":null},"seven_day":{"utilization":99.9999999999999999,"resets_at":null}}"#,
        )
        .unwrap();
        let exact_windows = parse(&exact).unwrap();
        assert_eq!(
            exact_windows[0].used_decimal.to_string(),
            "0.0000000000000001"
        );
        assert_eq!(
            exact_windows[1].used_decimal.to_string(),
            "99.9999999999999999"
        );
        // Serialized RPC shape preserves `usedPercent` without exposing `usedDecimal`.
        let serialized = serde_json::to_value(&exact_windows[1]).unwrap();
        assert_eq!(serialized["usedPercent"], json!(100.0));
        assert!(serialized.get("usedDecimal").is_none());
    }
    #[test]
    fn model_scoped_limits_become_windows_with_precise_figures() {
        let windows = parse(&json!({
            "five_hour": null,
            "seven_day": {"utilization": 2.0, "utilization_precise": 1.2, "resets_at": "2026-12-12T05:59:59.698404+00:00", "limit_dollars": null, "used_dollars": null, "remaining_dollars": null, "locked_reason": null},
            "seven_day_oauth_apps": null, "seven_day_opus": null, "seven_day_sonnet": null, "seven_day_cowork": null,
            "extra_usage": {"is_enabled": false, "monthly_limit": null, "used_credits": null, "utilization": null},
            "limits": [
                {"kind": "weekly_all", "group": "weekly", "percent": 2, "severity": "normal", "resets_at": "2026-12-12T05:59:59.698404+00:00", "scope": null, "is_active": false, "percent_precise": 1.2},
                {"kind": "weekly_scoped", "group": "weekly", "percent": 3, "severity": "normal", "resets_at": "2026-12-13T06:00:00.250000+00:00", "scope": {"model": {"id": null, "display_name": "Fable"}, "surface": null}, "is_active": true, "percent_precise": 2.2}
            ],
            "weekly_scoped_shares": [{"limit_index": 1, "used_percent_of_weekly": 2, "allowance_percent_of_weekly": 50}]
        }))
        .unwrap();
        let [idle, week, fable] = &windows[..] else {
            panic!("expected the idle five hours, the week and the Fable limit, got {windows:?}");
        };
        assert_eq!((idle.id.as_str(), idle.idle), ("five_hour", true));
        assert_eq!((week.idle, fable.idle), (false, false));
        assert_eq!(
            (week.id.as_str(), week.label.as_str()),
            ("seven_day", "当前 7d")
        );
        assert_eq!(week.used_percent, 1.2);
        assert_eq!(week.used_decimal.to_string(), "1.2");
        // Told a third of a second short of the hour, it is the hour.
        assert_eq!(week.resets_at, Some(1_797_055_200_000));
        assert_eq!(
            (fable.id.as_str(), fable.label.as_str()),
            ("weekly_scoped:fable", "Fable · 当前 7d")
        );
        assert_eq!(fable.used_percent, 2.2);
        assert_eq!(fable.used_decimal.to_string(), "2.2");
        // A quarter of a second past the hour is the hour as well.
        assert_eq!(fable.resets_at, Some(1_797_141_600_000));
        assert_eq!(week.weekly_model, None);
        assert_eq!(fable.weekly_model.as_deref(), Some("Fable"));
    }
    #[test]
    fn limit_already_reported_as_a_named_period_appears_once() {
        let windows = parse(&json!({
            "seven_day": {"utilization": 10, "resets_at": null},
            "seven_day_opus": {"utilization": 20, "utilization_precise": 19.5, "resets_at": null},
            "limits": [
                {"kind": "weekly_all", "group": "weekly", "percent": 10, "scope": null},
                {"kind": "weekly_scoped", "group": "weekly", "percent": 20, "percent_precise": 19.5, "scope": {"model": {"id": null, "display_name": "Opus"}, "surface": null}},
                {"kind": "weekly_scoped", "group": "weekly", "percent": 4, "scope": {"model": {"display_name": "Fable"}}},
                {"kind": "weekly_scoped", "group": "weekly", "percent": 5, "scope": {"model": {"display_name": "Fable"}}}
            ]
        }))
        .unwrap();
        let ids: Vec<_> = windows.iter().map(|w| w.id.as_str()).collect();
        assert_eq!(ids, ["seven_day", "seven_day_opus", "weekly_scoped:fable"]);
        assert_eq!(windows[1].used_percent, 19.5);
        assert_eq!(windows[2].used_percent, 4.0);
        let models: Vec<_> = windows.iter().map(|w| w.weekly_model.as_deref()).collect();
        assert_eq!(models, [None, Some("Opus"), Some("Fable")]);
    }
    #[test]
    fn rounded_figures_stand_in_and_unusable_limits_are_skipped() {
        let windows = parse(&json!({
            "seven_day": {"utilization": 7, "utilization_precise": null, "resets_at": null},
            "limits": [
                {"kind": "weekly_scoped", "group": "weekly", "percent": 3, "percent_precise": null, "scope": {"model": {"display_name": "Fable"}}},
                {"kind": "session_scoped", "group": "session", "percent": 4, "scope": {"model": null, "surface": {"display_name": "Cowork"}}},
                {"kind": "weekly_scoped", "group": "weekly", "percent": 5, "scope": {"surface": "Chrome"}},
                {"kind": "weekly_scoped", "group": "weekly", "percent": 6, "scope": {"model": {"display_name": ""}, "surface": null}},
                {"kind": "weekly_scoped", "group": "weekly", "percent": 6, "scope": {}},
                {"kind": "weekly_scoped", "group": "weekly", "percent": null, "scope": {"model": {"display_name": "Haiku"}}},
                "unexpected",
                null
            ]
        }))
        .unwrap();
        let shown: Vec<_> = windows
            .iter()
            .map(|w| (w.id.as_str(), w.label.as_str(), w.used_percent))
            .collect();
        assert_eq!(
            shown,
            [
                ("seven_day", "当前 7d", 7.0),
                ("weekly_scoped:fable", "Fable · 当前 7d", 3.0),
                ("session_scoped:cowork", "Cowork · session", 4.0),
                ("weekly_scoped:chrome", "Chrome · 当前 7d", 5.0),
            ]
        );
        // Only a model's week is one: not a surface's, nor a session.
        let models: Vec<_> = windows.iter().map(|w| w.weekly_model.as_deref()).collect();
        assert_eq!(models, [None, Some("Fable"), None, None]);
        for limits in [
            json!(null),
            json!({"kind": "weekly_scoped"}),
            json!("weekly"),
        ] {
            let windows = parse(
                &json!({"seven_day": {"utilization": 7, "resets_at": null}, "limits": limits}),
            )
            .unwrap();
            assert_eq!(windows.len(), 1);
        }
        assert!(parse(
            &json!({"limits": [{"kind": "weekly_all", "group": "weekly", "percent": 2, "scope": null}]})
        )
        .is_err());
    }
    #[test]
    fn plan_is_the_recorded_name_then_the_tier_then_the_subscription() {
        let login = |mut oauth: Value| {
            oauth["accessToken"] = json!("fixture");
            credentials(json!({"claudeAiOauth": oauth})).unwrap()
        };
        let plan = |oauth: Value, account: Value| plan_name(&login(oauth), &account);
        let max = || json!({"subscriptionType": "max", "rateLimitTier": "default_claude_max_20x", "accountUuid": "fixture-account"});
        assert_eq!(
            plan(
                max(),
                json!({"planDisplayName": "Ultra", "accountUuid": "fixture-account"})
            )
            .as_deref(),
            Some("Ultra")
        );
        assert_eq!(
            plan(max(), json!({"planDisplayName": "Ultra"})).as_deref(),
            Some("Ultra")
        );
        assert_eq!(
            plan(
                json!({"subscriptionType": "pro"}),
                json!({"planDisplayName": "Ultra", "accountUuid": "fixture-account"})
            )
            .as_deref(),
            Some("Ultra")
        );
        // The global file describes another account than the login.
        assert_eq!(
            plan(
                max(),
                json!({"planDisplayName": "Ultra", "accountUuid": "fixture-other"})
            )
            .as_deref(),
            Some("Max 20x")
        );
        assert_eq!(
            plan(max(), json!({"planDisplayName": ""})).as_deref(),
            Some("Max 20x")
        );
        assert_eq!(
            plan(
                json!({"subscriptionType": "max", "rateLimitTier": "default_claude_max_5x"}),
                Value::Null
            )
            .as_deref(),
            Some("Max 5x")
        );
        for (subscription, name) in [
            ("pro", "Pro"),
            ("max", "Max"),
            ("team", "Team"),
            ("enterprise", "Enterprise"),
            ("fixture_plan", "Fixture_plan"),
        ] {
            assert_eq!(
                plan(
                    json!({"subscriptionType": subscription, "rateLimitTier": "default_claude_ai"}),
                    Value::Null
                )
                .as_deref(),
                Some(name)
            );
        }
        assert_eq!(plan(json!({"subscriptionType": ""}), Value::Null), None);
        assert_eq!(plan(json!({}), json!({"planDisplayName": 1})), None);
    }
    #[test]
    fn missing_expired_and_inference_only_credentials_report_errors() {
        assert!(credentials(json!({})).is_err());
        assert!(
            credentials(json!({"claudeAiOauth":{"accessToken":"fixture","expiresAt":1}})).is_err()
        );
        assert!(credentials(
            json!({"claudeAiOauth":{"accessToken":"fixture","scopes":["user:inference"]}})
        )
        .is_err());
        assert!(credentials(
            json!({"claudeAiOauth":{"accessToken":"fixture","scopes":["user:profile"]}})
        )
        .is_ok());
    }
    #[tokio::test]
    async fn cache_refresh_account_switch_and_http_failures() {
        use std::sync::{
            atomic::{AtomicUsize, Ordering},
            Arc,
        };
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let calls = Arc::new(AtomicUsize::new(0));
        let counter = calls.clone();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let endpoint = format!("http://{}/", listener.local_addr().unwrap());
        let retry_date = std::time::SystemTime::now() + Duration::from_secs(120);
        let date_at = (retry_date
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs()
            * 1000) as i64;
        let date_header = format!("Retry-After: {}\r\n", httpdate::fmt_http_date(retry_date));
        let task = tokio::spawn(async move {
            loop {
                let (mut stream, _) = listener.accept().await.unwrap();
                let mut bytes = vec![0; 8192];
                let count = stream.read(&mut bytes).await.unwrap();
                let headers = String::from_utf8_lossy(&bytes[..count]);
                assert!(headers.contains("anthropic-beta: oauth-2025-04-20"));
                assert!(headers.contains("authorization: Bearer fixture-"));
                let n = counter.fetch_add(1, Ordering::SeqCst);
                let (status, extra, body) = match n {
                    1 => ("429 Too Many Requests", "Retry-After: 60\r\n", "{}".into()),
                    3 => ("401 Unauthorized", "", "{}".into()),
                    4 => ("403 Forbidden", "", "{}".into()),
                    5 => ("429 Too Many Requests", date_header.as_str(), "{}".into()),
                    _ => ("200 OK", "", json!({"five_hour":{"utilization":30.0,"resets_at":null},"seven_day":{"utilization":40.0,"resets_at":null}}).to_string()),
                };
                stream.write_all(format!("HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n{extra}Connection: close\r\n\r\n{body}", body.len()).as_bytes()).await.unwrap();
            }
        });
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().to_path_buf();
        let write = |token: &str| {
            std::fs::write(home.join(".credentials.json"), json!({"claudeAiOauth":{"accessToken":token,"subscriptionType":"max","accountUuid":"fixture-account","scopes":["user:profile"]}}).to_string()).unwrap()
        };
        let record = |account: &str| {
            std::fs::write(
                home.join(".claude.json"),
                json!({"oauthAccount":{"emailAddress":"fixture@example.invalid","accountUuid":account,"planDisplayName":"Ultra"}}).to_string(),
            )
            .unwrap()
        };
        record("fixture-account");
        let service = Service::default();
        let absent = service
            .get_at(home.clone(), false, &endpoint, async {
                file_credentials(&home)
            })
            .await;
        assert!(absent.error.unwrap().contains("登录"));
        assert!(service.cache.lock().await.is_none());
        write("fixture-one");
        let first = service
            .get_at(home.clone(), false, &endpoint, async {
                file_credentials(&home)
            })
            .await;
        assert_eq!(first.account.as_deref(), Some("fixture@example.invalid"));
        assert_eq!(first.plan.as_deref(), Some("Ultra"));
        assert_eq!(first.windows.len(), 2);
        assert!(first.error.is_none());
        service
            .get_at(home.clone(), false, &endpoint, async {
                panic!("cached quota must not read credentials")
            })
            .await;
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        let limited = service
            .get_at(home.clone(), true, &endpoint, async {
                file_credentials(&home)
            })
            .await;
        assert!(limited.error.unwrap().contains("受限"));
        assert!(
            service
                .cache
                .lock()
                .await
                .as_ref()
                .unwrap()
                .retry_at
                .unwrap()
                >= super::super::model::now() + 50_000
        );
        service
            .get_at(home.clone(), true, &endpoint, async {
                file_credentials(&home)
            })
            .await;
        assert_eq!(calls.load(Ordering::SeqCst), 2);
        // Automatic refresh can keep the previous account for five minutes.
        write("fixture-two");
        let cached = service
            .get_at(home.clone(), false, &endpoint, async {
                panic!("fresh cache must not read the changed account")
            })
            .await;
        assert!(cached.error.unwrap().contains("受限"));
        assert_eq!(calls.load(Ordering::SeqCst), 2);
        // Manual refresh reads the new account without inheriting the old throttle.
        record("fixture-other");
        let switched = service
            .get_at(home.clone(), true, &endpoint, async {
                file_credentials(&home)
            })
            .await;
        assert!(switched.error.is_none());
        // The name recorded for another account is not this login's plan.
        assert_eq!(switched.plan.as_deref(), Some("Max"));
        assert_eq!(calls.load(Ordering::SeqCst), 3);
        let expired = service
            .get_at(home.clone(), true, &endpoint, async {
                file_credentials(&home)
            })
            .await;
        assert!(expired.error.unwrap().contains("失效"));
        let denied = service
            .get_at(home.clone(), true, &endpoint, async {
                file_credentials(&home)
            })
            .await;
        assert!(denied.error.unwrap().contains("权限"));
        let date_limited = service
            .get_at(home.clone(), true, &endpoint, async {
                file_credentials(&home)
            })
            .await;
        assert!(date_limited.error.unwrap().contains("受限"));
        assert!(
            date_limited.updated_at.is_some(),
            "rate-limited fallback preserves last successful updated_at"
        );
        let retry_at = service
            .cache
            .lock()
            .await
            .as_ref()
            .unwrap()
            .retry_at
            .unwrap();
        assert_eq!(retry_at, date_at);
        std::fs::remove_file(home.join(".credentials.json")).unwrap();
        service.cache.lock().await.as_mut().unwrap().at -= Duration::from_secs(301);
        let absent = service
            .get_at(home.clone(), false, &endpoint, async {
                file_credentials(&home)
            })
            .await;
        assert!(absent.error.unwrap().contains("登录"));
        assert!(absent.windows.is_empty());
        task.abort();
    }
    #[tokio::test]
    async fn a_token_alone_is_asked_with_and_a_limit_says_when_to_ask_again() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let endpoint = format!("http://{}/", listener.local_addr().unwrap());
        let task = tokio::spawn(async move {
            for n in 0.. {
                let (mut stream, _) = listener.accept().await.unwrap();
                let mut bytes = vec![0; 8192];
                let count = stream.read(&mut bytes).await.unwrap();
                let headers = String::from_utf8_lossy(&bytes[..count]);
                assert!(headers.contains("anthropic-beta: oauth-2025-04-20"));
                assert!(headers.contains("authorization: Bearer fixture-token\r\n"));
                let (status, extra, body) = match n {
                    0 => ("200 OK", "", json!({"five_hour":{"utilization":30.0,"resets_at":null},"seven_day":{"utilization":40.0,"resets_at":null},"seven_day_breakdown":{"rows":[{"key":"fixture","display_name":"Fixture","percent":50.0,"percent_of_limit":20.0}]}}).to_string()),
                    _ => ("429 Too Many Requests", "Retry-After: 60\r\n", "{}".into()),
                };
                stream.write_all(format!("HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n{extra}Connection: close\r\n\r\n{body}", body.len()).as_bytes()).await.unwrap();
            }
        });
        let service = Service::default();
        let answer = service.ask(&endpoint, "fixture-token").await.unwrap();
        assert_eq!(answer.windows.len(), 2);
        assert!(answer.extra.is_none());
        assert_eq!(answer.breakdown.len(), 1);
        let asked = super::super::model::now();
        let limited = service.ask(&endpoint, "fixture-token").await.unwrap_err();
        assert!(limited.error.message.contains("受限"));
        assert!(limited.retry_at.unwrap() >= asked + 50_000);
        // Neither is kept: that is for whoever asked.
        assert!(service.cache.lock().await.is_none());
        task.abort();
    }
    #[tokio::test]
    async fn a_forgotten_quota_is_read_again_without_a_refresh() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let endpoint = format!("http://{}/", listener.local_addr().unwrap());
        let asked = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let tokens = asked.clone();
        let task = tokio::spawn(async move {
            loop {
                let (mut stream, _) = listener.accept().await.unwrap();
                let mut bytes = vec![0; 8192];
                let count = stream.read(&mut bytes).await.unwrap();
                let headers = String::from_utf8_lossy(&bytes[..count]).into_owned();
                let token = headers
                    .lines()
                    .find_map(|line| line.strip_prefix("authorization: Bearer "))
                    .unwrap_or_default();
                tokens.lock().unwrap().push(token.to_owned());
                let body = json!({"seven_day":{"utilization":40.0,"resets_at":null}}).to_string();
                stream.write_all(format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).as_bytes()).await.unwrap();
            }
        });
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().to_path_buf();
        let sign_in = |token: &str, email: &str| {
            std::fs::write(
                home.join(".credentials.json"),
                json!({"claudeAiOauth":{"accessToken":token,"scopes":["user:profile"]}})
                    .to_string(),
            )
            .unwrap();
            std::fs::write(
                home.join(".claude.json"),
                json!({"oauthAccount":{"emailAddress":email}}).to_string(),
            )
            .unwrap();
        };
        let service = Service::default();
        sign_in("fixture-one", "first@example.invalid");
        let first = service
            .get_at(home.clone(), false, &endpoint, async {
                file_credentials(&home)
            })
            .await;
        assert_eq!(first.account.as_deref(), Some("first@example.invalid"));
        // Another account signs in: what is held still answers for the first.
        sign_in("fixture-two", "second@example.invalid");
        let held = service
            .get_at(home.clone(), false, &endpoint, async {
                panic!("held quota must not read credentials")
            })
            .await;
        assert_eq!(held.account, first.account);
        assert_eq!(*asked.lock().unwrap(), ["fixture-one"]);
        service.forget().await;
        assert!(service.cache.lock().await.is_none());
        let next = service
            .get_at(home.clone(), false, &endpoint, async {
                file_credentials(&home)
            })
            .await;
        assert_eq!(next.account.as_deref(), Some("second@example.invalid"));
        assert!(next.error.is_none());
        assert_eq!(*asked.lock().unwrap(), ["fixture-one", "fixture-two"]);
        task.abort();
    }
    #[test]
    fn a_period_begins_where_claude_says_or_its_length_tells() {
        let windows = parse(&json!({
            "five_hour": {"utilization": 10, "resets_at": "2026-12-09T10:00:00+00:00"},
            "seven_day": {"utilization": 9, "utilization_precise": 8.9, "resets_at": "2026-12-12T05:59:59.609133+00:00"},
            "seven_day_opus": {"utilization": 3, "resets_at": "2026-12-13T00:00:00Z"},
            "seven_day_breakdown": {"as_of": "2026-12-09T02:00:00Z", "window_started_at": "2026-12-05T06:00:00.609133+00:00", "rows": []},
            "limits": [
                {"kind": "weekly_scoped", "group": "weekly", "percent": 3, "resets_at": "2026-12-14T00:00:00Z", "scope": {"model": {"display_name": "Fable"}}},
                {"kind": "session_scoped", "group": "session", "percent": 4, "resets_at": "2026-12-09T08:00:00Z", "scope": {"surface": {"display_name": "Cowork"}}},
                {"kind": "weekly_scoped", "group": "weekly", "percent": 5, "scope": {"surface": "Chrome"}}
            ]
        }))
        .unwrap();
        let at = |time: &str| reset(&json!(time)).unwrap();
        let bounds: Vec<_> = windows
            .iter()
            .map(|w| (w.id.as_str(), w.starts_at, w.resets_at))
            .collect();
        assert_eq!(
            bounds,
            [
                // Five hours before it resets.
                (
                    "five_hour",
                    Some(at("2026-12-09T05:00:00Z")),
                    Some(at("2026-12-09T10:00:00Z"))
                ),
                // Where the breakdown says, which is a second off seven days.
                (
                    "seven_day",
                    Some(at("2026-12-05T06:00:00.609Z")),
                    Some(at("2026-12-12T05:59:59.609Z"))
                ),
                // Any other week: seven days before it resets.
                (
                    "seven_day_opus",
                    Some(at("2026-12-06T00:00:00Z")),
                    Some(at("2026-12-13T00:00:00Z"))
                ),
                (
                    "weekly_scoped:fable",
                    Some(at("2026-12-07T00:00:00Z")),
                    Some(at("2026-12-14T00:00:00Z"))
                ),
                // How long a session is, nothing says.
                (
                    "session_scoped:cowork",
                    None,
                    Some(at("2026-12-09T08:00:00Z"))
                ),
                ("weekly_scoped:chrome", None, None),
            ]
        );
        // Without a breakdown the week is seven days as well, and one that
        // could not be of this period is passed over.
        let week = |breakdown: Value| {
            let windows = parse(&json!({
                "seven_day": {"utilization": 9, "resets_at": "2026-12-12T06:00:00Z"},
                "seven_day_breakdown": breakdown,
            }))
            .unwrap();
            windows[0].starts_at
        };
        let seven = Some(at("2026-12-05T06:00:00Z"));
        for unusable in [
            Value::Null,
            json!({}),
            json!({"window_started_at": null}),
            json!({"window_started_at": "soon"}),
            json!({"window_started_at": 1_796_450_400_000_i64}),
            // It began when it ends, or after.
            json!({"window_started_at": "2026-12-12T06:00:00Z"}),
            json!({"window_started_at": "2026-12-13T06:00:00Z"}),
            // More than eight days back is another week's.
            json!({"window_started_at": "2026-12-04T05:59:00Z"}),
        ] {
            assert_eq!(week(unusable.clone()), seven, "{unusable}");
        }
        assert_eq!(
            week(json!({"window_started_at": "2026-12-04T06:00:00Z"})),
            Some(at("2026-12-04T06:00:00Z"))
        );
        // Claude tells one bound up to a second apart from read to read.
        let told = |at: &str| {
            let windows =
                parse(&json!({"seven_day": {"utilization": 9, "resets_at": at}})).unwrap();
            (windows[0].starts_at, windows[0].resets_at)
        };
        let hour = (
            Some(at("2026-12-05T06:00:00Z")),
            Some(at("2026-12-12T06:00:00Z")),
        );
        for read in [
            "2026-12-12T06:00:00.502+00:00",
            "2026-12-12T05:59:59.684+00:00",
            "2026-12-12T05:59:59.842133+00:00",
        ] {
            assert_eq!(told(read), hour, "{read}");
        }
        // The same answer tells the same beginning whenever it is read.
        let again = json!({"seven_day": {"utilization": 9, "resets_at": "2026-12-12T06:00:00Z"}});
        assert_eq!(
            parse(&again).unwrap()[0].starts_at,
            parse(&again).unwrap()[0].starts_at
        );
    }
    #[test]
    fn a_period_named_and_left_null_is_idle_and_is_no_quota_by_itself() {
        let windows = parse(&json!({
            "five_hour": null,
            "seven_day": {"utilization": 9, "resets_at": null},
            "seven_day_opus": null,
            "seven_day_oauth_apps": null,
        }))
        .unwrap();
        let listed: Vec<_> = windows
            .iter()
            .map(|w| (w.id.as_str(), w.label.as_str(), w.idle))
            .collect();
        assert_eq!(
            listed,
            [
                ("five_hour", "当前 5h", true),
                ("seven_day", "当前 7d", false)
            ]
        );
        let idle = serde_json::to_value(&windows[0]).unwrap();
        assert_eq!(
            idle,
            json!({"id": "five_hour", "label": "当前 5h", "usedPercent": 0.0, "resetsAt": null,
                "startsAt": null, "restartedAt": null, "idle": true, "severity": null, "lockedReason": null, "usage": null})
        );
        // A period under way does not say that it is not idle.
        assert!(serde_json::to_value(&windows[1])
            .unwrap()
            .get("idle")
            .is_none());
        let week_idle = parse(&json!({
            "five_hour": {"utilization": 1, "resets_at": null},
            "seven_day": null,
        }))
        .unwrap();
        let idle: Vec<_> = week_idle.iter().map(|w| w.idle).collect();
        assert_eq!(idle, [false, true]);
        // A key that is not there names no period.
        let absent = parse(&json!({"seven_day": {"utilization": 9, "resets_at": null}})).unwrap();
        assert_eq!(absent.len(), 1);
        // Both periods named and neither under way: nothing was used yet,
        // which is an answer and not a failure.
        for quiet in [
            json!({"five_hour": null, "seven_day": null}),
            json!({"five_hour": null, "seven_day": null, "limits": [{"kind": "weekly_all", "group": "weekly", "percent": 0, "scope": null}]}),
        ] {
            let windows = parse(&quiet).unwrap();
            let ids: Vec<_> = windows.iter().map(|w| (w.id.as_str(), w.idle)).collect();
            assert_eq!(ids, [("five_hour", true), ("seven_day", true)], "{quiet}");
        }
        // One of them left out is no quota to show.
        for nothing in [
            json!({"five_hour": null}),
            json!({"seven_day": null}),
            json!({}),
        ] {
            let error = parse(&nothing).unwrap_err();
            assert_eq!(error.message, "Claude 未返回可用的周期额度", "{nothing}");
        }
        // An idle period takes nothing a limit says.
        let scoped = parse(&json!({
            "five_hour": null,
            "seven_day": null,
            "limits": [
                {"kind": "weekly_all", "group": "weekly", "percent": 0, "severity": "warning", "scope": null},
                {"kind": "weekly_scoped", "group": "weekly", "percent": 3, "scope": {"model": {"display_name": "Fable"}}}
            ]
        }))
        .unwrap();
        let shown: Vec<_> = scoped
            .iter()
            .map(|w| (w.id.as_str(), w.idle, w.severity.as_deref()))
            .collect();
        assert_eq!(
            shown,
            [
                ("five_hour", true, None),
                ("seven_day", true, None),
                ("weekly_scoped:fable", false, None)
            ]
        );
    }
    #[test]
    fn what_claude_says_of_a_limit_is_kept_unless_it_is_normal() {
        let windows = parse(&json!({
            "five_hour": {"utilization": 91, "resets_at": "2026-12-09T10:00:00Z", "locked_reason": null},
            "seven_day": {"utilization": 99, "resets_at": "2026-12-12T06:00:00Z", "locked_reason": "extra_usage_required"},
            "seven_day_sonnet": {"utilization": 3, "resets_at": "2026-12-12T06:00:00Z", "locked_reason": ""},
            "limits": [
                {"kind": "session_all", "group": "session", "percent": 91, "severity": "warning", "resets_at": "2026-12-09T10:00:00Z", "scope": null},
                {"kind": "weekly_all", "group": "weekly", "percent": 99, "severity": "critical", "resets_at": "2026-12-12T06:00:00Z", "scope": null},
                {"kind": "weekly_scoped", "group": "weekly", "percent": 3, "severity": "normal", "scope": {"model": {"display_name": "Sonnet"}}},
                {"kind": "weekly_scoped", "group": "weekly", "percent": 80, "severity": "warning", "locked_reason": "limit_reached", "scope": {"model": {"display_name": "Fable"}}},
                {"kind": "weekly_scoped", "group": "weekly", "percent": 1, "severity": "", "scope": {"surface": "Chrome"}}
            ]
        }))
        .unwrap();
        let said: Vec<_> = windows
            .iter()
            .map(|w| {
                (
                    w.id.as_str(),
                    w.severity.as_deref(),
                    w.locked_reason.as_deref(),
                )
            })
            .collect();
        assert_eq!(
            said,
            [
                ("five_hour", Some("warning"), None),
                ("seven_day", Some("critical"), Some("extra_usage_required")),
                ("seven_day_sonnet", None, None),
                (
                    "weekly_scoped:fable",
                    Some("warning"),
                    Some("limit_reached")
                ),
                ("weekly_scoped:chrome", None, None),
            ]
        );
        // An unscoped limit that ends at another time is not the five hours'.
        let other = parse(&json!({
            "five_hour": {"utilization": 91, "resets_at": "2026-12-09T10:00:00Z"},
            "limits": [
                {"kind": "session_all", "group": "session", "percent": 91, "severity": "warning", "resets_at": "2026-12-09T11:00:00Z", "scope": null},
                {"kind": "session_all", "group": "session", "percent": 91, "severity": "warning", "scope": null}
            ]
        }))
        .unwrap();
        assert_eq!(other[0].severity, None);
    }
    #[test]
    fn use_beyond_the_plan_is_told_where_it_is_on_and_its_shape_is_known() {
        let extra = |value: Value| parse_extra(&value);
        // As the account in hand answers: both off.
        assert_eq!(
            extra(json!({
                "extra_usage": {"is_enabled": false, "monthly_limit": null, "used_credits": null, "utilization": null, "currency": null, "decimal_places": null, "disabled_reason": null},
                "spend": {"used": {"amount_minor": 0, "currency": "USD", "exponent": 2}, "limit": null, "percent": 0, "severity": "normal", "enabled": false, "cap": null, "balance": null}
            })),
            None
        );
        assert_eq!(extra(json!({})), None);
        // `spend` says its own unit and comes first.
        let spent = extra(json!({
            "extra_usage": {"is_enabled": true, "monthly_limit": 9900, "used_credits": 77, "utilization": 1, "currency": "EUR", "decimal_places": 2},
            "spend": {"used": {"amount_minor": 1234, "currency": "USD", "exponent": 2}, "limit": {"amount_minor": 5000, "currency": "USD", "exponent": 2}, "percent": 24.68, "enabled": true}
        }))
        .unwrap();
        assert_eq!(
            spent,
            Extra {
                used: "12.34".into(),
                limit: Some("50.00".into()),
                currency: "USD".into(),
                used_percent: Some(24.68),
            }
        );
        assert_eq!(
            serde_json::to_value(&spent).unwrap(),
            json!({"used": "12.34", "limit": "50.00", "currency": "USD", "usedPercent": 24.68})
        );
        // No limit, a currency without cents, and a limit in another one.
        let open = extra(json!({"spend": {"used": {"amount_minor": 5, "currency": "USD", "exponent": 2}, "limit": null, "percent": null, "enabled": true}})).unwrap();
        assert_eq!(
            (open.used.as_str(), open.limit, open.used_percent),
            ("0.05", None, None)
        );
        let yen = extra(json!({"spend": {"used": {"amount_minor": 1500, "currency": "JPY", "exponent": 0}, "limit": {"amount_minor": 9000, "currency": "USD", "exponent": 2}, "enabled": true}})).unwrap();
        assert_eq!(
            (yen.used.as_str(), yen.limit, yen.currency.as_str()),
            ("1500", None, "JPY")
        );
        // `extra_usage` stands in where `spend` is off or says nothing usable.
        for spend in [
            json!(null),
            json!({"enabled": false, "used": {"amount_minor": 1, "currency": "USD", "exponent": 2}}),
            json!({"enabled": true, "used": {"amount_minor": "1", "currency": "USD", "exponent": 2}}),
            json!({"enabled": true, "used": {"amount_minor": 1, "currency": "USD", "exponent": 40}}),
            json!({"enabled": true, "used": {"amount_minor": -1, "currency": "USD", "exponent": 2}}),
            json!({"enabled": true, "used": {"amount_minor": 1, "exponent": 2}}),
            json!({"enabled": true, "used": 12.34}),
        ] {
            let told = extra(json!({
                "extra_usage": {"is_enabled": true, "monthly_limit": 5000, "used_credits": 1234.5, "utilization": 24.69, "currency": "USD", "decimal_places": 2},
                "spend": spend.clone()
            }));
            assert_eq!(
                told,
                Some(Extra {
                    used: "12.35".into(),
                    limit: Some("50.00".into()),
                    currency: "USD".into(),
                    used_percent: Some(24.69),
                }),
                "{spend}"
            );
        }
        // Without the count of decimal places the amounts are taken as they
        // are, and the currency is the dollar the earlier answers meant.
        let plain = extra(json!({"extra_usage": {"is_enabled": true, "monthly_limit": null, "used_credits": 12.5, "utilization": null}})).unwrap();
        assert_eq!(
            plain,
            Extra {
                used: "12.5".into(),
                limit: None,
                currency: "USD".into(),
                used_percent: None,
            }
        );
        for unusable in [
            json!({"is_enabled": true, "used_credits": null, "monthly_limit": 5000}),
            json!({"is_enabled": true, "used_credits": "12", "monthly_limit": 5000}),
            json!({"is_enabled": true, "used_credits": -1}),
            json!({"is_enabled": true, "used_credits": 1, "decimal_places": "2"}),
            json!({"is_enabled": true, "used_credits": 1, "decimal_places": 40}),
            json!({"is_enabled": "yes", "used_credits": 1}),
        ] {
            assert_eq!(
                extra(json!({"extra_usage": unusable.clone()})),
                None,
                "{unusable}"
            );
        }
    }
    #[test]
    fn the_seven_days_are_broken_down_by_where_they_were_used() {
        let shares = parse_breakdown(&json!({"seven_day_breakdown": {
            "as_of": "2026-12-09T02:00:00Z",
            "window_started_at": "2026-12-05T05:59:59.609133+00:00",
            "rows": [
                {"key": "claude_code", "display_name": "Claude Code", "percent": 100, "percent_of_limit": 9},
                {"key": "chat", "display_name": "Chat", "percent": 0, "percent_of_limit": 0.0},
                {"key": "", "display_name": "Nameless", "percent": 1, "percent_of_limit": 1},
                {"key": "cowork", "display_name": null, "percent": 1, "percent_of_limit": 1},
                {"key": "design", "display_name": "Design", "percent": "1", "percent_of_limit": 1},
                {"key": "chrome", "display_name": "Chrome", "percent": 1},
                "unexpected",
                null
            ]
        }}));
        assert_eq!(
            serde_json::to_value(&shares).unwrap(),
            json!([
                {"key": "claude_code", "name": "Claude Code", "percent": 100.0, "percentOfLimit": 9.0},
                {"key": "chat", "name": "Chat", "percent": 0.0, "percentOfLimit": 0.0}
            ])
        );
        for none in [
            json!({}),
            json!({"seven_day_breakdown": null}),
            json!({"seven_day_breakdown": {"rows": "none"}}),
        ] {
            assert!(parse_breakdown(&none).is_empty());
        }
    }
    #[test]
    fn a_login_names_its_account_unless_another_one_is_recorded() {
        let now = 1_797_000_000_000;
        let login =
            |oauth: Value| who(&json!({"claudeAiOauth": oauth, "organizationUuid": "fixture-org"}));
        let named =
            login(json!({"accessToken": "fixture-token", "accountUuid": "fixture-account"}));
        // Nothing of the token is kept beside whose login it is.
        assert_eq!(
            named,
            json!({"claudeAiOauth": {"accountUuid": "fixture-account", "organizationUuid": null}, "organizationUuid": "fixture-org"})
        );
        let key = live::account_key("fixture-account", Some("fixture-org"));
        let recorded = json!({"accountUuid": "fixture-account", "subscriptionCreatedAt": "2026-12-05T02:17:05Z"});
        assert_eq!(
            identity(&named, &recorded, now),
            Some(Identity {
                key: key.clone(),
                subscription_created_at: Some(1_796_437_025_000),
            })
        );
        // Nothing recorded tells no beginning, and the login still its account.
        assert_eq!(
            identity(&named, &Value::Null, now),
            Some(Identity {
                key: key.clone(),
                subscription_created_at: None,
            })
        );
        // An earlier login names none: the recorded account is its own.
        let unnamed = login(json!({"accessToken": "fixture-token"}));
        assert_eq!(
            identity(&unnamed, &recorded, now).map(|who| who.key),
            Some(key)
        );
        assert_eq!(identity(&unnamed, &Value::Null, now), None);
        // The global file still describes the account signed in before.
        let other = json!({"accountUuid": "fixture-other", "subscriptionCreatedAt": "2026-12-05T02:17:05Z"});
        assert_eq!(identity(&named, &other, now), None);
    }
    /// Answers every request with `body` and counts them.
    async fn serve(body: Value) -> (String, std::sync::Arc<std::sync::atomic::AtomicUsize>) {
        use std::sync::atomic::Ordering;
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let asked = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let counter = asked.clone();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let endpoint = format!("http://{}/", listener.local_addr().unwrap());
        tokio::spawn(async move {
            loop {
                let (mut stream, _) = listener.accept().await.unwrap();
                let mut bytes = vec![0; 8192];
                let _ = stream.read(&mut bytes).await.unwrap();
                counter.fetch_add(1, Ordering::SeqCst);
                let body = body.to_string();
                stream.write_all(format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).as_bytes()).await.unwrap();
            }
        });
        (endpoint, asked)
    }
    #[tokio::test]
    async fn a_view_tells_whose_it_is_and_what_else_claude_answered() {
        use std::sync::atomic::Ordering;
        let (endpoint, asked) = serve(json!({
            "five_hour": null,
            "seven_day": {"utilization": 9, "utilization_precise": 8.9, "resets_at": "2026-12-12T05:59:59.609133+00:00", "locked_reason": null},
            "seven_day_breakdown": {"window_started_at": "2026-12-05T05:59:59.609133+00:00", "rows": [{"key": "claude_code", "display_name": "Claude Code", "percent": 100, "percent_of_limit": 9}]},
            "spend": {"used": {"amount_minor": 1234, "currency": "USD", "exponent": 2}, "limit": null, "percent": null, "enabled": true}
        }))
        .await;
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().to_path_buf();
        let sign_in = |oauth: Value| {
            std::fs::write(
                home.join(".credentials.json"),
                json!({"claudeAiOauth": oauth, "organizationUuid": "fixture-org"}).to_string(),
            )
            .unwrap()
        };
        let record = |account: &str| {
            std::fs::write(
                home.join(".claude.json"),
                json!({"oauthAccount": {"emailAddress": "fixture@example.invalid", "accountUuid": account, "subscriptionCreatedAt": "2025-12-05T02:17:05Z"}}).to_string(),
            )
            .unwrap()
        };
        let key = live::account_key("fixture-account", Some("fixture-org"));
        let service = Service::default();
        // Nobody is signed in: nobody's quota, and the page still hears that
        // no subscription is known.
        let absent = service
            .get_at(home.clone(), true, &endpoint, async {
                file_credentials(&home)
            })
            .await;
        assert_eq!(absent.error.as_deref(), Some(SIGNED_OUT));
        assert_eq!(absent.identity, None);
        assert_eq!(
            serde_json::to_value(&absent).unwrap(),
            json!({"account": null, "plan": null, "windows": [], "error": SIGNED_OUT, "accountKey": null,
                "accounts": [], "stale": false, "extra": null, "breakdown": [], "subscription": null})
        );
        assert_eq!(
            service
                .signed_in_at(home.clone(), true, async { file_credentials(&home) })
                .await
                .identity,
            None
        );
        // A login without a token is nobody's either, whatever else it names.
        record("fixture-account");
        sign_in(json!({"accountUuid": "fixture-account"}));
        let empty = service
            .get_at(home.clone(), true, &endpoint, async {
                file_credentials(&home)
            })
            .await;
        assert_eq!(empty.error.as_deref(), Some(SIGNED_OUT));
        assert_eq!((empty.identity, empty.account_key), (None, None));
        // One that has run out is still somebody's, for what was kept of
        // that account, and is told by its address.
        sign_in(
            json!({"accessToken": "fixture-token", "accountUuid": "fixture-account", "expiresAt": 1}),
        );
        let expired = service
            .get_at(home.clone(), true, &endpoint, async {
                file_credentials(&home)
            })
            .await;
        assert_eq!(expired.error.as_deref(), Some(EXPIRED));
        assert_eq!(expired.account_key.as_deref(), Some(key.as_str()));
        assert_eq!(
            expired.identity,
            Some(Identity {
                key: key.clone(),
                subscription_created_at: Some(1_764_901_025_000),
            })
        );
        assert!(serde_json::to_value(&expired).unwrap()["subscription"].is_null());
        assert_eq!(
            (expired.account.as_deref(), expired.plan),
            (Some("fixture@example.invalid"), None)
        );
        let held = service
            .signed_in_at(home.clone(), true, async { file_credentials(&home) })
            .await;
        assert_eq!(held.account_key.as_deref(), Some(key.as_str()));
        assert_eq!(held.account.as_deref(), Some("fixture@example.invalid"));
        // Unless the file describes the account signed in before.
        record("fixture-other");
        let pending = service
            .get_at(home.clone(), true, &endpoint, async {
                file_credentials(&home)
            })
            .await;
        assert!(pending.error.is_some());
        assert_eq!((pending.identity, pending.account_key), (None, None));
        // Nor is the other account's address told as this login's.
        assert_eq!(pending.account, None);
        let held = service
            .signed_in_at(home.clone(), true, async { file_credentials(&home) })
            .await;
        assert_eq!((held.identity, held.account), (None, None));
        // Claude was asked nothing so far.
        assert_eq!(asked.load(Ordering::SeqCst), 0);

        record("fixture-account");
        sign_in(
            json!({"accessToken": "fixture-token", "accountUuid": "fixture-account", "subscriptionType": "max", "scopes": ["user:profile"]}),
        );
        let held = service
            .signed_in_at(home.clone(), true, async { file_credentials(&home) })
            .await;
        assert_eq!(held.account_key.as_deref(), Some(key.as_str()));
        assert!(held.windows.is_empty() && held.error.is_none());
        // Looked up a moment ago, it is not looked up again unless asked to.
        let again = service
            .signed_in_at(home.clone(), false, async {
                panic!("a recent lookup must not read credentials")
            })
            .await;
        assert_eq!(again.identity, held.identity);
        assert_eq!(again.account.as_deref(), Some("fixture@example.invalid"));
        assert_eq!(asked.load(Ordering::SeqCst), 0);
        let read = service
            .get_at(home.clone(), true, &endpoint, async {
                file_credentials(&home)
            })
            .await;
        assert_eq!(asked.load(Ordering::SeqCst), 1);
        assert_eq!(read.error, None);
        assert_eq!(read.account_key.as_deref(), Some(key.as_str()));
        assert_eq!(
            read.identity.as_ref().map(|who| who.key.as_str()),
            Some(key.as_str())
        );
        let mut told = serde_json::to_value(&read).unwrap();
        assert!(told["updatedAt"].is_i64());
        told.as_object_mut().unwrap().remove("updatedAt");
        assert_eq!(
            told,
            json!({
                "account": "fixture@example.invalid", "plan": "Max",
                "windows": [
                    {"id": "five_hour", "label": "当前 5h", "usedPercent": 0.0, "resetsAt": null, "startsAt": null, "restartedAt": null, "idle": true, "severity": null, "lockedReason": null, "usage": null},
                    {"id": "seven_day", "label": "当前 7d", "usedPercent": 8.9, "resetsAt": 1_797_055_200_000_i64, "startsAt": 1_796_450_400_000_i64, "restartedAt": null, "severity": null, "lockedReason": null, "usage": null}
                ],
                "error": null, "accountKey": key, "accounts": [], "stale": false,
                "extra": {"used": "12.34", "limit": null, "currency": "USD", "usedPercent": null},
                "breakdown": [{"key": "claude_code", "name": "Claude Code", "percent": 100.0, "percentOfLimit": 9.0}],
                "subscription": null
            })
        );
        // While that is recent, whose login it is takes no reading of it.
        let held = service
            .signed_in_at(home.clone(), false, async {
                panic!("held quota must not read credentials")
            })
            .await;
        assert_eq!(held.identity, read.identity);
        assert_eq!(held.account, read.account);
        assert!(held.windows.is_empty());
        assert_eq!(asked.load(Ordering::SeqCst), 1);
        // Forgotten with the quota: the next lookup reads the login.
        service.forget().await;
        std::fs::remove_file(home.join(".credentials.json")).unwrap();
        let gone = service
            .signed_in_at(home.clone(), false, async { file_credentials(&home) })
            .await;
        assert_eq!((gone.identity, gone.account), (None, None));
    }
    fn at(time: &str) -> i64 {
        reset(&json!(time)).unwrap()
    }
    /// The windows of `answer` read at `now`, set against the read `last`.
    fn reread(last: Option<(&[Window], i64)>, answer: Value, now: i64) -> Vec<Window> {
        reread_after(last, answer, now, &[])
    }
    /// The same, where Claude turned `refusals` away.
    fn reread_after(
        last: Option<(&[Window], i64)>,
        answer: Value,
        now: i64,
        refusals: &[Refusal],
    ) -> Vec<Window> {
        let mut windows = parse(&answer).unwrap();
        resets_since(last, &mut windows, now, refusals);
        windows
    }
    /// A time to the millisecond.
    fn ms(time: &str) -> i64 {
        chrono::DateTime::parse_from_rfc3339(time)
            .unwrap()
            .timestamp_millis()
    }
    /// A request turned away at `at` for `limit`, said to reset at `resets`.
    fn refusal(at: &str, limit: &str, resets: &str) -> Refusal {
        Refusal::told(ms(at), limit, ms(resets) / 1000).unwrap()
    }
    /// What `windows` tell of when each began and was reset.
    fn begun(windows: &[Window]) -> Vec<(&str, Option<i64>, Option<i64>)> {
        windows
            .iter()
            .map(|w| (w.id.as_str(), w.starts_at, w.restarted_at))
            .collect()
    }
    /// The five hours, the week ending `week_end` and Fable's week, used as
    /// much as told.
    fn answer(five: f64, week: f64, week_end: &str, fable: f64) -> Value {
        json!({
            "five_hour": {"utilization": five, "resets_at": "2026-12-09T10:00:00Z"},
            "seven_day": {"utilization": week, "resets_at": week_end},
            "limits": [
                {"kind": "weekly_scoped", "group": "weekly", "percent": fable, "resets_at": "2026-12-14T00:00:00Z", "scope": {"model": {"display_name": "Fable"}}}
            ]
        })
    }
    const WEEK_END: &str = "2026-12-12T06:00:00Z";
    #[test]
    fn a_period_whose_use_fell_was_reset_after_the_read_before() {
        let first = at("2026-12-09T08:00:00Z");
        let second = at("2026-12-09T09:00:00Z");
        let before = reread(None, answer(40.0, 80.0, WEEK_END, 30.0), first);
        let untouched = [
            ("five_hour", Some(at("2026-12-09T05:00:00Z")), None),
            ("seven_day", Some(at("2026-12-05T06:00:00Z")), None),
            (
                "weekly_scoped:fable",
                Some(at("2026-12-07T00:00:00Z")),
                None,
            ),
        ];
        // Nothing kept to set it against tells no reset.
        assert_eq!(begun(&before), untouched);
        let last = Some((before.as_slice(), first));
        // Down to nothing or to some: the week was reset after the read
        // before, and its use counts from then. The rest go on.
        for after in [0.0, 15.0] {
            let windows = reread(last, answer(40.0, after, WEEK_END, 30.0), second);
            assert_eq!(
                begun(&windows),
                [
                    untouched[0],
                    ("seven_day", Some(first), Some(first)),
                    untouched[2],
                ],
                "{after}"
            );
            assert_eq!(
                serde_json::to_value(&windows[1]).unwrap()["restartedAt"],
                json!(first)
            );
        }
        // Less than a point is Claude rounding, and more is more use.
        for after in [79.6, 80.0, 93.0] {
            let windows = reread(last, answer(40.0, after, WEEK_END, 30.0), second);
            assert_eq!(begun(&windows), untouched, "{after}");
        }
        // Fable's week alone given back: Fable's week alone was reset.
        let windows = reread(last, answer(40.0, 80.0, WEEK_END, 2.0), second);
        assert_eq!(
            begun(&windows),
            [
                untouched[0],
                untouched[1],
                ("weekly_scoped:fable", Some(first), Some(first)),
            ]
        );
        // The five hours filled again with it.
        let windows = reread(last, answer(0.0, 80.0, WEEK_END, 2.0), second);
        assert_eq!(
            begun(&windows),
            [
                ("five_hour", Some(first), Some(first)),
                untouched[1],
                ("weekly_scoped:fable", Some(first), Some(first)),
            ]
        );
        // The same read told again is not set against itself.
        let windows = reread(last, answer(40.0, 0.0, WEEK_END, 30.0), first);
        assert_eq!(begun(&windows), untouched);
    }
    #[test]
    fn a_period_that_fell_was_reset_after_the_last_request_turned_away_for_it() {
        const FIVE_END: &str = "2026-12-09T10:00:00Z";
        let first = at("2026-12-09T08:00:00Z");
        let second = at("2026-12-09T09:00:00Z");
        let before = reread(None, answer(40.0, 80.0, WEEK_END, 30.0), first);
        let last = Some((before.as_slice(), first));
        let untouched = begun(&before);
        let week = |used: f64, refusals: &[Refusal]| {
            let windows = reread_after(last, answer(40.0, used, WEEK_END, 30.0), second, refusals);
            assert_eq!(
                [begun(&windows)[0], begun(&windows)[2]],
                [untouched[0], untouched[2]]
            );
            (windows[1].starts_at, windows[1].restarted_at)
        };
        let reset_at = |time: i64| (Some(time), Some(time));
        let turned = ms("2026-12-09T08:48:56.755Z");
        let refused = refusal("2026-12-09T08:48:56.755Z", "seven_day", WEEK_END);
        // The week was used up, a request was turned away, and then the week
        // was given back: a moment after that request, which leaves it out.
        assert_eq!(
            week(0.0, std::slice::from_ref(&refused)),
            reset_at(turned + 1)
        );
        // The last of them, in whatever order they are told.
        let earlier = refusal("2026-12-09T08:10:00Z", "seven_day", WEEK_END);
        for refusals in [
            [earlier.clone(), refused.clone()],
            [refused.clone(), earlier.clone()],
        ] {
            assert_eq!(week(0.0, &refusals), reset_at(turned + 1));
        }
        // Claude tells the same end up to a second apart.
        let off = Refusal::told(turned, "seven_day", ms(WEEK_END) / 1000 + 1).unwrap();
        assert_eq!(week(0.0, &[off]), reset_at(turned + 1));
        // Only between the two reads: up to this one, and after the one
        // before.
        let as_read = refusal("2026-12-09T09:00:00Z", "seven_day", WEEK_END);
        assert_eq!(week(0.0, &[as_read]), reset_at(second + 1));
        for outside in [
            "2026-12-09T07:59:59.999Z",
            "2026-12-09T08:00:00Z",
            "2026-12-09T09:00:00.001Z",
        ] {
            let refusals = [refusal(outside, "seven_day", WEEK_END)];
            assert_eq!(week(0.0, &refusals), reset_at(first), "{outside}");
        }
        // A limit that resets at another time is another period's.
        let another = refusal(
            "2026-12-09T08:48:56.755Z",
            "seven_day",
            "2026-12-12T07:00:00Z",
        );
        assert_eq!(week(0.0, &[another]), reset_at(first));
        // So is one under another name, or under none that is known.
        for limit in ["five_hour", "overage", "unknown", ""] {
            let refusals = [refusal("2026-12-09T08:48:56.755Z", limit, WEEK_END)];
            assert_eq!(week(0.0, &refusals), reset_at(first), "{limit}");
        }
        // A week under a name no window here goes by, as Claude Code names
        // the week of a model whose limit takes in extra usage, was one of
        // the weeks that end then: the only one fell, so it was given back
        // after that request.
        for limit in ["seven_day_overage_included", "seven_day_opus"] {
            let refusals = [refusal("2026-12-09T08:48:56.755Z", limit, WEEK_END)];
            assert_eq!(week(0.0, &refusals), reset_at(turned + 1), "{limit}");
        }
        // Fable's week goes by its own name, and ends another day.
        let fable = [refusal(
            "2026-12-09T08:48:56.755Z",
            "seven_day_fable",
            WEEK_END,
        )];
        assert_eq!(week(0.0, &fable), reset_at(first));
        // A request turned away resets nothing: only less use tells a reset.
        assert_eq!(
            week(80.0, std::slice::from_ref(&refused)),
            (untouched[1].1, None)
        );
        assert!(fell_since(
            last,
            &parse(&answer(40.0, 0.0, WEEK_END, 30.0)).unwrap(),
            second
        ));
        for (used, now) in [(80.0, second), (0.0, first)] {
            let windows = parse(&answer(40.0, used, WEEK_END, 30.0)).unwrap();
            assert!(!fell_since(last, &windows, now), "{used} {now}");
            assert!(!fell_since(None, &windows, now));
        }

        // The five hours are told of under their own name, and say nothing
        // of the week.
        let burst = refusal("2026-12-09T08:30:00Z", "five_hour", FIVE_END);
        let windows = reread_after(
            last,
            answer(0.0, 0.0, WEEK_END, 30.0),
            second,
            &[
                burst,
                refusal("2026-12-09T08:20:00Z", "seven_day", FIVE_END),
            ],
        );
        let five = ms("2026-12-09T08:30:00Z") + 1;
        assert_eq!(
            begun(&windows),
            [
                ("five_hour", Some(five), Some(five)),
                ("seven_day", Some(first), Some(first)),
                untouched[2],
            ]
        );
    }
    #[test]
    fn weeks_that_end_together_and_fell_together_were_reset_together() {
        let answer = |week: f64, fable: f64, opus: f64| {
            json!({
                "five_hour": {"utilization": 40.0, "resets_at": "2026-12-09T10:00:00Z"},
                "seven_day": {"utilization": week, "resets_at": WEEK_END},
                "limits": [
                    {"kind": "weekly_scoped", "group": "weekly", "percent": fable, "resets_at": WEEK_END, "scope": {"model": {"display_name": "Fable"}}},
                    {"kind": "weekly_scoped", "group": "weekly", "percent": opus, "resets_at": "2026-12-14T00:00:00Z", "scope": {"model": {"display_name": "Opus"}}}
                ]
            })
        };
        let first = at("2026-12-09T08:00:00Z");
        let second = at("2026-12-09T09:00:00Z");
        let before = reread(None, answer(100.0, 60.0, 50.0), first);
        let last = Some((before.as_slice(), first));
        let resets = |windows: &[Window]| -> Vec<Option<i64>> {
            windows[1..].iter().map(|w| w.restarted_at).collect()
        };
        let turned = ms("2026-12-09T08:48:56.755Z") + 1;
        let whole = [refusal("2026-12-09T08:48:56.755Z", "seven_day", WEEK_END)];
        // The whole week was what ran out. Fable's week ends with it and
        // fell with it: one reset gave both back. Opus's week ends another
        // day, and nothing tells when that was given back.
        let windows = reread_after(last, answer(0.0, 0.0, 0.0), second, &whole);
        assert_eq!(resets(&windows), [Some(turned), Some(turned), Some(first)]);
        assert_eq!(windows[2].starts_at, Some(turned));
        // A week that did not fall was not reset, whatever ends with it.
        let windows = reread_after(last, answer(0.0, 60.0, 50.0), second, &whole);
        assert_eq!(resets(&windows), [Some(turned), None, None]);
        // And one that did, beside a week that did not, has only what was
        // turned away for itself to go by.
        let windows = reread_after(last, answer(100.0, 0.0, 50.0), second, &whole);
        assert_eq!(resets(&windows), [None, Some(first), None]);
        // A model's week that ran out tells when the whole week was reset
        // with it, and the later of two requests is the one before the reset.
        let both = [
            whole[0].clone(),
            refusal("2026-12-09T08:50:00Z", "seven_day_fable", WEEK_END),
        ];
        let later = ms("2026-12-09T08:50:00Z") + 1;
        let windows = reread_after(last, answer(0.0, 0.0, 50.0), second, &both);
        assert_eq!(resets(&windows), [Some(later), Some(later), None]);
        let windows = reread_after(last, answer(100.0, 0.0, 50.0), second, &both);
        assert_eq!(resets(&windows), [None, Some(later), None]);
        // A week turned away under a name none of them goes by was one of
        // those that end then. Both fell, so it was given back after; where
        // one did not fall, nothing tells which week it was.
        let unnamed = [refusal(
            "2026-12-09T08:48:56.755Z",
            "seven_day_overage_included",
            WEEK_END,
        )];
        let windows = reread_after(last, answer(0.0, 0.0, 0.0), second, &unnamed);
        assert_eq!(resets(&windows), [Some(turned), Some(turned), Some(first)]);
        let windows = reread_after(last, answer(100.0, 0.0, 50.0), second, &unnamed);
        assert_eq!(resets(&windows), [None, Some(first), None]);
    }
    #[test]
    fn a_week_claude_says_began_later_was_reset_then() {
        let answer = |used: f64, began: &str| {
            json!({
                "seven_day": {"utilization": used, "resets_at": WEEK_END},
                "seven_day_breakdown": {"window_started_at": began, "rows": []}
            })
        };
        let first = at("2026-12-09T08:00:00Z");
        let second = at("2026-12-09T09:00:00Z");
        let moved = at("2026-12-09T08:30:00Z");
        let before = reread(None, answer(80.0, "2026-12-05T06:00:00Z"), first);
        let last = Some((before.as_slice(), first));
        // Begun when Claude says, whether or not less is used: that is
        // later than the read before.
        for used in [85.0, 3.0] {
            let windows = reread(last, answer(used, "2026-12-09T08:30:00Z"), second);
            assert_eq!(
                begun(&windows),
                [("seven_day", Some(moved), Some(moved))],
                "{used}"
            );
        }
        // Said to have begun as before, or earlier: no reset.
        for began in ["2026-12-05T06:00:00Z", "2026-12-04T07:00:00Z"] {
            let windows = reread(last, answer(85.0, began), second);
            assert_eq!(windows[0].restarted_at, None, "{began}");
        }
        // A request turned away before then leaves it as Claude says; one
        // turned away after it is the later of the two, and counts.
        let refused = [refusal("2026-12-09T08:20:00Z", "seven_day", WEEK_END)];
        let windows = reread_after(last, answer(3.0, "2026-12-09T08:30:00Z"), second, &refused);
        assert_eq!(begun(&windows), [("seven_day", Some(moved), Some(moved))]);
        let refused = [refusal("2026-12-09T08:40:00Z", "seven_day", WEEK_END)];
        let windows = reread_after(last, answer(3.0, "2026-12-09T08:30:00Z"), second, &refused);
        let after = ms("2026-12-09T08:40:00Z") + 1;
        assert_eq!(begun(&windows), [("seven_day", Some(after), Some(after))]);
    }
    #[test]
    fn a_reset_stays_with_its_period_and_the_later_of_two_counts() {
        let reads = [
            "2026-12-09T08:00:00Z",
            "2026-12-09T09:00:00Z",
            "2026-12-09T10:00:00Z",
            "2026-12-09T11:00:00Z",
        ]
        .map(at);
        let week = |windows: &[Window]| (windows[1].starts_at, windows[1].restarted_at);
        let one = reread(None, answer(40.0, 80.0, WEEK_END, 30.0), reads[0]);
        let two = reread(
            Some((one.as_slice(), reads[0])),
            answer(40.0, 0.0, WEEK_END, 30.0),
            reads[1],
        );
        assert_eq!(week(&two), (Some(reads[0]), Some(reads[0])));
        // Used again since: still the reset it was.
        let three = reread(
            Some((two.as_slice(), reads[1])),
            answer(40.0, 10.0, WEEK_END, 30.0),
            reads[2],
        );
        assert_eq!(week(&three), (Some(reads[0]), Some(reads[0])));
        // Reset once more: from the later one.
        let four = reread(
            Some((three.as_slice(), reads[2])),
            answer(40.0, 2.0, WEEK_END, 30.0),
            reads[3],
        );
        assert_eq!(week(&four), (Some(reads[2]), Some(reads[2])));
        // The week that follows is another: nothing seen of the one before
        // is told of it.
        let next = reread(
            Some((four.as_slice(), reads[3])),
            answer(40.0, 1.0, "2026-12-19T06:00:00Z", 30.0),
            at("2026-12-12T07:00:00Z"),
        );
        assert_eq!(week(&next), (Some(at(WEEK_END)), None));
    }
}
