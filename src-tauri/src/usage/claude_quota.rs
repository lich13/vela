use crate::storage::{self, Result};
use serde::Serialize;
use serde_json::Value;
use std::{
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Window {
    pub id: String,
    pub label: String,
    pub used_percent: f64,
    #[serde(skip_serializing)]
    pub used_decimal: rust_decimal::Decimal,
    pub resets_at: Option<i64>,
    /// The model whose weekly limit this is, for the tray, which lists those
    /// under the two periods of the whole account.
    #[serde(skip_serializing)]
    pub weekly_model: Option<String>,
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
}
struct Credentials {
    token: String,
    subscription: Option<String>,
    rate_limit_tier: Option<String>,
    account_uuid: Option<String>,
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
    client: reqwest::Client,
}
impl Default for Service {
    fn default() -> Self {
        Self {
            cache: Default::default(),
            client: crate::download::direct_client(10, Some(10), "")
                .expect("Claude 额度连接初始化失败"),
        }
    }
}

/// What is said where Claude Code holds no official login.
pub(crate) const SIGNED_OUT: &str = "请先在 Claude Code 登录官方账号";
fn fail(message: &str) -> crate::storage::AppError {
    super::model::failure(message)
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
        return Err(fail("Claude 登录已过期，请打开 Claude Code 刷新登录"));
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
    })
}

fn parse_credentials(raw: &[u8]) -> Result<Credentials> {
    credentials(serde_json::from_slice(raw).map_err(|_| fail("Claude 登录凭据无法解析"))?)
}
#[cfg(any(test, not(target_os = "macos")))]
fn file_credentials(home: &Path) -> Result<Credentials> {
    let raw = storage::read_user_optional(&home.join(".credentials.json"))?
        .ok_or_else(|| fail(SIGNED_OUT))?;
    parse_credentials(&raw)
}
#[cfg(target_os = "macos")]
fn keychain_services(home: &Path) -> Vec<String> {
    // CLAUDE_CONFIG_DIR also gives the default directory a hashed entry name.
    let mut services = vec![format!(
        "Claude Code-credentials-{}",
        &storage::digest(home.to_string_lossy().as_bytes())[..8]
    )];
    if dirs::home_dir().is_some_and(|dir| home == dir.join(".claude")) {
        services.insert(0, "Claude Code-credentials".into());
    }
    services
}
async fn read_credentials(home: &Path) -> Result<Credentials> {
    #[cfg(target_os = "macos")]
    {
        let mut error = None;
        for service in keychain_services(home) {
            let output = tokio::time::timeout(
                Duration::from_secs(10),
                tokio::process::Command::new("/usr/bin/security")
                    .args(["find-generic-password", "-s", &service, "-w"])
                    .stdin(std::process::Stdio::null())
                    .stderr(std::process::Stdio::null())
                    .kill_on_drop(true)
                    .output(),
            )
            .await
            .map_err(|_| fail("Claude 登录读取超时，请重试"))?
            .map_err(|_| fail("无法读取 Claude 登录凭据"))?;
            if output.status.success() {
                match parse_credentials(&output.stdout) {
                    Ok(auth) => return Ok(auth),
                    Err(e) => error = Some(e),
                }
            }
        }
        if let Some(raw) = storage::read_user_optional(&home.join(".credentials.json"))? {
            return parse_credentials(&raw);
        }
        Err(error.unwrap_or_else(|| fail(SIGNED_OUT)))
    }
    #[cfg(not(target_os = "macos"))]
    file_credentials(home)
}

/// An account's address as it is shown where nobody named the account: its
/// first letter and its domain.
pub(crate) fn masked(email: &str) -> Option<String> {
    let (name, domain) = email.split_once('@')?;
    Some(format!("{}***@{domain}", name.chars().next()?))
}
/// Claude Code's global file for the settings directory `home`: beside the
/// default directory, inside any other. A directory named `.claude` that has
/// no such file while its parent does is the default directory of another
/// user, as a server finds it when it manages the client that user runs.
fn global_file(home: &Path, user_home: Option<&Path>) -> PathBuf {
    let beside = |home: &Path| home.parent().map(|parent| parent.join(".claude.json"));
    if user_home.is_some_and(|user| home == user.join(".claude")) {
        return beside(home).unwrap_or_else(|| home.join(".claude.json"));
    }
    let inside = home.join(".claude.json");
    if inside.exists() || home.file_name() != Some(std::ffi::OsStr::new(".claude")) {
        return inside;
    }
    beside(home)
        .filter(|beside| beside.is_file())
        .unwrap_or(inside)
}
/// The account Claude Code recorded in its global file, null where it
/// recorded none.
fn oauth_account(home: &Path) -> Value {
    let global = global_file(home, dirs::home_dir().as_deref());
    storage::read_user_optional(&global)
        .ok()
        .flatten()
        .and_then(|raw| serde_json::from_slice::<Value>(&raw).ok())
        .and_then(|mut value| value.get_mut("oauthAccount").map(Value::take))
        .unwrap_or_default()
}
fn account_label(account: &Value) -> Option<String> {
    masked(account["emailAddress"].as_str()?)
}
/// The plan under the name Claude Code recorded for this login; without one
/// it is told from the rate limit tier, then from the subscription type.
fn plan_name(auth: &Credentials, account: &Value) -> Option<String> {
    let recorded = |key: &str| account[key].as_str().filter(|s| !s.is_empty());
    let login = auth.account_uuid.as_deref().filter(|s| !s.is_empty());
    // The global file may still describe another account than the login.
    let other_account = matches!(
        (login, recorded("accountUuid")),
        (Some(login), Some(recorded)) if login != recorded
    );
    if let Some(name) = recorded("planDisplayName").filter(|_| !other_account) {
        return Some(name.to_owned());
    }
    let tier = auth.rate_limit_tier.as_deref().unwrap_or_default();
    if tier.contains("max_20x") {
        return Some("Max 20x".into());
    }
    if tier.contains("max_5x") {
        return Some("Max 5x".into());
    }
    let mut letters = auth.subscription.as_deref()?.chars();
    let first = letters.next()?;
    Some(first.to_uppercase().chain(letters).collect())
}

fn reset(value: &Value) -> Option<i64> {
    value
        .as_str()
        .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
        .map(|d| d.timestamp_millis())
}
/// A used share as the exact decimal the tray reads and the float the page
/// shows.
fn used(value: &Value) -> Option<(rust_decimal::Decimal, f64)> {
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
            continue;
        };
        windows.push(Window {
            id: id.into(),
            label: label.into(),
            used_percent,
            used_decimal,
            resets_at: reset(&period["resets_at"]),
            weekly_model: weekly_model.map(str::to_owned),
        });
    }
    // A limit scoped to a model or a surface is a window of its own; the
    // unscoped ones repeat the periods above.
    for limit in value["limits"].as_array().into_iter().flatten() {
        let scope = &limit["scope"];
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
        let weekly = limit["group"].as_str() == Some("weekly");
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
            resets_at: reset(&limit["resets_at"]),
            weekly_model: model.filter(|_| weekly).map(str::to_owned),
        });
    }
    if windows.is_empty() {
        return Err(fail("Claude 未返回可用的周期额度"));
    }
    Ok(windows)
}

impl Service {
    pub async fn get(&self, home: PathBuf, refresh: bool) -> View {
        self.get_at(
            home.clone(),
            refresh,
            "https://api.anthropic.com/api/oauth/usage",
            read_credentials(&home),
        )
        .await
    }
    async fn get_at(
        &self,
        home: PathBuf,
        refresh: bool,
        endpoint: &str,
        auth: impl std::future::Future<Output = Result<Credentials>>,
    ) -> View {
        let mut cache = self.cache.lock().await;
        if let Some(saved) = cache
            .as_ref()
            .filter(|c| !refresh && c.home == home && c.at.elapsed() < Duration::from_secs(300))
        {
            return saved.view.clone();
        }
        let auth = match auth.await {
            Ok(auth) => auth,
            Err(error) => {
                *cache = None;
                return View {
                    error: Some(error.message),
                    ..Default::default()
                };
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
        let account = oauth_account(&home);
        view.account = account_label(&account);
        view.plan = plan_name(&auth, &account);
        view.error = None;
        let mut retry_at = None;
        let result = async {
            let response = self
                .client
                .get(endpoint)
                .bearer_auth(&auth.token)
                .header("anthropic-beta", "oauth-2025-04-20")
                .send()
                .await
                .map_err(|_| fail("Claude 额度查询失败，请重试"))?;
            let status = response.status();
            if status.as_u16() == 429 {
                retry_at = Some(super::model::limited_until_with(
                    response.headers(),
                    300_000,
                    None,
                ));
                return Err(fail("Claude 额度查询受限，请稍后重试"));
            }
            if !status.is_success() {
                return Err(fail(match status.as_u16() {
                    401 => "Claude 登录已失效，请在 Claude Code 重新登录",
                    403 => "Claude 登录没有额度读取权限",
                    _ => "Claude 额度服务暂不可用，请重试",
                }));
            }
            let value: Value = response
                .json()
                .await
                .map_err(|_| fail("Claude 额度响应无法解析"))?;
            parse(&value)
        }
        .await;
        match result {
            Ok(windows) => {
                view.windows = windows;
                view.updated_at = Some(super::model::now());
            }
            Err(error) => view.error = Some(error.message),
        }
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

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn the_global_file_is_beside_a_default_directory_and_inside_any_other() {
        let root = tempfile::tempdir().unwrap();
        let user = root.path().join("user");
        let other = root.path().join("other");
        for dir in [
            user.join(".claude"),
            other.join(".claude"),
            other.join("custom"),
        ] {
            std::fs::create_dir_all(dir).unwrap();
        }
        let file = |home: &Path| global_file(home, Some(&user));
        assert_eq!(file(&user.join(".claude")), user.join(".claude.json"));
        assert_eq!(
            file(&other.join("custom")),
            other.join("custom/.claude.json")
        );
        // Another user's directory with nothing to tell where its file is.
        assert_eq!(
            file(&other.join(".claude")),
            other.join(".claude/.claude.json")
        );
        // That user runs Claude Code without naming the directory.
        std::fs::write(other.join(".claude.json"), "{}").unwrap();
        assert_eq!(file(&other.join(".claude")), other.join(".claude.json"));
        // And with it named, which moves the file inside.
        std::fs::write(other.join(".claude/.claude.json"), "{}").unwrap();
        assert_eq!(
            file(&other.join(".claude")),
            other.join(".claude/.claude.json")
        );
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
        let [week, fable] = &windows[..] else {
            panic!("expected the week and the Fable limit, got {windows:?}");
        };
        assert_eq!(
            (week.id.as_str(), week.label.as_str()),
            ("seven_day", "当前 7d")
        );
        assert_eq!(week.used_percent, 1.2);
        assert_eq!(week.used_decimal.to_string(), "1.2");
        assert_eq!(week.resets_at, Some(1_797_055_199_698));
        assert_eq!(
            (fable.id.as_str(), fable.label.as_str()),
            ("weekly_scoped:fable", "Fable · 当前 7d")
        );
        assert_eq!(fable.used_percent, 2.2);
        assert_eq!(fable.used_decimal.to_string(), "2.2");
        assert_eq!(fable.resets_at, Some(1_797_141_600_250));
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
    #[cfg(target_os = "macos")]
    #[test]
    fn keychain_name_matches_default_and_custom_directories() {
        let default = dirs::home_dir().unwrap().join(".claude");
        let custom = Path::new("/fixture/claude");
        let hashed = |home: &Path| {
            format!(
                "Claude Code-credentials-{}",
                &storage::digest(home.to_string_lossy().as_bytes())[..8]
            )
        };
        assert_eq!(
            keychain_services(&default),
            vec!["Claude Code-credentials".to_owned(), hashed(&default)]
        );
        assert_eq!(keychain_services(custom), vec![hashed(custom)]);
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
        assert_eq!(first.account.as_deref(), Some("f***@example.invalid"));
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
}
