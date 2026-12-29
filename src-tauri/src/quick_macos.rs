//! Native macOS SwiftUI + AppKit (`NSPanel`) quick panel state derivation and scheduling.
//! All ViewModel derivation, validation, and quota auto-refresh scheduling live in Rust;
//! `native/quick_panel.swift` is a pure renderer and window host.

use crate::{
    gateway::{self, quota::QuotaView, ClientId, ProviderView},
    instances::{self, InstanceState},
    power, process_control, quick,
    quick_model::*,
    remote::Target,
    usage::speed::{Rate, Speed},
    Runtime,
};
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

use actions::Place;

extern "C" {
    fn vela_macos_effective_dark() -> bool;
    fn vela_quick_init(callback: extern "C" fn(*const c_char));
    fn vela_quick_attach_status_item(raw: *const c_void);
    fn vela_quick_toggle(json: *const c_char) -> bool;
    fn vela_quick_render(json: *const c_char);
    fn vela_quick_hide();
    fn vela_quick_is_visible() -> bool;
}

const NOTICE_TTL: Duration = Duration::from_millis(6500);
/// How long the failure of one action stays shown, and what Vela found wrong
/// as it started; lasting states (accounts that cannot be read, an offline
/// server) are no messages.
const ERROR_TTL: Duration = Duration::from_secs(8);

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
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct QuickPanelViewModel {
    pub appearance_mode: String,
    pub pinned: bool,
    pub busy: bool,
    pub freeze: FreezeCardModel,
    pub clients: Vec<ClientTabModel>,
    pub selected_client: Option<ClientId>,
    pub client_visible: bool,
    pub error_banner: Option<String>,
    pub notice_banner: Option<String>,
    pub gateway: Option<GatewayCardModel>,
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

/// A client's tab, of this machine or of a server.
type Tab = (Option<String>, ClientId);

/// Who has something to say. The banner says one thing at a time, of the
/// first three the first that has any.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Speaker {
    /// An action that failed.
    Action,
    /// Vela as a whole, of what it found wrong as it started.
    Startup,
    /// A client that did not come back as it was left when its instance
    /// started: only in its own tab. The client's own page keeps it.
    Resume(Tab),
    /// The limit being entered, beside its field.
    Limit,
    /// What an action did.
    Notice,
}

struct Message {
    speaker: Speaker,
    text: String,
    /// None until it is shown; once this is past it has been said.
    until: Option<Instant>,
}

/// What the panel says for a while, one message of each speaker.
#[derive(Default)]
struct Messages(Vec<Message>);

impl Messages {
    fn get_mut(&mut self, speaker: &Speaker) -> Option<&mut Message> {
        self.0.iter_mut().find(|m| m.speaker == *speaker)
    }
    fn hush(&mut self, speaker: &Speaker) {
        self.0.retain(|m| m.speaker != *speaker);
    }
    /// Says `text` until `until`, shown or not, in place of what the speaker
    /// said last.
    fn say(&mut self, speaker: Speaker, text: String, until: Instant) {
        self.hush(&speaker);
        self.0.push(Message {
            speaker,
            text,
            until: Some(until),
        });
    }
    /// The speaker has `text` to say for as long as this is called with it.
    /// It is said once, from when the banner is first its to take.
    fn stand(&mut self, speaker: Speaker, text: Option<&str>) {
        let Some(text) = text else {
            return self.hush(&speaker);
        };
        if self.get_mut(&speaker).is_none_or(|m| m.text != text) {
            self.hush(&speaker);
            self.0.push(Message {
                speaker,
                text: text.to_owned(),
                until: None,
            });
        }
    }
    fn said(&mut self, speaker: &Speaker, now: Instant) -> Option<String> {
        self.get_mut(speaker)
            .filter(|m| m.until.is_some_and(|until| until > now))
            .map(|m| m.text.clone())
    }
    /// The banner of `tab`, and whether it has just been put up: the panel is
    /// then to be drawn again after `ERROR_TTL`. One that waits its turn is
    /// not shown and its time does not run; one cut short by what goes before
    /// it has its time over again.
    fn banner(&mut self, tab: Option<Tab>, now: Instant) -> (Option<String>, bool) {
        let mut banner = None;
        let mut fresh = false;
        let order = [Speaker::Action, Speaker::Startup];
        for speaker in order.into_iter().chain(tab.map(Speaker::Resume)) {
            let Some(message) = self.get_mut(&speaker) else {
                continue;
            };
            if message.until.is_some_and(|until| until <= now) {
                continue;
            }
            if banner.is_some() {
                message.until = None;
                continue;
            }
            fresh = message.until.is_none();
            message.until.get_or_insert(now + ERROR_TTL);
            banner = Some(message.text.clone());
        }
        (banner, fresh)
    }
    /// A new action takes away what the last one failed with, and what is
    /// being said of the start.
    fn clear_banner(&mut self, now: Instant) {
        self.hush(&Speaker::Action);
        let startup = self.get_mut(&Speaker::Startup);
        if let Some(startup) = startup.filter(|m| m.until.is_some()) {
            startup.until = Some(now);
        }
    }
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
/// and `held` puts off what is being asked for or was just refused. An
/// account has no quota to ask for, nor has a provider whose quota is off.
fn due_quotas(
    view: &gateway::View,
    held: &HashMap<QuotaKey, u64>,
    now_secs: u64,
) -> (Vec<QuotaKey>, Option<u64>) {
    let mut due = Vec::new();
    let mut next = None::<u64>;
    let asked = |p: &&ProviderView| p.kind.is_none() && !p.quota_off;
    for p in view.providers.iter().filter(asked) {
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

/// How often the server shown is asked again while the panel is up.
const SERVER_INTERVAL: Duration = Duration::from_secs(3);
/// How often the speed is read while the panel is up.
pub const SPEED_INTERVAL: Duration = Duration::from_secs(2);
/// How long a reading of the speed is shown. One that is older was read
/// before the panel was last hidden, and the dials rest until the next.
pub const SPEED_TTL: Duration = Duration::from_secs(6);

/// Whether the shown instance tells how fast it is spending: this machine
/// does, and a server that is connected.
pub fn speed_supported(state: Option<&InstanceState>) -> bool {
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

/// Lays what only this panel knows over a server's cards: the start of each
/// wait in this machine's time, and the waits being interrupted.
pub fn lay_over(cards: &mut Snapshot, cancelling: &HashSet<String>) {
    for wait in cards.gateway.iter_mut().flat_map(|g| &mut g.long_waits) {
        wait.started_at_text = clock_time(wait.started_at);
        wait.cancelling |= cancelling.contains(&wait.request_id);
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
    let before_active = st.instances.as_ref().map(|prev| prev.active.as_str());
    let before_target = st.instances.as_ref().and_then(active_target);
    let next_target = active_target(state);
    if before_active != Some(state.active.as_str()) || before_target != next_target {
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
    speed: Option<SpeedRead>,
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
        let Some((id, client)) = self.server().zip(self.current_selected_client()) else {
            return;
        };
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
                    let mut st = self.state.lock();
                    st.server_error = None;
                    st.server = Some(Answer {
                        place,
                        client,
                        snapshot,
                    });
                }
            }
            Err(e) if e.code != crate::errors::code::STALE && self.server() == Some(id) => {
                self.state.lock().server_error = Some(e.message);
            }
            Err(_) => {}
        }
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
        let client_visible = selected_client.is_some();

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

        let answer = st
            .server
            .as_ref()
            .filter(|answer| Some(&answer.place) == place.as_ref());
        let mut freeze = match (&server, answer) {
            (None, _) => derive_freeze_card(Some(&r.gateway.freeze_gate().view())),
            (_, Some(answer)) => answer.snapshot.freeze.clone(),
            (_, None) => derive_freeze_card(None),
        };
        freeze.disabled |= st.freeze_busy;
        let cards = match own {
            Some(view) => Some(self.own_cards(&r, view, &st)),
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
        let notice_banner = st.messages.said(&Speaker::Notice, now_inst);
        let limit_error = st.messages.said(&Speaker::Limit, now_inst);
        // What is wrong with this machine's accounts says nothing of a server's.
        let lasting = match &server {
            None => st.accounts_error.clone(),
            Some(_) => st.server_error.clone(),
        };
        let (gateway, error) = cards.map_or((None, None), |cards| (cards.gateway, cards.error));
        let error_banner = banner.or(error).or(lasting);
        let (instances, instance_status, instance_retry) = instance_row(st.instances.as_ref());
        // The dials rest until the shown instance has been read.
        let speed = speed_supported(st.instances.as_ref()).then(|| {
            let read = st.speed.as_ref().filter(|read| {
                Some(&read.place) == place.as_ref()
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
            freeze,
            clients,
            selected_client,
            client_visible,
            error_banner,
            notice_banner,
            gateway,
            controls,
            limit_error,
            limit_close_seq: st.limit_close_seq,
            instances,
            instance_status,
            instance_retry,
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
        let json = serde_json::to_string(&vm).ok()?;
        CString::new(json).ok()
    }

    /// The cards of a gateway of this machine, with the quotas that could not
    /// be asked for.
    fn own_cards(
        &self,
        r: &Runtime,
        view: std::result::Result<&gateway::View, &crate::storage::AppError>,
        st: &EphemeralState,
    ) -> Snapshot {
        let refused = view.iter().flat_map(|view| {
            view.providers.iter().filter_map(|p| {
                let refusal = st.quota_refusals.get(&(view.client_id, p.id.clone()))?;
                Some((p.id.clone(), refused_quota(p, refusal)?))
            })
        });
        let refused = refused.collect();
        let freeze = r.gateway.freeze_gate().view();
        Snapshot::of(view, &freeze, &refused, &st.cancelling_waits)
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
                if !speed_supported(self.state.lock().instances.as_ref()) {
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
                let target = (
                    self.server(),
                    speed_supported(self.state.lock().instances.as_ref()),
                );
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
                                speed_supported(self.state.lock().instances.as_ref()),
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
        vela_quick_init(actions::on_swift_action);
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
    if host.server().is_some() || host.current_selected_client() != Some(view.client_id) {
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
    use chrono::{Local, TimeZone};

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
        let unfrozen = derive_freeze_card(Some(&v));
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
        let draining = derive_freeze_card(Some(&v));
        assert_eq!(draining.tone, "yellow");
        assert_eq!(draining.label, "等待收尾");
        assert!(draining.disabled);

        v.total.draining = 0;
        let ready = derive_freeze_card(Some(&v));
        assert_eq!(ready.tone, "ice");
        assert_eq!(ready.label, "可休眠");
        assert_eq!(ready.button_label, "解冻");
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
        // is connected.
        assert!(speed_supported(None));
        assert!(speed_supported(Some(&alone)));
        assert!(speed_supported(Some(&connected)));
        assert!(!speed_supported(Some(&connecting)));
    }

    #[test]
    fn every_platform_has_a_tab_unless_the_instance_shown_hides_it() {
        use ClientId::{Agy, Claude, Codex, Dsh, Grok, Pi};
        let mut prefs = quick::Preferences {
            selected_client: Some(Pi),
            ..Default::default()
        };
        let there = InstanceState {
            revision: "r".into(),
            active: "m1".into(),
            machines: Vec::new(),
            connection: instances::Connection {
                status: instances::Status::Connecting,
                version: None,
                error: None,
                unsupported: Vec::new(),
            },
        };
        let every = [Codex, Claude, Agy, Grok, Dsh, Pi];
        assert_eq!(shown_clients(&prefs, None), every);
        assert_eq!(shown_clients(&prefs, Some(&there)), every);
        assert_eq!(
            every.map(quick_client_label),
            ["Codex", "Claude", "agy", "Grok", "DSH", "pi"]
        );
        // pi chosen here falls to a platform the server shows, and stays the
        // choice for an instance that shows it.
        let hidden = &mut prefs.hidden_clients_by_instance;
        hidden.insert("m1".into(), vec![Codex, Claude, Pi]);
        assert_eq!(shown_clients(&prefs, Some(&there)), [Agy, Grok, Dsh]);
        assert_eq!(
            shown_client(&prefs, &shown_clients(&prefs, Some(&there))),
            Some(Agy)
        );
        assert_eq!(shown_client(&prefs, &shown_clients(&prefs, None)), Some(Pi));
        assert_eq!(shown_client(&prefs, &[]), None);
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

        let prefs = quick::Preferences {
            hidden_clients: vec![ClientId::Pi],
            ..Default::default()
        };
        let card = derive_speed_card(&speed, &shown_clients(&prefs, None));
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
        let mut cards: Snapshot = serde_json::from_value(server_answer()).unwrap();
        lay_over(&mut cards, &HashSet::from(["b".to_owned()]));
        let waits = &cards.gateway.as_ref().unwrap().long_waits;
        // The start is told in this machine's time, not the server's.
        let here = Local.timestamp_opt(0, 0).single().expect("epoch");
        assert_eq!(
            waits[0].started_at_text,
            here.format("%H:%M:%S").to_string()
        );
        assert_eq!((waits[0].cancelling, waits[1].cancelling), (false, true));
        assert_eq!(cards.resume_error.as_deref(), Some("上次未恢复"));

        // The oldest server the panel shows and one of a later version: what
        // it adds is not this panel's to read.
        let mut later = server_answer();
        later["gateway"]["added"] = json!(1);
        assert!(serde_json::from_value::<Snapshot>(later).is_ok());
        let unread = json!({
            "freeze": server_answer()["freeze"],
            "gateway": null,
            "error": "读取失败",
            "configRevision": null,
            "recoveryPending": false,
        });
        let unread: Snapshot = serde_json::from_value(unread).unwrap();
        assert!(unread.gateway.is_none() && unread.resume_error.is_none());
    }

    /// What a server of v0.65.0 answers.
    fn server_answer() -> Value {
        let mut answer: Value = serde_json::from_str(
            r#"{
                "freeze": {
                    "tone": "green", "label": "未冻结", "buttonLabel": "全局冻结",
                    "frozen": false, "disabled": false, "error": null,
                    "stages": [{ "name": "接收中", "count": 1 }]
                },
                "gateway": {
                    "clientId": "codex", "revision": "r1", "running": true,
                    "statusLabel": "运行中", "mode": "auto", "modeLabel": "自动",
                    "powerLabel": "停用网关", "waitingBadge": null, "longWaits": [],
                    "providers": [{
                        "id": "p1", "name": "甲", "priority": "P1", "specialOnly": false,
                        "selected": false, "selectLabel": "选择", "handoffStatus": null,
                        "runtimeAlert": null, "faultEventId": null, "faultProviderId": null,
                        "showCodexPolicies": true, "showNewThreads": true,
                        "handoffAfterCompaction": false, "takeNewThreads": false,
                        "concurrencyLabel": "并发 0/∞", "maxConcurrency": 0,
                        "rpmLabel": "RPM 0/∞", "maxRpm": 0, "queued": true,
                        "queueLabel": "已入队", "canMoveUp": false, "canMoveDown": false,
                        "quotaOff": false,
                        "quota": {
                            "tone": "neutral", "subscriptionLabel": null, "compactValue": "—",
                            "headline": "未查询", "refreshDisabled": false, "loading": false,
                            "hasError": false, "refreshTitle": "刷新额度",
                            "detail": {
                                "keyOnlyBanner": null, "headline": "未查询",
                                "sourceLabel": null, "updatedTime": null, "updatedTitle": null,
                                "keyWarning": null, "errorText": null, "subscriptions": [],
                                "standaloneUnit": null, "standalonePlans": [],
                                "expiryText": null, "usageRows": []
                            }
                        }
                    }]
                },
                "error": null, "resumeError": "上次未恢复",
                "configRevision": "c1", "recoveryPending": false
            }"#,
        )
        .unwrap();
        answer["gateway"]["longWaits"] = ["a", "b"]
            .map(|id| {
                json!({
                    "requestId": id, "startedAt": 0, "providerName": "甲", "model": "m",
                    "startedAtText": "server", "phaseText": "等待首字节",
                    "timingText": "本次 70 秒 · 总计 70 秒", "cancelling": false,
                    "receivedText": null, "rateText": null,
                })
            })
            .to_vec()
            .into();
        answer
    }

    #[test]
    fn a_limit_is_a_whole_number_up_to_100000() {
        assert_eq!(validate_limit_input("0").unwrap(), 0);
        assert_eq!(validate_limit_input("100000").unwrap(), 100_000);
        assert!(validate_limit_input("100001").is_err());
        assert!(validate_limit_input("-1").is_err());
        assert!(validate_limit_input("12.5").is_err());
    }

    fn view_of(providers: Vec<ProviderView>) -> gateway::View {
        let dir = tempfile::tempdir().unwrap();
        let gw = gateway::Gateway::new(dir.path().to_path_buf()).unwrap();
        let mut view = gw.try_view().unwrap();
        view.providers = providers;
        view
    }

    #[test]
    fn a_quota_is_asked_for_when_the_gateways_service_says_and_nothing_holds_it_back() {
        let provider = |id: &str, next_refresh_at: Option<u64>| {
            let mut p = sample_provider(id, id);
            p.quota_version = "v1".into();
            p.quota = next_refresh_at.map(|at| QuotaView {
                next_refresh_at: Some(at),
                ..empty_quota(id, "v1")
            });
            p
        };
        let key = |id: &str, version: &str| (ClientId::Codex, id.to_owned(), version.to_owned());
        // One whose quota is off, and an account, have none to ask for,
        // whatever was read of them before.
        let mut off = provider("off", Some(1_050));
        off.quota_off = true;
        let mut account = provider("account", None);
        account.kind = serde_json::from_value(json!("chatgpt_account")).unwrap();
        let mut view = view_of(vec![
            provider("new", None),
            provider("due", Some(1_100)),
            provider("later", Some(1_200)),
            off,
            account,
        ]);
        let mut held = HashMap::new();
        assert_eq!(
            due_quotas(&view, &held, 1_100),
            (vec![key("new", "v1"), key("due", "v1")], Some(1_200))
        );
        // One being asked for is not asked for again, one just refused waits,
        // and what the provider is asked with now is held back by neither.
        held.insert(key("new", "v1"), u64::MAX);
        held.insert(key("due", "v1"), 1_105);
        assert_eq!(due_quotas(&view, &held, 1_100), (Vec::new(), Some(1_105)));
        view.providers[0].quota_version = "v2".into();
        assert_eq!(due_quotas(&view, &held, 1_100).0, [key("new", "v2")]);
        assert_eq!(due_quotas(&view_of(Vec::new()), &held, 1_100).1, None);
    }

    #[test]
    fn a_quota_that_cannot_be_asked_for_says_why_beside_what_was_last_read() {
        let mut p = sample_provider("p1", "Primary");
        p.quota_version = "v1".into();
        p.quota = Some(QuotaView {
            state: "ok".into(),
            checked_at: Some(950),
            success_at: Some(950),
            ..empty_quota("p1", "v1")
        });
        let refusal = |version: &str| QuotaRefusal {
            version: version.into(),
            message: "尚未设置 Key".into(),
            at: 1_000,
        };
        let shown = refused_quota(&p, &refusal("v1")).unwrap();
        assert_eq!((shown.state.as_str(), shown.stale), ("error", true));
        assert_eq!(shown.error.as_deref(), Some("尚未设置 Key"));
        assert_eq!(shown.success_at, Some(950));
        // Asked for since, or asked with something else now, it is no longer so.
        assert!(refused_quota(&p, &refusal("v0")).is_none());
        p.quota.as_mut().unwrap().checked_at = Some(1_001);
        assert!(refused_quota(&p, &refusal("v1")).is_none());
        p.quota = None;
        let shown = refused_quota(&p, &refusal("v1")).unwrap();
        assert!(!shown.stale);

        let refused = HashMap::from([("p1".to_owned(), shown)]);
        let mut account = sample_provider("p2", "Account");
        account.kind = serde_json::from_value(json!("chatgpt_account")).unwrap();
        let view = view_of(vec![p, account]);
        let card = derive_gateway_card(&view, &refused, 1_000, &HashSet::new());
        assert!(card.providers[0].quota.has_error);
        assert_eq!(card.providers[1].quota.headline, "不可查询");
    }

    #[test]
    fn the_panel_is_drawn_again_only_when_something_on_it_moves() {
        let waiting = |elapsed: u64, phase: &str| PendingRequest {
            request_id: "r".into(),
            provider_id: None,
            model: None,
            started_at: 0,
            elapsed_seconds: elapsed,
            attempt_seconds: elapsed,
            remaining_seconds: None,
            phase: phase.into(),
            received_bytes: None,
            bytes_per_second: None,
            silent_seconds: None,
        };
        let seconds = |view: &gateway::View| next_tick(view, 1_000).map(|d| d.as_secs());
        let mut view = view_of(vec![sample_provider("p1", "Primary")]);
        assert_eq!(seconds(&view), None);
        // A wait is shown from its sixtieth second and counts from then on;
        // one put away does not.
        view.pending_requests = vec![waiting(12, "headers"), waiting(300, "frozen")];
        assert_eq!(seconds(&view), Some(48));
        view.pending_requests[0].elapsed_seconds = 60;
        assert_eq!(seconds(&view), Some(1));
        view.pending_requests.clear();
        // A refused quota may be asked for again from its time on.
        view.providers[0].quota = Some(QuotaView {
            retry_at: Some(1_015),
            ..empty_quota("p1", "v1")
        });
        assert_eq!(seconds(&view), Some(15));
        view.providers[0].rpm_limited = true;
        assert_eq!(seconds(&view), Some(1));
        view.providers[0].rpm_limited = false;
        view.providers[0].quota.as_mut().unwrap().retry_at = Some(900);
        assert_eq!(seconds(&view), None);
        view.transient_retries = vec![CapacityRetry {
            provider_id: "p1".into(),
            retry_in: 5,
            existing_owner: false,
        }];
        assert_eq!(seconds(&view), Some(1));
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

    fn shown(text: &str) -> Option<String> {
        Some(text.to_owned())
    }
    const SHORT: Duration = Duration::from_millis(1);

    #[test]
    fn a_resume_notice_is_shown_in_its_own_tab_once_and_for_a_while() {
        let start = Instant::now();
        let notice = "DSH 受管路由已被移除，已保留当前文件";
        let dsh = (None::<String>, ClientId::Dsh);
        let codex = (None::<String>, ClientId::Codex);
        let mut messages = Messages::default();
        // One drawing of a tab whose gateway has `notice` to say, or nothing.
        let mut draw = |tab: &Tab, notice: Option<&str>, at: Instant| {
            messages.stand(Speaker::Resume(tab.clone()), notice);
            messages.banner(Some(tab.clone()), at)
        };

        // The tab of a client that came back has nothing to say.
        assert_eq!(draw(&codex, None, start), (None, false));
        // DSH's tab says what stopped DSH, from when it is first shown.
        let put_up = start + Duration::from_secs(60);
        assert_eq!(draw(&dsh, Some(notice), put_up), (shown(notice), true));
        // Another client's tab never says it, whichever is shown when.
        assert_eq!(draw(&codex, None, put_up), (None, false));
        // It is still up just before its time, without being scheduled again,
        // and gone once the time is up, with nothing for the user to do.
        let over = put_up + ERROR_TTL;
        assert_eq!(
            draw(&dsh, Some(notice), over - SHORT),
            (shown(notice), false)
        );
        assert_eq!(draw(&dsh, Some(notice), over), (None, false));
        let later = put_up + Duration::from_secs(3600);
        assert_eq!(draw(&dsh, Some(notice), later), (None, false));
        // The same client on a server is another tab, with a time of its own.
        let there = (Some("srv-a".to_owned()), ClientId::Dsh);
        assert_eq!(draw(&there, Some(notice), later), (shown(notice), true));
        // Started or stopped since, the client says nothing; what next stops
        // it is told anew, though it reads the same.
        assert_eq!(draw(&dsh, None, later), (None, false));
        assert_eq!(draw(&dsh, Some(notice), later), (shown(notice), true));
    }

    #[test]
    fn a_resume_notice_waits_for_the_banner_and_then_has_all_of_its_time() {
        let start = Instant::now();
        let notice = "DSH 受管路由已被移除，已保留当前文件";
        let draw = |messages: &mut Messages, startup: Option<&str>, at: Instant| {
            let tab = (None::<String>, ClientId::Dsh);
            messages.stand(Speaker::Startup, startup);
            messages.stand(Speaker::Resume(tab.clone()), Some(notice));
            messages.banner(Some(tab), at)
        };

        // Both are there as the panel opens. What Vela found wrong as it
        // started is put up; DSH's notice waits, and its time does not run.
        let startup = "远程控制未能开启";
        let mut messages = Messages::default();
        let m = &mut messages;
        assert_eq!(draw(m, Some(startup), start), (shown(startup), true));
        let freed = start + ERROR_TTL;
        assert_eq!(
            draw(m, Some(startup), freed - SHORT),
            (shown(startup), false)
        );
        // That one gone after its time, the banner is the notice's, for the
        // whole of its own. Neither is said again.
        assert_eq!(draw(m, Some(startup), freed), (shown(notice), true));
        let over = freed + ERROR_TTL;
        assert_eq!(draw(m, Some(startup), over - SHORT), (shown(notice), false));
        assert_eq!(draw(m, Some(startup), over), (None, false));

        // A failure that comes up while the notice is shown cuts that showing
        // short: it is none, and the notice has its time over again.
        let mut messages = Messages::default();
        let m = &mut messages;
        assert_eq!(draw(m, None, start), (shown(notice), true));
        let failed_at = start + Duration::from_secs(2);
        let freed = failed_at + ERROR_TTL;
        m.say(Speaker::Action, "切换失败".into(), freed);
        assert_eq!(draw(m, None, failed_at), (shown("切换失败"), false));
        assert_eq!(draw(m, None, freed), (shown(notice), true));
        let over = freed + ERROR_TTL;
        assert_eq!(draw(m, None, over - SHORT), (shown(notice), false));
        assert_eq!(draw(m, None, over), (None, false));
        // One that comes up once the notice has had its time brings nothing
        // back.
        m.say(Speaker::Action, "切换失败".into(), over + ERROR_TTL);
        assert_eq!(draw(m, None, over).0, shown("切换失败"));
        assert_eq!(draw(m, None, over + ERROR_TTL), (None, false));
    }

    #[test]
    fn what_was_found_wrong_at_the_start_is_said_once_and_gives_way_to_an_action() {
        let start = Instant::now();
        let draw = |messages: &mut Messages, startup: Option<&str>, at: Instant| {
            messages.stand(Speaker::Startup, startup);
            messages.banner(None, at).0
        };
        let link = Some("无法关联 vela:// 链接");
        let control = Some("远程控制未能开启");
        let mut messages = Messages::default();
        let m = &mut messages;
        assert_eq!(draw(m, None, start), None);
        assert_eq!(draw(m, link, start).as_deref(), link);
        // Another takes its place and has a time of its own; once collected
        // by the main window it goes at once.
        let later = start + Duration::from_secs(5);
        assert_eq!(draw(m, control, later).as_deref(), control);
        assert_eq!(draw(m, control, start + ERROR_TTL).as_deref(), control);
        assert_eq!(draw(m, None, later), None);

        // An action takes it away for good, and its failure goes before it.
        assert_eq!(draw(m, link, start).as_deref(), link);
        m.clear_banner(start);
        assert_eq!(draw(m, link, start), None);
        m.say(Speaker::Action, "切换失败".into(), start + ERROR_TTL);
        assert_eq!(draw(m, control, start), shown("切换失败"));
        assert_eq!(draw(m, control, start + ERROR_TTL).as_deref(), control);
    }

    #[test]
    fn a_message_goes_after_its_own_time_and_a_newer_one_stays_for_its_own() {
        let start = Instant::now();
        let mut m = Messages::default();
        for speaker in [Speaker::Action, Speaker::Limit, Speaker::Notice] {
            m.say(speaker.clone(), "first".into(), start + ERROR_TTL);
            let second = start + Duration::from_secs(2) + ERROR_TTL;
            m.say(speaker.clone(), "second".into(), second);
            assert_eq!(m.said(&speaker, second - SHORT), shown("second"));
            assert_eq!(m.said(&speaker, second), None);
            m.hush(&speaker);
            assert_eq!(m.said(&speaker, start), None);
        }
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
        let place = Place::Server {
            id: "srv-a".into(),
            channel: 1,
        };
        st.server = Some(Answer {
            place: place.clone(),
            client: ClientId::Codex,
            snapshot: serde_json::from_value(server_answer()).unwrap(),
        });
        st.speed = Some(SpeedRead {
            place,
            at: Instant::now(),
            speed: Speed::idle(0),
        });
        let until = Instant::now() + ERROR_TTL;
        st.messages.say(Speaker::Limit, "old error".into(), until);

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
        assert!(st.messages.said(&Speaker::Limit, Instant::now()).is_none());
    }
}
