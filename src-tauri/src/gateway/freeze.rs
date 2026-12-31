//! Shared dispatch control. Only live requests and in-memory recovery times are kept.
use super::ClientId;
use parking_lot::Mutex;
use std::{collections::BTreeMap, sync::Arc, time::Duration};
use tokio::{sync::watch, time::Instant};

/// Every client, each in the place its scope is kept at. The scopes kept are
/// as many as are listed here.
const CLIENTS: &[ClientId] = &[
    ClientId::Codex,
    ClientId::Claude,
    ClientId::Agy,
    ClientId::Grok,
    ClientId::Dsh,
    ClientId::Pi,
];
const N: usize = CLIENTS.len();
/// How long a request is held by a freeze before the user is reminded of it.
const REMIND_AFTER: Duration = Duration::from_secs(5 * 60);
/// Where the scope of `client` is kept.
fn index(client: ClientId) -> usize {
    CLIENTS
        .iter()
        .position(|listed| *listed == client)
        .expect("every client has a scope")
}
#[derive(Clone, Default, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    pub frozen: bool,
    pub draining: usize,
    pub receiving: usize,
    pub waiting: usize,
    pub headers: usize,
    pub streaming: usize,
    pub finishing: usize,
    pub queued: usize,
}
#[derive(Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ClientView {
    pub client_id: ClientId,
    #[serde(flatten)]
    pub status: Status,
    pub resume_at: Option<i64>,
}
#[derive(Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct View {
    #[serde(flatten)]
    pub total: Status,
    pub partial: bool,
    pub clients: Vec<ClientView>,
    /// How often the freeze of every client has begun or ended so far. The lid
    /// setting of a desktop goes by it.
    #[serde(skip)]
    #[cfg_attr(not(feature = "desktop"), allow(dead_code))]
    pub round: u64,
    /// When the one that is on began.
    #[serde(skip)]
    #[cfg_attr(not(feature = "desktop"), allow(dead_code))]
    pub since: Option<Instant>,
}
impl View {
    pub fn is_frozen(&self, client: ClientId) -> bool {
        self.clients
            .iter()
            .any(|c| c.client_id == client && c.status.frozen)
    }
}
impl std::ops::Deref for View {
    type Target = Status;
    fn deref(&self) -> &Status {
        &self.total
    }
}
#[derive(Clone, Copy, PartialEq)]
enum Phase {
    Receiving,
    Waiting,
    Headers,
    Streaming,
    Finishing,
    Done,
}
struct Request {
    scope: usize,
    phase: Phase,
    paused: Duration,
    paused_since: Option<Instant>,
}
impl Request {
    fn paused_for(&self) -> Duration {
        self.paused + self.paused_since.map_or(Duration::ZERO, |at| at.elapsed())
    }
    fn resume_clock(&mut self) {
        self.paused = self.paused_for();
        self.paused_since = None;
    }
}
#[derive(Default)]
struct Frozen {
    frozen: bool,
    resume_at: Option<i64>,
    /// The user was reminded of this freeze.
    reminded: bool,
}
#[derive(Default)]
struct State {
    scopes: [Frozen; N],
    round: u64,
    since: Option<Instant>,
    next: u64,
    requests: BTreeMap<u64, Request>,
}
impl State {
    fn statuses(&self) -> [Status; N] {
        let mut views = std::array::from_fn(|i| Status {
            frozen: self.scopes[i].frozen,
            ..Default::default()
        });
        for request in self.requests.values() {
            let v = &mut views[request.scope];
            match request.phase {
                Phase::Receiving => v.receiving += 1,
                Phase::Waiting if v.frozen => v.queued += 1,
                Phase::Waiting => v.waiting += 1,
                Phase::Headers => v.headers += 1,
                Phase::Streaming => v.streaming += 1,
                Phase::Finishing => v.finishing += 1,
                Phase::Done => {}
            }
        }
        for v in &mut views {
            v.draining = v.receiving + v.headers + v.streaming + v.finishing;
        }
        views
    }
    fn set_scope(&mut self, scope: usize, frozen: bool) -> bool {
        if self.scopes[scope].frozen == frozen {
            return false;
        }
        self.scopes[scope] = Frozen {
            frozen,
            ..Default::default()
        };
        let every = self.scopes.iter().all(|v| v.frozen);
        if every != self.since.is_some() {
            self.round += 1;
            self.since = every.then(Instant::now);
        }
        for r in self.requests.values_mut().filter(|r| r.scope == scope) {
            if frozen && r.phase == Phase::Waiting {
                r.paused_since = Some(Instant::now());
            } else if !frozen {
                r.resume_clock();
            }
        }
        true
    }
    /// When the user is to be reminded that the scope is still frozen: once a
    /// freeze, for what is held by then, and only where nothing else ends it.
    fn reminder(&self, scope: usize) -> Option<Instant> {
        let kept = &self.scopes[scope];
        if !kept.frozen || kept.reminded || kept.resume_at.is_some() {
            return None;
        }
        let held = self.requests.values().filter(|r| r.scope == scope);
        let since = held.filter_map(|r| r.paused_since).min()?;
        Some(since + REMIND_AFTER)
    }
}
struct Shared {
    state: Mutex<State>,
    changes: watch::Sender<()>,
    control_changes: watch::Sender<()>,
}
#[derive(Clone)]
pub struct Gate(Arc<Shared>);
impl Default for Gate {
    fn default() -> Self {
        Self(Arc::new(Shared {
            state: Mutex::default(),
            changes: watch::channel(()).0,
            control_changes: watch::channel(()).0,
        }))
    }
}
impl Gate {
    fn view_locked(s: &State) -> View {
        let statuses = s.statuses();
        let mut total = Status {
            frozen: statuses.iter().all(|v| v.frozen),
            ..Default::default()
        };
        for v in &statuses {
            total.draining += v.draining;
            total.receiving += v.receiving;
            total.waiting += v.waiting;
            total.headers += v.headers;
            total.streaming += v.streaming;
            total.finishing += v.finishing;
            total.queued += v.queued;
        }
        View {
            partial: !total.frozen && statuses.iter().any(|v| v.frozen),
            total,
            clients: CLIENTS
                .iter()
                .enumerate()
                .map(|(i, &client_id)| ClientView {
                    client_id,
                    status: statuses[i].clone(),
                    resume_at: s.scopes[i].resume_at,
                })
                .collect(),
            round: s.round,
            since: s.since,
        }
    }
    pub fn view(&self) -> View {
        Self::view_locked(&self.0.state.lock())
    }
    pub fn is_frozen(&self, client: ClientId) -> bool {
        self.0.state.lock().scopes[index(client)].frozen
    }
    pub fn has_frozen(&self) -> bool {
        self.0
            .state
            .lock()
            .scopes
            .iter()
            .any(|v| v.frozen || v.resume_at.is_some())
    }
    /// Whether a response goes to `client`, up to its end.
    pub fn answering(&self, client: ClientId) -> bool {
        let s = self.0.state.lock();
        s.requests.values().any(|r| {
            r.scope == index(client) && matches!(r.phase, Phase::Streaming | Phase::Finishing)
        })
    }
    pub fn subscribe(&self) -> watch::Receiver<()> {
        self.0.changes.subscribe()
    }
    pub fn subscribe_control(&self) -> watch::Receiver<()> {
        self.0.control_changes.subscribe()
    }
    pub fn set(&self, frozen: bool) -> crate::storage::Result<View> {
        self.set_selected(None, frozen)
    }
    pub fn set_selected(
        &self,
        client: Option<ClientId>,
        frozen: bool,
    ) -> crate::storage::Result<View> {
        let mut s = self.0.state.lock();
        let selected = |i: usize| client.is_none_or(|c| index(c) == i);
        let mut changed = false;
        for i in 0..s.scopes.len() {
            if selected(i) {
                changed |= s.set_scope(i, frozen);
            }
        }
        if changed {
            self.0.control_changes.send_replace(());
            self.0.changes.send_replace(());
        }
        Ok(Self::view_locked(&s))
    }
    pub fn schedule(
        &self,
        client: ClientId,
        resume_at: Option<i64>,
        now: i64,
    ) -> crate::storage::Result<View> {
        let mut s = self.0.state.lock();
        let i = index(client);
        if let Some(at) = resume_at {
            let status = &s.statuses()[i];
            if !status.frozen || status.draining != 0 {
                return Err(crate::usage::model::failure("请在冻结完成后设置恢复时间"));
            }
            if at <= now {
                return Err(crate::usage::model::failure("恢复时间应晚于当前时间"));
            }
        }
        if s.scopes[i].resume_at != resume_at {
            s.scopes[i].resume_at = resume_at;
            self.0.changes.send_replace(());
        }
        Ok(Self::view_locked(&s))
    }
    pub fn next_resume(&self) -> Option<i64> {
        let s = self.0.state.lock();
        if !s.scopes.iter().any(|v| v.resume_at.is_some()) {
            return None;
        }
        let statuses = s.statuses();
        s.scopes
            .iter()
            .enumerate()
            .filter(|(i, _)| statuses[*i].draining == 0)
            .filter_map(|(_, v)| v.resume_at)
            .min()
    }
    pub fn resume_due(&self, now: i64) {
        let mut s = self.0.state.lock();
        if !s
            .scopes
            .iter()
            .any(|v| v.resume_at.is_some_and(|at| at <= now))
        {
            return;
        }
        let statuses = s.statuses();
        let mut changed = false;
        for (i, status) in statuses.iter().enumerate() {
            if status.draining == 0 && s.scopes[i].resume_at.is_some_and(|at| at <= now) {
                changed |= s.set_scope(i, false);
            }
        }
        if changed {
            self.0.control_changes.send_replace(());
            self.0.changes.send_replace(());
        }
    }
    pub fn next_reminder(&self) -> Option<Instant> {
        let s = self.0.state.lock();
        (0..N).filter_map(|i| s.reminder(i)).min()
    }
    /// The clients whose freeze the user is to be reminded of now.
    pub fn take_reminders(&self) -> Vec<ClientId> {
        let mut s = self.0.state.lock();
        let now = Instant::now();
        let mut due = Vec::new();
        for (i, &client) in CLIENTS.iter().enumerate() {
            if s.reminder(i).is_some_and(|at| at <= now) {
                s.scopes[i].reminded = true;
                due.push(client);
            }
        }
        due
    }
    pub fn request(&self, client: ClientId) -> Ticket {
        let mut s = self.0.state.lock();
        s.next += 1;
        let id = s.next;
        s.requests.insert(
            id,
            Request {
                scope: index(client),
                phase: Phase::Receiving,
                paused: Duration::ZERO,
                paused_since: None,
            },
        );
        self.0.changes.send_replace(());
        Ticket(Arc::new(Entry {
            gate: self.clone(),
            id,
        }))
    }
}
struct Entry {
    gate: Gate,
    id: u64,
}
impl Drop for Entry {
    fn drop(&mut self) {
        let removed = self.gate.0.state.lock().requests.remove(&self.id);
        if removed.is_some_and(|r| r.phase != Phase::Done) {
            self.gate.0.changes.send_replace(());
        }
    }
}
#[derive(Clone)]
pub struct Ticket(Arc<Entry>);
pub async fn changed(receiver: &mut Option<watch::Receiver<()>>) {
    if let Some(receiver) = receiver {
        let _ = receiver.changed().await;
    } else {
        std::future::pending::<()>().await;
    }
}
impl Ticket {
    fn phase(&self, phase: Phase) {
        let mut s = self.0.gate.0.state.lock();
        let scopes = s.scopes.each_ref().map(|v| v.frozen);
        if let Some(r) = s.requests.get_mut(&self.0.id) {
            if r.phase == phase || r.phase == Phase::Done {
                return;
            }
            r.resume_clock();
            r.phase = phase;
            if scopes[r.scope] && phase == Phase::Waiting {
                r.paused_since = Some(Instant::now());
            }
            self.0.gate.0.changes.send_replace(());
        }
    }
    pub fn waiting(&self) {
        self.phase(Phase::Waiting);
    }
    pub fn streaming(&self) {
        self.phase(Phase::Streaming);
    }
    pub fn finishing(&self) {
        self.phase(Phase::Finishing);
    }
    pub fn finish(&self) {
        self.phase(Phase::Done);
    }
    pub fn paused(&self) -> bool {
        let s = self.0.gate.0.state.lock();
        s.requests
            .get(&self.0.id)
            .is_some_and(|r| s.scopes[r.scope].frozen && r.phase == Phase::Waiting)
    }
    pub fn paused_for(&self) -> Duration {
        self.0
            .gate
            .0
            .state
            .lock()
            .requests
            .get(&self.0.id)
            .map_or(Duration::ZERO, Request::paused_for)
    }
    /// Changes of what is frozen, the only ones of other requests that bear
    /// on how long this one may wait.
    pub fn subscribe_control(&self) -> watch::Receiver<()> {
        self.0.gate.subscribe_control()
    }
    /// Admission and freeze edits share the same lock; only already granted work drains.
    pub fn dispatch(&self) -> bool {
        let mut s = self.0.gate.0.state.lock();
        let Some(scope) = s.requests.get(&self.0.id).map(|r| r.scope) else {
            return false;
        };
        if s.scopes[scope].frozen {
            return false;
        }
        let r = s.requests.get_mut(&self.0.id).unwrap();
        r.resume_clock();
        r.phase = Phase::Headers;
        self.0.gate.0.changes.send_replace(());
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test(start_paused = true)]
    async fn platform_freeze_and_timed_resume_are_independent() {
        let gate = Gate::default();
        let mut tickets = Vec::new();
        for &client in CLIENTS {
            let ticket = gate.request(client);
            ticket.waiting();
            tickets.push(ticket);
        }
        gate.set_selected(Some(ClientId::Codex), true).unwrap();
        assert!(gate.view().partial);
        assert!(!gate.view().frozen);
        assert!(!tickets[0].dispatch());
        for ticket in &tickets[1..] {
            assert!(ticket.dispatch());
            ticket.finish();
        }
        gate.schedule(ClientId::Codex, Some(60_000), 0).unwrap();
        gate.set(true).unwrap();
        assert!(gate.view().frozen);
        assert_eq!(gate.next_resume(), Some(60_000));
        assert_eq!(gate.view().clients[0].resume_at, Some(60_000));
        gate.schedule(ClientId::Claude, Some(120_000), 0).unwrap();
        gate.schedule(ClientId::Claude, Some(180_000), 0).unwrap();
        gate.schedule(ClientId::Claude, None, 0).unwrap();
        tokio::time::advance(Duration::from_secs(90)).await;
        gate.resume_due(90_000);
        assert!(!gate.is_frozen(ClientId::Codex));
        assert!(gate.is_frozen(ClientId::Claude));
        assert_eq!(tickets[0].paused_for(), Duration::from_secs(90));
        assert!(tickets[0].dispatch());
        tickets[0].finish();
        gate.schedule(ClientId::Grok, Some(300_000), 90_000)
            .unwrap();
        gate.set(false).unwrap();
        assert_eq!(gate.next_resume(), None);
        assert!(gate
            .view()
            .clients
            .iter()
            .all(|c| !c.status.frozen && c.resume_at.is_none()));
    }
    #[test]
    fn schedule_requires_finished_freeze_and_a_future_time() {
        let gate = Gate::default();
        assert!(gate.schedule(ClientId::Codex, Some(2000), 1000).is_err());
        let active = gate.request(ClientId::Codex);
        assert!(active.dispatch());
        gate.set_selected(Some(ClientId::Codex), true).unwrap();
        assert!(gate.schedule(ClientId::Codex, Some(2000), 1000).is_err());
        active.finish();
        assert!(gate.schedule(ClientId::Codex, Some(1000), 1000).is_err());
        gate.schedule(ClientId::Codex, Some(2000), 1000).unwrap();
        gate.set_selected(Some(ClientId::Codex), false).unwrap();
        assert_eq!(gate.next_resume(), None);
        assert!(!Gate::default().view().frozen);
    }
    #[tokio::test(start_paused = true)]
    async fn a_drain_is_waited_for_and_waiting_time_is_excluded() {
        let gate = Gate::default();
        let current = gate.request(ClientId::Codex);
        current.waiting();
        assert!(current.dispatch());
        current.streaming();
        let queued = gate.request(ClientId::Codex);
        queued.waiting();
        let view = gate.set(true).unwrap();
        assert_eq!((view.draining, view.streaming, view.queued), (1, 1, 1));
        assert!(!queued.dispatch());
        tokio::time::advance(Duration::from_secs(3600)).await;
        assert_eq!(queued.paused_for(), Duration::from_secs(3600));
        assert_eq!(current.paused_for(), Duration::ZERO);
        current.finishing();
        assert_eq!(gate.view().draining, 1);
        current.finish();
        assert_eq!(gate.view().draining, 0);
        gate.set(false).unwrap();
        assert!(queued.dispatch());
        drop(queued);
        assert_eq!(gate.view().draining, 0);
    }
    #[tokio::test(start_paused = true)]
    async fn a_thaw_does_not_wait_for_the_drain() {
        let gate = Gate::default();
        gate.set_selected(Some(ClientId::Codex), true).unwrap();
        gate.schedule(ClientId::Codex, Some(60_000), 0).unwrap();
        let sent = gate.request(ClientId::Claude);
        assert!(sent.dispatch());
        sent.streaming();
        let queued = gate.request(ClientId::Claude);
        queued.waiting();
        let view = gate.set(true).unwrap();
        assert_eq!((view.draining, view.queued), (1, 1));
        tokio::time::advance(Duration::from_secs(20)).await;

        // Codex' own time to go on goes with the thaw of them all.
        let view = gate.set(false).unwrap();
        assert!(!view.frozen && !view.partial);
        assert!(view.clients.iter().all(|c| c.resume_at.is_none()));
        assert_eq!((view.streaming, view.waiting, view.queued), (1, 1, 0));
        // What was sent goes on, and what waited is let go and timed again.
        assert!(!sent.paused() && !queued.paused());
        tokio::time::advance(Duration::from_secs(10)).await;
        assert_eq!(queued.paused_for(), Duration::from_secs(20));
        assert_eq!(sent.paused_for(), Duration::ZERO);
        assert!(queued.dispatch());
        sent.finishing();
        sent.finish();
        assert_eq!(gate.view().draining, 1);
        queued.finish();
        assert_eq!(gate.view().draining, 0);
    }
    #[tokio::test(start_paused = true)]
    async fn a_freeze_that_holds_a_request_for_long_is_reminded_of_once() {
        let minutes = |n: u64| Duration::from_secs(n * 60);
        let gate = Gate::default();
        gate.set(true).unwrap();
        // Nothing waits, so there is nothing to be reminded of.
        assert_eq!(gate.next_reminder(), None);
        let cancelled = gate.request(ClientId::Codex);
        cancelled.waiting();
        tokio::time::advance(minutes(1)).await;
        let held = gate.request(ClientId::Codex);
        held.waiting();
        let other = gate.request(ClientId::Claude);
        other.waiting();
        assert_eq!(gate.next_reminder(), Some(Instant::now() + minutes(4)));
        // It goes by those that still wait, and not by a client that goes on
        // by itself.
        drop(cancelled);
        gate.schedule(ClientId::Claude, Some(1), 0).unwrap();
        assert_eq!(gate.next_reminder(), Some(Instant::now() + minutes(5)));
        tokio::time::advance(minutes(4)).await;
        assert!(gate.take_reminders().is_empty());
        tokio::time::advance(minutes(1)).await;
        assert_eq!(gate.take_reminders(), [ClientId::Codex]);
        assert!(gate.take_reminders().is_empty());
        assert_eq!(gate.next_reminder(), None);
        // The next freeze is another.
        gate.set(false).unwrap();
        assert_eq!(gate.next_reminder(), None);
        gate.set_selected(Some(ClientId::Codex), true).unwrap();
        assert_eq!(gate.next_reminder(), Some(Instant::now() + minutes(5)));
    }
    #[test]
    fn cancelled_waiter_is_removed_and_idle_connections_are_not_requests() {
        let gate = Gate::default();
        gate.set(true).unwrap();
        let request = gate.request(ClientId::Codex);
        assert_eq!(gate.view().draining, 1);
        request.waiting();
        assert_eq!(gate.view().queued, 1);
        drop(request);
        assert_eq!(gate.view().queued, 0);
        assert_eq!(gate.view().draining, 0);
    }
}

#[cfg(test)]
#[test]
fn control_subscribers_only_wake_on_freeze_and_thaw() {
    let gate = Gate::default();
    let mut control = gate.subscribe_control();
    let mut traffic = gate.subscribe();
    let ticket = gate.request(ClientId::Codex);
    ticket.waiting();
    ticket.dispatch();
    ticket.streaming();
    ticket.finishing();
    ticket.finish();
    drop(ticket);
    assert!(!control.has_changed().unwrap());
    assert!(traffic.has_changed().unwrap());
    traffic.borrow_and_update();
    gate.set_selected(Some(ClientId::Codex), true).unwrap();
    assert!(control.has_changed().unwrap());
    control.borrow_and_update();
    assert!(traffic.has_changed().unwrap());
    gate.schedule(ClientId::Codex, Some(2000), 1000).unwrap();
    assert!(!control.has_changed().unwrap());
    gate.resume_due(2000);
    assert!(control.has_changed().unwrap());
    control.borrow_and_update();
    gate.set_selected(Some(ClientId::Codex), false).unwrap();
    assert!(!control.has_changed().unwrap());
}
