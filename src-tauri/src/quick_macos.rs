//! Native macOS SwiftUI + AppKit (`NSPanel`) quick panel state derivation and scheduling.
//! All ViewModel derivation, validation, and quota auto-refresh scheduling live in Rust;
//! `native/quick_panel.swift` is a pure renderer and window host.

use crate::{
    gateway::{self, quota::QuotaView, ClientId, ProviderView},
    instances::{self, InstanceState},
    power, process_control, quick,
    quick_model::*,
    usage::speed::{Rate, Speed},
    Runtime,
};
use chrono::{Local, TimeZone};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::{HashMap, HashSet},
    ffi::{c_char, c_void, CStr, CString},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, OnceLock,
    },
    time::{Duration, Instant},
};
use tauri::Manager;
use tokio::sync::watch;

extern "C" {
    fn vela_macos_effective_dark() -> bool;
    fn vela_quick_init(callback: extern "C" fn(*const c_char));
    fn vela_quick_attach_status_item(raw: *const c_void);
    fn vela_quick_toggle(json: *const c_char) -> bool;
    fn vela_quick_render(json: *const c_char);
    fn vela_quick_hide();
    fn vela_quick_is_visible() -> bool;
}

pub const NOTICE_TTL: Duration = Duration::from_millis(6500);
/// How long the failure of one action stays shown, and what Vela found wrong
/// as it started; lasting states (accounts that cannot be read, an offline
/// server) are not set through `expire`.
const ERROR_TTL: Duration = Duration::from_secs(8);

/// The places a one-off failure is shown in the panel.
#[derive(Clone, Copy)]
enum ErrorSlot {
    Banner,
    Limit,
    Freeze,
}

static VISIBLE: AtomicBool = AtomicBool::new(false);
static PANEL_HOST: OnceLock<Arc<Host>> = OnceLock::new();

pub fn effective_dark() -> bool {
    unsafe { vela_macos_effective_dark() }
}

pub fn is_visible() -> bool {
    VISIBLE.load(Ordering::Acquire)
}

pub fn attach_status_item(raw: *const c_void) {
    unsafe {
        vela_quick_attach_status_item(raw);
    }
}

// MARK: - Serializable ViewModel (Matches quick_panel.swift 1:1)

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ClientTabModel {
    pub id: ClientId,
    pub label: String,
    pub selected: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InstanceTabModel {
    pub id: String,
    pub label: String,
    pub selected: bool,
}

/// A card worked out here, or the one a server answered with.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(untagged)]
pub enum Shown<T> {
    Here(T),
    There(Value),
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ControlsCardModel {
    pub power_error: Option<String>,
    pub show_clamshell: bool,
    pub clamshell_enabled: bool,
    pub clamshell_disabled: bool,
    pub clamshell_read_error: Option<String>,
    pub quit_busy: Option<String>,
}

/// One dial of the speed card.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SpeedDialModel {
    /// The client it is of and is coloured as; empty for all of them.
    pub id: String,
    pub label: String,
    /// What it reads as shown, and the unit after it.
    pub reading: String,
    pub unit: String,
    /// The reading in full.
    pub exact: String,
    /// How far up the dial the needle stands, from 0 to 1.
    pub level: f64,
}

/// A mark of the large dial: `label` stands at `level` of it.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SpeedMarkModel {
    pub label: String,
    pub level: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SpeedCardModel {
    pub total: SpeedDialModel,
    /// The marks of the total's dial, as the instance that was read has them.
    pub marks: Vec<SpeedMarkModel>,
    pub clients: Vec<SpeedDialModel>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct QuickPanelViewModel {
    pub appearance_mode: String,
    pub pinned: bool,
    pub busy: bool,
    pub freeze: Shown<FreezeCardModel>,
    pub clients: Vec<ClientTabModel>,
    pub selected_client: Option<ClientId>,
    pub client_visible: bool,
    pub error_banner: Option<String>,
    pub notice_banner: Option<String>,
    pub gateway: Option<Shown<GatewayCardModel>>,
    pub controls: ControlsCardModel,
    pub limit_error: Option<String>,
    pub limit_close_seq: u64,
    /// This machine and the servers, once there is a server to switch to.
    pub instances: Vec<InstanceTabModel>,
    pub instance_status: Option<String>,
    pub instance_retry: bool,
    /// A server is shown: what belongs to this machine alone is left out.
    pub remote: bool,
    /// How fast the shown instance is spending; none where it cannot say.
    pub speed: Option<SpeedCardModel>,
}

// MARK: - Pure Derivation & Validation Logic

pub const ALL_CLIENTS: &[ClientId] = &[
    ClientId::Codex,
    ClientId::Claude,
    ClientId::Agy,
    ClientId::Grok,
    ClientId::Dsh,
    ClientId::Pi,
];

/// Whether the instance shown knows the pi client. A server from before pi
/// answers none of its commands; one that has not yet said what it answers
/// is taken to, as the windows take it.
pub fn instance_knows_pi(state: Option<&InstanceState>) -> bool {
    state.is_none_or(|state| {
        state.active == instances::LOCAL
            || !state
                .connection
                .unsupported
                .iter()
                .any(|name| name == instances::PI_COMMAND)
    })
}

/// The platforms the panel shows for the instance shown, in the order of the
/// tabs: those it has not hidden there, and pi only where it is known.
pub fn shown_clients(prefs: &quick::Preferences, state: Option<&InstanceState>) -> Vec<ClientId> {
    let hidden = prefs.hidden_for(state.map_or(instances::LOCAL, |state| state.active.as_str()));
    let knows_pi = instance_knows_pi(state);
    ALL_CLIENTS
        .iter()
        .copied()
        .filter(|id| !hidden.contains(id) && (knows_pi || *id != ClientId::Pi))
        .collect()
}

/// The platform the panel shows of `shown`: the one chosen where it is
/// there, otherwise the first. The choice is kept, for an instance that
/// shows it.
pub fn shown_client(prefs: &quick::Preferences, shown: &[ClientId]) -> Option<ClientId> {
    prefs
        .selected_client
        .filter(|id| shown.contains(id))
        .or_else(|| shown.first().copied())
}

pub fn quick_client_label(client: ClientId) -> &'static str {
    match client {
        ClientId::Codex => "Codex",
        ClientId::Claude => "Claude",
        ClientId::Agy => "agy",
        ClientId::Grok => "Grok",
        ClientId::Dsh => "DSH",
        ClientId::Pi => "pi",
    }
}

pub fn validate_limit_input(raw: &str) -> std::result::Result<u32, &'static str> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || !trimmed.bytes().all(|b| b.is_ascii_digit()) {
        return Err("请输入 0–100000 的整数");
    }
    let val = trimmed
        .parse::<u32>()
        .map_err(|_| "请输入 0–100000 的整数")?;
    if val > 100_000 {
        return Err("请输入 0–100000 的整数");
    }
    Ok(val)
}

/// The notice text while it is still within its time to live.
pub fn active_notice_at(notice: Option<(&str, Instant)>, now: Instant) -> Option<String> {
    notice
        .filter(|(_, expires_at)| *expires_at > now)
        .map(|(text, _)| text.to_owned())
}

/// Delay until the next wait/retry render tick: 1s while active non-frozen
/// requests are advancing, otherwise a single sleep until the earliest
/// `retry_at` unlock deadline, or `None` when nothing needs time-based redraws.
pub fn next_wait_tick_delay(
    has_active_wait: bool,
    retry_ats: impl IntoIterator<Item = u64>,
    now_secs: u64,
) -> Option<Duration> {
    if has_active_wait {
        return Some(Duration::from_secs(1));
    }
    retry_ats
        .into_iter()
        .filter(|&at| at > now_secs)
        .map(|at| at - now_secs)
        .min()
        .map(Duration::from_secs)
}

/// Shows what the app as a whole found wrong as it started, once for each
/// message. Returns whether it has just been put up: like the failure of an
/// action it is then to `expire`, and asks nothing of the user.
pub fn reconcile_startup_error(
    local_error: &mut Option<String>,
    local_error_from_startup: &mut bool,
    seeded_startup_message: &mut Option<String>,
    startup_now: Option<&str>,
) -> bool {
    if *local_error_from_startup && startup_now.is_none() {
        *local_error = None;
        *local_error_from_startup = false;
    }
    if let Some(msg) = startup_now {
        if seeded_startup_message.as_deref() != Some(msg) {
            *seeded_startup_message = Some(msg.to_owned());
            if local_error.is_none() || *local_error_from_startup {
                *local_error = Some(msg.to_owned());
                *local_error_from_startup = true;
                return true;
            }
        }
    }
    false
}

/// What stopped a client coming back as it was left when its instance
/// started, while the client's tab may say so: for `ERROR_TTL` from when
/// the tab first showed it, and not again until another takes its place. The
/// client's own page keeps it. Returns it, and whether this is the first
/// showing, after which the panel is to be drawn again once the time is up.
///
/// The banner says one thing at a time, and with `taken` it is saying what
/// goes before this: the notice is not shown, and does not count as shown,
/// until the banner is its to take. A showing the other cuts short is none
/// either: the notice has its time over again.
fn resume_notice_at<K: std::hash::Hash + Eq>(
    told: &mut HashMap<K, (String, Instant)>,
    tab: K,
    notice: Option<&str>,
    taken: bool,
    now: Instant,
) -> (Option<String>, bool) {
    let Some(notice) = notice else {
        told.remove(&tab);
        return (None, false);
    };
    let up = told
        .get(&tab)
        .filter(|(text, _)| text == notice)
        .map(|(_, until)| *until > now);
    match (up, taken) {
        // It has had its time.
        (Some(false), _) => (None, false),
        (Some(true), false) => (Some(notice.to_owned()), false),
        (Some(true), true) => {
            told.remove(&tab);
            (None, false)
        }
        (None, true) => (None, false),
        (None, false) => {
            told.insert(tab, (notice.to_owned(), now + ERROR_TTL));
            (Some(notice.to_owned()), true)
        }
    }
}

pub fn synthesize_quota_error_view(
    provider: &ProviderView,
    cached: Option<&QuotaView>,
    error_message: String,
    refresh_seconds: u64,
    now_secs: u64,
) -> QuotaView {
    let mut base = cached
        .filter(|q| q.version == provider.quota_version)
        .or(provider.quota.as_ref())
        .cloned()
        .unwrap_or_else(|| QuotaView::empty(&provider.id, &provider.quota_version));
    base.state = "error".into();
    base.stale = base.success_at.is_some();
    base.checked_at = Some(now_secs);
    base.error = Some(error_message);
    base.next_refresh_at = (refresh_seconds > 0).then(|| now_secs.saturating_add(refresh_seconds));
    base
}

pub fn should_accept_quota_push(
    providers: Option<&[ProviderView]>,
    existing_cached: Option<&QuotaView>,
    incoming: &QuotaView,
) -> bool {
    if let Some(list) = providers {
        return list
            .iter()
            .any(|p| p.id == incoming.provider_id && p.quota_version == incoming.version);
    }
    existing_cached.is_none_or(|c| c.version == incoming.version)
}

pub fn next_quota_schedule_step(
    providers: &[ProviderView],
    cached: &HashMap<String, QuotaView>,
    in_flight: &HashSet<(String, String)>,
    backoff_until: &HashMap<(String, String), u64>,
    refresh_seconds: u64,
    now_secs: u64,
) -> (Vec<(String, String)>, u64) {
    if providers.is_empty() || refresh_seconds == 0 {
        return (Vec::new(), now_secs.saturating_add(refresh_seconds.max(1)));
    }
    let delay_for = |q: Option<&QuotaView>| -> u64 {
        if q.is_some_and(|v| v.state == "unsupported") {
            refresh_seconds.max(86_400)
        } else {
            refresh_seconds
        }
    };
    let mut due = Vec::new();
    let mut next_at = u64::MAX;
    for p in providers {
        // One whose quota is turned off has none to refresh.
        if p.quota_off {
            continue;
        }
        let pv = (p.id.clone(), p.quota_version.clone());
        let wildcard = (p.id.clone(), String::new());
        if in_flight.contains(&pv) || in_flight.contains(&wildcard) {
            continue;
        }
        let q = cached
            .get(&p.id)
            .filter(|q| q.version == p.quota_version)
            .or(p.quota.as_ref());
        let scheduled = q
            .and_then(|v| v.next_refresh_at)
            .or_else(|| {
                q.and_then(|v| v.checked_at)
                    .map(|c| c.saturating_add(delay_for(q)))
            })
            .unwrap_or(0);
        let backoff = backoff_until
            .get(&pv)
            .copied()
            .unwrap_or(0)
            .max(backoff_until.get(&wildcard).copied().unwrap_or(0));
        let at = scheduled
            .max(q.and_then(|v| v.retry_at).unwrap_or(0))
            .max(backoff);
        if at <= now_secs {
            due.push(pv);
        } else {
            next_at = next_at.min(at);
        }
    }
    if next_at == u64::MAX {
        next_at = now_secs.saturating_add(refresh_seconds);
    }
    (due, next_at)
}

/// The row that switches instances: empty until there is a server, then this
/// machine first. The status is only said while it is not simply connected.
pub fn instance_row(
    state: Option<&InstanceState>,
) -> (Vec<InstanceTabModel>, Option<String>, bool) {
    let Some(state) = state.filter(|state| !state.machines.is_empty()) else {
        return (Vec::new(), None, false);
    };
    let tab = |id: &str, label: &str| InstanceTabModel {
        id: id.into(),
        label: label.into(),
        selected: state.active == id,
    };
    let tabs = std::iter::once(tab(instances::LOCAL, "本机"))
        .chain(state.machines.iter().map(|m| tab(&m.id, &m.name)))
        .collect();
    let offline = state.connection.status == instances::Status::Offline;
    let status = match (state.connection.status, &state.connection.error) {
        (instances::Status::Connecting, _) => Some("连接中…".into()),
        (instances::Status::Offline, Some(error)) => Some(format!("离线：{error}")),
        (instances::Status::Offline, None) => Some("离线".into()),
        _ => None,
    };
    (tabs, status, offline)
}

/// How often the speed is read while the panel is up.
pub const SPEED_INTERVAL: Duration = Duration::from_secs(2);
/// How long a reading of the speed is shown. One that is older was read
/// before the panel was last hidden, and the dials rest until the next.
pub const SPEED_TTL: Duration = Duration::from_secs(6);

/// Whether the shown instance tells how fast it is spending: this machine
/// does, and a server that is connected and answers the command.
pub fn speed_supported(state: Option<&InstanceState>) -> bool {
    state.is_none_or(|state| {
        state.active == instances::LOCAL
            || (state.connection.status == instances::Status::Connected
                && !state
                    .connection
                    .unsupported
                    .iter()
                    .any(|name| name == "get_usage_speed"))
    })
}

fn speed_dial(id: &str, label: &str, rate: &Rate) -> SpeedDialModel {
    let raw: f64 = rate.cost_per_hour.parse().unwrap_or(0.0);
    let per_hour = if raw.is_finite() && raw > 0.0 {
        raw
    } else {
        0.0
    };
    // To the cent below ten dollars, to ten cents below a hundred and to the
    // dollar from there, using post-rounding thresholds so 9.996 -> $10.0/h
    // and 99.96 -> $100/h.
    let fixed = |digits: usize| {
        let scale = 10f64.powi(digits as i32);
        format!("${:.digits$}", (per_hour * scale).round() / scale)
    };
    let (reading, unit) = if rate.unpriced {
        ("未定价".into(), "")
    } else if per_hour >= 99.95 {
        (fixed(0), "/h")
    } else if per_hour >= 9.995 {
        (fixed(1), "/h")
    } else {
        (fixed(2), "/h")
    };
    SpeedDialModel {
        id: id.into(),
        label: label.into(),
        reading,
        unit: unit.into(),
        exact: if rate.unpriced {
            "未定价".into()
        } else {
            format!("${}/h", rate.cost_per_hour)
        },
        level: rate.level,
    }
}

/// The speed card of a reading: the dial of every client taken together, and
/// one for each of `visible`, in their order.
pub fn derive_speed_card(speed: &Speed, visible: &[ClientId]) -> SpeedCardModel {
    SpeedCardModel {
        total: speed_dial("", "总速率", &speed.total),
        marks: speed
            .dial
            .iter()
            .map(|mark| SpeedMarkModel {
                label: mark.label.clone(),
                level: mark.level,
            })
            .collect(),
        clients: visible
            .iter()
            .filter_map(|client| {
                let named = speed
                    .clients
                    .iter()
                    .find(|named| named.id == client.usage_name())?;
                let id = serde_json::to_value(client).ok()?;
                Some(speed_dial(
                    id.as_str()?,
                    quick_client_label(*client),
                    &named.rate,
                ))
            })
            .collect(),
    }
}

/// The cards of a server's answer with what only this panel knows laid over
/// them: the start of each wait in this machine's time, the waits being
/// interrupted, and a freeze switch that is in use.
pub fn server_cards(
    snapshot: &Value,
    cancelling: &HashSet<String>,
    freeze_busy: bool,
) -> (Value, Option<Value>) {
    let mut freeze = snapshot["freeze"].clone();
    if freeze_busy {
        freeze["disabled"] = Value::Bool(true);
    }
    let mut gateway = snapshot.get("gateway").filter(|g| !g.is_null()).cloned();
    let waits = gateway
        .as_mut()
        .and_then(|gateway| gateway["longWaits"].as_array_mut());
    for wait in waits.into_iter().flatten() {
        let started = wait["startedAt"]
            .as_i64()
            .and_then(|at| Local.timestamp_opt(at, 0).single());
        if let Some(started) = started {
            wait["startedAtText"] = started.format("%H:%M:%S").to_string().into();
        }
        if wait["requestId"]
            .as_str()
            .is_some_and(|id| cancelling.contains(id))
        {
            wait["cancelling"] = Value::Bool(true);
        }
    }
    (freeze, gateway)
}

/// What the panel says once a wait was interrupted.
pub fn interrupted_notice(outcome: &str) -> &'static str {
    match outcome {
        "resent" => "已打断并重发",
        "ended" => "回应已开始交付，已中止，需由客户端重试",
        _ => "等待已结束",
    }
}

/// What the panel says once this machine's gateway of `client` was turned on
/// (`on`) or off.
pub fn power_notice(client: ClientId, on: bool) -> String {
    match (client, on) {
        (ClientId::Agy, true) => "已接入，请打开新的终端运行 agy".into(),
        (ClientId::Agy, false) => "已停用，新运行的 agy 恢复直连".into(),
        // pi reads its models again by itself; nothing is to be reopened.
        (ClientId::Pi, true) => "已接入，在 pi 的 /model 选择 vela 模型".into(),
        (ClientId::Pi, false) => "已停用".into(),
        _ => format!("配置已切换，请重新打开 {}", client.name()),
    }
}

/// What the panel says once a provider of this machine's `client` was
/// chosen, with its gateway `running` or not. `official` is Claude Code left
/// signed in to Anthropic.
pub fn select_notice(client: ClientId, running: bool, official: bool) -> String {
    match client {
        _ if running => "供应商已切换，新请求已生效".into(),
        ClientId::Dsh => "已选择供应商，可在接入面板启用路由".into(),
        // Neither writes a file of its client's until its gateway is on.
        ClientId::Agy | ClientId::Pi => "已选择供应商，启用网关后生效".into(),
        // Nor is a provider written for a Claude Code left signed in.
        ClientId::Claude if official => "已选择供应商，启用网关后生效".into(),
        _ => format!("配置已切换，请重新打开 {}", client.name()),
    }
}

// MARK: - Host State, Action Dispatcher & Schedulers

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "camelCase")]
enum QuickAction {
    PanelVisibility {
        visible: bool,
    },
    ToggleFreeze {
        #[serde(default, rename = "instanceId")]
        instance_id: Option<String>,
    },
    SelectClient {
        #[serde(rename = "clientId")]
        client_id: ClientId,
    },
    TogglePinned,
    ClosePanel,
    OpenMain {
        page: Option<String>,
        #[serde(rename = "providerId")]
        provider_id: Option<String>,
        #[serde(rename = "clientId")]
        client_id: Option<ClientId>,
        #[serde(rename = "eventId")]
        event_id: Option<String>,
        #[serde(rename = "providerAction")]
        provider_action: Option<crate::ProviderAction>,
    },
    ToggleGatewayMode {
        #[serde(default, rename = "instanceId")]
        instance_id: Option<String>,
        #[serde(default, rename = "clientId")]
        client_id: Option<ClientId>,
    },
    ToggleGatewayPower {
        #[serde(default, rename = "instanceId")]
        instance_id: Option<String>,
        #[serde(default, rename = "clientId")]
        client_id: Option<ClientId>,
    },
    CancelWait {
        #[serde(rename = "requestId")]
        request_id: String,
        #[serde(default, rename = "instanceId")]
        instance_id: Option<String>,
        #[serde(default, rename = "clientId")]
        client_id: Option<ClientId>,
    },
    ReorderProviders {
        ids: Vec<String>,
        #[serde(rename = "expectedRevision")]
        expected_revision: Option<String>,
        #[serde(default, rename = "instanceId")]
        instance_id: Option<String>,
        #[serde(default, rename = "clientId")]
        client_id: Option<ClientId>,
    },
    RefreshQuota {
        id: String,
        #[serde(default, rename = "instanceId")]
        instance_id: Option<String>,
        #[serde(default, rename = "clientId")]
        client_id: Option<ClientId>,
    },
    SelectProvider {
        id: String,
        #[serde(default, rename = "instanceId")]
        instance_id: Option<String>,
        #[serde(default, rename = "clientId")]
        client_id: Option<ClientId>,
    },
    ResetProvider {
        id: String,
        #[serde(default, rename = "instanceId")]
        instance_id: Option<String>,
        #[serde(default, rename = "clientId")]
        client_id: Option<ClientId>,
    },
    ToggleProviderPolicy {
        id: String,
        field: String,
        #[serde(default, rename = "instanceId")]
        instance_id: Option<String>,
        #[serde(default, rename = "clientId")]
        client_id: Option<ClientId>,
    },
    SaveProviderLimit {
        id: String,
        kind: String,
        value: String,
        #[serde(rename = "expectedRevision")]
        expected_revision: Option<String>,
        #[serde(default, rename = "instanceId")]
        instance_id: Option<String>,
        #[serde(default, rename = "clientId")]
        client_id: Option<ClientId>,
    },
    ClearLimitError,
    ToggleProviderQueue {
        id: String,
        #[serde(default, rename = "instanceId")]
        instance_id: Option<String>,
        #[serde(default, rename = "clientId")]
        client_id: Option<ClientId>,
    },
    DismissPowerError,
    ToggleClamshell,
    ForceQuit {
        target: process_control::Target,
    },
    SelectInstance {
        id: String,
    },
}

/// Rejects actions originating from a previously selected instance or client so
/// late clicks/submits can never mutate a newly selected target.
fn matches_action_target(
    current_instance: &str,
    current_client: Option<ClientId>,
    action_instance: Option<&str>,
    action_client: Option<ClientId>,
) -> bool {
    if let Some(inst) = action_instance {
        if inst != current_instance {
            return false;
        }
    }
    if let Some(cid) = action_client {
        if current_client != Some(cid) {
            return false;
        }
    }
    true
}

/// Connection target fingerprint of the currently selected remote server.
#[derive(Clone, Debug, PartialEq, Eq)]
struct InstanceTargetKey {
    id: String,
    kind: instances::Kind,
    ssh_host: String,
    fallback_host: Option<String>,
    use_sudo: bool,
}

fn active_target_key(state: &InstanceState) -> Option<InstanceTargetKey> {
    if state.active == instances::LOCAL {
        return None;
    }
    state
        .machines
        .iter()
        .find(|m| m.id == state.active)
        .map(|m| InstanceTargetKey {
            id: m.id.clone(),
            kind: m.kind,
            ssh_host: m.ssh_host.clone(),
            fallback_host: m.fallback_host.clone(),
            use_sudo: m.use_sudo,
        })
}

fn apply_instances_transition(st: &mut EphemeralState, state: &InstanceState) {
    let before_active = st.instances.as_ref().map(|prev| prev.active.as_str());
    let before_target = st.instances.as_ref().and_then(active_target_key);
    let next_target = active_target_key(state);
    if before_active != Some(state.active.as_str()) || before_target != next_target {
        st.server = None;
        st.server_error = None;
        st.cancelling_waits.clear();
        st.limit_error = None;
        st.freeze_error = None;
        st.speed = None;
    }
    st.instances = Some(state.clone());
}

/// What a server last answered about one of its clients.
struct Answer {
    instance: String,
    channel: u64,
    client: ClientId,
    snapshot: Value,
}

/// The little of a gateway the actions decide by, from this machine's gateway
/// or from a server's answer.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Lens {
    revision: String,
    running: bool,
    /// Run for pi alone; only this machine's gateway tells it.
    #[serde(skip)]
    pi_only: bool,
    /// Claude Code is left signed in to Anthropic; only Claude's tells it.
    #[serde(default)]
    official_login: bool,
    mode: String,
    providers: Vec<LensProvider>,
    #[serde(skip)]
    config_revision: Option<String>,
    #[serde(skip)]
    recovery_pending: bool,
    #[serde(skip)]
    channel: Option<u64>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct LensProvider {
    id: String,
    queued: bool,
    handoff_after_compaction: bool,
    take_new_threads: bool,
}

type QuotaSchedulePlan = (ClientId, Vec<(String, String)>, Duration);

#[derive(Default)]
struct EphemeralState {
    busy: bool,
    freeze_busy: bool,
    freeze_error: Option<String>,
    local_error: Option<String>,
    local_error_from_startup: bool,
    seeded_startup_message: Option<String>,
    /// The resume notice each client's tab has shown, of this machine or of
    /// a server, and until when.
    resume_notices: HashMap<(Option<String>, ClientId), (String, Instant)>,
    notice: Option<(String, Instant, u64)>,
    notice_seq: u64,
    limit_error: Option<String>,
    limit_close_seq: u64,
    /// Bumped by every one-off failure of a slot, so only its newest timer clears it.
    error_seqs: [u64; 3],
    /// Why this machine's accounts could not be read, as the last state told.
    accounts_error: Option<String>,
    cancelling_waits: HashSet<String>,
    quotas: HashMap<(ClientId, String), QuotaView>,
    in_flight_quotas: HashSet<(ClientId, String, String)>,
    quota_backoff_until: HashMap<(ClientId, String, String), u64>,
    power_state: Option<power::State>,
    power_busy: bool,
    power_read_error: Option<String>,
    power_error: Option<String>,
    quit_busy: Option<String>,
    /// The instances as last told. With a server selected the cards come from
    /// `server` and the actions go to it.
    instances: Option<InstanceState>,
    instance_busy: bool,
    server: Option<Answer>,
    server_error: Option<String>,
    /// An answer is on its way, and another is wanted after it.
    server_reading: bool,
    server_stale: bool,
    speed: Option<SpeedRead>,
}

/// How fast an instance was spending when it was last asked.
struct SpeedRead {
    /// The server that answered; none where this machine did.
    server: Option<String>,
    /// The channel generation when `server` is `Some`.
    channel: Option<u64>,
    at: Instant,
    speed: Speed,
}

/// What the panel shows and what it is to show next, under one lock with the
/// reading of the state they are made of: whether a model is new is always
/// told against the one drawn last, or being drawn just now.
#[derive(Default)]
struct Frames {
    shown: Option<Arc<CString>>,
    next: Option<Arc<CString>>,
}
impl Frames {
    /// Leaves `model` to be drawn, in place of one still waiting to be. False
    /// where the panel shows it already, and is left to.
    fn offer(&mut self, model: CString) -> bool {
        let changed = self.shown.as_deref() != Some(&model);
        self.next = changed.then(|| Arc::new(model));
        changed
    }
    /// The model that is waiting, which counts as shown from here on.
    fn take(&mut self) -> Option<Arc<CString>> {
        let model = self.next.take()?;
        self.shown = Some(model.clone());
        Some(model)
    }
    /// The panel opens with `model`, or closes with none.
    fn reset(&mut self, model: Option<CString>) -> Option<Arc<CString>> {
        self.next = None;
        self.shown = model.map(Arc::new);
        self.shown.clone()
    }
}

struct Host {
    app: tauri::AppHandle,
    state: Mutex<EphemeralState>,
    frames: Mutex<Frames>,
    wake_tx: watch::Sender<u64>,
    wake_seq: std::sync::atomic::AtomicU64,
    /// Wakes only the power poller: the panel was shown or the switch used.
    power_wake_tx: watch::Sender<u64>,
}

extern "C" fn on_swift_action(raw: *const c_char) {
    let _ = std::panic::catch_unwind(|| {
        if raw.is_null() {
            return;
        }
        let Ok(json) = unsafe { CStr::from_ptr(raw) }.to_str() else {
            return;
        };
        let Ok(action) = serde_json::from_str::<QuickAction>(json) else {
            return;
        };
        let Some(host) = PANEL_HOST.get().cloned() else {
            return;
        };
        host.handle_action(action);
    });
}

impl Host {
    fn bump_wake(&self) {
        let next = self.wake_seq.fetch_add(1, Ordering::Relaxed) + 1;
        let _ = self.wake_tx.send(next);
    }

    fn bump_power_wake(&self) {
        self.power_wake_tx.send_modify(|seq| *seq += 1);
    }

    /// Settles what a render only reads: the gateway learns the home
    /// directory of the client shown. A selected client the instance has
    /// hidden gives way to a visible one and stays the selected: another
    /// instance may still show it.
    fn prepare(&self) {
        let Some(r) = self.app.try_state::<Arc<Runtime>>() else {
            return;
        };
        if self.state.lock().instances.is_none() {
            let told = self
                .app
                .try_state::<Arc<instances::Service>>()
                .and_then(|service| service.state().ok());
            if let Some(state) = told {
                self.state.lock().instances.get_or_insert(state);
            }
        }
        if let Some(cid) = self.current_selected_client() {
            if self.server().is_none() {
                if let Ok(home) = r.home(cid) {
                    r.gateway(cid).observe_home(&home);
                }
            }
        }
        self.read_server();
    }

    /// Whether the selected server can be asked without dialling it again:
    /// an offline one is left to the next action or to the retry button.
    fn server_reachable(&self) -> bool {
        let st = self.state.lock();
        st.instances.as_ref().is_some_and(|state| {
            state.active != instances::LOCAL
                && state.connection.status != instances::Status::Offline
        })
    }

    /// The server the panel shows, if it is not this machine.
    fn server(&self) -> Option<String> {
        let st = self.state.lock();
        let state = st.instances.as_ref()?;
        (state.active != instances::LOCAL).then(|| state.active.clone())
    }

    fn active_instance_id(&self) -> String {
        self.server().unwrap_or_else(|| instances::LOCAL.to_owned())
    }

    fn resolve_action_target(
        &self,
        action_instance: Option<&str>,
        action_client: Option<ClientId>,
    ) -> Option<(String, ClientId)> {
        let current_instance = self.active_instance_id();
        let current_client = self.current_selected_client();
        if !matches_action_target(
            &current_instance,
            current_client,
            action_instance,
            action_client,
        ) {
            return None;
        }
        Some((current_instance, current_client?))
    }

    fn active_server_channel(&self, instance: &str) -> Option<u64> {
        self.app
            .try_state::<Arc<instances::Service>>()
            .and_then(|service| service.active_channel(instance))
    }

    /// Runs a shared command on `instance`, optionally bound to an expected
    /// connection channel generation.
    async fn ask_channel(
        &self,
        instance: &str,
        expected_channel: Option<u64>,
        name: &str,
        args: Value,
    ) -> crate::storage::Result<(u64, Value)> {
        let Some(service) = self
            .app
            .try_state::<Arc<instances::Service>>()
            .map(|service| service.inner().clone())
        else {
            return Err(crate::storage::AppError::new(
                crate::errors::code::STATE,
                "实例尚未就绪",
            ));
        };
        service
            .call_on_channel(instance, expected_channel, name, args, false)
            .await
    }

    /// Asks the selected server for the selected client again. Calls that
    /// arrive while one is under way are answered by one more after it.
    fn read_server(&self) {
        let Some(host) = PANEL_HOST.get().cloned() else {
            return;
        };
        if !host.server_reachable() {
            return;
        }
        {
            let mut st = host.state.lock();
            if st.server_reading {
                st.server_stale = true;
                return;
            }
            st.server_reading = true;
        }
        tauri::async_runtime::spawn(async move {
            loop {
                let asked = host.server().zip(host.current_selected_client());
                let answer = match &asked {
                    Some((instance, client)) => {
                        let cancelling: Vec<String> =
                            host.state.lock().cancelling_waits.iter().cloned().collect();
                        let args = json!({ "clientId": client, "cancelling": cancelling });
                        Some(
                            host.ask_channel(instance, None, "quick_snapshot", args)
                                .await,
                        )
                    }
                    None => None,
                };
                let current_channel = asked
                    .as_ref()
                    .and_then(|(instance, _)| host.active_server_channel(instance));
                let again = {
                    let mut st = host.state.lock();
                    match (asked, answer) {
                        (Some((instance, client)), Some(Ok((channel, snapshot)))) => {
                            if current_channel == Some(channel)
                                && st.instances.as_ref().map(|s| s.active.as_str())
                                    == Some(instance.as_str())
                            {
                                st.server_error = None;
                                st.server = Some(Answer {
                                    instance,
                                    channel,
                                    client,
                                    snapshot,
                                });
                            }
                        }
                        (_, Some(Err(error))) if error.code != crate::errors::code::STALE => {
                            st.server_error = Some(error.message);
                        }
                        _ => {}
                    }
                    let again = std::mem::take(&mut st.server_stale);
                    st.server_reading = again;
                    again
                };
                host.render_if_visible();
                if !again {
                    break;
                }
            }
        });
    }

    /// The server's answer about `client`, if it is the selected server's and
    /// still matches the active connection channel generation.
    fn answer<T>(&self, client: ClientId, read: impl FnOnce(u64, &Value) -> T) -> Option<T> {
        let active = self.server()?;
        let current_channel = self.active_server_channel(&active)?;
        let st = self.state.lock();
        let still_active = st.instances.as_ref().map(|state| state.active.as_str());
        st.server
            .as_ref()
            .filter(|answer| {
                Some(answer.instance.as_str()) == still_active
                    && answer.instance == active
                    && answer.channel == current_channel
                    && answer.client == client
            })
            .map(|answer| read(answer.channel, &answer.snapshot))
    }

    fn snapshot_channel(&self, instance: &str, client: ClientId) -> Option<u64> {
        let current_channel = self.active_server_channel(instance)?;
        let st = self.state.lock();
        st.server
            .as_ref()
            .filter(|answer| {
                answer.instance == instance
                    && answer.channel == current_channel
                    && answer.client == client
            })
            .map(|answer| answer.channel)
    }

    fn lens(&self, client: ClientId) -> Option<Lens> {
        if self.server().is_none() {
            let r = self.app.try_state::<Arc<Runtime>>()?;
            let view = r.gateway(client).try_view().ok()?;
            return Some(Lens {
                revision: view.revision,
                running: view.running,
                pi_only: view.pi_only,
                official_login: view.official_login == Some(true),
                mode: view.mode,
                providers: view
                    .providers
                    .into_iter()
                    .map(|p| LensProvider {
                        id: p.id,
                        queued: p.queued,
                        handoff_after_compaction: p.handoff_after_compaction,
                        take_new_threads: p.take_new_threads,
                    })
                    .collect(),
                config_revision: view.config_revision,
                recovery_pending: view.recovery_pending,
                channel: None,
            });
        }
        self.answer(client, |channel, snapshot| {
            let mut lens: Lens = serde_json::from_value(snapshot["gateway"].clone()).ok()?;
            lens.config_revision = snapshot["configRevision"].as_str().map(str::to_owned);
            lens.recovery_pending = snapshot["recoveryPending"] == true;
            lens.channel = Some(channel);
            Some(lens)
        })
        .flatten()
    }

    /// Keeps what the instances service told. Touches nothing but the panel's
    /// own state, so the service may call it while it holds its own.
    fn keep_instances(&self, state: &InstanceState) {
        let mut st = self.state.lock();
        apply_instances_transition(&mut st, state);
    }

    /// Shows the instances as they are now.
    fn show_instances(&self) {
        self.read_server();
        self.bump_wake();
        self.render_if_visible();
    }

    fn wait_interrupted(&self, request_id: &str, outcome: &str) {
        self.state.lock().cancelling_waits.remove(request_id);
        self.set_notice(interrupted_notice(outcome).into());
    }

    fn set_notice(&self, text: String) {
        let seq = {
            let mut st = self.state.lock();
            st.notice_seq += 1;
            let seq = st.notice_seq;
            st.notice = Some((text, Instant::now() + NOTICE_TTL, seq));
            seq
        };
        self.render_if_visible();
        let host = PANEL_HOST.get().cloned();
        tauri::async_runtime::spawn(async move {
            tokio::time::sleep(NOTICE_TTL).await;
            if let Some(host) = host {
                let expired = {
                    let mut st = host.state.lock();
                    if st.notice.as_ref().is_some_and(|(_, _, s)| *s == seq) {
                        st.notice = None;
                        true
                    } else {
                        false
                    }
                };
                if expired {
                    host.render_if_visible();
                }
            }
        });
    }

    fn set_error(&self, text: String) {
        {
            let mut st = self.state.lock();
            st.local_error = Some(text);
            st.local_error_from_startup = false;
        }
        expire(ErrorSlot::Banner);
        self.render_if_visible();
    }

    fn build_view_model_json(&self) -> Option<CString> {
        let r = self.app.try_state::<Arc<Runtime>>()?;
        let panel = self.app.try_state::<quick::Panel>()?;
        let prefs = panel.snapshot();
        let server = self.server();
        let visible_clients = shown_clients(&prefs, self.state.lock().instances.as_ref());
        let selected_client = shown_client(&prefs, &visible_clients);
        let client_visible = selected_client.is_some();

        let appearance_mode = match r.core.lock().preferences().theme.as_str() {
            theme @ ("dark" | "light") => theme.to_owned(),
            _ => "system".to_owned(),
        };

        let server_channel = server
            .as_deref()
            .and_then(|instance| self.active_server_channel(instance));
        let freeze_view = r.gateway.freeze_gate().view();
        let gateway_result = selected_client
            .filter(|_| server.is_none())
            .map(|cid| r.gateway(cid).try_view());

        let now_inst = Instant::now();
        let now_secs = gateway::quota::now();

        let startup_now = r.startup_error.lock().clone();
        let mut st = self.state.lock();
        let startup_shown = {
            let st_ref = &mut *st;
            reconcile_startup_error(
                &mut st_ref.local_error,
                &mut st_ref.local_error_from_startup,
                &mut st_ref.seeded_startup_message,
                startup_now.as_ref().map(|e| e.message.as_str()),
            )
        };
        let notice_banner = active_notice_at(
            st.notice.as_ref().map(|(text, at, _)| (text.as_str(), *at)),
            now_inst,
        );
        if notice_banner.is_none() {
            st.notice = None;
        }

        let mut gateway_err: Option<String> = None;
        // The resume notice of the tab shown, once its gateway has been read.
        let mut resume_now: Option<Option<String>> = None;
        let gateway_card = match (selected_client, gateway_result) {
            (Some(cid), Some(Ok(gw))) => {
                gateway_err = gw.error.clone();
                resume_now = Some(gw.resume_error.clone());
                let client_quotas: HashMap<String, QuotaView> = st
                    .quotas
                    .iter()
                    .filter(|((c, _), _)| *c == cid)
                    .map(|((_, pid), q)| (pid.clone(), q.clone()))
                    .collect();
                Some(derive_gateway_card(
                    &gw,
                    &client_quotas,
                    now_secs,
                    &st.cancelling_waits,
                ))
            }
            (_, Some(Err(e))) => {
                gateway_err = Some(e.message);
                None
            }
            _ => None,
        };

        let (freeze_card, gateway_card) = match &server {
            None => (
                Shown::Here(derive_freeze_card(
                    Some(&freeze_view),
                    st.freeze_error.as_deref(),
                    st.freeze_busy,
                )),
                gateway_card.map(Shown::Here),
            ),
            Some(instance) => {
                let answer = st
                    .server
                    .as_ref()
                    .filter(|a| &a.instance == instance && Some(a.channel) == server_channel);
                gateway_err = st.server_error.clone().or_else(|| {
                    answer.and_then(|a| a.snapshot["error"].as_str().map(str::to_owned))
                });
                match answer {
                    Some(answer) => {
                        if Some(answer.client) == selected_client {
                            let notice = answer.snapshot["resumeError"].as_str();
                            resume_now = Some(notice.map(str::to_owned));
                        }
                        let (freeze, gateway) =
                            server_cards(&answer.snapshot, &st.cancelling_waits, st.freeze_busy);
                        (
                            Shown::There(freeze),
                            gateway
                                .filter(|_| Some(answer.client) == selected_client)
                                .map(Shown::There),
                        )
                    }
                    None => (Shown::Here(derive_freeze_card(None, None, false)), None),
                }
            }
        };
        // The failure of an action, and what Vela found wrong as it started,
        // go before the resume notice, which waits for them to go.
        let banner_taken = st.local_error.is_some();
        let (resume_banner, resume_shown) = match (selected_client, resume_now) {
            (Some(cid), Some(notice)) => resume_notice_at(
                &mut st.resume_notices,
                (server.clone(), cid),
                notice.as_deref(),
                banner_taken,
                now_inst,
            ),
            _ => (None, false),
        };
        // What is wrong with this machine's accounts says nothing of a server's.
        let error_banner = st
            .local_error
            .clone()
            .or(resume_banner)
            .or(gateway_err)
            .or_else(|| st.accounts_error.clone().filter(|_| server.is_none()));
        let (instances, instance_status, instance_retry) = instance_row(st.instances.as_ref());
        // The dials rest until the shown instance has been read.
        let speed = speed_supported(st.instances.as_ref()).then(|| {
            let read = st.speed.as_ref().filter(|read| {
                read.server == server
                    && read.channel == server_channel
                    && now_inst.saturating_duration_since(read.at) < SPEED_TTL
            });
            match read {
                Some(read) => derive_speed_card(&read.speed, &visible_clients),
                None => derive_speed_card(&Speed::idle(0), &visible_clients),
            }
        });
        let clients = visible_clients
            .iter()
            .map(|&cid| ClientTabModel {
                id: cid,
                label: quick_client_label(cid).into(),
                selected: Some(cid) == selected_client,
            })
            .collect();
        let controls = ControlsCardModel {
            power_error: st.power_error.clone(),
            show_clamshell: st.power_state.as_ref().is_some_and(|p| p.supported)
                || st.power_read_error.is_some(),
            clamshell_enabled: st.power_state.as_ref().is_some_and(|p| p.enabled),
            clamshell_disabled: st.power_busy
                || st.power_read_error.is_some()
                || st.power_state.is_none(),
            clamshell_read_error: st.power_read_error.clone(),
            quit_busy: st.quit_busy.clone(),
        };
        let vm = QuickPanelViewModel {
            appearance_mode,
            pinned: prefs.pinned,
            busy: st.busy || st.instance_busy,
            freeze: freeze_card,
            clients,
            selected_client,
            client_visible,
            error_banner,
            notice_banner,
            gateway: gateway_card,
            controls,
            limit_error: st.limit_error.clone(),
            limit_close_seq: st.limit_close_seq,
            instances,
            instance_status,
            instance_retry,
            remote: server.is_some(),
            speed,
        };
        drop(st);
        if startup_shown {
            expire(ErrorSlot::Banner);
        }
        if resume_shown {
            if let Some(host) = PANEL_HOST.get().cloned() {
                tauri::async_runtime::spawn(async move {
                    tokio::time::sleep(ERROR_TTL).await;
                    host.render_if_visible();
                });
            }
        }
        let json = serde_json::to_string(&vm).ok()?;
        CString::new(json).ok()
    }

    fn render_if_visible(&self) {
        if !is_visible() {
            return;
        }
        {
            let mut frames = self.frames.lock();
            let Some(model) = self.build_view_model_json() else {
                return;
            };
            if !frames.offer(model) {
                return;
            }
        }
        let Some(host) = PANEL_HOST.get().cloned() else {
            return;
        };
        let _ = self.app.run_on_main_thread(move || {
            if is_visible() {
                let model = host.frames.lock().take();
                if let Some(model) = model {
                    unsafe {
                        vela_quick_render(model.as_ptr());
                    }
                }
            } else {
                host.frames.lock().next = None;
            }
        });
    }

    /// Locks the panel's state to learn the instance shown: not to be called
    /// while that is held.
    fn current_selected_client(&self) -> Option<ClientId> {
        let panel = self.app.try_state::<quick::Panel>()?;
        let prefs = panel.snapshot();
        let visible_clients = shown_clients(&prefs, self.state.lock().instances.as_ref());
        shown_client(&prefs, &visible_clients)
    }
}

impl Host {
    fn handle_action(self: &Arc<Self>, action: QuickAction) {
        match action {
            QuickAction::PanelVisibility { visible } => {
                VISIBLE.store(visible, Ordering::Release);
                if let Some(r) = self.app.try_state::<Arc<Runtime>>() {
                    r.mark_window_visible("quick", visible);
                }
                self.bump_wake();
            }
            QuickAction::ClosePanel => {
                hide(&self.app);
            }
            QuickAction::TogglePinned => {
                if let Some(panel) = self.app.try_state::<quick::Panel>() {
                    let current = panel.snapshot().pinned;
                    if let Err(e) = panel.update(&self.app, Some(!current), None, None) {
                        self.set_error(e.message);
                    }
                }
            }
            QuickAction::SelectClient { client_id } => {
                if let Some(panel) = self.app.try_state::<quick::Panel>() {
                    self.state.lock().limit_error = None;
                    if let Err(e) = panel.update(&self.app, None, None, Some(client_id)) {
                        self.set_error(e.message);
                        self.bump_wake();
                    }
                    self.prepare();
                }
            }
            QuickAction::OpenMain {
                page,
                provider_id,
                client_id,
                event_id,
                provider_action,
            } => {
                let app = self.app.clone();
                let host = self.clone();
                tauri::async_runtime::spawn(async move {
                    if let Err(e) = crate::open_main(
                        app,
                        page,
                        provider_id,
                        client_id,
                        event_id,
                        provider_action,
                    )
                    .await
                    {
                        host.set_error(e.message);
                    }
                });
            }
            QuickAction::ToggleFreeze { instance_id } => {
                let origin_instance = self.active_instance_id();
                if !matches_action_target(&origin_instance, None, instance_id.as_deref(), None) {
                    return;
                }
                let server = (origin_instance != instances::LOCAL).then(|| origin_instance.clone());
                // Whether it is frozen, and whether the switch is locked.
                let (frozen, locked, channel) =
                    match &server {
                        None => {
                            let Some(r) = self.app.try_state::<Arc<Runtime>>() else {
                                return;
                            };
                            let view = r.gateway.freeze_gate().view();
                            (view.frozen, view.frozen && view.draining > 0, None)
                        }
                        Some(instance) => {
                            let Some(current_channel) = self.active_server_channel(instance) else {
                                return;
                            };
                            let st = self.state.lock();
                            let Some(answer) = st.server.as_ref().filter(|a| {
                                &a.instance == instance && a.channel == current_channel
                            }) else {
                                return;
                            };
                            let card = &answer.snapshot["freeze"];
                            (
                                card["frozen"] == true,
                                card["disabled"] == true,
                                Some(answer.channel),
                            )
                        }
                    };
                if locked {
                    return;
                }
                {
                    let mut st = self.state.lock();
                    if st.freeze_busy {
                        return;
                    }
                    if st.freeze_error.is_some() {
                        st.freeze_error = None;
                        drop(st);
                        self.render_if_visible();
                        return;
                    }
                    st.freeze_busy = true;
                }
                self.render_if_visible();
                match server {
                    None => {
                        let res = self
                            .app
                            .try_state::<Arc<Runtime>>()
                            .map(|r| r.gateway.freeze_gate().set(!frozen));
                        let mut st = self.state.lock();
                        st.freeze_busy = false;
                        st.freeze_error = res.and_then(|res| res.err()).map(|e| e.message);
                        let failed = st.freeze_error.is_some();
                        drop(st);
                        if failed {
                            expire(ErrorSlot::Freeze);
                        }
                        self.bump_wake();
                        self.render_if_visible();
                    }
                    Some(instance) => {
                        let host = self.clone();
                        tauri::async_runtime::spawn(async move {
                            let args = json!({ "frozen": !frozen });
                            let res = host
                                .ask_channel(&instance, channel, "set_gateway_frozen", args)
                                .await;
                            host.state.lock().freeze_busy = false;
                            if host.active_instance_id() != origin_instance
                                || host.active_server_channel(&instance) != channel
                            {
                                host.render_if_visible();
                                return;
                            }
                            // The card is the server's; its failure is told above it.
                            if let Err(e) = res {
                                host.set_error(e.message);
                            }
                            host.read_server();
                            host.render_if_visible();
                        });
                    }
                }
            }
            QuickAction::ToggleGatewayMode {
                instance_id,
                client_id,
            } => {
                let Some((origin_instance, cid)) =
                    self.resolve_action_target(instance_id.as_deref(), client_id)
                else {
                    return;
                };
                let host = self.clone();
                tauri::async_runtime::spawn(async move {
                    if host.active_instance_id() != origin_instance {
                        return;
                    }
                    let Some(view) = host.lens(cid) else {
                        return;
                    };
                    let next_mode = if view.mode == "auto" {
                        "manual"
                    } else {
                        "auto"
                    };
                    host.commit_gateway_edit(
                        &origin_instance,
                        cid,
                        gateway::Edit::Mode {
                            mode: next_mode.into(),
                        },
                        Some(view.revision),
                        true,
                    )
                    .await;
                });
            }
            QuickAction::ToggleGatewayPower {
                instance_id,
                client_id,
            } => {
                let Some((origin_instance, cid)) =
                    self.resolve_action_target(instance_id.as_deref(), client_id)
                else {
                    return;
                };
                let host = self.clone();
                tauri::async_runtime::spawn(async move {
                    if host.active_instance_id() != origin_instance {
                        return;
                    }
                    let Some(view) = host.lens(cid) else {
                        return;
                    };
                    let server =
                        (origin_instance != instances::LOCAL).then(|| origin_instance.clone());
                    let r = host
                        .app
                        .try_state::<Arc<Runtime>>()
                        .map(|r| r.inner().clone());
                    {
                        let mut st = host.state.lock();
                        if st.busy {
                            return;
                        }
                        st.busy = true;
                        st.local_error = None;
                        st.local_error_from_startup = false;
                    }
                    host.render_if_visible();
                    let config = view.config_revision.as_deref();
                    let stop = view.running || view.recovery_pending;
                    let outcome = match (&server, &r) {
                        (Some(instance), _) => {
                            let Some(channel) = view.channel else {
                                host.state.lock().busy = false;
                                host.render_if_visible();
                                return;
                            };
                            if stop {
                                let args =
                                    json!({ "clientId": cid, "expectedConfigRevision": config });
                                host.ask_channel(instance, Some(channel), "stop_gateway", args)
                                    .await
                            } else {
                                let args = json!({
                                    "clientId": cid,
                                    "expectedRevision": view.revision,
                                    "expectedConfigRevision": config,
                                });
                                host.ask_channel(instance, Some(channel), "start_gateway", args)
                                    .await
                            }
                            .map(|_| ())
                        }
                        (None, Some(r)) => if stop {
                            crate::rpc::handlers::stop_gateway_for(r, cid, config).await
                        } else {
                            crate::rpc::handlers::start_gateway_for(r, cid, &view.revision, config)
                                .await
                        }
                        .map(|_| ()),
                        (None, None) => Ok(()),
                    };
                    host.state.lock().busy = false;
                    if host.active_instance_id() != origin_instance
                        || server.as_deref().is_some_and(|instance| {
                            host.active_server_channel(instance) != view.channel
                        })
                    {
                        host.bump_wake();
                        host.render_if_visible();
                        return;
                    }
                    match outcome {
                        // A server says so itself, as it does to every window.
                        Ok(()) if server.is_some() => host.read_server(),
                        Ok(()) => host.set_notice(power_notice(cid, !stop)),
                        Err(e) => host.set_error(e.message),
                    }
                    host.bump_wake();
                    host.render_if_visible();
                });
            }
            QuickAction::CancelWait {
                request_id,
                instance_id,
                client_id,
            } => {
                let Some((origin_instance, cid)) =
                    self.resolve_action_target(instance_id.as_deref(), client_id)
                else {
                    return;
                };
                self.state
                    .lock()
                    .cancelling_waits
                    .insert(request_id.clone());
                self.render_if_visible();
                let Some(instance) =
                    (origin_instance != instances::LOCAL).then(|| origin_instance.clone())
                else {
                    if let Some(r) = self.app.try_state::<Arc<Runtime>>() {
                        let outcome = r.gateway(cid).interrupt_wait(&request_id);
                        self.wait_interrupted(&request_id, outcome);
                    }
                    return;
                };
                let Some(channel) = self.snapshot_channel(&instance, cid) else {
                    self.state.lock().cancelling_waits.remove(&request_id);
                    self.render_if_visible();
                    return;
                };
                let host = self.clone();
                tauri::async_runtime::spawn(async move {
                    let args = json!({ "clientId": cid, "requestId": request_id });
                    let res = host
                        .ask_channel(&instance, Some(channel), "cancel_gateway_wait", args)
                        .await;
                    if host.active_instance_id() != origin_instance
                        || host.active_server_channel(&instance) != Some(channel)
                    {
                        host.state.lock().cancelling_waits.remove(&request_id);
                        return;
                    }
                    match res {
                        Ok((_, outcome)) => {
                            host.wait_interrupted(&request_id, outcome.as_str().unwrap_or(""));
                        }
                        Err(e) => {
                            host.state.lock().cancelling_waits.remove(&request_id);
                            host.set_error(e.message);
                        }
                    }
                    host.read_server();
                });
            }
            QuickAction::ReorderProviders {
                ids,
                expected_revision,
                instance_id,
                client_id,
            } => {
                let Some((origin_instance, cid)) =
                    self.resolve_action_target(instance_id.as_deref(), client_id)
                else {
                    return;
                };
                let host = self.clone();
                tauri::async_runtime::spawn(async move {
                    host.commit_gateway_edit(
                        &origin_instance,
                        cid,
                        gateway::Edit::Reorder { ids },
                        expected_revision,
                        true,
                    )
                    .await;
                });
            }
            QuickAction::RefreshQuota {
                id,
                instance_id,
                client_id,
            } => {
                let Some((origin_instance, cid)) =
                    self.resolve_action_target(instance_id.as_deref(), client_id)
                else {
                    return;
                };
                let Some(instance) =
                    (origin_instance != instances::LOCAL).then(|| origin_instance.clone())
                else {
                    self.spawn_quota_query(cid, id, None, true);
                    return;
                };
                let Some(channel) = self.snapshot_channel(&instance, cid) else {
                    return;
                };
                let host = self.clone();
                tauri::async_runtime::spawn(async move {
                    let args = json!({ "clientId": cid, "providerId": id, "force": true });
                    let res = host
                        .ask_channel(&instance, Some(channel), "query_provider_quota", args)
                        .await;
                    if host.active_instance_id() != origin_instance
                        || host.active_server_channel(&instance) != Some(channel)
                    {
                        return;
                    }
                    if let Err(e) = res {
                        host.set_error(e.message);
                    }
                    host.read_server();
                });
            }
            QuickAction::SelectProvider {
                id,
                instance_id,
                client_id,
            } => {
                let Some((origin_instance, cid)) =
                    self.resolve_action_target(instance_id.as_deref(), client_id)
                else {
                    return;
                };
                let host = self.clone();
                tauri::async_runtime::spawn(async move {
                    if host.active_instance_id() != origin_instance {
                        return;
                    }
                    let before = host.lens(cid);
                    let running_before = before
                        .as_ref()
                        .is_some_and(|view| view.running || view.pi_only);
                    let official = before.is_some_and(|view| view.official_login);
                    // A server says what the choice did itself, as it does to every window.
                    if host
                        .commit_gateway_edit(
                            &origin_instance,
                            cid,
                            gateway::Edit::Select { id },
                            None,
                            true,
                        )
                        .await
                        && origin_instance == instances::LOCAL
                        && host.active_instance_id() == origin_instance
                    {
                        host.set_notice(select_notice(cid, running_before, official));
                    }
                });
            }
            QuickAction::ResetProvider {
                id,
                instance_id,
                client_id,
            } => {
                let Some((origin_instance, cid)) =
                    self.resolve_action_target(instance_id.as_deref(), client_id)
                else {
                    return;
                };
                let host = self.clone();
                tauri::async_runtime::spawn(async move {
                    if host
                        .commit_gateway_edit(
                            &origin_instance,
                            cid,
                            gateway::Edit::Reset { id },
                            None,
                            true,
                        )
                        .await
                        && host.active_instance_id() == origin_instance
                    {
                        host.set_notice("已重置熔断".into());
                    }
                });
            }
            QuickAction::ToggleProviderPolicy {
                id,
                field,
                instance_id,
                client_id,
            } => {
                let Some((origin_instance, cid)) =
                    self.resolve_action_target(instance_id.as_deref(), client_id)
                else {
                    return;
                };
                let host = self.clone();
                tauri::async_runtime::spawn(async move {
                    if host.active_instance_id() != origin_instance {
                        return;
                    }
                    let Some(view) = host.lens(cid) else {
                        return;
                    };
                    let Some(p) = view.providers.iter().find(|p| p.id == id) else {
                        return;
                    };
                    let edit = match field.as_str() {
                        "handoffAfterCompaction" => gateway::Edit::TakeoverProvider {
                            id,
                            handoff_after_compaction: Some(!p.handoff_after_compaction),
                            take_new_threads: None,
                        },
                        "takeNewThreads" => gateway::Edit::TakeoverProvider {
                            id,
                            handoff_after_compaction: None,
                            take_new_threads: Some(!p.take_new_threads),
                        },
                        _ => return,
                    };
                    host.commit_gateway_edit(
                        &origin_instance,
                        cid,
                        edit,
                        Some(view.revision),
                        true,
                    )
                    .await;
                });
            }
            QuickAction::ClearLimitError => {
                self.state.lock().limit_error = None;
                self.render_if_visible();
            }
            QuickAction::SaveProviderLimit {
                id,
                kind,
                value,
                expected_revision,
                instance_id,
                client_id,
            } => {
                let Some((origin_instance, cid)) =
                    self.resolve_action_target(instance_id.as_deref(), client_id)
                else {
                    return;
                };
                let parsed = match validate_limit_input(&value) {
                    Ok(v) => v,
                    Err(msg) => {
                        self.state.lock().limit_error = Some(msg.into());
                        expire(ErrorSlot::Limit);
                        self.render_if_visible();
                        return;
                    }
                };
                let edit = if kind == "rpm" {
                    gateway::Edit::RpmProvider {
                        id,
                        max_rpm: parsed,
                    }
                } else {
                    gateway::Edit::ConcurrencyProvider {
                        id,
                        max_concurrency: parsed,
                    }
                };
                let host = self.clone();
                tauri::async_runtime::spawn(async move {
                    host.state.lock().limit_error = None;
                    if host
                        .commit_gateway_edit(&origin_instance, cid, edit, expected_revision, false)
                        .await
                        && host.active_instance_id() == origin_instance
                        && host.current_selected_client() == Some(cid)
                    {
                        let mut st = host.state.lock();
                        st.limit_error = None;
                        st.limit_close_seq += 1;
                        drop(st);
                        host.render_if_visible();
                    }
                });
            }
            QuickAction::ToggleProviderQueue {
                id,
                instance_id,
                client_id,
            } => {
                let Some((origin_instance, cid)) =
                    self.resolve_action_target(instance_id.as_deref(), client_id)
                else {
                    return;
                };
                let host = self.clone();
                tauri::async_runtime::spawn(async move {
                    if host.active_instance_id() != origin_instance {
                        return;
                    }
                    let Some(view) = host.lens(cid) else {
                        return;
                    };
                    let Some(p) = view.providers.iter().find(|p| p.id == id) else {
                        return;
                    };
                    host.commit_gateway_edit(
                        &origin_instance,
                        cid,
                        gateway::Edit::QueueProvider {
                            id,
                            queued: !p.queued,
                        },
                        Some(view.revision),
                        true,
                    )
                    .await;
                });
            }
            QuickAction::DismissPowerError => {
                self.state.lock().power_error = None;
                self.render_if_visible();
            }
            QuickAction::ToggleClamshell => {
                let host = self.clone();
                tauri::async_runtime::spawn(async move {
                    let Some(r) = host
                        .app
                        .try_state::<Arc<Runtime>>()
                        .map(|s| s.inner().clone())
                    else {
                        return;
                    };
                    let target = {
                        let mut st = host.state.lock();
                        if st.power_busy {
                            return;
                        }
                        let Some(cur) = st.power_state.clone() else {
                            return;
                        };
                        st.power_busy = true;
                        st.power_error = None;
                        (!cur.enabled, cur.revision)
                    };
                    host.render_if_visible();
                    // The shared path publishes the new state or the error to
                    // this panel and the main window alike.
                    let res =
                        crate::commands::set_clamshell(&host.app, &r, target.0, target.1).await;
                    host.state.lock().power_busy = false;
                    match res {
                        Ok(next) => host.set_notice(if next.enabled {
                            "已开启合盖不休眠".into()
                        } else {
                            "已恢复电池休眠设置".into()
                        }),
                        Err(_) => host.render_if_visible(),
                    }
                    host.bump_power_wake();
                });
            }
            QuickAction::SelectInstance { id } => {
                let Some(service) = self
                    .app
                    .try_state::<Arc<instances::Service>>()
                    .map(|service| service.inner().clone())
                else {
                    return;
                };
                let revision = {
                    let mut st = self.state.lock();
                    let Some(revision) = st.instances.as_ref().map(|s| s.revision.clone()) else {
                        return;
                    };
                    if st.instance_busy {
                        return;
                    }
                    st.instance_busy = true;
                    st.local_error = None;
                    st.local_error_from_startup = false;
                    revision
                };
                self.render_if_visible();
                let host = self.clone();
                tauri::async_runtime::spawn(async move {
                    // The same instance again is how an offline one is retried.
                    let selected = service.select(&revision, &id).await;
                    host.state.lock().instance_busy = false;
                    // On a failure too: the list may be what was stale.
                    if let Ok(state) = service.state() {
                        host.keep_instances(&state);
                    }
                    if let Err(e) = selected {
                        host.set_error(e.message);
                    }
                    host.show_instances();
                });
            }
            QuickAction::ForceQuit { target } => {
                let label = match target {
                    process_control::Target::Codex => "codex",
                    process_control::Target::Claude => "claude",
                    // The panel has no control for it.
                    process_control::Target::Agy => return,
                };
                {
                    let mut st = self.state.lock();
                    if st.quit_busy.is_some() {
                        return;
                    }
                    st.quit_busy = Some(label.into());
                }
                self.render_if_visible();
                let host = self.clone();
                tauri::async_runtime::spawn(async move {
                    let Some(r) = host
                        .app
                        .try_state::<Arc<Runtime>>()
                        .map(|s| s.inner().clone())
                    else {
                        host.state.lock().quit_busy = None;
                        return;
                    };
                    let res = crate::commands::force_quit(&r, target).await;
                    host.state.lock().quit_busy = None;
                    match res {
                        Ok(out) => {
                            let failed = if out.failed > 0 {
                                format!("，{} 个未能退出", out.failed)
                            } else {
                                String::new()
                            };
                            let term = if out.terminal_cleanup_failed > 0 {
                                "；部分终端未能安全恢复，请重新打开对应终端"
                            } else {
                                ""
                            };
                            host.set_notice(format!(
                                "已退出 {} 个进程{failed}{term}",
                                out.terminated
                            ));
                        }
                        Err(e) => host.set_error(e.message),
                    }
                    host.render_if_visible();
                });
            }
        }
    }
}

impl Host {
    async fn commit_gateway_edit(
        self: &Arc<Self>,
        expected_instance: &str,
        client_id: ClientId,
        edit: gateway::Edit,
        expected_revision: Option<String>,
        surface_in_banner: bool,
    ) -> bool {
        let Some(r) = self
            .app
            .try_state::<Arc<Runtime>>()
            .map(|s| s.inner().clone())
        else {
            return false;
        };
        if self.active_instance_id() != expected_instance {
            return false;
        }
        let server = (expected_instance != instances::LOCAL).then(|| expected_instance.to_owned());
        // What the server last answered is what the edit is checked against.
        let seen = server.as_ref().map(|_| self.lens(client_id));
        if matches!(seen, Some(None)) {
            return false;
        }
        {
            let mut st = self.state.lock();
            if st.busy {
                return false;
            }
            st.busy = true;
            if surface_in_banner {
                st.local_error = None;
                st.local_error_from_startup = false;
            }
        }
        self.render_if_visible();

        let expected_channel = seen
            .as_ref()
            .and_then(|opt| opt.as_ref().and_then(|current| current.channel));
        let outcome = if let (Some(instance), Some(Some(current))) = (&server, seen) {
            let Some(channel) = current.channel else {
                self.state.lock().busy = false;
                self.render_if_visible();
                return false;
            };
            let config = (matches!(&edit, gateway::Edit::Select { .. }) && !current.running)
                .then_some(current.config_revision)
                .flatten();
            let args = json!({
                "clientId": client_id,
                "edit": edit,
                "expectedRevision": expected_revision.unwrap_or(current.revision),
                "expectedConfigRevision": config,
            });
            self.ask_channel(instance, Some(channel), "update_gateway", args)
                .await
                .map(|_| ())
        } else {
            let _guard = r.official_tx.lock().await;
            match (r.home(client_id), r.gateway(client_id).try_view()) {
                (Ok(home), Ok(current)) => {
                    let rev = expected_revision.unwrap_or_else(|| current.revision.clone());
                    let cfg_rev =
                        if matches!(&edit, gateway::Edit::Select { .. }) && !current.running {
                            current.config_revision.as_deref()
                        } else {
                            None
                        };
                    r.gateway(client_id)
                        .edit_checked(edit, &rev, &home, cfg_rev)
                        .map(|_| ())
                        .map_err(|e| r.config_failure(client_id, e))
                }
                (Err(e), _) | (_, Err(e)) => Err(e),
            }
        };

        self.state.lock().busy = false;
        let still_same_instance = self.active_instance_id() == expected_instance
            && server
                .as_deref()
                .is_none_or(|instance| self.active_server_channel(instance) == expected_channel);
        match outcome {
            Ok(()) if server.is_some() => {
                if still_same_instance {
                    self.read_server();
                }
                self.render_if_visible();
                still_same_instance
            }
            Ok(()) => {
                let _ = r.refresh();
                self.bump_wake();
                self.render_if_visible();
                still_same_instance
            }
            Err(e) => {
                if still_same_instance {
                    let selected = self.current_selected_client();
                    let mut st = self.state.lock();
                    if surface_in_banner {
                        st.local_error = Some(e.message);
                        st.local_error_from_startup = false;
                        drop(st);
                        expire(ErrorSlot::Banner);
                    } else if selected == Some(client_id) {
                        st.limit_error = Some(e.message);
                        drop(st);
                        expire(ErrorSlot::Limit);
                    }
                }
                self.bump_wake();
                self.render_if_visible();
                false
            }
        }
    }

    fn spawn_quota_query(
        self: &Arc<Self>,
        client_id: ClientId,
        provider_id: String,
        expected_version: Option<String>,
        force: bool,
    ) {
        if self.server().is_some() {
            return;
        }
        let resolved_version = expected_version.unwrap_or_else(|| {
            self.app
                .try_state::<Arc<Runtime>>()
                .and_then(|r| r.gateway(client_id).try_view().ok())
                .and_then(|v| v.providers.into_iter().find(|p| p.id == provider_id))
                .map(|p| p.quota_version)
                .unwrap_or_default()
        });
        let flight_key = (client_id, provider_id.clone(), resolved_version.clone());
        {
            let mut st = self.state.lock();
            if !st.in_flight_quotas.insert(flight_key.clone()) {
                return;
            }
        }
        let cache_key = (client_id, provider_id.clone());
        let host = self.clone();
        tauri::async_runtime::spawn(async move {
            let mut force_banner_err: Option<String> = None;
            if let Some(r) = host
                .app
                .try_state::<Arc<Runtime>>()
                .map(|s| s.inner().clone())
            {
                let refresh_seconds = r.core.lock().preferences().quota_refresh_seconds;
                match r.gateway(client_id).query_quota(&provider_id, force).await {
                    Ok(view) => {
                        let cur_providers =
                            r.gateway(client_id).try_view().ok().map(|v| v.providers);
                        let now_secs = gateway::quota::now();
                        let unscheduled = view.checked_at.is_none()
                            && view.next_refresh_at.is_none()
                            && view.retry_at.is_none();
                        let mut st = host.state.lock();
                        if should_accept_quota_push(
                            cur_providers.as_deref(),
                            st.quotas.get(&cache_key),
                            &view,
                        ) {
                            let ver_key = (client_id, provider_id.clone(), view.version.clone());
                            let wild_key = (client_id, provider_id.clone(), String::new());
                            if unscheduled {
                                st.quota_backoff_until
                                    .insert(ver_key, now_secs.saturating_add(1));
                            } else {
                                st.quota_backoff_until.remove(&ver_key);
                                st.quota_backoff_until.remove(&wild_key);
                            }
                            st.quotas.insert(cache_key.clone(), view);
                        }
                    }
                    Err(e) => {
                        let now_secs = gateway::quota::now();
                        if e.code == crate::errors::code::STALE {
                            host.state
                                .lock()
                                .quota_backoff_until
                                .insert(flight_key.clone(), now_secs.saturating_add(1));
                        } else {
                            if force {
                                force_banner_err = Some(e.message.clone());
                            }
                            let cur_provider = r.gateway(client_id).try_view().ok().and_then(|v| {
                                v.providers.into_iter().find(|p| p.id == provider_id)
                            });
                            let mut st = host.state.lock();
                            match cur_provider {
                                Some(p)
                                    if resolved_version.is_empty()
                                        || p.quota_version == resolved_version =>
                                {
                                    let err_view = synthesize_quota_error_view(
                                        &p,
                                        st.quotas.get(&cache_key),
                                        e.message,
                                        refresh_seconds,
                                        now_secs,
                                    );
                                    let ver_key =
                                        (client_id, provider_id.clone(), p.quota_version.clone());
                                    st.quotas.insert(cache_key.clone(), err_view);
                                    if refresh_seconds == 0 {
                                        st.quota_backoff_until
                                            .insert(ver_key, now_secs.saturating_add(5));
                                    } else {
                                        st.quota_backoff_until.remove(&ver_key);
                                    }
                                }
                                Some(_) => {}
                                None => {
                                    st.quota_backoff_until.insert(
                                        flight_key.clone(),
                                        now_secs.saturating_add(refresh_seconds.max(5)),
                                    );
                                }
                            }
                        }
                    }
                }
            }
            {
                let mut st = host.state.lock();
                st.in_flight_quotas.remove(&flight_key);
                if let Some(msg) = force_banner_err {
                    st.local_error = Some(msg);
                    st.local_error_from_startup = false;
                    drop(st);
                    expire(ErrorSlot::Banner);
                }
            }
            host.bump_wake();
            host.render_if_visible();
        });
    }

    fn spawn_quota_scheduler(self: &Arc<Self>) {
        let host = self.clone();
        let mut wake_rx = self.wake_tx.subscribe();
        tauri::async_runtime::spawn(async move {
            loop {
                if !is_visible() {
                    if wake_rx.changed().await.is_err() {
                        break;
                    }
                    continue;
                }
                let plan = (|| -> Option<QuotaSchedulePlan> {
                    if host.server().is_some() {
                        return None;
                    }
                    let r = host.app.try_state::<Arc<Runtime>>()?;
                    if r.quitting.load(Ordering::Relaxed) {
                        return None;
                    }
                    let cid = host.current_selected_client()?;
                    let freeze = r.gateway.freeze_gate().view();
                    if freeze
                        .clients
                        .iter()
                        .any(|c| c.client_id == cid && c.status.frozen)
                    {
                        return None;
                    }
                    let refresh_seconds = r.core.lock().preferences().quota_refresh_seconds;
                    if refresh_seconds == 0 {
                        return None;
                    }
                    let view = r.gateway(cid).try_view().ok()?;
                    if view.providers.is_empty() {
                        return None;
                    }
                    let now_secs = gateway::quota::now();
                    let (client_quotas, client_in_flight, client_backoff) = {
                        let st = host.state.lock();
                        let quotas: HashMap<String, QuotaView> = st
                            .quotas
                            .iter()
                            .filter(|((c, _), _)| *c == cid)
                            .map(|((_, pid), q)| (pid.clone(), q.clone()))
                            .collect();
                        let in_flight: HashSet<(String, String)> = st
                            .in_flight_quotas
                            .iter()
                            .filter(|(c, _, _)| *c == cid)
                            .map(|(_, pid, ver)| (pid.clone(), ver.clone()))
                            .collect();
                        let backoff: HashMap<(String, String), u64> = st
                            .quota_backoff_until
                            .iter()
                            .filter(|((c, _, _), _)| *c == cid)
                            .map(|((_, pid, ver), &until)| ((pid.clone(), ver.clone()), until))
                            .collect();
                        (quotas, in_flight, backoff)
                    };
                    let (due, next_at) = next_quota_schedule_step(
                        &view.providers,
                        &client_quotas,
                        &client_in_flight,
                        &client_backoff,
                        refresh_seconds,
                        now_secs,
                    );
                    let wait_secs = next_at.saturating_sub(now_secs).clamp(1, 86_400);
                    Some((cid, due, Duration::from_secs(wait_secs)))
                })();

                match plan {
                    None => {
                        if wake_rx.changed().await.is_err() {
                            break;
                        }
                    }
                    Some((cid, due, sleep_for)) => {
                        for (pid, ver) in &due {
                            host.spawn_quota_query(cid, pid.clone(), Some(ver.clone()), false);
                        }
                        let delay = if due.is_empty() {
                            sleep_for
                        } else {
                            Duration::from_secs(1)
                        };
                        tokio::select! {
                            res = wake_rx.changed() => if res.is_err() { break; },
                            _ = tokio::time::sleep(delay) => {}
                        }
                    }
                }
            }
        });
    }

    fn spawn_power_poller(self: &Arc<Self>) {
        let host = self.clone();
        let mut wake_rx = self.power_wake_tx.subscribe();
        tauri::async_runtime::spawn(async move {
            loop {
                if !is_visible() {
                    if wake_rx.changed().await.is_err() {
                        break;
                    }
                    continue;
                }
                // A server's lid is not this machine's, and a Mac without a
                // battery does not grow one: neither is read.
                let wanted = host.server().is_none() && {
                    let st = host.state.lock();
                    !st.power_busy && st.power_state.as_ref().is_none_or(|p| p.supported)
                };
                if wanted {
                    if let Some(r) = host
                        .app
                        .try_state::<Arc<Runtime>>()
                        .map(|s| s.inner().clone())
                    {
                        if let Ok(res) =
                            tauri::async_runtime::spawn_blocking(move || r.shell.power.state())
                                .await
                        {
                            let mut st = host.state.lock();
                            if !st.power_busy {
                                match res {
                                    Ok(s) => {
                                        st.power_state = Some(s);
                                        st.power_read_error = None;
                                    }
                                    Err(e) => {
                                        st.power_read_error = Some(e.message);
                                    }
                                }
                            }
                            drop(st);
                            host.render_if_visible();
                        }
                    }
                }
                tokio::select! {
                    res = wake_rx.changed() => if res.is_err() { break; },
                    _ = tokio::time::sleep(Duration::from_secs(5)) => {}
                }
            }
        });
    }

    fn spawn_wait_ticker(self: &Arc<Self>) {
        let host = self.clone();
        let mut wake_rx = self.wake_tx.subscribe();
        tauri::async_runtime::spawn(async move {
            loop {
                if is_visible() && host.server().is_some() {
                    tokio::select! {
                        res = wake_rx.changed() => if res.is_err() { break; },
                        _ = tokio::time::sleep(Duration::from_secs(3)) => host.read_server(),
                    }
                    continue;
                }
                let tick_delay = if is_visible() {
                    let selected = host.current_selected_client();
                    let has_active_wait = selected
                        .and_then(|cid| {
                            let r = host.app.try_state::<Arc<Runtime>>()?;
                            r.gateway(cid).try_view().ok()
                        })
                        .is_some_and(|v| v.pending_requests.iter().any(|p| p.phase != "frozen"));
                    let now = gateway::quota::now();
                    let retry_ats: Vec<u64> = host
                        .state
                        .lock()
                        .quotas
                        .iter()
                        .filter(|((cid, _), _)| Some(*cid) == selected)
                        .filter_map(|(_, q)| q.retry_at)
                        .collect();
                    next_wait_tick_delay(has_active_wait, retry_ats, now)
                } else {
                    None
                };
                let Some(delay) = tick_delay else {
                    if wake_rx.changed().await.is_err() {
                        break;
                    }
                    continue;
                };
                tokio::select! {
                    res = wake_rx.changed() => if res.is_err() { break; },
                    _ = tokio::time::sleep(delay) => {
                        host.render_if_visible();
                    }
                }
            }
        });
    }

    /// Asks the shown instance how fast it is spending and shows the answer.
    /// One that cannot be had leaves the dials at rest: it is asked again in
    /// a moment, and nothing is said of it.
    async fn read_speed(&self) {
        let server = self.server();
        let (channel, speed) = match &server {
            None => {
                let Some(r) = self
                    .app
                    .try_state::<Arc<Runtime>>()
                    .map(|r| r.inner().clone())
                else {
                    return;
                };
                let speed = tauri::async_runtime::spawn_blocking(move || r.usage.speed())
                    .await
                    .ok()
                    .and_then(Result::ok);
                (None, speed)
            }
            Some(instance) => {
                if !speed_supported(self.state.lock().instances.as_ref()) {
                    return;
                }
                match self
                    .ask_channel(instance, None, "get_usage_speed", json!({}))
                    .await
                {
                    Ok((channel, answer)) => {
                        (Some(channel), serde_json::from_value::<Speed>(answer).ok())
                    }
                    Err(_) => (None, None),
                }
            }
        };
        if self.server() != server {
            return;
        }
        if let Some(instance) = server.as_deref() {
            if self.active_server_channel(instance) != channel {
                return;
            }
        }
        self.state.lock().speed = speed.map(|speed| SpeedRead {
            server,
            channel,
            at: Instant::now(),
            speed,
        });
        self.render_if_visible();
    }

    fn spawn_speed_ticker(self: &Arc<Self>) {
        let host = self.clone();
        let mut wake_rx = self.wake_tx.subscribe();
        tauri::async_runtime::spawn(async move {
            loop {
                if !is_visible() {
                    if wake_rx.changed().await.is_err() {
                        break;
                    }
                    continue;
                }
                let _ = wake_rx.borrow_and_update();
                let target = (
                    host.server(),
                    speed_supported(host.state.lock().instances.as_ref()),
                );
                host.read_speed().await;
                let deadline = tokio::time::Instant::now() + SPEED_INTERVAL;
                loop {
                    tokio::select! {
                        res = wake_rx.changed() => {
                            if res.is_err() {
                                return;
                            }
                            if !is_visible() {
                                break;
                            }
                            let now_target = (
                                host.server(),
                                speed_supported(host.state.lock().instances.as_ref()),
                            );
                            if now_target != target {
                                break;
                            }
                        }
                        _ = tokio::time::sleep_until(deadline) => break,
                    }
                }
            }
        });
    }
}

pub fn connect(app: &tauri::AppHandle) {
    let (wake_tx, _) = watch::channel(0u64);
    let (power_wake_tx, _) = watch::channel(0u64);
    let host = Arc::new(Host {
        app: app.clone(),
        state: Mutex::new(EphemeralState::default()),
        frames: Mutex::new(Frames::default()),
        wake_tx,
        wake_seq: std::sync::atomic::AtomicU64::new(0),
        power_wake_tx,
    });
    if PANEL_HOST.set(host.clone()).is_ok() {
        let _ = app.run_on_main_thread(|| unsafe {
            vela_quick_init(on_swift_action);
        });
        host.spawn_quota_scheduler();
        host.spawn_power_poller();
        host.spawn_wait_ticker();
        host.spawn_speed_ticker();
    }
}

pub fn toggle(app: &tauri::AppHandle) {
    let Some(host) = PANEL_HOST.get().cloned() else {
        return;
    };
    let handle = app.clone();
    let do_toggle = move || {
        if unsafe { vela_quick_is_visible() } {
            host.frames.lock().reset(None);
            let now_visible = unsafe { vela_quick_toggle(std::ptr::null()) };
            VISIBLE.store(now_visible, Ordering::Release);
            if let Some(r) = handle.try_state::<Arc<Runtime>>() {
                r.mark_window_visible("quick", now_visible);
            }
            host.bump_wake();
            return;
        }
        host.prepare();
        let model = {
            let mut frames = host.frames.lock();
            let model = frames.reset(host.build_view_model_json());
            VISIBLE.store(true, Ordering::Release);
            model
        };
        let ptr = model.as_ref().map_or(std::ptr::null(), |m| m.as_ptr());
        let now_visible = unsafe { vela_quick_toggle(ptr) };
        VISIBLE.store(now_visible, Ordering::Release);
        if !now_visible {
            host.frames.lock().reset(None);
        }
        if let Some(r) = handle.try_state::<Arc<Runtime>>() {
            r.mark_window_visible("quick", now_visible);
        }
        host.bump_wake();
        host.bump_power_wake();
    };
    if objc2::MainThreadMarker::new().is_some() {
        do_toggle();
    } else {
        let _ = app.run_on_main_thread(do_toggle);
    }
}

pub fn hide(app: &tauri::AppHandle) {
    let handle = app.clone();
    let do_hide = move || {
        let mut frames = PANEL_HOST.get().map(|host| host.frames.lock());
        VISIBLE.store(false, Ordering::Release);
        if let Some(frames) = &mut frames {
            frames.reset(None);
        }
        drop(frames);
        unsafe {
            vela_quick_hide();
        }
        if let Some(r) = handle.try_state::<Arc<Runtime>>() {
            r.mark_window_visible("quick", false);
        }
        if let Some(host) = PANEL_HOST.get() {
            host.bump_wake();
        }
    };
    if objc2::MainThreadMarker::new().is_some() {
        do_hide();
    } else {
        let _ = app.run_on_main_thread(do_hide);
    }
}

/// This machine's account state was told anew. Only why it could not be read
/// is kept: the panel reads the rest where it lives.
pub fn accounts_changed(app: &tauri::AppHandle, error: Option<String>) {
    if let Some(host) = PANEL_HOST.get() {
        host.state.lock().accounts_error = error;
    }
    notify_state_changed(app);
}

pub fn notify_state_changed(_app: &tauri::AppHandle) {
    if let Some(host) = PANEL_HOST.get() {
        if is_visible() {
            host.prepare();
        }
        host.bump_wake();
        host.render_if_visible();
    }
}

/// The instances service says what it shows now. It still holds its state, so
/// only what the panel keeps is touched here.
pub fn instances_changed(state: &InstanceState) {
    let Some(host) = PANEL_HOST.get().cloned() else {
        return;
    };
    host.keep_instances(state);
    tauri::async_runtime::spawn(async move { host.show_instances() });
}

/// A server told of a change. What the panel shows of it is read again; what
/// it says to every window is said here too.
pub fn server_event(instance: &str, event: &str, payload: &Value) {
    let Some(host) = PANEL_HOST.get().cloned() else {
        return;
    };
    if !is_visible() || host.server().as_deref() != Some(instance) {
        return;
    }
    match (event, payload.as_str()) {
        ("switch-notice", Some(message)) => host.set_notice(message.into()),
        ("gateway-state" | "gateway-freeze" | "switch-state" | "provider-quota", _) => {
            host.read_server();
        }
        _ => {}
    }
}

pub fn on_freeze_changed(_app: &tauri::AppHandle) {
    if let Some(host) = PANEL_HOST.get() {
        host.state.lock().freeze_error = None;
        host.bump_wake();
        host.render_if_visible();
    }
}

pub fn push_quota(app: &tauri::AppHandle, client_id: ClientId, quota: QuotaView) {
    if let Some(host) = PANEL_HOST.get() {
        // Hidden, the panel builds no view to check the version against:
        // whatever reads the answer kept checks it again.
        let cur_providers = app
            .try_state::<Arc<Runtime>>()
            .filter(|_| is_visible())
            .and_then(|r| r.gateway(client_id).try_view().ok())
            .map(|v| v.providers);
        let key = (client_id, quota.provider_id.clone());
        let clear_backoff = quota.state != "loading"
            && (quota.checked_at.is_some()
                || quota.next_refresh_at.is_some()
                || quota.retry_at.is_some());
        let accepted = {
            let mut st = host.state.lock();
            if should_accept_quota_push(cur_providers.as_deref(), st.quotas.get(&key), &quota) {
                if clear_backoff {
                    st.quota_backoff_until.remove(&(
                        client_id,
                        quota.provider_id.clone(),
                        quota.version.clone(),
                    ));
                    st.quota_backoff_until.remove(&(
                        client_id,
                        quota.provider_id.clone(),
                        String::new(),
                    ));
                }
                st.quotas.insert(key, quota);
                true
            } else {
                false
            }
        };
        if accepted {
            host.bump_wake();
            host.render_if_visible();
        }
    }
}

pub fn push_notice(_app: &tauri::AppHandle, message: String) {
    if let Some(host) = PANEL_HOST.get() {
        host.set_notice(message);
    }
}

/// Clears the failure just shown in `slot` after `ERROR_TTL`, unless a newer
/// one took its place. Call right after setting it.
fn expire(slot: ErrorSlot) {
    let Some(host) = PANEL_HOST.get().cloned() else {
        return;
    };
    let seq = bump_error(&mut host.state.lock(), slot);
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(ERROR_TTL).await;
        let cleared = clear_error(&mut host.state.lock(), slot, seq);
        if cleared {
            host.render_if_visible();
        }
    });
}

fn bump_error(st: &mut EphemeralState, slot: ErrorSlot) -> u64 {
    let seq = &mut st.error_seqs[slot as usize];
    *seq += 1;
    *seq
}

/// Whether the failure of `slot` numbered `seq` was still shown and is now gone.
fn clear_error(st: &mut EphemeralState, slot: ErrorSlot, seq: u64) -> bool {
    if st.error_seqs[slot as usize] != seq {
        return false;
    }
    match slot {
        ErrorSlot::Banner => {
            st.local_error_from_startup = false;
            st.local_error.take().is_some()
        }
        ErrorSlot::Limit => st.limit_error.take().is_some(),
        ErrorSlot::Freeze => st.freeze_error.take().is_some(),
    }
}

pub fn push_error(_app: &tauri::AppHandle, message: String) {
    if let Some(host) = PANEL_HOST.get() {
        host.set_error(message);
    }
}

pub fn push_power_state(_app: &tauri::AppHandle, state: power::State) {
    if let Some(host) = PANEL_HOST.get() {
        let mut st = host.state.lock();
        st.power_state = Some(state);
        st.power_read_error = None;
        st.power_error = None;
        drop(st);
        host.render_if_visible();
    }
}

pub fn push_power_error(_app: &tauri::AppHandle, error: Option<String>) {
    if let Some(host) = PANEL_HOST.get() {
        host.state.lock().power_error = error;
        host.render_if_visible();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        events::Reason,
        gateway::{
            circuit::{Cause, CircuitState, Health},
            freeze,
            model_health::ModelHealth,
            quota::{Plan, Subscription, Usage},
            wait_budget::PendingRequest,
            CapacityRetry, HandoffWaiting,
        },
    };

    fn sample_health() -> Health {
        Health {
            state: CircuitState::Closed,
            failures: 0,
            retry_in: 0,
            cooldown_reason: None,
            probe_in_flight: false,
            available: true,
            revision: 1,
            cause: None,
        }
    }

    fn empty_quota(id: &str, version: &str) -> QuotaView {
        QuotaView {
            provider_id: id.into(),
            version: version.into(),
            state: "idle".into(),
            source: None,
            checked_at: None,
            success_at: None,
            retry_at: None,
            next_refresh_at: None,
            stale: false,
            error: None,
            key_status: None,
            plans: Vec::new(),
            subscriptions: Vec::new(),
            expires_at: None,
            expires_at_unix: None,
            today: None,
            total_usage: None,
        }
    }

    fn sample_provider(id: &str, name: &str) -> ProviderView {
        let dir = tempfile::tempdir().unwrap();
        let gw = gateway::Gateway::new(dir.path().to_path_buf()).unwrap();
        let home = dir.path().join("codex");
        std::fs::create_dir_all(&home).unwrap();
        gw.edit(
            gateway::Edit::SaveProvider {
                delegate: Default::default(),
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
                base_url: "https://api.example.invalid/v1".into(),
                token: "sk-test-token".into(),
                quota_access_token: None,
                name: Some(name.into()),
                kind: None,
                account: None,
                quota_off: None,
            },
            &gw.try_view().unwrap().revision,
            &home,
        )
        .unwrap();
        let mut p = gw.try_view().unwrap().providers.remove(0);
        p.id = id.into();
        p
    }

    #[test]
    fn a_state_that_comes_back_while_another_is_drawn_is_drawn_again() {
        let model = |text: &str| CString::new(text).unwrap();
        let drawn = |frames: &mut Frames| frames.take().map(|m| m.to_str().unwrap().to_owned());
        let mut frames = Frames::default();
        assert!(frames.reset(Some(model("a"))).is_some());
        // Told again unchanged, it is not drawn again.
        assert!(!frames.offer(model("a")));
        // Changed and changed back before anything was drawn: neither is it.
        assert!(frames.offer(model("b")));
        assert!(!frames.offer(model("a")));
        assert_eq!(drawn(&mut frames), None);
        // Changed back while the change is being drawn, it follows.
        assert!(frames.offer(model("b")));
        assert_eq!(drawn(&mut frames).as_deref(), Some("b"));
        assert!(frames.offer(model("a")));
        assert_eq!(drawn(&mut frames).as_deref(), Some("a"));
        assert_eq!(drawn(&mut frames), None);

        // Closed with a change still to be drawn, the panel forgets it, and
        // opens with what it is opened with.
        assert!(frames.offer(model("b")));
        assert!(frames.reset(None).is_none());
        assert_eq!(drawn(&mut frames), None);
        assert!(frames.reset(Some(model("b"))).is_some());
        assert!(!frames.offer(model("b")));
        assert!(frames.offer(model("a")));
        assert_eq!(drawn(&mut frames).as_deref(), Some("a"));
    }
    #[test]
    fn freeze_card_derives_tones_labels_and_nonzero_stages() {
        let mut v = freeze::View {
            total: freeze::Status {
                frozen: false,
                draining: 0,
                receiving: 0,
                waiting: 2,
                headers: 0,
                streaming: 1,
                finishing: 0,
                queued: 3,
            },
            partial: false,
            clients: vec![],
        };
        let unfrozen = derive_freeze_card(Some(&v), None, false);
        assert_eq!(unfrozen.tone, "green");
        assert_eq!(unfrozen.label, "未冻结");
        assert_eq!(unfrozen.button_label, "全局冻结");
        assert_eq!(
            unfrozen
                .stages
                .iter()
                .map(|s| (s.name.as_str(), s.count))
                .collect::<Vec<_>>(),
            vec![("等待发送", 2), ("传输中", 1), ("暂存", 3)]
        );

        v.total.frozen = true;
        v.total.draining = 1;
        let draining = derive_freeze_card(Some(&v), None, false);
        assert_eq!(draining.tone, "yellow");
        assert_eq!(draining.label, "等待收尾");
        assert!(draining.disabled);

        v.total.draining = 0;
        let ready = derive_freeze_card(Some(&v), None, false);
        assert_eq!(ready.tone, "ice");
        assert_eq!(ready.label, "可休眠");
        assert_eq!(ready.button_label, "解冻");

        let fault = derive_freeze_card(Some(&v), Some("状态读取失败"), false);
        assert_eq!(fault.tone, "red");
        assert_eq!(fault.label, "状态异常");
        assert_eq!(fault.button_label, "重试");
    }

    #[test]
    fn provider_status_handoff_and_long_waits_match_frontend_semantics() {
        let dir = tempfile::tempdir().unwrap();
        let gw = gateway::Gateway::new(dir.path().to_path_buf()).unwrap();
        let mut view = gw.try_view().unwrap();
        let mut p = sample_provider("p1", "Primary");
        p.queued = true;
        p.health.cause = Some(Cause {
            event_id: "00000000-0000-4000-8000-000000000001".into(),
            code: "STREAM_TIMEOUT".into(),
            upstream_reason: None,
            error_basis: None,
            reason: Reason::UpstreamService,
            status: Some(502),
            ws_close_code: None,
        });
        view.providers = vec![p];
        view.transient_retries = vec![CapacityRetry {
            provider_id: "p1".into(),
            retry_in: 5,
            existing_owner: false,
        }];
        view.handoff_waiting = vec![HandoffWaiting {
            provider_id: "p1".into(),
            state: "awaiting_compaction".into(),
        }];
        view.pending_requests = vec![
            PendingRequest {
                request_id: "r-short".into(),
                provider_id: Some("p1".into()),
                model: Some("claude-sonnet-4-5".into()),
                started_at: 1_700_000_000,
                elapsed_seconds: 61,
                attempt_seconds: 15,
                remaining_seconds: None,
                phase: "buffering".into(),
                received_bytes: Some(735_846),
                bytes_per_second: Some(1_638),
                silent_seconds: Some(4),
            },
            PendingRequest {
                request_id: "r-frozen".into(),
                provider_id: Some("p1".into()),
                model: None,
                started_at: 1_700_000_000,
                elapsed_seconds: 59,
                attempt_seconds: 59,
                remaining_seconds: Some(120),
                phase: "frozen".into(),
                received_bytes: None,
                bytes_per_second: None,
                silent_seconds: None,
            },
            PendingRequest {
                request_id: "r-silent".into(),
                provider_id: Some("p1".into()),
                model: None,
                started_at: 1_700_000_000,
                elapsed_seconds: 90,
                attempt_seconds: 90,
                remaining_seconds: None,
                phase: "buffering".into(),
                received_bytes: Some(512),
                bytes_per_second: Some(0),
                silent_seconds: Some(45),
            },
            PendingRequest {
                request_id: "r-retry".into(),
                provider_id: Some("p1".into()),
                model: None,
                started_at: 1_700_000_000,
                elapsed_seconds: 93,
                attempt_seconds: 23,
                remaining_seconds: Some(27),
                phase: "retry".into(),
                received_bytes: None,
                bytes_per_second: None,
                silent_seconds: None,
            },
        ];

        let card = derive_gateway_card(&view, &HashMap::new(), 1_700_000_100, &HashSet::new());
        assert_eq!(
            card.providers[0].handoff_status.as_deref(),
            Some("待压缩后接管")
        );
        assert_eq!(
            card.providers[0].runtime_alert.as_deref(),
            Some("流超时 · 原线路重试5秒")
        );
        assert_eq!(
            card.providers[0].fault_event_id.as_deref(),
            Some("00000000-0000-4000-8000-000000000001")
        );
        assert_eq!(card.providers[0].priority.as_deref(), Some("P1"));

        // A wait is listed from 60s on: r-short at 61s with buffering ->
        // "缓冲响应"; r-frozen at 59s is not yet.
        // The text counts the attempt in progress and the whole request.
        let waits = &card.long_waits;
        assert_eq!(
            waits
                .iter()
                .map(|w| w.request_id.as_str())
                .collect::<Vec<_>>(),
            ["r-short", "r-silent", "r-retry"]
        );
        assert_eq!(waits[0].phase_text, "缓冲响应");
        assert_eq!(waits[0].timing_text, "本次 15 秒 · 总计 61 秒");
        assert_eq!(waits[2].timing_text, "本次 23 秒 · 总计 93 秒 · 剩余 27 秒");

        // A transfer adds what it has received and its rate, or its silence
        // from five seconds on; a request that is not receiving adds nothing.
        assert_eq!(waits[0].received_text.as_deref(), Some("已收 718.6 KB"));
        assert_eq!(waits[0].rate_text.as_deref(), Some("1.6 KB/s"));
        assert_eq!(waits[1].received_text.as_deref(), Some("已收 512 B"));
        assert_eq!(waits[1].rate_text.as_deref(), Some("静默 45 秒"));
        assert_eq!(waits[2].received_text, None);
        assert_eq!(waits[2].rate_text, None);
        assert_eq!(format_bytes(5 * 1024 * 1024), "5.0 MB");
        assert_eq!(format_bytes(3 * 1024 * 1024 * 1024), "3.0 GB");

        // Model-scoped open circuit surfaces stripped gpt-* model label.
        let mut p2 = sample_provider("p2", "Scoped");
        let mut mh = sample_health();
        mh.state = CircuitState::Open;
        mh.available = false;
        mh.retry_in = 12;
        p2.model_health = vec![ModelHealth {
            model: "gpt-5.4-codex".into(),
            health: mh,
        }];
        assert_eq!(provider_status(&p2), "codex · 熔断 · 等待12秒");
    }

    #[test]
    fn quota_card_formats_abbreviations_filters_wallet_placeholders_and_dedups_sub2api() {
        assert!(is_wallet_placeholder_name(Some("钱包余额")));
        assert!(is_wallet_placeholder_name(Some("Wallet Balance")));
        assert!(!is_wallet_placeholder_name(Some("Pro Team")));

        let amount = |remaining: f64, unit: &str| {
            capsule_amount(&Plan {
                remaining: Some(remaining),
                unit: unit.into(),
                ..Plan::default()
            })
        };
        // Two decimals below one; cut off, never rounded up, and not by
        // float error either; no trailing space without a unit.
        assert_eq!(amount(0.917, "USD"), "0.91 USD");
        assert_eq!(amount(1.999, "USD"), "1 USD");
        assert_eq!(amount(0.29, "USD"), "0.29 USD");
        assert_eq!(amount(87_495.917, ""), "87,495");

        let plan = Plan {
            name: "Pro Team".into(),
            remaining: Some(87_495.917),
            used: Some(12_500.0),
            total: Some(100_000.0),
            unit: "USD".into(),
            unlimited: false,
            reset_at: None,
        };
        let q = QuotaView {
            provider_id: "p1".into(),
            version: "v1".into(),
            state: "ok".into(),
            source: Some("sub2api".into()),
            checked_at: Some(1000),
            success_at: Some(1000),
            retry_at: Some(1050),
            next_refresh_at: Some(1060),
            stale: false,
            error: None,
            key_status: None,
            plans: vec![plan.clone()],
            subscriptions: vec![Subscription {
                name: Some("Pro Team".into()),
                status: Some("active".into()),
                expires_at: None,
                active: Some(true),
                plans: vec![plan],
            }],
            expires_at: None,
            expires_at_unix: None,
            today: Some(Usage {
                requests: Some(1200.0),
                tokens: Some(87_500.0),
                cost: Some(3.25),
            }),
            total_usage: None,
        };
        let card = derive_quota_card(Some(&q), 1020);
        assert_eq!(card.tone, "good");
        assert_eq!(card.subscription_label.as_deref(), Some("Pro Team"));
        assert_eq!(card.compact_value, "87,495 USD");
        assert_eq!(card.headline, "剩余 87,495.917 USD");
        assert!(
            card.refresh_disabled,
            "retryAt > now disables manual refresh"
        );
        assert!(
            card.detail.standalone_plans.is_empty(),
            "Sub2API repeated single-subscription summary must be deduplicated"
        );
        assert_eq!(card.detail.usage_rows.len(), 1);
        assert_eq!(card.detail.usage_rows[0].tokens, "87.5K");
        // Each interface a quota is read from is named as the window names it.
        assert_eq!(card.detail.source_label.as_deref(), Some("Sub2API"));
        for (source, label) in [("newapi", "New API"), ("deepseek", "DeepSeek")] {
            let mut read = q.clone();
            read.source = Some(source.into());
            let card = derive_quota_card(Some(&read), 1020);
            assert_eq!(card.detail.source_label.as_deref(), Some(label));
        }

        // Cycle reset and updated timestamps include seconds (with cross-year prefix when needed),
        // while subscription and key expiries stay date-only.
        let now_dt = chrono::Local
            .with_ymd_and_hms(2026, 11, 29, 14, 5, 9)
            .unwrap();
        let refresh_dt = chrono::Local
            .with_ymd_and_hms(2026, 11, 29, 14, 5, 7)
            .unwrap();
        let reset_same = chrono::Local
            .with_ymd_and_hms(2026, 11, 29, 19, 15, 37)
            .unwrap();
        let reset_next = chrono::Local
            .with_ymd_and_hms(2027, 1, 1, 8, 30, 5)
            .unwrap();
        let mut q2 = q.clone();
        q2.success_at = Some(refresh_dt.timestamp() as u64);
        q2.expires_at = Some(reset_next.to_rfc3339());
        q2.subscriptions[0].expires_at = Some(reset_next.to_rfc3339());
        q2.subscriptions[0].plans = vec![
            Plan {
                name: "5H".into(),
                remaining: Some(5.0),
                used: Some(5.0),
                total: Some(10.0),
                unit: "USD".into(),
                unlimited: false,
                reset_at: Some(reset_same.to_rfc3339()),
            },
            Plan {
                name: "跨年".into(),
                remaining: Some(5.0),
                used: Some(5.0),
                total: Some(10.0),
                unit: "USD".into(),
                unlimited: false,
                reset_at: Some(reset_next.to_rfc3339()),
            },
        ];
        let card2 = derive_quota_card(Some(&q2), now_dt.timestamp() as u64);
        assert_eq!(card2.detail.updated_time.as_deref(), Some("14:05:07"));
        assert_eq!(
            card2.detail.subscriptions[0].plans[0].reset_text.as_deref(),
            Some("重置 11/29 19:15:37")
        );
        assert_eq!(
            card2.detail.subscriptions[0].plans[1].reset_text.as_deref(),
            Some("重置 2027/01/01 08:30:05")
        );
        assert_eq!(
            card2.detail.subscriptions[0].expires_text.as_deref(),
            Some("到期 2027/01/01")
        );
        assert_eq!(
            card2.detail.expiry_text.as_deref(),
            Some("Key 到期 2027/01/01")
        );
    }

    #[test]
    fn quota_tone_tiers_and_gateway_power_switch_follow_their_thresholds() {
        let quota = |remaining: f64, total: f64| QuotaView {
            provider_id: "p1".into(),
            version: "v1".into(),
            state: "ok".into(),
            source: None,
            checked_at: Some(1000),
            success_at: Some(1000),
            retry_at: None,
            next_refresh_at: None,
            stale: false,
            error: None,
            key_status: None,
            plans: vec![Plan {
                name: "Fixture".into(),
                remaining: Some(remaining),
                used: None,
                total: Some(total),
                unit: "USD".into(),
                unlimited: false,
                reset_at: None,
            }],
            subscriptions: vec![],
            expires_at: None,
            expires_at_unix: None,
            today: None,
            total_usage: None,
        };
        for (remaining, tone) in [
            (60.0, "good"),
            (59.0, "normal"),
            (26.0, "normal"),
            (25.0, "warn"),
            (9.0, "warn"),
            (8.0, "critical"),
            (0.0, "critical"),
        ] {
            assert_eq!(
                quota_tone(Some(&quota(remaining, 100.0)), 1000),
                tone,
                "{remaining}"
            );
        }
        // An expired subscription is critical whatever is left.
        let mut expired = quota(90.0, 100.0);
        expired.expires_at_unix = Some(1000);
        assert_eq!(quota_tone(Some(&expired), 999), "good");
        assert_eq!(quota_tone(Some(&expired), 1000), "critical");
        let mut failed = quota(90.0, 100.0);
        failed.state = "error".into();
        assert_eq!(quota_tone(Some(&failed), 1000), "good");
        failed.plans.clear();
        assert_eq!(quota_tone(Some(&failed), 1000), "critical");
        assert_eq!(quota_tone(None, 1000), "neutral");

        // A gateway with no provider still has its switch labelled either way.
        let dir = tempfile::tempdir().unwrap();
        let gw = gateway::Gateway::new(dir.path().to_path_buf()).unwrap();
        let mut view = gw.try_view().unwrap();
        let card = |view: &gateway::View| {
            derive_gateway_card(view, &HashMap::new(), 1000, &HashSet::new())
        };
        view.running = false;
        view.recovery_pending = false;
        view.providers.clear();
        assert_eq!(card(&view).power_label, "启用网关");
        view.running = true;
        let running = card(&view);
        assert_eq!(
            (running.status_label.as_str(), running.power_label.as_str()),
            ("运行中", "停用网关")
        );
        // Run for pi alone, the gateway has taken nothing over: turning it on
        // takes the client over.
        view.running = false;
        view.pi_only = true;
        let pi_only = card(&view);
        assert!(!pi_only.running);
        assert_eq!(
            (pi_only.status_label.as_str(), pi_only.power_label.as_str()),
            ("仅 pi 运行", "启用网关")
        );
    }

    /// The Swift panel decodes exactly what Rust serializes: every model
    /// struct has the same property names on both sides.
    #[test]
    fn swift_models_declare_the_same_properties_as_the_rust_view_model() {
        fn fields(source: &str, open: &str, keyword: &[&str]) -> Vec<String> {
            let start = source
                .find(open)
                .unwrap_or_else(|| panic!("missing {open}"));
            let body = &source[start..];
            let body = &body[..body.find("\n}").expect("struct end")];
            body.lines()
                .skip(1)
                .filter_map(|line| {
                    let line = line.strip_prefix("    ")?;
                    let rest = keyword.iter().find_map(|k| line.strip_prefix(k))?;
                    let (name, kind) = rest.split_once(':')?;
                    // A Swift computed property opens a block; it is not decoded.
                    (!kind.contains('{') && name.chars().all(|c| c.is_alphanumeric() || c == '_'))
                        .then(|| name.to_owned())
                })
                .collect()
        }
        let camel = |name: &str| {
            let mut out = String::new();
            let mut upper = false;
            for c in name.chars() {
                if c == '_' {
                    upper = true;
                } else if std::mem::take(&mut upper) {
                    out.extend(c.to_uppercase());
                } else {
                    out.push(c);
                }
            }
            out
        };
        // The cards are in the model, what the panel adds around them is here.
        let rust = concat!(
            include_str!("quick_model.rs"),
            include_str!("quick_macos.rs")
        );
        let swift = include_str!("../native/quick_panel.swift");
        let names = [
            "FreezeStageModel",
            "FreezeCardModel",
            "ClientTabModel",
            "InstanceTabModel",
            "LongWaitModel",
            "QuotaPlanRowModel",
            "QuotaSubscriptionDetailModel",
            "QuotaUsageRowModel",
            "QuotaDetailModel",
            "QuotaCardModel",
            "ProviderCardModel",
            "GatewayCardModel",
            "ControlsCardModel",
            "SpeedDialModel",
            "SpeedMarkModel",
            "SpeedCardModel",
            "QuickPanelViewModel",
        ];
        for name in names {
            let mut ours: Vec<_> = fields(rust, &format!("pub struct {name} {{"), &["pub "])
                .iter()
                .map(|f| camel(f))
                .collect();
            let mut theirs = fields(swift, &format!("struct {name}: "), &["let ", "var "]);
            assert!(!ours.is_empty(), "{name}");
            ours.sort();
            theirs.sort();
            assert_eq!(ours, theirs, "{name}");
        }
        // Every Codable model in the Swift file is covered above.
        let declared = swift
            .lines()
            .filter(|l| l.starts_with("struct ") && l.contains("Codable"))
            .count();
        assert_eq!(declared, names.len());
    }

    #[test]
    fn the_instance_row_appears_with_a_server_and_says_when_it_is_not_connected() {
        let state = |active: &str, status, error: Option<&str>| InstanceState {
            revision: "r".into(),
            active: active.into(),
            machines: vec![instances::Machine {
                id: "m1".into(),
                name: "fixture".into(),
                kind: Default::default(),
                ssh_host: "example.invalid".into(),
                fallback_host: None,
                use_sudo: true,
            }],
            connection: instances::Connection {
                status,
                version: None,
                error: error.map(str::to_owned),
                unsupported: Vec::new(),
            },
        };
        assert_eq!(instance_row(None), (Vec::new(), None, false));
        let alone = InstanceState {
            machines: Vec::new(),
            ..state(instances::LOCAL, instances::Status::Local, None)
        };
        assert_eq!(instance_row(Some(&alone)), (Vec::new(), None, false));

        let (tabs, status, retry) = instance_row(Some(&state(
            "m1",
            instances::Status::Offline,
            Some("fixture failure"),
        )));
        let shown: Vec<_> = tabs
            .iter()
            .map(|tab| (tab.id.as_str(), tab.label.as_str(), tab.selected))
            .collect();
        assert_eq!(
            shown,
            [(instances::LOCAL, "本机", false), ("m1", "fixture", true)]
        );
        assert_eq!(status.as_deref(), Some("离线：fixture failure"));
        assert!(retry);

        let connecting = state("m1", instances::Status::Connecting, None);
        assert_eq!(
            instance_row(Some(&connecting)).1.as_deref(),
            Some("连接中…")
        );
        let connected = state("m1", instances::Status::Connected, None);
        assert_eq!(instance_row(Some(&connected)).1, None);

        // This machine tells how fast it spends, and so does a server that
        // is connected and answers the command.
        assert!(speed_supported(None));
        assert!(speed_supported(Some(&alone)));
        assert!(speed_supported(Some(&connected)));
        assert!(!speed_supported(Some(&connecting)));
        let older = InstanceState {
            connection: instances::Connection {
                unsupported: vec!["get_usage_speed".into()],
                ..connected.connection.clone()
            },
            ..connected.clone()
        };
        assert!(!speed_supported(Some(&older)));
    }

    /// An instance as the panel is told it: `active`, connected or not, and
    /// the commands it does not answer.
    fn instance(active: &str, status: instances::Status, unsupported: &[&str]) -> InstanceState {
        InstanceState {
            revision: "r".into(),
            active: active.into(),
            machines: vec![instances::Machine {
                id: "m1".into(),
                name: "fixture".into(),
                kind: Default::default(),
                ssh_host: "example.invalid".into(),
                fallback_host: None,
                use_sudo: true,
            }],
            connection: instances::Connection {
                status,
                version: None,
                error: None,
                unsupported: unsupported.iter().map(|name| (*name).to_owned()).collect(),
            },
        }
    }

    #[test]
    fn pi_is_the_sixth_tab_and_a_server_from_before_it_shows_none_of_it() {
        use ClientId::{Agy, Claude, Codex, Dsh, Grok, Pi};
        let prefs = quick::Preferences::default();
        let local = instance(instances::LOCAL, instances::Status::Local, &[]);
        let older = instance(
            "m1",
            instances::Status::Connected,
            &[instances::PI_COMMAND, "get_pi_usage_quota"],
        );
        let newer = instance("m1", instances::Status::Connected, &["get_usage_speed"]);
        let connecting = instance("m1", instances::Status::Connecting, &[]);

        let every = [Codex, Claude, Agy, Grok, Dsh, Pi];
        assert_eq!(shown_clients(&prefs, None), every);
        assert_eq!(shown_clients(&prefs, Some(&local)), every);
        assert_eq!(
            every.map(quick_client_label),
            ["Codex", "Claude", "agy", "Grok", "DSH", "pi"]
        );
        assert!(instance_knows_pi(Some(&newer)));
        assert_eq!(shown_clients(&prefs, Some(&newer)), every);
        // Until a server says what it answers it is taken to know pi.
        assert_eq!(shown_clients(&prefs, Some(&connecting)), every);
        assert!(!instance_knows_pi(Some(&older)));
        assert_eq!(
            shown_clients(&prefs, Some(&older)),
            [Codex, Claude, Agy, Grok, Dsh]
        );

        // pi chosen here falls to a platform the older server has, and stays
        // the choice for an instance that shows it.
        let mut prefs = quick::Preferences {
            selected_client: Some(Pi),
            ..Default::default()
        };
        assert_eq!(shown_client(&prefs, &shown_clients(&prefs, None)), Some(Pi));
        assert_eq!(
            shown_client(&prefs, &shown_clients(&prefs, Some(&older))),
            Some(Codex)
        );
        assert_eq!(
            shown_client(&prefs, &shown_clients(&prefs, Some(&newer))),
            Some(Pi)
        );
        // It goes by what that server hides as well.
        prefs
            .hidden_clients_by_instance
            .insert("m1".into(), vec![Codex, Claude]);
        assert_eq!(
            shown_client(&prefs, &shown_clients(&prefs, Some(&older))),
            Some(Agy)
        );
        prefs
            .hidden_clients_by_instance
            .insert("m1".into(), vec![Codex, Claude, Agy, Grok, Dsh]);
        assert!(shown_clients(&prefs, Some(&older)).is_empty());
        assert_eq!(shown_client(&prefs, &[]), None);
        assert_eq!(
            shown_client(&prefs, &shown_clients(&prefs, Some(&newer))),
            Some(Pi)
        );
    }

    #[test]
    fn pi_has_a_dial_of_its_own_where_it_is_shown() {
        let mut speed = Speed::idle(0);
        speed.total = Rate {
            cost_per_hour: "3.5".into(),
            level: 0.4,
            unpriced: false,
        };
        speed
            .clients
            .iter_mut()
            .find(|named| named.id == "pi")
            .unwrap()
            .rate = Rate {
            cost_per_hour: "3.5".into(),
            level: 0.4,
            unpriced: false,
        };
        let prefs = quick::Preferences::default();
        let card = derive_speed_card(&speed, &shown_clients(&prefs, None));
        let pi = card.clients.last().unwrap();
        assert_eq!(
            (pi.id.as_str(), pi.label.as_str(), pi.reading.as_str()),
            ("pi", "pi", "$3.50")
        );
        assert_eq!((pi.exact.as_str(), pi.level), ("$3.5/h", 0.4));
        assert!(card.clients[..5].iter().all(|dial| dial.level == 0.0));

        let older = instance("m1", instances::Status::Connected, &[instances::PI_COMMAND]);
        let card = derive_speed_card(&speed, &shown_clients(&prefs, Some(&older)));
        assert_eq!(card.clients.len(), 5);
        assert!(card.clients.iter().all(|dial| dial.id != "pi"));
        // What pi spends is still part of the total.
        assert_eq!(card.total.exact, "$3.5/h");
    }

    #[test]
    fn turning_pis_gateway_on_or_choosing_its_provider_asks_for_no_reopening() {
        assert_eq!(
            power_notice(ClientId::Pi, true),
            "已接入，在 pi 的 /model 选择 vela 模型"
        );
        assert_eq!(power_notice(ClientId::Pi, false), "已停用");
        assert_eq!(
            power_notice(ClientId::Agy, false),
            "已停用，新运行的 agy 恢复直连"
        );
        assert_eq!(
            power_notice(ClientId::Claude, true),
            "配置已切换，请重新打开 Claude Code"
        );
        assert_eq!(
            select_notice(ClientId::Pi, false, false),
            "已选择供应商，启用网关后生效"
        );
        assert_eq!(
            select_notice(ClientId::Pi, true, false),
            "供应商已切换，新请求已生效"
        );
        assert_eq!(
            select_notice(ClientId::Dsh, false, false),
            "已选择供应商，可在接入面板启用路由"
        );
        assert_eq!(
            select_notice(ClientId::Codex, false, false),
            "配置已切换，请重新打开 Codex"
        );
        // A provider goes into Claude Code's settings as it is chosen, unless
        // Claude Code is left signed in to Anthropic.
        assert_eq!(
            select_notice(ClientId::Claude, false, false),
            "配置已切换，请重新打开 Claude Code"
        );
        assert_eq!(
            select_notice(ClientId::Claude, false, true),
            "已选择供应商，启用网关后生效"
        );
        assert_eq!(
            select_notice(ClientId::Claude, true, true),
            "供应商已切换，新请求已生效"
        );
    }

    #[test]
    fn every_platform_of_the_panel_has_a_colour_of_its_own_in_swift() {
        let swift = include_str!("../native/quick_panel.swift");
        for client in ALL_CLIENTS.iter().filter(|id| **id != ClientId::Codex) {
            let id = serde_json::to_value(client).unwrap();
            let case = format!("case {id}: return accent");
            // Once for the colour and once for its soft fill.
            assert_eq!(swift.matches(&case).count(), 2, "{case}");
        }
        // As `--accent-fuchsia` and its soft fill are in src/styles/tokens.css.
        assert!(swift.contains(
            "var accentFuchsia: Color { isDark ? Self.hex(0xE879F9) : Self.hex(0xC026D3) }"
        ));
        assert!(swift.contains(
            "var accentFuchsiaSoft: Color { isDark ? Self.rgba(232, 121, 249, 0.14) : Self.rgba(192, 38, 211, 0.10) }"
        ));
        assert!(swift.contains("case \"pi\": return accentFuchsia\n"));
    }

    #[test]
    fn the_speed_card_reads_every_shown_client_and_all_of_them_together() {
        let rate = |per_hour: &str, level: f64, unpriced: bool| Rate {
            cost_per_hour: per_hour.into(),
            level,
            unpriced,
        };
        let mut speed = Speed::idle(0);
        speed.total = rate("123.4567", 0.93, false);
        for (id, read) in [
            ("codex", rate("0.4249", 0.15, false)),
            ("claude", rate("12.3449", 0.59, false)),
            ("antigravity", rate("110.5", 0.91, false)),
            ("grok", rate("0", 0.0, true)),
        ] {
            speed
                .clients
                .iter_mut()
                .find(|named| named.id == id)
                .unwrap()
                .rate = read;
        }
        // DSH is hidden: it has no dial, and is still part of the total.
        let card = derive_speed_card(
            &speed,
            &[
                ClientId::Codex,
                ClientId::Claude,
                ClientId::Agy,
                ClientId::Grok,
            ],
        );
        let dial = |id: &str, label: &str, reading: &str, unit: &str, exact: &str, level: f64| {
            SpeedDialModel {
                id: id.into(),
                label: label.into(),
                reading: reading.into(),
                unit: unit.into(),
                exact: exact.into(),
                level,
            }
        };
        assert_eq!(
            card.total,
            dial("", "总速率", "$123", "/h", "$123.4567/h", 0.93)
        );
        assert_eq!(
            card.clients,
            [
                dial("codex", "Codex", "$0.42", "/h", "$0.4249/h", 0.15),
                dial("claude", "Claude", "$12.3", "/h", "$12.3449/h", 0.59),
                dial("agy", "agy", "$111", "/h", "$110.5/h", 0.91),
                dial("grok", "Grok", "未定价", "", "未定价", 0.0),
            ]
        );
        assert_eq!(
            card.marks
                .iter()
                .map(|mark| (mark.label.as_str(), mark.level))
                .collect::<Vec<_>>(),
            speed
                .dial
                .iter()
                .map(|mark| (mark.label.as_str(), mark.level))
                .collect::<Vec<_>>()
        );
        assert_eq!(card.marks.len(), 4);

        // Before anything was read every dial rests.
        let resting = derive_speed_card(&Speed::idle(0), ALL_CLIENTS);
        assert_eq!(
            resting.total,
            dial("", "总速率", "$0.00", "/h", "$0/h", 0.0)
        );
        assert_eq!(
            resting
                .clients
                .iter()
                .map(|dial| (dial.label.as_str(), dial.reading.as_str(), dial.level))
                .collect::<Vec<_>>(),
            [
                ("Codex", "$0.00", 0.0),
                ("Claude", "$0.00", 0.0),
                ("agy", "$0.00", 0.0),
                ("Grok", "$0.00", 0.0),
                ("DSH", "$0.00", 0.0),
                ("pi", "$0.00", 0.0),
            ]
        );
    }

    #[test]
    fn a_servers_cards_are_shown_with_what_only_this_panel_knows() {
        let snapshot = json!({
            "freeze": { "frozen": false, "disabled": false },
            "gateway": {
                "revision": "r1",
                "longWaits": [
                    { "requestId": "a", "startedAt": 0, "startedAtText": "server", "cancelling": false },
                    { "requestId": "b", "startedAt": 0, "startedAtText": "server", "cancelling": false },
                ],
            },
        });
        let cancelling = HashSet::from(["b".to_owned()]);
        let (freeze, gateway) = server_cards(&snapshot, &cancelling, true);
        assert_eq!(freeze["disabled"], true);
        let waits = &gateway.expect("gateway")["longWaits"];
        // The start is told in this machine's time, not the server's.
        let here = Local.timestamp_opt(0, 0).single().expect("epoch");
        assert_eq!(
            waits[0]["startedAtText"],
            here.format("%H:%M:%S").to_string()
        );
        assert_eq!(waits[0]["cancelling"], false);
        assert_eq!(waits[1]["cancelling"], true);

        let (freeze, gateway) = server_cards(
            &json!({ "freeze": {}, "gateway": null }),
            &cancelling,
            false,
        );
        assert!(freeze.get("disabled").is_none());
        assert!(gateway.is_none());
    }

    #[test]
    fn validators_and_notice_ttl_enforce_exact_boundaries() {
        assert_eq!(validate_limit_input("0").unwrap(), 0);
        assert_eq!(validate_limit_input("100000").unwrap(), 100_000);
        assert!(validate_limit_input("100001").is_err());
        assert!(validate_limit_input("-1").is_err());
        assert!(validate_limit_input("12.5").is_err());

        assert_eq!(next_wait_tick_delay(false, [900, 1000], 1000), None);
        assert_eq!(
            next_wait_tick_delay(false, [900, 1042, 1015], 1000),
            Some(Duration::from_secs(15))
        );
        assert_eq!(
            next_wait_tick_delay(true, [1042], 1000),
            Some(Duration::from_secs(1))
        );

        let t0 = Instant::now();
        let notice = Some(("已重置熔断", t0 + NOTICE_TTL));
        assert_eq!(
            active_notice_at(notice, t0 + Duration::from_millis(6499)).as_deref(),
            Some("已重置熔断")
        );
        assert!(active_notice_at(notice, t0 + NOTICE_TTL).is_none());
        assert!(active_notice_at(None, t0).is_none());
    }

    #[test]
    fn quota_scheduler_respects_unsupported_86400_floor_next_refresh_and_retry_at() {
        let mut p_due = sample_provider("due", "Due");
        p_due.quota_version = "v1".into();
        let mut p_unsup = sample_provider("unsup", "Unsupported");
        p_unsup.quota_version = "v1".into();
        let mut p_retry = sample_provider("retry", "Retry");
        p_retry.quota_version = "v1".into();

        let mut cached = HashMap::new();
        cached.insert(
            "unsup".into(),
            QuotaView {
                state: "unsupported".into(),
                checked_at: Some(1_000),
                ..empty_quota("unsup", "v1")
            },
        );
        cached.insert(
            "retry".into(),
            QuotaView {
                state: "error".into(),
                checked_at: Some(1_000),
                next_refresh_at: Some(1_060),
                retry_at: Some(1_200),
                ..empty_quota("retry", "v1")
            },
        );

        let providers = vec![p_due.clone(), p_unsup, p_retry];
        let (due, next_at) = next_quota_schedule_step(
            &providers,
            &cached,
            &HashSet::new(),
            &HashMap::new(),
            60,
            1_100,
        );
        assert_eq!(due, vec![("due".to_owned(), "v1".to_owned())]);
        // retry_at=1200 is earlier than unsupported's 1000 + 86400 = 87400
        assert_eq!(next_at, 1_200);

        // In-flight provider is not re-dispatched while its same-version query is running,
        // whereas editing the provider to v2 dispatches v2 immediately without waiting for v1.
        let in_flight = HashSet::from([("due".to_owned(), "v1".to_owned())]);
        let (due_inflight, next_inflight) =
            next_quota_schedule_step(&providers, &cached, &in_flight, &HashMap::new(), 60, 1_100);
        assert!(due_inflight.is_empty());
        assert_eq!(next_inflight, 1_200);

        let mut p_due_v2 = p_due.clone();
        p_due_v2.quota_version = "v2".into();
        let (due_v2, _) = next_quota_schedule_step(
            &[p_due_v2.clone()],
            &cached,
            &in_flight,
            &HashMap::from([(("due".to_owned(), "v1".to_owned()), 1_500_u64)]),
            60,
            1_100,
        );
        assert_eq!(
            due_v2,
            vec![("due".to_owned(), "v2".to_owned())],
            "new quota_version must not be blocked by stale v1 flight or v1 backoff"
        );
        assert!(!should_accept_quota_push(
            Some(&[p_due_v2.clone()]),
            None,
            &empty_quota("due", "v1"),
        ));
        assert!(should_accept_quota_push(
            Some(&[p_due_v2]),
            Some(&empty_quota("due", "v1")),
            &empty_quota("due", "v2"),
        ));
        assert!(!should_accept_quota_push(
            None,
            Some(&empty_quota("due", "v2")),
            &empty_quota("due", "v1"),
        ));

        // Failed query synthesizes error view with next_refresh_at so scheduler never spins at 0ms.
        let mut prior_ok = empty_quota("due", "v1");
        prior_ok.state = "ok".into();
        prior_ok.success_at = Some(950);
        let err_view =
            synthesize_quota_error_view(&p_due, Some(&prior_ok), "上游连接超时".into(), 60, 1_100);
        assert_eq!(err_view.state, "error");
        assert!(err_view.stale);
        assert_eq!(err_view.error.as_deref(), Some("上游连接超时"));
        assert_eq!(err_view.next_refresh_at, Some(1_160));
        cached.insert("due".into(), err_view);
        let (due_after_err, next_after_err) = next_quota_schedule_step(
            &providers,
            &cached,
            &HashSet::new(),
            &HashMap::new(),
            60,
            1_100,
        );
        assert!(
            due_after_err.is_empty(),
            "error view must back off until next_refresh_at"
        );
        assert_eq!(next_after_err, 1_160);

        // Transient STALE / BUSY backoff floor also suppresses immediate re-query when cached is empty.
        cached.remove("due");
        let backoff = HashMap::from([(("due".to_owned(), "v1".to_owned()), 1_105_u64)]);
        let (due_backoff, next_backoff) =
            next_quota_schedule_step(&providers, &cached, &HashSet::new(), &backoff, 60, 1_100);
        assert!(due_backoff.is_empty());
        assert_eq!(next_backoff, 1_105);

        cached.insert(
            "due".into(),
            QuotaView {
                state: "ok".into(),
                checked_at: Some(1_200),
                next_refresh_at: Some(90_000),
                ..empty_quota("due", "v1")
            },
        );
        let (due2, next_at2) = next_quota_schedule_step(
            &providers,
            &cached,
            &HashSet::new(),
            &HashMap::new(),
            60,
            1_200,
        );
        assert_eq!(due2, vec![("retry".to_owned(), "v1".to_owned())]);
        // unsupported checked_at=1000 + max(60, 86400) = 87_400
        assert_eq!(next_at2, 87_400);
    }

    #[test]
    fn the_quota_scheduler_passes_over_a_provider_whose_quota_is_off() {
        let mut asked = sample_provider("asked", "Asked");
        asked.quota_version = "v1".into();
        let mut off = sample_provider("off", "Off");
        off.quota_version = "v1".into();
        off.quota_off = true;
        // What was read of it before does not say when it is next looked at.
        let cached = HashMap::from([(
            "off".to_owned(),
            QuotaView {
                checked_at: Some(1_000),
                next_refresh_at: Some(1_110),
                ..empty_quota("off", "v1")
            },
        )]);
        let step = |providers: &[ProviderView]| {
            next_quota_schedule_step(
                providers,
                &cached,
                &HashSet::new(),
                &HashMap::new(),
                60,
                1_100,
            )
        };
        // Neither was ever read on its own count; only the one asked is due.
        assert_eq!(
            step(&[off.clone(), asked]),
            (vec![("asked".to_owned(), "v1".to_owned())], 1_160)
        );
        assert_eq!(step(&[off]), (Vec::new(), 1_160));
    }

    #[test]
    fn a_row_tells_a_quota_turned_off_and_a_provider_that_takes_only_what_it_takes_over() {
        let dir = tempfile::tempdir().unwrap();
        let gw = gateway::Gateway::new(dir.path().to_path_buf()).unwrap();
        let mut view = gw.try_view().unwrap();
        let provider = |id: &str, queued: bool, special_only: bool| {
            let mut p = sample_provider(id, id);
            p.queued = queued;
            p.special_only = special_only;
            p
        };
        view.providers = vec![
            provider("first", true, false),
            provider("taker", true, true),
            provider("idle", false, true),
            provider("second", true, false),
        ];
        view.providers[3].quota_off = true;
        let card = derive_gateway_card(&view, &HashMap::new(), 1_000, &HashSet::new());
        let rows: Vec<_> = card
            .providers
            .iter()
            .map(|p| {
                (
                    p.id.as_str(),
                    p.priority.as_deref(),
                    p.special_only,
                    p.quota_off,
                )
            })
            .collect();
        assert_eq!(
            rows,
            [
                ("first", Some("P1"), false, false),
                // Queued for what it takes over alone, it has no place among
                // the priorities, which go on past it.
                ("taker", None, true, false),
                // Out of the queue it takes nothing, and still cannot be the
                // provider chosen: it is marked all the same.
                ("idle", None, true, false),
                ("second", Some("P2"), false, true),
            ]
        );
        // The row's main action reads as the web panel's does.
        let labels = |card: &GatewayCardModel| -> Vec<_> {
            let rows = card.providers.iter();
            rows.map(|p| (p.queue_label.clone(), p.select_label.clone()))
                .collect()
        };
        let row = |queue: &str, select: &str| (queue.to_owned(), select.to_owned());
        assert_eq!(
            labels(&card),
            [
                row("已入队", "选择"),
                row("已入队", "选择"),
                row("未入队", "选择"),
                row("已入队", "选择"),
            ]
        );
        view.mode = "manual".into();
        view.selected = Some("second".into());
        let manual = derive_gateway_card(&view, &HashMap::new(), 1_000, &HashSet::new());
        assert_eq!(labels(&manual)[3], row("已入队", "已选择"));
        // One that takes no ordinary request is handed no thread, so it has
        // neither of the switches that hand one over.
        let policies: Vec<_> = card
            .providers
            .iter()
            .map(|p| p.show_codex_policies && p.show_new_threads)
            .collect();
        assert_eq!(policies, [true, false, false, true]);
    }

    #[test]
    fn reconcile_startup_error_tracks_async_arrival_and_main_consumption() {
        let mut local_error: Option<String> = None;
        let mut from_startup = false;
        let mut seeded: Option<String> = None;

        // 1. Opening quick before anything was found wrong does not lock out a later arrival.
        assert!(!reconcile_startup_error(
            &mut local_error,
            &mut from_startup,
            &mut seeded,
            None
        ));
        assert!(local_error.is_none());
        assert!(!from_startup);
        assert!(seeded.is_none());

        // 2. A failure of the app as a whole arrives and is put up, to go
        // after a while like the failure of an action.
        assert!(reconcile_startup_error(
            &mut local_error,
            &mut from_startup,
            &mut seeded,
            Some("无法关联 vela:// 链接"),
        ));
        assert_eq!(local_error.as_deref(), Some("无法关联 vela:// 链接"));
        assert!(from_startup);
        // Drawn again with the same message, it is not put up a second time.
        assert!(!reconcile_startup_error(
            &mut local_error,
            &mut from_startup,
            &mut seeded,
            Some("无法关联 vela:// 链接"),
        ));

        // 3. Another takes its place, and is put up in turn.
        assert!(reconcile_startup_error(
            &mut local_error,
            &mut from_startup,
            &mut seeded,
            Some("远程控制未能开启"),
        ));
        assert_eq!(local_error.as_deref(), Some("远程控制未能开启"));
        assert!(from_startup);

        // 4. Once it has gone, by its time or by an action in the panel, the
        // same message is not put up again while main has yet to collect it.
        local_error = None;
        from_startup = false;
        assert!(!reconcile_startup_error(
            &mut local_error,
            &mut from_startup,
            &mut seeded,
            Some("远程控制未能开启"),
        ));
        assert!(local_error.is_none());
        assert!(!from_startup);

        // 5. If the message is up and "main" collects it, quick clears it immediately.
        let mut local2: Option<String> = None;
        let mut from_startup2 = false;
        let mut seeded2: Option<String> = None;
        reconcile_startup_error(
            &mut local2,
            &mut from_startup2,
            &mut seeded2,
            Some("远程控制未能开启"),
        );
        assert_eq!(local2.as_deref(), Some("远程控制未能开启"));
        reconcile_startup_error(&mut local2, &mut from_startup2, &mut seeded2, None);
        assert!(local2.is_none());
        assert!(!from_startup2);

        // 6. The failure of an action is preserved when nothing is in the slot.
        let mut runtime_err = Some("切换失败".to_owned());
        let mut runtime_from_startup = false;
        reconcile_startup_error(
            &mut runtime_err,
            &mut runtime_from_startup,
            &mut seeded2,
            None,
        );
        assert_eq!(runtime_err.as_deref(), Some("切换失败"));
    }

    #[test]
    fn a_resume_notice_is_shown_in_its_own_tab_once_and_for_a_while() {
        let start = Instant::now();
        let mut told = HashMap::new();
        let dsh = (None::<String>, ClientId::Dsh);
        let codex = (None::<String>, ClientId::Codex);
        let notice = "DSH 受管路由已被移除，已保留当前文件";

        // The tab of a client that came back has nothing to say.
        assert_eq!(
            resume_notice_at(&mut told, codex.clone(), None, false, start),
            (None, false)
        );
        // DSH's tab says what stopped DSH, from when it is first shown.
        let shown = start + Duration::from_secs(60);
        assert_eq!(
            resume_notice_at(&mut told, dsh.clone(), Some(notice), false, shown),
            (Some(notice.to_owned()), true)
        );
        // Another client's tab never says it, whichever is shown when.
        assert_eq!(
            resume_notice_at(&mut told, codex.clone(), None, false, shown),
            (None, false)
        );
        // It is still up just before its time, without being scheduled again,
        // and gone once the time is up, with nothing for the user to do.
        let almost = shown + ERROR_TTL - Duration::from_millis(1);
        assert_eq!(
            resume_notice_at(&mut told, dsh.clone(), Some(notice), false, almost),
            (Some(notice.to_owned()), false)
        );
        assert_eq!(
            resume_notice_at(
                &mut told,
                dsh.clone(),
                Some(notice),
                false,
                shown + ERROR_TTL
            ),
            (None, false)
        );
        let later = shown + Duration::from_secs(3600);
        assert_eq!(
            resume_notice_at(&mut told, dsh.clone(), Some(notice), false, later),
            (None, false)
        );
        // The same client on a server is another tab, with a time of its own.
        let there = (Some("srv-a".to_owned()), ClientId::Dsh);
        assert_eq!(
            resume_notice_at(&mut told, there, Some(notice), false, later),
            (Some(notice.to_owned()), true)
        );
        // Started or stopped since, the client says nothing; what next stops
        // it is told anew, though it reads the same.
        assert_eq!(
            resume_notice_at(&mut told, dsh.clone(), None, false, later),
            (None, false)
        );
        assert_eq!(
            resume_notice_at(&mut told, dsh, Some(notice), false, later),
            (Some(notice.to_owned()), true)
        );
    }

    #[test]
    fn a_resume_notice_waits_for_the_banner_and_then_has_all_of_its_time() {
        let start = Instant::now();
        let notice = "DSH 受管路由已被移除，已保留当前文件";
        // One drawing of DSH's tab, as the panel puts its banner together.
        let draw = |st: &mut EphemeralState, at: Instant| {
            let taken = st.local_error.is_some();
            let tab = (None::<String>, ClientId::Dsh);
            resume_notice_at(&mut st.resume_notices, tab, Some(notice), taken, at)
        };
        let shown = (Some(notice.to_owned()), false);
        let short = Duration::from_millis(1);

        // Both are there as the panel opens. What Vela found wrong as it
        // started is put up; DSH's notice waits, and its time does not run.
        let mut st = EphemeralState::default();
        assert!(reconcile_startup_error(
            &mut st.local_error,
            &mut st.local_error_from_startup,
            &mut st.seeded_startup_message,
            Some("远程控制未能开启"),
        ));
        let startup = bump_error(&mut st, ErrorSlot::Banner);
        assert_eq!(draw(&mut st, start), (None, false));
        assert_eq!(draw(&mut st, start + ERROR_TTL - short), (None, false));
        assert!(st.resume_notices.is_empty());
        // That one gone after its time, the banner is the notice's, for the
        // whole of its own.
        assert!(clear_error(&mut st, ErrorSlot::Banner, startup));
        let freed = start + ERROR_TTL;
        assert_eq!(draw(&mut st, freed), (Some(notice.to_owned()), true));
        assert_eq!(draw(&mut st, freed + ERROR_TTL - short), shown);
        assert_eq!(draw(&mut st, freed + ERROR_TTL), (None, false));

        // A failure that comes up while the notice is shown cuts that showing
        // short: it is none, and the notice has its time over again.
        let mut st = EphemeralState::default();
        assert_eq!(draw(&mut st, start), (Some(notice.to_owned()), true));
        let failed_at = start + Duration::from_secs(2);
        st.local_error = Some("切换失败".into());
        let failed = bump_error(&mut st, ErrorSlot::Banner);
        assert_eq!(draw(&mut st, failed_at), (None, false));
        assert!(clear_error(&mut st, ErrorSlot::Banner, failed));
        let freed = failed_at + ERROR_TTL;
        assert_eq!(draw(&mut st, freed), (Some(notice.to_owned()), true));
        assert_eq!(draw(&mut st, freed + ERROR_TTL - short), shown);
        let over = freed + ERROR_TTL;
        assert_eq!(draw(&mut st, over), (None, false));
        // One that comes up once the notice has had its time brings nothing
        // back.
        st.local_error = Some("切换失败".into());
        assert_eq!(draw(&mut st, over + short), (None, false));
        st.local_error = None;
        assert_eq!(draw(&mut st, over + ERROR_TTL), (None, false));
    }

    #[test]
    fn speed_dial_formats_post_rounding_thresholds_and_clamps_invalid_rates() {
        let rate = |cost: &str| Rate {
            cost_per_hour: cost.into(),
            level: 0.5,
            unpriced: false,
        };
        let nine = speed_dial("codex", "Codex", &rate("9.996"));
        assert_eq!(format!("{}{}", nine.reading, nine.unit), "$10.0/h");

        let hundred = speed_dial("codex", "Codex", &rate("99.96"));
        assert_eq!(format!("{}{}", hundred.reading, hundred.unit), "$100/h");

        let nan = speed_dial("codex", "Codex", &rate("NaN"));
        assert_eq!(format!("{}{}", nan.reading, nan.unit), "$0.00/h");

        let neg = speed_dial("codex", "Codex", &rate("-1"));
        assert_eq!(format!("{}{}", neg.reading, neg.unit), "$0.00/h");
    }

    #[test]
    fn quick_actions_decode_target_fields_and_reject_mismatched_instance_or_client() {
        assert!(matches_action_target(
            "srv-a",
            Some(ClientId::Codex),
            Some("srv-a"),
            Some(ClientId::Codex),
        ));
        assert!(!matches_action_target(
            "srv-b",
            Some(ClientId::Codex),
            Some("srv-a"),
            Some(ClientId::Codex),
        ));
        assert!(!matches_action_target(
            "srv-a",
            Some(ClientId::Claude),
            Some("srv-a"),
            Some(ClientId::Codex),
        ));
        assert!(!matches_action_target(
            "srv-a",
            None,
            Some("srv-a"),
            Some(ClientId::Codex),
        ));
        assert!(matches_action_target(
            "srv-a",
            Some(ClientId::Codex),
            None,
            None,
        ));

        let decoded: QuickAction = serde_json::from_str(
            r#"{"op":"selectProvider","id":"p1","instanceId":"srv-a","clientId":"claude"}"#,
        )
        .unwrap();
        match decoded {
            QuickAction::SelectProvider {
                id,
                instance_id,
                client_id,
            } => {
                assert_eq!(id, "p1");
                assert_eq!(instance_id.as_deref(), Some("srv-a"));
                assert_eq!(client_id, Some(ClientId::Claude));
            }
            _ => panic!("expected SelectProvider"),
        }

        let freeze: QuickAction =
            serde_json::from_str(r#"{"op":"toggleFreeze","instanceId":"srv-a"}"#).unwrap();
        match freeze {
            QuickAction::ToggleFreeze { instance_id } => {
                assert_eq!(instance_id.as_deref(), Some("srv-a"));
            }
            _ => panic!("expected ToggleFreeze"),
        }
    }

    #[test]
    fn same_id_host_change_clears_remote_snapshot_and_speed() {
        let machine = |ssh_host: &str| instances::Machine {
            id: "srv-a".into(),
            name: "Prod".into(),
            kind: instances::Kind::Linux,
            ssh_host: ssh_host.into(),
            fallback_host: None,
            use_sudo: true,
        };
        let state_a = InstanceState {
            active: "srv-a".into(),
            machines: vec![machine("host-old")],
            connection: instances::Connection {
                status: instances::Status::Connected,
                version: Some("0.53.0".into()),
                unsupported: vec![],
                error: None,
            },
            revision: "rev-1".into(),
        };
        let mut st = EphemeralState::default();
        apply_instances_transition(&mut st, &state_a);
        st.server = Some(Answer {
            instance: "srv-a".into(),
            channel: 1,
            client: ClientId::Codex,
            snapshot: json!({ "freeze": { "frozen": true, "disabled": false } }),
        });
        st.speed = Some(SpeedRead {
            server: Some("srv-a".into()),
            channel: Some(1),
            at: Instant::now(),
            speed: Speed::idle(0),
        });
        st.freeze_error = Some("old error".into());

        // Same ID, edited host -> must immediately clear cached remote snapshot and speed.
        let state_b = InstanceState {
            active: "srv-a".into(),
            machines: vec![machine("host-new")],
            connection: instances::Connection {
                status: instances::Status::Offline,
                version: None,
                unsupported: vec![],
                error: Some("连接设置已修改，请重新连接".into()),
            },
            revision: "rev-2".into(),
        };
        apply_instances_transition(&mut st, &state_b);
        assert!(st.server.is_none());
        assert!(st.speed.is_none());
        assert!(st.freeze_error.is_none());
    }

    #[test]
    fn only_the_newest_failure_of_a_slot_is_cleared_the_startup_message_like_any_other() {
        let mut st = EphemeralState {
            limit_error: Some("first".into()),
            ..Default::default()
        };
        let first = bump_error(&mut st, ErrorSlot::Limit);
        st.limit_error = Some("second".into());
        let second = bump_error(&mut st, ErrorSlot::Limit);
        // The first failure's timer leaves the newer one shown.
        assert!(!clear_error(&mut st, ErrorSlot::Limit, first));
        assert_eq!(st.limit_error.as_deref(), Some("second"));
        assert!(clear_error(&mut st, ErrorSlot::Limit, second));
        assert!(st.limit_error.is_none());

        st.freeze_error = Some("freeze".into());
        let freeze = bump_error(&mut st, ErrorSlot::Freeze);
        assert!(clear_error(&mut st, ErrorSlot::Freeze, freeze));
        assert!(st.freeze_error.is_none());

        // What was found wrong as Vela started goes after its time like any
        // other, and is nothing the user has to dismiss.
        st.local_error = Some("startup".into());
        st.local_error_from_startup = true;
        let startup = bump_error(&mut st, ErrorSlot::Banner);
        assert!(clear_error(&mut st, ErrorSlot::Banner, startup));
        assert!(st.local_error.is_none() && !st.local_error_from_startup);

        // The failure of an action that took its place has a time of its own.
        st.local_error = Some("startup".into());
        st.local_error_from_startup = true;
        let startup = bump_error(&mut st, ErrorSlot::Banner);
        st.local_error = Some("failed".into());
        st.local_error_from_startup = false;
        let failed = bump_error(&mut st, ErrorSlot::Banner);
        assert!(!clear_error(&mut st, ErrorSlot::Banner, startup));
        assert_eq!(st.local_error.as_deref(), Some("failed"));
        assert!(clear_error(&mut st, ErrorSlot::Banner, failed));
        assert!(st.local_error.is_none());
    }
}
