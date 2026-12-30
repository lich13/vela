//! Which Vela the pages show and operate: this machine, or another reached
//! over SSH, a Linux server or a Mac with the app open. Keeps the list of
//! them in `instances.json`, the channel to the selected one and what the
//! windows are told about both.
use crate::{
    errors::code,
    events::{self, Action, Level, Reason, Record},
    notice,
    notice_links::Links,
    remote::{self, Channel, Dialer, Listener, Program, Route, Target},
    storage::{self, AppError, Result},
    wire::Capabilities,
};
use parking_lot::{Mutex, MutexGuard};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{Arc, Weak},
    time::Duration,
};

/// The instance that is this machine; every other one is a machine id.
pub(crate) const LOCAL: &str = "local";
const FILE: &str = "instances.json";
const NAME_LIMIT: usize = 64;
/// How long the channel of a server switched away from stays open, so that
/// switching back needs no new SSH connection.
const PARKED_FOR: Duration = Duration::from_secs(15 * 60);
/// How long the windows show a server whose connection was lost as
/// connecting, while it is dialed again, before they show it offline.
const GRACE: Duration = Duration::from_secs(10);
/// The seconds waited before each dial that follows a lost connection. The
/// last is waited before every later one.
const REDIAL: [u64; 5] = [1, 2, 5, 10, 30];
/// How many different failures of the dials after one lost connection go
/// into the journal.
const TOLD: usize = 8;

/// What runs Vela on a machine. A file from before there were Macs lists
/// Linux servers only.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Kind {
    /// The `vela-server` service.
    #[default]
    Linux,
    /// The Vela app, open and set to let itself be controlled.
    Mac,
}

impl Kind {
    /// The app belongs to the user who logs in, so a Mac is never asked for
    /// `sudo`.
    fn runs(self, sudo: bool) -> Program {
        match (self, sudo) {
            (Self::Mac, _) => Program::MacApp,
            (Self::Linux, true) => Program::ServerWithSudo,
            (Self::Linux, false) => Program::Server,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Machine {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub kind: Kind,
    pub ssh_host: String,
    pub fallback_host: Option<String>,
    pub use_sudo: bool,
}

impl Machine {
    /// The machine reached under the instance's id, its name being no part of
    /// it: what was read before this was edited is another machine's.
    pub(crate) fn target(&self) -> Target {
        Target {
            host: self.ssh_host.clone(),
            fallback: self.fallback_host.clone(),
            runs: self.kind.runs(self.use_sudo),
        }
    }
}

/// A machine as the manage dialog saves it; without an id it is a new one.
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct MachineInput {
    pub id: Option<String>,
    pub name: String,
    #[serde(default)]
    pub kind: Kind,
    pub ssh_host: String,
    pub fallback_host: Option<String>,
    pub use_sudo: bool,
}

/// The file. Without one there is only this machine.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Stored {
    active: String,
    machines: Vec<Machine>,
}

impl Stored {
    fn machine(&self, id: &str) -> Option<&Machine> {
        self.machines.iter().find(|machine| machine.id == id)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Status {
    Local,
    Connecting,
    Connected,
    Offline,
}

/// The connection to the selected instance.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct Connection {
    pub status: Status,
    /// The server's version, as last heard.
    pub version: Option<String>,
    pub error: Option<String>,
    /// Shared commands of this app that the server does not answer.
    pub unsupported: Vec<String>,
}

impl Connection {
    fn new(status: Status) -> Self {
        Self {
            status,
            version: None,
            error: None,
            unsupported: Vec::new(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct InstanceState {
    pub revision: String,
    pub active: String,
    pub machines: Vec<Machine>,
    pub connection: Connection,
}

#[derive(Debug, Serialize)]
pub(crate) struct Tested {
    pub version: String,
}

/// A shared event of a server, as the windows receive it.
#[derive(Debug, Serialize)]
pub(crate) struct RemoteEvent<'a> {
    pub instance: &'a str,
    pub event: &'a str,
    pub payload: &'a Value,
}

/// Where the service tells the windows what changed.
pub(crate) trait Sink: Send + Sync + 'static {
    /// Goes out as `instance-state`. Called while the service holds its
    /// state, so that every state is told in its turn: it must not call back
    /// into the service.
    fn state(&self, state: &InstanceState);
    /// Goes out as `remote-event`, with the service free to be asked. The
    /// machine may have been switched away from by then, and the event names
    /// it for whoever shows another.
    fn remote(&self, event: &RemoteEvent<'_>);
    /// Goes into this machine's journal. Called as `state` is.
    fn journal(&self, record: Record);
    /// The selected `machine` refused the connection itself, and is not
    /// dialed again. Called as `state` is.
    fn refused(&self, _machine: &str) {}
}

impl Sink for tauri::AppHandle {
    fn state(&self, state: &InstanceState) {
        #[cfg(target_os = "macos")]
        crate::quick_macos::instances_changed(state);
        if let Some(links) = tauri::Manager::try_state::<Arc<Links>>(self) {
            links.state(state);
        }
        if let Some(tray) = tauri::Manager::try_state::<Arc<crate::tray_quota::Tray>>(self) {
            tray.instances_changed(state);
        }
        let _ = tauri::Emitter::emit(self, "instance-state", state);
    }
    fn remote(&self, event: &RemoteEvent<'_>) {
        if event.event == crate::wire::NOTICE {
            if let Some(links) = tauri::Manager::try_state::<Arc<Links>>(self) {
                links.heard(event.instance, event.payload.clone());
            }
            return;
        }
        #[cfg(target_os = "macos")]
        crate::quick_macos::server_event(event.instance, event.event, event.payload);
        if event.event == "antigravity-quota" {
            if let Some(tray) = tauri::Manager::try_state::<Arc<crate::tray_quota::Tray>>(self) {
                tray.remote_antigravity_changed(event.instance);
            }
            if event.payload.get("changed").and_then(Value::as_bool) == Some(false) {
                return;
            }
        }
        let _ = tauri::Emitter::emit(self, "remote-event", event);
    }
    fn journal(&self, record: Record) {
        if let Some(runtime) = tauri::Manager::try_state::<Arc<crate::runtime::Runtime>>(self) {
            runtime.diagnostics.emit(record);
        }
    }
    fn refused(&self, machine: &str) {
        if let Some(links) = tauri::Manager::try_state::<Arc<Links>>(self) {
            links.refused(machine);
        }
    }
}

struct Inner {
    /// Whether `stored` is what the file says. A file that cannot be read is
    /// tried again by the next command.
    read: bool,
    stored: Stored,
    revision: String,
    connection: Connection,
    /// The channel to the selected server and the number that tells it from
    /// every earlier one. There is one exactly while a server is selected.
    channel: Option<(u64, Arc<Channel>)>,
    channels: u64,
    /// The channels of servers switched away from, by machine id. Nothing
    /// listens to them until they are selected again.
    parked: HashMap<String, Parked>,
    /// Gives every park a generation of its own, so the timer of an earlier
    /// one leaves a channel parked again alone.
    parks: u64,
    /// The selected channel's lost connection, while it is dialed again.
    outage: Option<Outage>,
    outages: u64,
}

/// A connection of the selected channel that was up and is gone, from its
/// loss until another one is up or the channel is no longer the selected one.
struct Outage {
    /// Tells this loss from every other, for what it started.
    id: u64,
    since: tokio::time::Instant,
    /// The dials since that failed.
    failed: u32,
    /// Why there is no connection, as last heard.
    error: String,
    /// Why dials failed, as the journal was told. The same again is not
    /// told again, and neither is one more than `TOLD` kinds of it.
    told: Vec<String>,
}

struct Parked {
    number: u64,
    channel: Arc<Channel>,
    generation: u64,
}

impl Inner {
    /// Ends the parked channel of `id`, which would reach a machine that is
    /// gone or moved.
    fn unpark(&mut self, id: &str) {
        if let Some(parked) = self.parked.remove(id) {
            parked.channel.close();
        }
    }

    fn view(&self) -> InstanceState {
        InstanceState {
            revision: self.revision.clone(),
            active: self.stored.active.clone(),
            machines: self.stored.machines.clone(),
            connection: self.connection.clone(),
        }
    }

    fn check(&self, revision: &str) -> Result<()> {
        if self.revision == revision {
            Ok(())
        } else {
            Err(AppError::new(code::CONFLICT, "实例列表已更新，请重试"))
        }
    }
}

pub(crate) struct Service {
    me: Weak<Service>,
    data: PathBuf,
    /// The shared commands of this app.
    local: &'static [&'static str],
    dialer: Dialer,
    sink: Arc<dyn Sink>,
    inner: Mutex<Inner>,
    /// One change of the list or the selection at a time.
    changing: tokio::sync::Mutex<()>,
    /// Wakes whoever waits for the selection or its connection to change.
    changed: tokio::sync::Notify,
}

/// What the selected server's channel reports. A channel that is no longer
/// the selected one is not listened to.
struct Watch {
    service: Weak<Service>,
    machine: String,
    number: u64,
}

impl Listener for Watch {
    fn event(&self, event: String, payload: Value) {
        let Some(service) = self.service.upgrade() else {
            return;
        };
        let selected = matches!(
            &service.inner.lock().channel,
            Some((number, _)) if *number == self.number
        );
        if selected {
            service.sink.remote(&RemoteEvent {
                instance: &self.machine,
                event: &event,
                payload: &payload,
            });
        }
    }

    fn connected(&self, capabilities: &Capabilities, route: &Route) {
        let Some(service) = self.service.upgrade() else {
            return;
        };
        let mut inner = service.inner.lock();
        if matches!(&inner.channel, Some((number, _)) if *number == self.number) {
            if let Some(outage) = inner.outage.take() {
                let said = format!(
                    "已重新连接：经{} {} 握手 {} 毫秒，自动重连失败 {} 次，中断 {} 秒",
                    if route.spare {
                        "备用别名"
                    } else {
                        "主别名"
                    },
                    route.alias,
                    route.took.as_millis(),
                    outage.failed,
                    outage.since.elapsed().as_secs(),
                );
                let attempt = Some(outage.failed + 1);
                service.journal(&inner, Level::Info, Action::Reconnecting, attempt, &said);
            }
            let connection = service.connected(capabilities);
            service.show(&mut inner, connection);
        }
    }

    fn offline(&self, error: &AppError) {
        if let Some(service) = self.service.upgrade() {
            service.lost(self.number, error);
        }
    }
}

impl Service {
    /// Reads nothing and starts nothing until `start` or the first command.
    pub(crate) fn new(
        data: PathBuf,
        local: &'static [&'static str],
        dialer: Dialer,
        sink: Arc<dyn Sink>,
    ) -> Arc<Self> {
        Arc::new_cyclic(|me| Self {
            me: me.clone(),
            data,
            local,
            dialer,
            sink,
            inner: Mutex::new(Inner {
                read: false,
                stored: Stored {
                    active: LOCAL.into(),
                    machines: Vec::new(),
                },
                revision: storage::revision(None),
                connection: Connection::new(Status::Local),
                channel: None,
                channels: 0,
                parked: HashMap::new(),
                parks: 0,
                outage: None,
                outages: 0,
            }),
            changing: tokio::sync::Mutex::new(()),
            changed: tokio::sync::Notify::new(),
        })
    }

    /// Reads the file and, when it selects a server, connects to it in the
    /// background. Needs the tokio runtime. A file that cannot be read is
    /// reported by the commands, which read it again.
    pub(crate) fn start(&self) {
        drop(self.loaded());
    }

    pub(crate) fn state(&self) -> Result<InstanceState> {
        Ok(self.loaded()?.view())
    }

    /// Adds a machine or changes one. A new address ends the machine's
    /// connection, parked or not, and any dialing after a lost one; for the
    /// selected server the next call or a retry connects again.
    pub(crate) async fn save(&self, expected: &str, input: MachineInput) -> Result<InstanceState> {
        let _changing = self.changing.lock().await;
        let mut inner = self.loaded()?;
        inner.check(expected)?;
        let name = input.name.trim();
        if name.is_empty() || name.chars().count() > NAME_LIMIT {
            return Err(AppError::new(code::NAME, "名称需为 1–64 个字符"));
        }
        remote::check_alias(&input.ssh_host)?;
        if let Some(fallback) = &input.fallback_host {
            remote::check_alias(fallback)?;
        }
        let machine = Machine {
            id: input
                .id
                .clone()
                .unwrap_or_else(|| uuid::Uuid::new_v4().to_string()),
            name: name.to_string(),
            kind: input.kind,
            ssh_host: input.ssh_host,
            fallback_host: input.fallback_host,
            use_sudo: input.use_sudo && input.kind == Kind::Linux,
        };
        let mut stored = inner.stored.clone();
        let moved = match &input.id {
            None => {
                stored.machines.push(machine.clone());
                false
            }
            Some(id) => {
                let known = stored
                    .machines
                    .iter_mut()
                    .find(|known| known.id == *id)
                    .ok_or_else(missing)?;
                let moved = known.target() != machine.target();
                *known = machine.clone();
                moved
            }
        };
        let selected = stored.active == machine.id;
        self.write(&mut inner, stored)?;
        if moved && !selected {
            inner.unpark(&machine.id);
        }
        if moved && selected {
            self.open(&mut inner, &machine);
            inner.connection = Connection {
                error: Some("连接设置已修改，请重新连接".into()),
                ..Connection::new(Status::Offline)
            };
        }
        self.tell(&inner);
        Ok(inner.view())
    }

    /// Removes a machine and ends its connection. Without the selected one,
    /// this machine is selected.
    pub(crate) async fn delete(&self, expected: &str, id: &str) -> Result<InstanceState> {
        let _changing = self.changing.lock().await;
        let mut inner = self.loaded()?;
        inner.check(expected)?;
        let mut stored = inner.stored.clone();
        if stored.machine(id).is_none() {
            return Err(missing());
        }
        stored.machines.retain(|machine| machine.id != id);
        let selected = stored.active == id;
        if selected {
            stored.active = LOCAL.into();
        }
        self.write(&mut inner, stored)?;
        if selected {
            self.leave(&mut inner);
        } else {
            inner.unpark(id);
        }
        self.tell(&inner);
        Ok(inner.view())
    }

    /// Selects this machine at once and a server only after it answered the
    /// handshake; until then, and when it does not, the selection stays what
    /// it was. Selecting the selected server again connects to it again. The
    /// channel of the server switched away from is parked while its
    /// connection is up, and switching back to it while it is takes it up
    /// again.
    pub(crate) async fn select(&self, expected: &str, id: &str) -> Result<InstanceState> {
        let _changing = self.changing.lock().await;
        let (number, channel, selected) = {
            let mut inner = self.loaded()?;
            inner.check(expected)?;
            if id == LOCAL {
                if inner.stored.active != LOCAL {
                    let former = inner.stored.active.clone();
                    let stored = Stored {
                        active: LOCAL.into(),
                        machines: inner.stored.machines.clone(),
                    };
                    self.write(&mut inner, stored)?;
                    if let Some((number, channel)) = inner.channel.take() {
                        self.park(&mut inner, former, number, channel);
                    }
                    inner.connection = Connection::new(Status::Local);
                    self.tell(&inner);
                }
                return Ok(inner.view());
            }
            let machine = inner.stored.machine(id).cloned().ok_or_else(missing)?;
            if inner.stored.active != id {
                // Not the selected channel yet: the one in use stays in use.
                let (number, channel) = match inner.parked.remove(id) {
                    Some(parked) if *parked.channel.target() == machine.target() => {
                        (parked.number, parked.channel)
                    }
                    stale => {
                        if let Some(stale) = stale {
                            stale.channel.close();
                        }
                        self.channel(&mut inner, &machine)
                    }
                };
                (number, channel, false)
            } else {
                let (number, channel) = match inner.channel.clone() {
                    Some(current) => current,
                    None => self.open(&mut inner, &machine),
                };
                if channel.is_open() {
                    return Ok(inner.view());
                }
                let connection = Connection {
                    status: Status::Connecting,
                    error: None,
                    ..inner.connection.clone()
                };
                self.show(&mut inner, connection);
                (number, channel, true)
            }
        };
        let capabilities = match channel.connect().await {
            Ok(capabilities) => capabilities,
            Err(error) => {
                if selected {
                    self.failed(number, &error);
                } else {
                    channel.close();
                }
                return Err(error);
            }
        };
        let mut inner = self.inner.lock();
        if !selected {
            let former = inner.stored.active.clone();
            let stored = Stored {
                active: id.into(),
                machines: inner.stored.machines.clone(),
            };
            if let Err(error) = self.write(&mut inner, stored) {
                channel.close();
                return Err(error);
            }
            if let Some((former_number, former_channel)) =
                inner.channel.replace((number, channel.clone()))
            {
                self.park(&mut inner, former, former_number, former_channel);
            }
            inner.connection = if channel.is_open() {
                self.connected(&capabilities)
            } else {
                // It ended before anyone listened to it.
                Connection {
                    error: Some("连接已断开，请重试".into()),
                    ..Connection::new(Status::Offline)
                }
            };
            self.tell(&inner);
        }
        Ok(inner.view())
    }

    /// Whether a server answers at an address, on a channel of its own.
    pub(crate) async fn test(&self, target: Target) -> Result<Tested> {
        let channel = Channel::new(target, self.dialer.clone(), Arc::new(remote::Silent));
        let capabilities = channel.connect().await;
        channel.close();
        Ok(Tested {
            version: capabilities?.version,
        })
    }

    /// Returns the active channel generation number when `instance` is the
    /// currently selected remote server.
    #[cfg(any(target_os = "macos", test))]
    pub(crate) fn active_channel(&self, instance: &str) -> Option<u64> {
        let inner = self.inner.lock();
        (instance != LOCAL && inner.stored.active == instance)
            .then(|| inner.channel.as_ref().map(|(number, _)| *number))
            .flatten()
    }

    /// Runs a shared command on the selected server and answers what the
    /// server answered, its errors included. `instance` is the one the caller
    /// believes is selected. This is the way of whatever a window asked for:
    /// the request does not say it is internal, and what only this app's
    /// Rust may ask is refused before anything is sent.
    pub(crate) async fn call(&self, instance: &str, name: &str, args: Value) -> Result<Value> {
        if crate::rpc::internal(name) {
            return Err(crate::rpc::unsupported());
        }
        self.selected(instance, None, name, args, false)
            .await
            .map(|(_, value)| value)
    }

    /// Runs a shared command on the selected server bound to an optional
    /// channel generation number, atomically rejecting with `STALE` if the
    /// active instance or its host target changed before sending.
    pub(crate) async fn call_on_channel(
        &self,
        instance: &str,
        expected_channel: Option<u64>,
        name: &str,
        args: Value,
    ) -> Result<(u64, Value)> {
        if crate::rpc::internal(name) {
            return Err(crate::rpc::unsupported());
        }
        self.selected(instance, expected_channel, name, args, false)
            .await
    }

    /// Runs a command on the selected server. What only reads
    /// (`rpc::replayable`) and no Rust of this app asked for itself is sent
    /// once more when its connection ended before the answer: after the
    /// channel has a connection again, over that same channel, so to the
    /// same machine at the same address, and only if the new connection's
    /// handshake lists the command. Everything else is sent once.
    async fn selected(
        &self,
        instance: &str,
        expected_channel: Option<u64>,
        name: &str,
        args: Value,
        internal: bool,
    ) -> Result<(u64, Value)> {
        let again = !internal && crate::rpc::replayable(name);
        let kept = again.then(|| args.clone());
        let sent = self.once(instance, expected_channel, name, args, internal);
        match (sent.await, kept) {
            (
                Err(Missed {
                    cut: Some(number),
                    error,
                }),
                Some(args),
            ) => {
                if !self.back(number).await {
                    return Err(error);
                }
                let sent = self.once(instance, Some(number), name, args, false);
                sent.await.map_err(|missed| missed.error)
            }
            (sent, _) => sent.map_err(|missed| missed.error),
        }
    }

    /// Sends a command to the selected server once, over its channel, or
    /// over the channel `expected_channel` or not at all.
    async fn once(
        &self,
        instance: &str,
        expected_channel: Option<u64>,
        name: &str,
        args: Value,
        internal: bool,
    ) -> std::result::Result<(u64, Value), Missed> {
        let (number, channel) = {
            let inner = self.loaded()?;
            if instance == LOCAL || inner.stored.active != instance {
                return Err(switched().into());
            }
            let (number, channel) = inner.channel.clone().ok_or_else(switched)?;
            if expected_channel.is_some_and(|expected| expected != number) {
                return Err(switched().into());
            }
            // What the windows know the server not to answer is from the last
            // connection: once that has ended, the next handshake says.
            if channel.is_open()
                && inner
                    .connection
                    .unsupported
                    .iter()
                    .any(|known| known == name)
            {
                return Err(unsupported().into());
            }
            (number, channel)
        };
        // An offline channel connects here, once, before anything is sent.
        let capabilities = match channel.connect().await {
            Ok(capabilities) => capabilities,
            Err(error) => {
                self.failed(number, &error);
                return Err(error.into());
            }
        };
        if self.local.contains(&name) && !capabilities.commands.iter().any(|known| known == name) {
            return Err(unsupported().into());
        }
        {
            let inner = self.inner.lock();
            if inner.stored.active != instance
                || !inner
                    .channel
                    .as_ref()
                    .is_some_and(|(current, _)| *current == number)
            {
                return Err(switched().into());
            }
        }
        match channel.attempt(name, args, internal).await {
            Ok(value) => Ok((number, value)),
            Err(unanswered) => Err(Missed {
                cut: unanswered.cut.then_some(number),
                error: unanswered.error,
            }),
        }
    }

    /// Runs a command this app's Rust asks for itself on a machine of the
    /// list: the selected one over its channel, any other over a channel of
    /// its own that is closed with the answer. The request says it is
    /// internal, which no request a window asked for does.
    pub(crate) async fn ask(&self, machine: &str, name: &str, args: Value) -> Result<Value> {
        let target = {
            let inner = self.loaded()?;
            if inner.stored.active == machine {
                None
            } else {
                Some(inner.stored.machine(machine).ok_or_else(missing)?.target())
            }
        };
        let Some(target) = target else {
            return self
                .selected(machine, None, name, args, true)
                .await
                .map(|(_, value)| value);
        };
        let channel = Channel::new(target, self.dialer.clone(), Arc::new(remote::Silent));
        let answer = async {
            let capabilities = channel.connect().await?;
            if !capabilities.commands.iter().any(|known| known == name) {
                return Err(unsupported());
            }
            channel.call(name, args, true).await
        }
        .await;
        channel.close();
        answer
    }

    /// What the selected `machine` told of since, over the connection the
    /// windows use, which is told the rest as it comes. One that has ended by
    /// now is left to be dialed again in its time: the next asks for itself.
    pub(crate) async fn missed_notices(
        &self,
        machine: &str,
        since: &notice::Since,
    ) -> Result<notice::Missed> {
        let held = {
            let inner = self.loaded()?;
            let channel = inner.channel.as_ref();
            let selected = channel.filter(|_| inner.stored.active == machine);
            selected.and_then(|(_, channel)| channel.held())
        };
        let held = held.ok_or_else(switched)?;
        let since = serde_json::to_value(since).unwrap_or_default();
        let answer = held.call(crate::wire::WATCH_NOTICES, since, true).await?;
        serde_json::from_value(answer).map_err(|_| unsupported())
    }

    /// Reaches a machine of the list for several commands this app's Rust
    /// asks for itself, one after another, all over the one connection whose
    /// handshake listed every one of `needed`, or the machine is asked for
    /// none of them: the selected machine's connection, connected first when
    /// it is offline, or one of its own for any other machine, ended when
    /// what this answers is dropped.
    pub(crate) async fn reach(&self, machine: &str, needed: &[&str]) -> Result<Reached> {
        let (selected, channel) = {
            let inner = self.loaded()?;
            match &inner.channel {
                Some((number, channel)) if inner.stored.active == machine => {
                    (Some(*number), channel.clone())
                }
                _ => {
                    let target = inner.stored.machine(machine).ok_or_else(missing)?.target();
                    let listener = Arc::new(remote::Silent);
                    let channel = Channel::new(target, self.dialer.clone(), listener);
                    (None, Arc::new(channel))
                }
            }
        };
        // An offline channel connects here, once, before anything is sent.
        let held = match channel.hold().await {
            Ok(held) => held,
            Err(error) => {
                if let Some(number) = selected {
                    self.failed(number, &error);
                }
                return Err(error);
            }
        };
        let commands = &held.capabilities().commands;
        if !needed
            .iter()
            .all(|name| commands.iter().any(|known| known == name))
        {
            return Err(unsupported());
        }
        Ok(Reached(held))
    }

    /// The state, read from the file the first time. A file that selects a
    /// server starts the connection to it.
    fn loaded(&self) -> Result<MutexGuard<'_, Inner>> {
        let mut inner = self.inner.lock();
        if !inner.read {
            let bytes = storage::read_optional(&self.data.join(FILE))?;
            if let Some(bytes) = &bytes {
                let damaged = || {
                    AppError::new(
                        code::SETTINGS,
                        "实例配置 instances.json 已损坏，请修复或删除该文件后重试",
                    )
                };
                let stored: Stored = serde_json::from_slice(bytes).map_err(|_| damaged())?;
                if stored.active != LOCAL && stored.machine(&stored.active).is_none() {
                    return Err(damaged());
                }
                inner.stored = stored;
            }
            inner.revision = storage::revision(bytes.as_deref());
            inner.read = true;
            let active = inner.stored.active.clone();
            if let Some(machine) = inner.stored.machine(&active).cloned() {
                let (number, channel) = self.open(&mut inner, &machine);
                inner.connection = Connection::new(Status::Connecting);
                let service = self.me.clone();
                tokio::spawn(async move {
                    if let Err(error) = channel.connect().await {
                        if let Some(service) = service.upgrade() {
                            service.failed(number, &error);
                        }
                    }
                });
            }
            self.tell(&inner);
        }
        Ok(inner)
    }

    /// Writes the list and only then takes it for the current one.
    fn write(&self, inner: &mut Inner, stored: Stored) -> Result<()> {
        let bytes = serde_json::to_vec_pretty(&stored)
            .map_err(|_| AppError::new(code::JSON, "实例配置无法保存"))?;
        storage::atomic_write(&self.data.join(FILE), &bytes, None)?;
        inner.revision = storage::digest(&bytes);
        inner.stored = stored;
        Ok(())
    }

    /// A channel to `machine` that nothing listens to until it is selected.
    fn channel(&self, inner: &mut Inner, machine: &Machine) -> (u64, Arc<Channel>) {
        inner.channels += 1;
        let watch = Watch {
            service: self.me.clone(),
            machine: machine.id.clone(),
            number: inner.channels,
        };
        let channel = Channel::new(machine.target(), self.dialer.clone(), Arc::new(watch));
        (inner.channels, Arc::new(channel))
    }

    /// Replaces the selected channel with a new one to `machine`, not yet
    /// connected.
    fn open(&self, inner: &mut Inner, machine: &Machine) -> (u64, Arc<Channel>) {
        let opened = self.channel(inner, machine);
        inner.outage = None;
        if let Some((_, former)) = inner.channel.replace(opened.clone()) {
            former.close();
        }
        opened
    }

    /// Back to this machine, ending the selected server's connection.
    fn leave(&self, inner: &mut Inner) {
        inner.outage = None;
        if let Some((_, former)) = inner.channel.take() {
            former.close();
        }
        inner.connection = Connection::new(Status::Local);
    }

    /// Keeps the channel of server `id`, just switched away from, open for
    /// `PARKED_FOR`. It keeps its number, so selecting it again makes its
    /// reports heard again. One without a connection is ended instead: it is
    /// dialed no more, and a dial under way comes to nothing.
    fn park(&self, inner: &mut Inner, id: String, number: u64, channel: Arc<Channel>) {
        inner.outage = None;
        if !channel.is_open() {
            channel.close();
            return;
        }
        inner.parks += 1;
        let generation = inner.parks;
        let parked = Parked {
            number,
            channel,
            generation,
        };
        if let Some(former) = inner.parked.insert(id.clone(), parked) {
            former.channel.close();
        }
        let service = self.me.clone();
        // Counted from now, not from whenever the task first runs.
        let until = tokio::time::Instant::now() + PARKED_FOR;
        tokio::spawn(async move {
            tokio::time::sleep_until(until).await;
            let Some(service) = service.upgrade() else {
                return;
            };
            let mut inner = service.inner.lock();
            // Taken back since, and maybe parked again.
            if inner
                .parked
                .get(&id)
                .is_some_and(|parked| parked.generation == generation)
            {
                inner.unpark(&id);
            }
        });
    }

    fn connected(&self, capabilities: &Capabilities) -> Connection {
        Connection {
            status: Status::Connected,
            version: Some(capabilities.version.clone()),
            error: None,
            unsupported: self
                .local
                .iter()
                .filter(|name| !capabilities.commands.iter().any(|known| known == *name))
                .map(|name| name.to_string())
                .collect(),
        }
    }

    /// A connection of channel `number` that was up is gone, because of
    /// `error`. The selected server is dialed again from here on, with the
    /// waits of `REDIAL` between the dials, and shown as connecting for
    /// `GRACE` and as offline after it for as long as that takes. A parked
    /// channel was only kept for its connection and goes with it.
    fn lost(&self, number: u64, error: &AppError) {
        let mut inner = self.inner.lock();
        let parked = inner
            .parked
            .iter()
            .find(|(_, parked)| parked.number == number)
            .map(|(id, _)| id.clone());
        if let Some(id) = parked {
            inner.unpark(&id);
            return;
        }
        // A later connection of the same channel may already be up.
        if !matches!(&inner.channel, Some((current, channel)) if *current == number && !channel.is_open())
        {
            return;
        }
        inner.outages += 1;
        let id = inner.outages;
        let since = tokio::time::Instant::now();
        inner.outage = Some(Outage {
            id,
            since,
            failed: 0,
            error: error.message.clone(),
            told: Vec::new(),
        });
        self.journal(
            &inner,
            Level::Warning,
            Action::Reconnecting,
            None,
            &error.message,
        );
        // What is known of the server stays. By its version a window opened
        // meanwhile tells this from a first connection, and reads its pages
        // again once the server is back.
        let connection = Connection {
            status: Status::Connecting,
            error: None,
            ..inner.connection.clone()
        };
        self.show(&mut inner, connection);
        drop(inner);
        let service = self.me.clone();
        tokio::spawn(async move {
            tokio::time::sleep_until(since + GRACE).await;
            if let Some(service) = service.upgrade() {
                service.overdue(id);
            }
        });
        tokio::spawn(redial(self.me.clone(), id, number));
    }

    /// The outage `id` has lasted `GRACE`: the windows are told the server
    /// is offline. It is dialed on.
    fn overdue(&self, id: u64) {
        let mut inner = self.inner.lock();
        let Some(outage) = inner.outage.as_ref().filter(|outage| outage.id == id) else {
            return;
        };
        let connection = Connection {
            status: Status::Offline,
            error: Some(outage.error.clone()),
            ..inner.connection.clone()
        };
        self.show(&mut inner, connection);
    }

    /// A dial of the selected channel `number` failed, because of `error`,
    /// whoever dialed: the dials that follow a lost connection, a retry or a
    /// command. The windows are told at once, unless they still show the
    /// server as connecting after a connection lost less than `GRACE` ago.
    /// The server's own refusal, which no other dial changes, is told at
    /// once whenever it comes, and ends the dialing after a lost connection.
    fn failed(&self, number: u64, error: &AppError) {
        let mut inner = self.inner.lock();
        // A later connection of the same channel may already be up.
        if !matches!(&inner.channel, Some((current, channel)) if *current == number && !channel.is_open())
        {
            return;
        }
        if error.code != remote::SSH {
            if let Some(outage) = inner.outage.take() {
                let attempt = Some(outage.failed).filter(|failed| *failed > 0);
                let said = format!("已停止自动重连：{}", error.message);
                self.journal(&inner, Level::Error, Action::Stopped, attempt, &said);
                self.sink.refused(&inner.stored.active);
            }
        } else if let Some(outage) = &mut inner.outage {
            outage.error = error.message.clone();
            if outage.since.elapsed() < GRACE {
                return;
            }
        }
        let connection = Connection {
            status: Status::Offline,
            error: Some(error.message.clone()),
            ..inner.connection.clone()
        };
        self.show(&mut inner, connection);
    }

    /// A dial of the outage `id` failed. Answers whether to dial again: not
    /// once the outage is over, which the server's own refusal makes it.
    fn redial_failed(&self, id: u64, number: u64, error: &AppError) -> bool {
        {
            let mut inner = self.inner.lock();
            let Some(outage) = inner.outage.as_mut().filter(|outage| outage.id == id) else {
                return false;
            };
            outage.failed += 1;
            let attempt = Some(outage.failed);
            let news = error.code == remote::SSH
                && outage.told.len() < TOLD
                && !outage.told.contains(&error.message);
            if news {
                outage.told.push(error.message.clone());
                let said = format!("重连失败：{}", error.message);
                self.journal(&inner, Level::Warning, Action::Waiting, attempt, &said);
            }
        }
        self.failed(number, error);
        let inner = self.inner.lock();
        inner.outage.as_ref().is_some_and(|outage| outage.id == id)
    }

    /// Tells this machine's journal what became of the selected server's
    /// connection: the aliases, the times and what the windows are shown of
    /// why, which is the last lines `ssh` said at most.
    fn journal(
        &self,
        inner: &Inner,
        level: Level,
        action: Action,
        attempt: Option<u32>,
        said: &str,
    ) {
        let active = &inner.stored.active;
        let name = inner
            .stored
            .machine(active)
            .map_or(active.as_str(), |machine| machine.name.as_str());
        let mut record = Record::new(
            None,
            None,
            None,
            Reason::InstanceLink,
            action,
            None,
            attempt,
        );
        record.level = level;
        record.details.message = events::safe_message(&format!("{name}：{said}"));
        self.sink.journal(record);
    }

    /// Takes a connection state and tells the windows when it is a new one.
    fn show(&self, inner: &mut Inner, connection: Connection) {
        if inner.connection != connection {
            inner.connection = connection;
            self.tell(inner);
        }
    }

    /// Tells the windows the state as it is now.
    fn tell(&self, inner: &Inner) {
        self.sink.state(&inner.view());
        self.changed.notify_waiters();
    }

    /// Waits for the selected channel `number` to have a connection again
    /// after it lost one, which the dials that follow the loss give it.
    /// Answers whether it has: not once another channel is the selected one,
    /// and not when `GRACE` went by without one.
    async fn back(&self, number: u64) -> bool {
        let until = tokio::time::Instant::now() + GRACE;
        loop {
            let changed = self.changed.notified();
            tokio::pin!(changed);
            // Listening before the look, so no change between them is missed.
            changed.as_mut().enable();
            let open = match &self.inner.lock().channel {
                Some((current, channel)) if *current == number => channel.is_open(),
                _ => return false,
            };
            if open {
                return true;
            }
            if tokio::time::timeout_at(until, changed).await.is_err() {
                return false;
            }
        }
    }
}

/// A machine that `Service::reach` reached, by the connection whose
/// handshake listed every command it was reached for. A connection of its
/// own ends with this, the last to hold it.
pub(crate) struct Reached(remote::Held);

impl Reached {
    /// Runs a command the machine was reached for. The request says it is
    /// internal and, like every other, is sent once, and only over that
    /// connection: once it ended, the answer is the error it ended with,
    /// with no other connection made, which could reach another server.
    pub(crate) async fn ask(&self, name: &str, args: Value) -> Result<Value> {
        self.0.call(name, args, true).await
    }

    /// Whether the handshake of that connection listed the command `name`.
    fn lists(&self, name: &str) -> bool {
        let commands = &self.0.capabilities().commands;
        commands.iter().any(|known| known == name)
    }
}

/// Dials the selected server again after its connection was lost, until one
/// is up, the outage `id` is over because the channel `number` is no longer
/// the selected one, or the server itself refuses.
async fn redial(service: Weak<Service>, id: u64, number: u64) {
    let last = REDIAL[REDIAL.len() - 1];
    for wait in REDIAL.into_iter().chain(std::iter::repeat(last)) {
        tokio::time::sleep(Duration::from_secs(wait)).await;
        let channel = {
            let Some(service) = service.upgrade() else {
                return;
            };
            let inner = service.inner.lock();
            match (&inner.outage, &inner.channel) {
                (Some(outage), Some((current, channel)))
                    if outage.id == id && *current == number =>
                {
                    channel.clone()
                }
                _ => return,
            }
        };
        // The channel's listener tells the service of a connection.
        let Err(error) = channel.connect().await else {
            return;
        };
        let Some(service) = service.upgrade() else {
            return;
        };
        if !service.redial_failed(id, number, &error) {
            return;
        }
    }
}

/// A command of `Service::once` that came to no result.
struct Missed {
    error: AppError,
    /// The channel whose connection ended and left it without an answer.
    cut: Option<u64>,
}

impl From<AppError> for Missed {
    fn from(error: AppError) -> Self {
        Self { error, cut: None }
    }
}

fn switched() -> AppError {
    AppError::new(code::STALE, "实例已切换，请重试")
}

fn unsupported() -> AppError {
    AppError::new(
        code::UNSUPPORTED,
        "服务器版本不支持此操作，请升级服务器上的 Vela",
    )
}

fn missing() -> AppError {
    AppError::new(code::MISSING, "实例不存在，请刷新后重试")
}

/// Runs a command on an instance for this app's own Rust: in this machine's
/// table, or on another machine as a request that says it is internal. What
/// carries credentials between instances goes this way and through no window.
pub(crate) async fn on(
    service: &Service,
    runtime: &Arc<crate::runtime::Runtime>,
    instance: &str,
    name: &str,
    args: Value,
) -> Result<Value> {
    if instance == LOCAL {
        crate::rpc::call(runtime, name, args).await
    } else {
        service.ask(instance, name, args).await
    }
}

#[tauri::command]
pub(crate) async fn get_instances(
    service: tauri::State<'_, Arc<Service>>,
) -> Result<InstanceState> {
    service.state()
}

#[tauri::command]
pub(crate) async fn save_instance(
    service: tauri::State<'_, Arc<Service>>,
    expected_revision: String,
    machine: MachineInput,
) -> Result<InstanceState> {
    service.save(&expected_revision, machine).await
}

#[tauri::command]
pub(crate) async fn delete_instance(
    service: tauri::State<'_, Arc<Service>>,
    expected_revision: String,
    id: String,
) -> Result<InstanceState> {
    service.delete(&expected_revision, &id).await
}

#[tauri::command]
pub(crate) async fn select_instance(
    service: tauri::State<'_, Arc<Service>>,
    expected_revision: String,
    id: String,
) -> Result<InstanceState> {
    service.select(&expected_revision, &id).await
}

#[tauri::command]
pub(crate) async fn test_instance(
    service: tauri::State<'_, Arc<Service>>,
    kind: Option<Kind>,
    ssh_host: String,
    fallback_host: Option<String>,
    use_sudo: bool,
) -> Result<Tested> {
    let target = Target {
        host: ssh_host,
        fallback: fallback_host,
        runs: kind.unwrap_or_default().runs(use_sudo),
    };
    service.test(target).await
}

#[tauri::command]
pub(crate) async fn remote_call(
    service: tauri::State<'_, Arc<Service>>,
    instance: String,
    name: String,
    args: Value,
) -> Result<Value> {
    service.call(&instance, &name, args).await
}

/// Adds a copy of a provider of one instance to another. The copy holds the
/// provider's tokens: it goes from one Rust to the other, over SSH where
/// either is a server, and the window hears only whether it arrived. It is
/// sent once; after a failure the user looks before trying again.
#[tauri::command]
pub(crate) async fn copy_provider(
    service: tauri::State<'_, Arc<Service>>,
    runtime: tauri::State<'_, Arc<crate::runtime::Runtime>>,
    instance: String,
    client_id: crate::gateway::ClientId,
    provider_id: String,
    target: String,
) -> Result<()> {
    copy_provider_between(
        &service,
        &runtime,
        &instance,
        client_id,
        &provider_id,
        &target,
    )
    .await
}

/// What ends the copy of a provider set as the target's version cannot keep
/// it.
const OUTDATED: &str =
    "目标实例的 Vela 版本过旧，无法保留该供应商的“仅特殊请求”“不查询额度”或“不含命令审批”设置，请先升级目标实例";
/// What ends the copy of a provider that follows DSH's key to a version that
/// follows none.
const UNFOLLOWED: &str =
    "目标实例的 Vela 版本过旧，不支持使用 DeepSeek Harness 的 Key，请先升级目标实例";

/// A provider that takes no ordinary request, whose quota is not asked for,
/// or that leaves Codex's review of a command to the others, goes only to a
/// target that knows the setting: one from before it would take the copy in
/// without it, and send the provider ordinary requests, ask for its quota or
/// hand it the reviews. The target's handshake tells, by the command that
/// came with the three settings.
pub(crate) async fn copy_provider_between(
    service: &Service,
    runtime: &Arc<crate::runtime::Runtime>,
    instance: &str,
    client_id: crate::gateway::ClientId,
    provider_id: &str,
    target: &str,
) -> Result<()> {
    use serde_json::json;
    if instance == target {
        return Err(AppError::new(code::STALE, "请选择另一个实例"));
    }
    let named = json!({"clientId": client_id, "providerId": provider_id});
    let copy = on(service, runtime, instance, "export_provider_copy", named).await?;
    let to = Place::of(service, runtime, target, &["import_provider_copy"]).await?;
    let provider = &copy["provider"];
    let set = provider["specialOnly"] == true
        || provider["quotaOff"] == true
        || copy["delegate"]["auxiliarySkipsReview"] == true;
    // One that follows DSH's key comes without it, and follows the key of the
    // DSH beside the instance it is copied to.
    let follows = !provider["keyFrom"].is_null();
    if follows && !to.lists("get_dsh_deepseek_key") {
        return Err(AppError::new(code::UNSUPPORTED, UNFOLLOWED));
    }
    if set && !to.lists("add_deepseek_key") {
        return Err(AppError::new(code::UNSUPPORTED, OUTDATED));
    }
    let handed = json!({"clientId": client_id, "copy": copy});
    to.ask("import_provider_copy", handed).await?;
    Ok(())
}

/// The clients whose saved accounts one instance hands to another.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum AccountClient {
    Codex,
    Claude,
    Antigravity,
    Pi,
}

/// What became of an account on the instance it was copied to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Copied {
    /// It is saved there as a new account.
    Added,
    /// It was saved there already, and its login gave way to this one.
    Updated,
    /// It was saved there already, and stays as it was.
    Skipped,
}

/// An instance for the length of one copy: this machine's table, or another
/// machine over the one channel it was reached by.
enum Place<'a> {
    Here(&'a Arc<crate::runtime::Runtime>),
    There(Reached),
}

impl<'a> Place<'a> {
    /// `instance`, once it is known to answer every one of `needed`, as this
    /// machine does.
    async fn of(
        service: &Service,
        runtime: &'a Arc<crate::runtime::Runtime>,
        instance: &str,
        needed: &[&str],
    ) -> Result<Self> {
        if instance == LOCAL {
            Ok(Self::Here(runtime))
        } else {
            service.reach(instance, needed).await.map(Self::There)
        }
    }

    async fn ask(&self, name: &str, args: Value) -> Result<Value> {
        match self {
            Self::Here(runtime) => crate::rpc::call(runtime, name, args).await,
            Self::There(reached) => reached.ask(name, args).await,
        }
    }

    /// Whether the instance answers the command `name`: this machine every
    /// one of its table, another what its handshake listed.
    fn lists(&self, name: &str) -> bool {
        match self {
            Self::Here(_) => true,
            Self::There(reached) => reached.lists(name),
        }
    }
}

/// Saves an account of one instance on another, by the commands either has
/// for the files of an export and an import: the account is taken in there as
/// from a file, and nobody is signed in by it. The login goes from one Rust to
/// the other, over SSH where either is a server; it is written to no file of
/// this machine and the window hears only what became of the account.
#[tauri::command]
pub(crate) async fn copy_account(
    service: tauri::State<'_, Arc<Service>>,
    runtime: tauri::State<'_, Arc<crate::runtime::Runtime>>,
    instance: String,
    client: AccountClient,
    account_id: String,
    target: String,
) -> Result<Copied> {
    copy_account_between(&service, &runtime, &instance, client, &account_id, &target).await
}

/// The target is asked first, and for nothing unless it answers all the copy
/// needs of it: one that is offline or from before these commands ends the
/// copy with the login still where it was. Every request is sent once.
pub(crate) async fn copy_account_between(
    service: &Service,
    runtime: &Arc<crate::runtime::Runtime>,
    instance: &str,
    client: AccountClient,
    account_id: &str,
    target: &str,
) -> Result<Copied> {
    use serde_json::json;
    if instance == target {
        return Err(AppError::new(code::STALE, "请选择另一个实例"));
    }
    let (state, export, import) = match client {
        AccountClient::Codex => {
            return copy_codex_account(service, runtime, instance, account_id, target).await
        }
        AccountClient::Claude => (
            "get_claude_auth_state",
            "export_claude_account_document",
            "import_claude_account_document",
        ),
        AccountClient::Antigravity => (
            "get_antigravity_auth_state",
            "export_antigravity_account_document",
            "import_antigravity_account_document",
        ),
        AccountClient::Pi => (
            "get_pi_auth_state",
            "export_pi_account_document",
            "import_pi_account_document",
        ),
    };
    // Either side changes its accounts only against the revision it has now.
    let revision = |state: Value| match state.get("revision") {
        Some(Value::String(revision)) => Ok(revision.clone()),
        _ => Err(crate::rpc::unsupported()),
    };
    let to = Place::of(service, runtime, target, &[state, import]).await?;
    let expected = revision(to.ask(state, json!({})).await?)?;
    let from = Place::of(service, runtime, instance, &[state, export]).await?;
    let read = revision(from.ask(state, json!({})).await?)?;
    let named = json!({"ids": [account_id], "expectedRevision": read});
    let document = from.ask(export, named).await?;
    let handed = json!({"document": document, "expectedRevision": expected});
    // The answer lists the target's accounts, which the window reads itself.
    let taken = to.ask(import, handed).await?;
    Ok(if taken["added"] == 1 {
        Copied::Added
    } else if taken["updated"] == 1 {
        Copied::Updated
    } else {
        Copied::Skipped
    })
}

/// What of the CLIProxyAPI file of a Codex account goes to the target: the
/// fields an export works out from the login itself. The export also keeps
/// whatever else the file the account came in by had, which may be private
/// to that instance, a proxy's login say, and stays there.
const CODEX_FILE: [&str; 9] = [
    "type",
    "id_token",
    "access_token",
    "refresh_token",
    "account_id",
    "expired",
    "last_refresh",
    "email",
    "plan_type",
];

/// A Codex account goes as the file CLIProxyAPI reads, which only a ChatGPT
/// account has, and is taken in by the two steps of an import: listed, then
/// committed. An account the target has saved gets this login, unless the one
/// it has is the later.
async fn copy_codex_account(
    service: &Service,
    runtime: &Arc<crate::runtime::Runtime>,
    instance: &str,
    account_id: &str,
    target: &str,
) -> Result<Copied> {
    use serde_json::json;
    let misshapen = crate::rpc::unsupported;
    let refused = |row: &Value| {
        let reason = row["error"].as_str()?;
        Some(AppError::new(code::ACCOUNT_EXCHANGE, reason))
    };
    let takes = [
        "preview_account_documents",
        "commit_account_import",
        "cancel_account_exchange",
    ];
    let to = Place::of(service, runtime, target, &takes).await?;
    let gives = ["preview_account_export", "export_account_documents"];
    let from = Place::of(service, runtime, instance, &gives).await?;
    let listed = from.ask("preview_account_export", json!({})).await?;
    let row = listed["rows"]
        .as_array()
        .ok_or_else(misshapen)?
        .iter()
        .find(|row| row["id"] == account_id)
        .ok_or_else(|| AppError::new(code::ACCOUNT, "账号不存在"))?;
    if let Some(error) = refused(row) {
        return Err(error);
    }
    let named = json!({
        "ids": [account_id],
        "expectedRevision": listed["revision"],
        "format": "cliproxyapi",
    });
    let exported = match from.ask("export_account_documents", named).await? {
        Value::Array(mut documents) if documents.len() == 1 => documents.remove(0),
        _ => return Err(misshapen()),
    };
    let exported = exported.as_object().ok_or_else(misshapen)?;
    let mut document: serde_json::Map<String, Value> = CODEX_FILE
        .into_iter()
        .filter_map(|key| Some((key.to_string(), exported.get(key)?.clone())))
        .collect();
    // The file has no name of the account in it; an import reads one.
    document.insert("name".into(), row["name"].clone());
    let read = json!({"documents": [document]});
    let preview = to.ask("preview_account_documents", read).await?;
    let token = preview["token"].as_str().ok_or_else(misshapen)?;
    let committed = async {
        let row = &preview["rows"][0];
        if let Some(error) = refused(row) {
            return Err(error);
        }
        let update = row["duplicate"].as_bool().ok_or_else(misshapen)?;
        let chosen = json!({
            "token": token,
            "selected": [{"id": 0, "update": update}],
            "expectedRevision": preview["revision"],
        });
        to.ask("commit_account_import", chosen).await?;
        Ok(if update {
            Copied::Updated
        } else {
            Copied::Added
        })
    }
    .await;
    if committed.is_err() {
        // What the target kept for the commit holds the login. Whether or
        // not it lets go of it, the copy failed for the reason it already has.
        let cancelled = json!({"token": token});
        let _ = to.ask("cancel_account_exchange", cancelled).await;
    }
    committed
}

/// Puts one of the keys an instance handed out on this machine's clipboard.
/// The key goes from that instance's Rust to this one, over SSH where it is a
/// server, and the window hears only whether it was copied.
#[tauri::command]
pub(crate) async fn copy_gateway_key(
    app: tauri::AppHandle,
    window: tauri::WebviewWindow,
    service: tauri::State<'_, Arc<Service>>,
    runtime: tauri::State<'_, Arc<crate::runtime::Runtime>>,
    instance: String,
    client_id: crate::gateway::ClientId,
    key_id: String,
) -> Result<()> {
    use tauri_plugin_clipboard_manager::ClipboardExt;
    if window.label() != "main" {
        return Err(AppError::new(code::FORBIDDEN, "仅主窗口可复制 Key"));
    }
    let named = serde_json::json!({"clientId": client_id, "keyId": key_id});
    let key = on(&service, &runtime, &instance, "export_gateway_key", named).await?;
    let key = key.as_str().ok_or_else(crate::rpc::unsupported)?;
    app.clipboard()
        .write_text(key)
        .map_err(|_| AppError::new(code::CLIPBOARD, "无法写入剪贴板，请重试"))
}

#[cfg(test)]
#[path = "instances_tests.rs"]
mod tests;
