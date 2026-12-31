//! Native macOS SwiftUI + AppKit (`NSPanel`) quick panel state derivation and scheduling.
//! All ViewModel derivation, validation, and quota auto-refresh scheduling live in Rust;
//! `native/quick_panel.swift` is a pure renderer and window host.

use crate::{
    gateway::{self, quota::QuotaView, ClientId, ProviderView},
    i18n::{locale, tr, translated},
    instances::{self, InstanceState},
    power, process_control, quick,
    quick_model::*,
    remote::Target,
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

mod actions;
mod language;
mod messages;

use actions::Place;
use messages::*;

extern "C" {
    fn vela_macos_effective_dark() -> bool;
    fn vela_quick_init(
        callback: extern "C" fn(*const c_char),
        words: extern "C" fn(*const c_char, *const c_char) -> *const c_char,
    );
    fn vela_quick_attach_status_item(raw: *const c_void);
    fn vela_quick_toggle(json: *const c_char) -> bool;
    fn vela_quick_render(json: *const c_char);
    fn vela_quick_hide();
    fn vela_quick_is_visible() -> bool;
}

static VISIBLE: AtomicBool = AtomicBool::new(false);
static PANEL_HOST: OnceLock<Host> = OnceLock::new();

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
    /// How its gateway stands; none while that is not known.
    pub state: Option<String>,
}

/// What stands where the gateway would, while there is none to show.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AbsentModel {
    pub title: String,
    pub detail: Option<String>,
    /// It is on its way.
    pub busy: bool,
    /// It can be asked for again.
    pub retry: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InstanceTabModel {
    pub id: String,
    pub label: String,
    pub selected: bool,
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
    /// Nothing is being spent.
    pub idle: bool,
    /// It was read since the panel is up, and the dials do not merely rest.
    pub read: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct QuickPanelViewModel {
    /// The language of every text here. In another, Swift makes the panel anew.
    pub language: &'static str,
    pub appearance_mode: String,
    pub pinned: bool,
    pub busy: bool,
    /// Another instance is being reached: nothing is done to the one shown.
    pub switching: bool,
    pub freeze: FreezeCardModel,
    pub clients: Vec<ClientTabModel>,
    /// None while every platform is hidden.
    pub selected_client: Option<ClientId>,
    /// Said for a while, over what is shown.
    pub error_banner: Option<String>,
    pub notice_banner: Option<String>,
    /// What is wrong for as long as it lasts, beside what it is wrong with.
    pub standing_error: Option<String>,
    pub gateway: Option<GatewayCardModel>,
    pub absent: Option<AbsentModel>,
    pub controls: ControlsCardModel,
    pub limit_error: Option<String>,
    pub limit_close_seq: u64,
    /// Counts the orders of the providers that were not taken: what was
    /// dropped goes back to where the gateway has it.
    pub order_back_seq: u64,
    /// This machine and the servers, once there is a server to switch to.
    pub instances: Vec<InstanceTabModel>,
    /// A server is shown: what belongs to this machine alone is left out.
    pub remote: bool,
    /// How fast the shown instance is spending; none where it cannot say.
    pub speed: Option<SpeedCardModel>,
}

// MARK: - Pure Derivation & Validation Logic

/// The platforms the panel shows for the instance shown, in the order of the
/// tabs: those it has not hidden there.
pub fn shown_clients(prefs: &quick::Preferences, state: Option<&InstanceState>) -> Vec<ClientId> {
    let hidden = prefs.hidden_for(state.map_or(instances::LOCAL, |state| state.active.as_str()));
    ALL_CLIENTS
        .iter()
        .copied()
        .filter(|id| !hidden.contains(id))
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

/// When a view next reads otherwise with no event to announce it: in a second
/// while a long wait or a countdown is shown, otherwise once the first request
/// has waited long enough to be shown or the first quota may be asked for
/// again. A circuit's countdown is not among them, the runtime tells the view
/// anew for it. None while nothing moves by itself.
fn next_tick(view: &gateway::View, now_secs: u64) -> Option<Duration> {
    let waited = || {
        let moving = view.pending_requests.iter().filter(|r| r.phase != "frozen");
        moving.map(|r| r.elapsed_seconds)
    };
    let counting = !view.capacity_retries.is_empty()
        || !view.websocket_retries.is_empty()
        || !view.transient_retries.is_empty()
        || view.providers.iter().any(|p| p.rpm_limited)
        || waited().any(|elapsed| elapsed >= LONG_WAIT_SECS);
    if counting {
        return Some(Duration::from_secs(1));
    }
    let retries = view
        .providers
        .iter()
        .filter_map(|p| p.quota.as_ref()?.retry_at)
        .filter_map(|at| at.checked_sub(now_secs));
    waited()
        .map(|elapsed| LONG_WAIT_SECS - elapsed)
        .chain(retries.filter(|left| *left > 0))
        .min()
        .map(Duration::from_secs)
}

/// Why a quota could not be asked for at all, which the gateway's own record
/// of it says nothing of.
struct QuotaRefusal {
    version: String,
    message: String,
    at: u64,
}

/// What a row says of a quota that could not be asked for: what was last read
/// of it, and why there is nothing newer. None once it was asked for since.
fn refused_quota(provider: &ProviderView, refusal: &QuotaRefusal) -> Option<QuotaView> {
    let asked = provider.quota.as_ref().and_then(|q| q.checked_at);
    if refusal.version != provider.quota_version || asked.is_some_and(|at| at > refusal.at) {
        return None;
    }
    let mut view = provider
        .quota
        .clone()
        .unwrap_or_else(|| QuotaView::empty(&provider.id, &provider.quota_version));
    view.state = "error".into();
    view.stale = view.success_at.is_some();
    view.checked_at = Some(refusal.at);
    view.error = Some(refusal.message.clone());
    Some(view)
}

/// A provider's quota as it is asked for: its client, its id and the version
/// of what it is asked with.
type QuotaKey = (ClientId, String, String);

/// The quotas of `view` that are due, and when the next one is. When each is
/// to be asked for again the gateway's own quota service says in the view,
/// and `held` puts off what is being asked for or was just refused. A provider
/// whose quota is off has none to ask for.
fn due_quotas(
    view: &gateway::View,
    held: &HashMap<QuotaKey, u64>,
    now_secs: u64,
) -> (Vec<QuotaKey>, Option<u64>) {
    let mut due = Vec::new();
    let mut next = None::<u64>;
    for p in view.providers.iter().filter(|p| !p.quota_off) {
        let key = (view.client_id, p.id.clone(), p.quota_version.clone());
        let scheduled = p.quota.as_ref().and_then(|q| q.next_refresh_at);
        let at = scheduled
            .unwrap_or(0)
            .max(held.get(&key).copied().unwrap_or(0));
        if at <= now_secs {
            due.push(key);
        } else {
            next = Some(next.map_or(at, |next| next.min(at)));
        }
    }
    (due, next)
}

/// The instances to switch between: empty until there is a server, then this
/// machine first.
pub fn instance_tabs(state: Option<&InstanceState>) -> Vec<InstanceTabModel> {
    let Some(state) = state.filter(|state| !state.machines.is_empty()) else {
        return Vec::new();
    };
    let tab = |id: &str, label: &str| InstanceTabModel {
        id: id.into(),
        label: label.into(),
        selected: state.active == id,
    };
    std::iter::once(tab(instances::LOCAL, &tr!("本机")))
        .chain(state.machines.iter().map(|m| tab(&m.id, &m.name)))
        .collect()
}

/// Why there is no gateway to show. `error` is why it could not be read
/// where the instance itself is there.
pub fn absence(state: Option<&InstanceState>, error: Option<String>) -> AbsentModel {
    let connection = state
        .filter(|state| state.active != instances::LOCAL)
        .map(|state| &state.connection);
    let (title, detail, retry) = match connection.map(|c| c.status) {
        Some(instances::Status::Offline) => {
            ("离线", connection.and_then(|c| c.error.clone()), true)
        }
        Some(instances::Status::Connecting) => ("连接中…", None, false),
        _ if error.is_some() => ("无法读取供应商", error, true),
        _ => ("正在读取供应商…", None, false),
    };
    AbsentModel {
        title: title.into(),
        busy: !retry,
        detail,
        retry,
    }
}

/// How often the server shown is asked again while the panel is up.
const SERVER_INTERVAL: Duration = Duration::from_secs(3);
/// How often the speed is read while the panel is up.
pub const SPEED_INTERVAL: Duration = Duration::from_secs(2);
/// How long a reading of the speed is shown. One that is older was read
/// before the panel was last hidden, and the dials rest until the next.
pub const SPEED_TTL: Duration = Duration::from_secs(6);

/// Whether the shown instance is there to tell anything: this machine is, and
/// a server that is connected.
pub fn reached(state: Option<&InstanceState>) -> bool {
    state.is_none_or(|state| {
        state.active == instances::LOCAL || state.connection.status == instances::Status::Connected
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
        (tr!("未定价"), "")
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
            tr!("未定价")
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
        read: true,
        idle: speed.total.level <= 0.0 && !speed.total.unpriced,
        total: speed_dial("", &tr!("总速率"), &speed.total),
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

/// The freeze of a server, whose switch has its name on it: it is not this
/// machine that is frozen, nor this one that may sleep by then.
pub fn server_freeze(told: Option<&FreezeCardModel>, name: &str) -> FreezeCardModel {
    let mut card = told.cloned().unwrap_or_else(|| derive_freeze_card(None));
    if card.tone == "ice" {
        card.label = "已冻结".into();
    }
    card.button_label = if card.frozen {
        tr!("解冻 {}", name)
    } else {
        tr!("冻结 {}", name)
    };
    // An earlier version tells of it as not to be thawed until what is under
    // way has ended, and says so itself when it is asked to.
    card.disabled = told.is_none();
    card
}

/// How many seconds of waiting are told as such. A longer wait is told by the
/// time it ends at.
const TOLD_IN_SECONDS: i64 = 120;
/// Tells the long waits of a provider's line by the time they end at, in
/// Unix seconds and this machine's time zone. A wait counts in whole seconds
/// and is told of a moment late: an end close to the `last` one is that one,
/// or it would be a minute apart from one reading to the next.
fn by_the_clock(line: &str, now: i64, last: &mut Option<i64>) -> String {
    let mut told = |clause: &str| {
        // words: off
        let wait = clause.strip_suffix("秒")?;
        let waits = ["原供应商等待", "等待", "冷却", "重连", "原线路重试"];
        // words: on
        let (kind, seconds) = waits
            .iter()
            .enumerate()
            .find_map(|(kind, wait_for)| Some((kind, wait.strip_prefix(wait_for)?)))?;
        let seconds = seconds.parse().ok().filter(|s| *s > TOLD_IN_SECONDS)?;
        let end = now.saturating_add(seconds);
        let end = *last.insert(last.filter(|last| last.abs_diff(end) < 5).unwrap_or(end));
        let local = |at| Local.timestamp_opt(at, 0).single();
        let (now, end) = (local(now)?, local(end)?);
        let today = now.date_naive() == end.date_naive();
        let at = end.format(if today { "%H:%M" } else { "%m/%d %H:%M" });
        Some(match kind {
            0 => format!("原供应商等待至 {at}"),
            1 => format!("等待至 {at}"),
            2 => format!("冷却至 {at}"),
            3 => format!("将于 {at} 重连"),
            _ => format!("原线路将于 {at} 重试"),
        })
    };
    let clauses: Vec<_> = line
        .split(CLAUSES)
        .map(|clause| told(clause).unwrap_or_else(|| clause.to_owned()))
        .collect();
    clauses.join(CLAUSES)
}
/// The same for every provider of a card, each with the last end told of it.
fn tell_ends(gateway: Option<&mut GatewayCardModel>, ends: &mut HashMap<String, i64>) {
    let now = Local::now().timestamp();
    for provider in gateway.into_iter().flat_map(|g| &mut g.providers) {
        if let Some(alert) = &mut provider.runtime_alert {
            let mut last = ends.get(&provider.id).copied();
            *alert = by_the_clock(alert, now, &mut last);
            ends.extend(last.map(|last| (provider.id.clone(), last)));
        }
    }
}

/// Lays what only this panel knows over a server's cards: the start of each
/// wait in this machine's time, and the waits being interrupted.
pub fn lay_over(cards: &mut Snapshot, cancelling: &HashSet<String>) {
    for wait in cards.gateway.iter_mut().flat_map(|g| &mut g.long_waits) {
        wait.started_at_text = clock_time(wait.started_at);
        wait.cancelling |= cancelling.contains(&wait.request_id);
    }
    let Some(gateway) = &mut cards.gateway else {
        return;
    };
    if gateway.client_id == ClientId::Agy {
        gateway.power_blocked = Some("服务器版暂不支持接管 agy".into());
    }
    for provider in &mut gateway.providers {
        provider
            .can_reset
            .get_or_insert(provider.runtime_alert.is_some());
    }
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

/// The machine reached as the selected server; none for this one.
fn active_target(state: &InstanceState) -> Option<Target> {
    let selected = state.machines.iter().find(|m| m.id == state.active)?;
    Some(selected.target())
}

fn apply_instances_transition(st: &mut EphemeralState, state: &InstanceState) {
    // What a server told is of the connection it came by: once that is lost
    // there is nothing to show, and nothing until it is asked over the next.
    let before = st.instances.as_ref();
    if before.is_none_or(|before| before.active != state.active)
        || before.and_then(active_target) != active_target(state)
        || reached(before) != reached(Some(state))
    {
        st.server = None;
        st.server_error = None;
        st.cancelling_waits.clear();
        st.messages.hush(&Speaker::Limit);
        st.speed = None;
    }
    st.instances = Some(state.clone());
}

/// What a server last answered about one of its clients.
struct Answer {
    place: Place,
    client: ClientId,
    snapshot: Snapshot,
}

#[derive(Default)]
struct EphemeralState {
    busy: bool,
    freeze_busy: bool,
    messages: Messages,
    limit_close_seq: u64,
    order_back_seq: u64,
    /// Why this machine's accounts could not be read, as the last state told.
    accounts_error: Option<String>,
    cancelling_waits: HashSet<String>,
    /// Quotas not to be asked for before a time: `u64::MAX` while the answer
    /// is on its way.
    quota_holds: HashMap<QuotaKey, u64>,
    quota_refusals: HashMap<(ClientId, String), QuotaRefusal>,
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
    /// How this machine's gateways stand, by client.
    platforms: HashMap<ClientId, &'static str>,
    speed: Option<SpeedRead>,
    /// When the long wait of a provider was last said to end.
    wait_ends: HashMap<String, i64>,
}

impl EphemeralState {
    /// Keeps what a server answered, unless its connection was lost since.
    fn keep_answer(&mut self, mut answer: Answer) {
        if reached(self.instances.as_ref()) {
            tell_ends(answer.snapshot.gateway.as_mut(), &mut self.wait_ends);
            self.server_error = None;
            self.server = Some(answer);
        }
    }
}

/// How fast an instance was spending when it was last asked.
struct SpeedRead {
    place: Place,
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
    /// When what is shown is to be looked at again; not while it is read.
    pace: watch::Sender<Option<Instant>>,
    /// Wakes the speed reader: the panel was shown, or shows another instance.
    wake_tx: watch::Sender<u64>,
    /// Wakes only the power poller: the panel was shown or the switch used.
    power_wake_tx: watch::Sender<u64>,
}

impl Host {
    fn bump_wake(&self) {
        self.wake_tx.send_modify(|seq| *seq += 1);
    }

    fn bump_power_wake(&self) {
        self.power_wake_tx.send_modify(|seq| *seq += 1);
    }

    /// Settles what a render only reads: the gateway learns the home
    /// directory of the client shown. A selected client the instance has
    /// hidden gives way to a visible one and stays the selected: another
    /// instance may still show it.
    fn prepare(&'static self) {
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
            .call_on_channel(instance, expected_channel, name, args)
            .await
    }

    /// Asks the selected server for the selected client again. Calls that
    /// arrive while one is under way are answered by one more after it.
    fn read_server(&'static self) {
        if !self.server_reachable() {
            return;
        }
        {
            let mut st = self.state.lock();
            if st.server_reading {
                st.server_stale = true;
                return;
            }
            st.server_reading = true;
        }
        tauri::async_runtime::spawn(async move {
            loop {
                self.take_answer().await;
                let again = {
                    let mut st = self.state.lock();
                    st.server_reading = std::mem::take(&mut st.server_stale);
                    st.server_reading
                };
                self.render_if_visible();
                if !again {
                    break;
                }
            }
            if self.server().is_some() {
                self.pace
                    .send_replace(Some(Instant::now() + SERVER_INTERVAL));
            }
        });
    }

    async fn take_answer(&self) {
        let Some(id) = self.server() else {
            return;
        };
        // Where it hides every platform its freeze is still to be told.
        let client = self.current_selected_client().unwrap_or(ALL_CLIENTS[0]);
        let cancelling = self.state.lock().cancelling_waits.clone();
        let args = json!({ "clientId": client, "cancelling": cancelling });
        let cards = self.ask_channel(&id, None, "quick_snapshot", args).await;
        let cards = cards.and_then(|(channel, cards)| match serde_json::from_value(cards) {
            Ok(snapshot) => Ok((channel, snapshot)),
            Err(_) => Err(crate::storage::AppError::new(
                crate::errors::code::STATE,
                "服务器的应答无法识别",
            )),
        });
        match cards {
            Ok((channel, snapshot)) => {
                let place = Place::Server { id, channel };
                if self.shows(&place) {
                    let answer = Answer {
                        place,
                        client,
                        snapshot,
                    };
                    self.state.lock().keep_answer(answer);
                }
            }
            Err(e) if e.code != crate::errors::code::STALE && self.server() == Some(id) => {
                self.state.lock().server_error = Some(e.message);
            }
            Err(_) => {}
        }
    }

    /// Reads how every gateway of this machine stands, for the dots on the
    /// tabs; from then on each says so itself.
    fn read_platforms(&'static self) {
        tauri::async_runtime::spawn_blocking(move || {
            let r = self.app.state::<Arc<Runtime>>();
            for id in ALL_CLIENTS {
                if let Ok(view) = r.gateway(id).try_view() {
                    let mut st = self.state.lock();
                    st.platforms.insert(id, platform_state(&view));
                }
            }
            self.render_if_visible();
        });
    }

    /// Keeps what the instances service told. Touches nothing but the panel's
    /// own state, so the service may call it while it holds its own.
    fn keep_instances(&self, state: &InstanceState) {
        let mut st = self.state.lock();
        apply_instances_transition(&mut st, state);
    }

    /// Shows the instances as they are now.
    fn show_instances(&'static self) {
        self.read_server();
        self.bump_wake();
        self.render_if_visible();
    }

    /// Shows `text` for `ttl` and takes it away again.
    fn say(&'static self, speaker: Speaker, text: String, ttl: Duration) {
        let until = Instant::now() + ttl;
        self.state.lock().messages.say(speaker, text, until);
        self.render_if_visible();
        self.render_after(ttl);
    }

    fn set_notice(&'static self, text: String) {
        self.say(Speaker::Notice, text, NOTICE_TTL);
    }

    fn set_error(&'static self, text: String) {
        self.say(Speaker::Action, text, ERROR_TTL);
    }

    fn render_after(&'static self, delay: Duration) {
        tauri::async_runtime::spawn(async move {
            tokio::time::sleep(delay).await;
            self.render_if_visible();
        });
    }

    /// Works out what the panel shows now, and settles when it is to be
    /// looked at again. `told` is the gateway shown as it was just told of,
    /// which is read where it was not.
    fn build_view_model_json(&'static self, told: Option<&gateway::View>) -> Option<CString> {
        let r = self.app.try_state::<Arc<Runtime>>()?;
        let panel = self.app.try_state::<quick::Panel>()?;
        let prefs = panel.snapshot();
        let server = self.server();
        let visible_clients = shown_clients(&prefs, self.state.lock().instances.as_ref());
        let selected_client = shown_client(&prefs, &visible_clients);

        let appearance_mode = match r.core.lock().preferences().theme.as_str() {
            theme @ ("dark" | "light") => theme.to_owned(),
            _ => "system".to_owned(),
        };

        let place = match &server {
            None => Some(Place::Here),
            Some(id) => self.active_server_channel(id).map(|channel| Place::Server {
                id: id.clone(),
                channel,
            }),
        };
        let read;
        let own = match selected_client.filter(|_| server.is_none()) {
            Some(client) => match told.filter(|view| view.client_id == client) {
                Some(view) => Some(Ok(view)),
                None => {
                    read = r.gateway(client).try_view();
                    Some(read.as_ref())
                }
            },
            None => None,
        };

        let now_inst = Instant::now();
        let startup_now = r.startup_error.lock().clone();
        let mut st = self.state.lock();
        let startup = startup_now.as_ref().map(|e| e.message.as_str());
        st.messages.stand(Speaker::Startup, startup);

        if let Some(Ok(view)) = own {
            st.platforms.insert(view.client_id, platform_state(view));
        }
        let answer = st
            .server
            .as_ref()
            .filter(|answer| Some(&answer.place) == place.as_ref());
        let local = r.gateway.freeze_gate().view();
        let instances = instance_tabs(st.instances.as_ref());
        let mut freeze = match &server {
            None => derive_freeze_card(Some(&local)),
            Some(id) => {
                let named = instances.iter().find(|tab| tab.id == *id);
                server_freeze(
                    answer.map(|answer| &answer.snapshot.freeze),
                    named.map_or("", |tab| &tab.label),
                )
            }
        };
        freeze.disabled |= st.freeze_busy || st.instance_busy;
        let there = reached(st.instances.as_ref());
        if !there {
            freeze.label = "未连接".into();
        }
        let clients = visible_clients
            .iter()
            .map(|&id| ClientTabModel {
                id,
                label: quick_client_label(id).into(),
                selected: Some(id) == selected_client,
                state: match (&server, answer) {
                    (None, _) => st
                        .platforms
                        .get(&id)
                        .map(|state| held_state(state, local.is_frozen(id)).into()),
                    (_, Some(answer)) => answer.snapshot.platform(id),
                    (_, None) => None,
                },
            })
            .collect();
        let own_cards = own.map(|view| self.own_cards(view, &local, &st));
        let cards = match own_cards {
            Some(mut cards) => {
                tell_ends(cards.gateway.as_mut(), &mut st.wait_ends);
                Some(cards)
            }
            None => answer
                .filter(|answer| Some(answer.client) == selected_client)
                .map(|answer| {
                    let mut cards = answer.snapshot.clone();
                    lay_over(&mut cards, &st.cancelling_waits);
                    cards
                }),
        };
        let tab = selected_client.map(|client| (server.clone(), client));
        if let (Some(tab), Some(cards)) = (&tab, &cards) {
            let speaker = Speaker::Resume(tab.clone());
            st.messages.stand(speaker, cards.resume_error.as_deref());
        }
        let (banner, fresh) = st.messages.banner(tab, now_inst);
        // What is wrong with this machine's accounts says nothing of a server's.
        let lasting = match &server {
            None => st.accounts_error.clone(),
            Some(_) => st.server_error.clone(),
        };
        let (gateway, error) = cards.map_or((None, None), |cards| (cards.gateway, cards.error));
        let error = error.or(lasting);
        // A server that is away says so whatever is shown of it.
        let (absent, standing_error) = match (&gateway, selected_client) {
            (None, client) if client.is_some() || !there => {
                (Some(absence(st.instances.as_ref(), error)), None)
            }
            _ => (None, error),
        };
        // The dials rest until the shown instance has been read.
        let speed = there.then(|| {
            let read = st.speed.as_ref().filter(|read| {
                Some(&read.place) == place.as_ref()
                    && now_inst.saturating_duration_since(read.at) < SPEED_TTL
            });
            match read {
                Some(read) => derive_speed_card(&read.speed, &visible_clients),
                None => SpeedCardModel {
                    read: false,
                    ..derive_speed_card(&Speed::idle(0), &visible_clients)
                },
            }
        });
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
        let mut vm = QuickPanelViewModel {
            language: locale().code(),
            appearance_mode,
            pinned: prefs.pinned,
            busy: st.busy || st.instance_busy,
            switching: st.instance_busy,
            freeze,
            clients,
            selected_client,
            error_banner: banner,
            notice_banner: st.messages.said(&Speaker::Notice, now_inst),
            standing_error,
            gateway,
            absent,
            controls,
            limit_error: st.messages.said(&Speaker::Limit, now_inst),
            limit_close_seq: st.limit_close_seq,
            order_back_seq: st.order_back_seq,
            instances,
            remote: server.is_some(),
            speed,
        };
        drop(st);
        if fresh {
            self.render_after(ERROR_TTL);
        }
        if server.is_none() {
            let next = own.and_then(|view| self.keep_pace(&r, view.ok()?));
            self.pace.send_replace(next.map(|delay| now_inst + delay));
        }
        language::put_model(&mut vm);
        let json = serde_json::to_string(&vm).ok()?;
        CString::new(json).ok()
    }

    /// The cards of a gateway of this machine, with the quotas that could not
    /// be asked for.
    fn own_cards(
        &self,
        view: std::result::Result<&gateway::View, &crate::storage::AppError>,
        freeze: &gateway::freeze::View,
        st: &EphemeralState,
    ) -> Snapshot {
        let refused = view.iter().flat_map(|view| {
            view.providers.iter().filter_map(|p| {
                let refusal = st.quota_refusals.get(&(view.client_id, p.id.clone()))?;
                Some((p.id.clone(), refused_quota(p, refusal)?))
            })
        });
        Snapshot::of(view, freeze, &refused.collect(), &st.cancelling_waits)
    }

    fn render_if_visible(&'static self) {
        self.render(None);
    }

    fn render(&'static self, told: Option<&gateway::View>) {
        if !is_visible() {
            return;
        }
        {
            let mut frames = self.frames.lock();
            let Some(model) = self.build_view_model_json(told) else {
                return;
            };
            if !frames.offer(model) {
                return;
            }
        }
        let _ = self.app.run_on_main_thread(move || {
            if is_visible() {
                let model = self.frames.lock().take();
                if let Some(model) = model {
                    unsafe {
                        vela_quick_render(model.as_ptr());
                    }
                }
            } else {
                self.frames.lock().next = None;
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
    fn quota_key(&self, client_id: ClientId, provider_id: &str) -> Option<QuotaKey> {
        let r = self.app.try_state::<Arc<Runtime>>()?;
        let view = r.gateway(client_id).try_view().ok()?;
        let provider = view.providers.into_iter().find(|p| p.id == provider_id)?;
        Some((client_id, provider.id, provider.quota_version))
    }

    /// Asks for a quota, unless it is being asked for already. The answer is
    /// the gateway's to keep and to tell; only why it could not be asked for
    /// is kept here.
    fn query_quota(&'static self, key: QuotaKey, force: bool) {
        let Some(r) = self
            .app
            .try_state::<Arc<Runtime>>()
            .map(|r| r.inner().clone())
            .filter(|_| self.server().is_none())
        else {
            return;
        };
        let holds = &mut self.state.lock().quota_holds;
        if holds.insert(key.clone(), u64::MAX) == Some(u64::MAX) {
            return;
        }
        tauri::async_runtime::spawn(async move {
            let refresh_seconds = r.core.lock().preferences().quota_refresh_seconds;
            let answer = r.gateway(key.0).query_quota(&key.1, force).await;
            let now = gateway::quota::now();
            let mut failed = None;
            {
                let mut st = self.state.lock();
                let hold = match answer {
                    Ok(view) => {
                        st.quota_refusals.remove(&(key.0, key.1.clone()));
                        // Frozen since it was found due, it was not asked for.
                        let asked = view.checked_at.is_some()
                            || view.next_refresh_at.is_some()
                            || view.retry_at.is_some();
                        (!asked).then_some(1)
                    }
                    Err(e) if e.code == crate::errors::code::STALE => Some(1),
                    Err(e) => {
                        failed = force.then(|| e.message.clone());
                        let refusal = QuotaRefusal {
                            version: key.2.clone(),
                            message: e.message,
                            at: now,
                        };
                        st.quota_refusals.insert((key.0, key.1.clone()), refusal);
                        Some(refresh_seconds.max(5))
                    }
                };
                match hold {
                    Some(seconds) => st.quota_holds.insert(key, now.saturating_add(seconds)),
                    None => st.quota_holds.remove(&key),
                };
            }
            if let Some(message) = failed {
                self.set_error(message);
            }
            self.render_if_visible();
        });
    }

    /// Looks again when the panel said it was to be: at what moves by itself,
    /// at the quotas that come due, or at the server shown.
    fn spawn_pacer(&'static self) {
        let mut pace = self.pace.subscribe();
        tauri::async_runtime::spawn(async move {
            loop {
                let at = *pace.borrow_and_update();
                if let Some(at) = at {
                    tokio::select! {
                        res = pace.changed() => if res.is_err() { break; } else { continue; },
                        _ = tokio::time::sleep_until(at.into()) => {}
                    }
                    if self.server().is_none() {
                        self.render_if_visible();
                    } else if is_visible() {
                        self.read_server();
                    }
                }
                if pace.changed().await.is_err() {
                    break;
                }
            }
        });
    }

    /// Asks for the quotas shown that are due, and answers how long until
    /// something is due or reads otherwise.
    fn keep_pace(&'static self, r: &Runtime, view: &gateway::View) -> Option<Duration> {
        let now = gateway::quota::now();
        let frozen = r.gateway.freeze_gate().is_frozen(view.client_id);
        let refreshed = r.core.lock().preferences().quota_refresh_seconds > 0;
        let next = if refreshed && !frozen && !r.quitting.load(Ordering::Relaxed) {
            let (due, next) = {
                let holds = &mut self.state.lock().quota_holds;
                holds.retain(|_, until| *until > now);
                due_quotas(view, holds, now)
            };
            for key in due {
                self.query_quota(key, false);
            }
            next.map(|at| Duration::from_secs(at.saturating_sub(now).clamp(1, 86_400)))
        } else {
            None
        };
        next.into_iter().chain(next_tick(view, now)).min()
    }

    fn spawn_power_poller(&'static self) {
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
                let wanted = self.server().is_none() && {
                    let st = self.state.lock();
                    !st.power_busy && st.power_state.as_ref().is_none_or(|p| p.supported)
                };
                if wanted {
                    if let Some(r) = self
                        .app
                        .try_state::<Arc<Runtime>>()
                        .map(|s| s.inner().clone())
                    {
                        if let Ok(res) =
                            tauri::async_runtime::spawn_blocking(move || r.shell.power.state())
                                .await
                        {
                            let mut st = self.state.lock();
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
                            self.render_if_visible();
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

    /// Asks the shown instance how fast it is spending and shows the answer.
    /// One that cannot be had leaves the dials at rest: it is asked again in
    /// a moment, and nothing is said of it.
    async fn read_speed(&'static self) {
        let (place, speed) = match self.server() {
            None => {
                let r = self.app.state::<Arc<Runtime>>().inner().clone();
                let speed = tauri::async_runtime::spawn_blocking(move || r.usage.speed()).await;
                (Place::Here, speed.ok().and_then(Result::ok))
            }
            Some(id) => {
                if !reached(self.state.lock().instances.as_ref()) {
                    return;
                }
                let name = "get_usage_speed";
                match self.ask_channel(&id, None, name, json!({})).await {
                    Ok((channel, answer)) => {
                        let speed = serde_json::from_value::<Speed>(answer).ok();
                        (Place::Server { id, channel }, speed)
                    }
                    Err(_) => {
                        self.state.lock().speed = None;
                        return self.render_if_visible();
                    }
                }
            }
        };
        if !self.shows(&place) {
            return;
        }
        self.state.lock().speed = speed.map(|speed| SpeedRead {
            place,
            at: Instant::now(),
            speed,
        });
        self.render_if_visible();
    }

    fn spawn_speed_ticker(&'static self) {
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
                let target = (self.server(), reached(self.state.lock().instances.as_ref()));
                self.read_speed().await;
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
                                self.server(),
                                reached(self.state.lock().instances.as_ref()),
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

/// What `t` of `native/words.swift` shows for `key` and the JSON array of its
/// values; null where the text is shown as it is written. The answer is good
/// until the next on the same thread.
extern "C" fn swift_words(key: *const c_char, values: *const c_char) -> *const c_char {
    thread_local! {
        static TOLD: std::cell::RefCell<CString> = std::cell::RefCell::default();
    }
    let told = || {
        // SAFETY: Swift hands over two C strings that outlive the call.
        let (key, values) = unsafe { (CStr::from_ptr(key), CStr::from_ptr(values)) };
        let values: Vec<String> = serde_json::from_slice(values.to_bytes()).ok()?;
        CString::new(translated(key.to_str().ok()?, &values)?).ok()
    };
    told().map_or(std::ptr::null(), |told| {
        TOLD.with_borrow_mut(|kept| {
            *kept = told;
            kept.as_ptr()
        })
    })
}

pub fn connect(app: &tauri::AppHandle) {
    let (wake_tx, _) = watch::channel(0u64);
    let (power_wake_tx, _) = watch::channel(0u64);
    let host = Host {
        app: app.clone(),
        state: Mutex::new(EphemeralState::default()),
        frames: Mutex::new(Frames::default()),
        pace: watch::channel(None).0,
        wake_tx,
        power_wake_tx,
    };
    if PANEL_HOST.set(host).is_err() {
        return;
    }
    let _ = app.run_on_main_thread(|| unsafe {
        vela_quick_init(actions::on_swift_action, swift_words);
    });
    if let Some(host) = PANEL_HOST.get() {
        host.spawn_pacer();
        host.spawn_power_poller();
        host.spawn_speed_ticker();
    }
}

pub fn toggle(app: &tauri::AppHandle) {
    let Some(host) = PANEL_HOST.get() else {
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
        // The dials go by what is read from here on.
        host.state.lock().speed = None;
        let model = {
            let mut frames = host.frames.lock();
            let model = frames.reset(host.build_view_model_json(None));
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
        host.read_platforms();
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
        host.render_if_visible();
    }
}

/// A gateway of this machine was told anew. Its `view` is shown as it is,
/// unless the gateway was changed again since.
pub fn gateway_changed(app: &tauri::AppHandle, view: &gateway::View) {
    let Some(host) = PANEL_HOST.get().filter(|_| is_visible()) else {
        return;
    };
    // Also behind a server: the tabs are this machine's again after it.
    let state = platform_state(view);
    let anew = host.state.lock().platforms.insert(view.client_id, state) != Some(state);
    if host.server().is_some() {
        return;
    }
    if host.current_selected_client() != Some(view.client_id) {
        if anew {
            host.render_if_visible();
        }
        return;
    }
    let current = app.state::<Arc<Runtime>>();
    let current = current.gateway(view.client_id).revision() == view.revision;
    host.render(current.then_some(view));
}

/// The instances service says what it shows now. It still holds its state, so
/// only what the panel keeps is touched here.
pub fn instances_changed(state: &InstanceState) {
    let Some(host) = PANEL_HOST.get() else {
        return;
    };
    host.keep_instances(state);
    tauri::async_runtime::spawn(async move { host.show_instances() });
}

/// A server told of a change. What the panel shows of it is read again; what
/// it says to every window is said here too.
pub fn server_event(instance: &str, event: &str, payload: &Value) {
    let Some(host) = PANEL_HOST.get() else {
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
        host.render_if_visible();
    }
}

/// A quota of this machine's `client` was told anew. The gateway keeps it.
pub fn quota_changed(client: ClientId) {
    let Some(host) = PANEL_HOST.get().filter(|_| is_visible()) else {
        return;
    };
    if host.server().is_none() && host.current_selected_client() == Some(client) {
        host.render_if_visible();
    }
}

pub fn push_notice(_app: &tauri::AppHandle, message: String) {
    if let Some(host) = PANEL_HOST.get() {
        host.set_notice(message);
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
mod tests;
