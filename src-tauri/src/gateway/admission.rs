//! Request slots and bounded FIFO admission. Behavior informed by Sub2API
//! a3eb7ef3 concurrency_service / account scheduler; independently implemented in Rust.
use super::rpm::Ledger;
use super::{
    ability::{Learned, Needs},
    circuit::{Circuit, Health},
    health_settlement::Permits,
    model::{Ability, AbilityMode, Provider, RetryClass},
    routing::Requirement,
    Route,
};
use parking_lot::Mutex;
use std::{
    collections::{BTreeMap, HashMap, VecDeque},
    sync::Arc,
    time::Duration,
};
use tokio::{
    sync::{broadcast, Notify},
    time::Instant,
};

#[derive(Clone)]
pub struct Scheduler(Arc<Shared>);
/// Whether a provider can take a request right now, in the order admission
/// checks it. Admission, the failure preview and the failover evidence all
/// read this one rule.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Gate {
    Ready,
    /// The circuit is unavailable; seconds until it may recover, or none
    /// while only a reset opens it.
    Health(Option<u64>),
    Capacity,
    Rpm(Duration),
    /// The provider rate-limited a request and is sent nothing for a while.
    Rest(Duration),
}
struct Shared {
    state: Mutex<State>,
    wake: Notify,
    events: broadcast::Sender<()>,
    /// What the providers were seen not to serve. Taken after `state`
    /// where both are.
    learned: Learned,
}
struct WaitingEntry {
    ticket: u64,
    /// The providers it queues for: the ones that may take it now.
    providers: Vec<String>,
    /// Every provider it came with. One that is not among `providers` it is
    /// held out of, by that provider's health where nothing else rules it out.
    routes: Vec<String>,
    wake: Arc<Notify>,
}
#[derive(Default)]
struct State {
    running: bool,
    manual: bool,
    selected: Option<String>,
    epoch: u64,
    next: u64,
    limits: HashMap<String, u32>,
    order: HashMap<String, usize>,
    queued: std::collections::HashSet<String>,
    versions: HashMap<String, String>,
    rpm_limits: HashMap<String, u32>,
    models: HashMap<String, Option<Vec<String>>>,
    /// The abilities each provider is set to, as they are now.
    abilities: HashMap<String, BTreeMap<Ability, AbilityMode>>,
    intake: HashMap<String, (bool, bool)>,
    active: HashMap<String, usize>,
    rpm: Ledger,
    waiting: VecDeque<WaitingEntry>,
    capacity_waits: HashMap<u64, Wait>,
    resets: HashMap<String, u64>,
    /// Endless-mode retry timing of each provider.
    paces: HashMap<String, Pace>,
    /// When each endless provider last rate-limited a request.
    limited: HashMap<String, Instant>,
    /// The share every retry gets instead of a random one.
    fixed_share: Option<f64>,
}
impl State {
    fn head_waiter(&self, provider_id: &str) -> Option<Arc<Notify>> {
        self.waiting
            .iter()
            .find(|entry| entry.providers.iter().any(|p| p == provider_id))
            .map(|entry| entry.wake.clone())
    }
    fn mode_eligible(&self, id: &str) -> bool {
        if self.manual {
            self.selected.as_deref() == Some(id)
        } else {
            self.queued.contains(id)
        }
    }
}
/// A request waiting out a delay outside the admission queue.
struct Wait {
    provider: String,
    until: Instant,
    kind: WaitKind,
    /// An endless retry, whose release time follows the provider's pace.
    hit: Option<Hit>,
    /// The reset of its provider this retry was spaced out for instead of
    /// sent at once.
    spaced: Option<u64>,
}
/// The failure an endless retry waits out.
#[derive(Clone, Copy)]
struct Hit {
    at: Instant,
    class: RetryClass,
    /// The retry's own share, in [0, 1), of the stretch a wait may take. It
    /// is drawn once, so that a change of pace moves the retry no further.
    share: f64,
}
impl Wait {
    /// A risk-control or rate-limit retry, whose wait follows the load.
    fn paced(&self) -> bool {
        self.hit.is_some_and(|hit| hit.class != RetryClass::Normal)
    }
}
/// The longest a retry's wait is stretched, as a share of the wait.
const STRETCH: f64 = 0.2;
/// How an endless provider spaces its retries, in seconds for each class.
#[derive(Clone, Copy, PartialEq)]
struct Pace {
    risk: u64,
    limit: u64,
    normal: u64,
    intensity: u8,
    /// Seconds the provider is sent nothing after a rate limit; 0 for none.
    rest: u64,
}
impl Pace {
    fn of(provider: &Provider) -> Self {
        // A day at most, whatever the store holds: the wait is added to a clock.
        let seconds = |saved: u64| saved.clamp(1, 86_400);
        Self {
            risk: seconds(provider.upstream_retry_seconds),
            limit: seconds(provider.limit_retry_seconds()),
            normal: seconds(provider.normal_retry_seconds),
            intensity: provider.retry_intensity(),
            rest: provider.limit_rest_seconds().min(86_400),
        }
    }
    /// How much longer than computed a retry with random `share` waits: up
    /// to a fifth, so that retries do not return on a fixed beat. Never
    /// shorter, and intensity 0 keeps every wait exactly as set.
    fn stretch(self, share: f64) -> f64 {
        if self.intensity == 0 {
            1.0
        } else {
            1.0 + STRETCH * share
        }
    }
    /// When a retry with `share` may go out after the rate limit at `limited`.
    fn rested(self, limited: Instant, share: f64) -> Instant {
        limited + Duration::from_secs(self.rest).mul_f64(self.stretch(share))
    }
    fn base(self, class: RetryClass) -> u64 {
        match class {
            RetryClass::Risk => self.risk,
            RetryClass::Limit => self.limit,
            RetryClass::Normal => self.normal,
        }
    }
    /// The wait of a risk-control or rate-limit retry while `load` requests
    /// press on the provider, as a share of the class's base:
    ///
    /// - two ninths for every request past the second, kept between a fifth
    ///   and five thirds: up to three requests wait about a fifth, to notice
    ///   a recovery soon; the base falls between six and seven; ten or more
    ///   wait five thirds;
    /// - a fifteenth for every request once that is longer, past twenty-five,
    ///   so a crowd's retries never reach the provider closer together than
    ///   a fifteenth of the base.
    ///
    /// The intensity is the exponent in fifths: 0 keeps the base, 5 gives the
    /// shares above and 10 their squares. Never under a second.
    fn paced_delay(self, class: RetryClass, load: usize) -> Duration {
        let load = load.max(1) as f64;
        let reference = (2.0 * (load - 2.0) / 9.0)
            .clamp(0.2, 5.0 / 3.0)
            .max(load / 15.0);
        let factor = reference.powf(f64::from(self.intensity) / 5.0);
        Duration::from_secs_f64(self.base(class) as f64 * factor).max(Duration::from_secs(1))
    }
}
#[derive(Clone)]
pub struct CapacitySource {
    pub provider_id: String,
    pub reset_generation: u64,
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum WaitKind {
    Capacity,
    ExistingCapacity,
    Websocket,
    Transient,
}
#[derive(serde::Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct CapacityRetry {
    pub provider_id: String,
    pub retry_in: u64,
    pub existing_owner: bool,
}
pub struct Slot {
    scheduler: Scheduler,
    id: String,
}
/// An endless retry's place among its provider's retries.
pub(super) struct Retry {
    place: CapacityWait,
    source: CapacitySource,
    epoch: u64,
}

struct RpmReservation {
    scheduler: Scheduler,
    id: String,
    token: u64,
    sent: bool,
}

struct Waiting {
    scheduler: Scheduler,
    ticket: u64,
}
struct CapacityWait {
    scheduler: Scheduler,
    ticket: u64,
}
pub struct Admission {
    pub handoff_wait: Option<crate::usage::model::RoutingDecision>,
    pub route: Route,
    pub permits: Permits,
    pub slot: Slot,
    rpm: Option<RpmReservation>,
    pub reset_generation: u64,
}
#[derive(Debug, PartialEq)]
pub enum Rejected {
    Reconnect,
    Stopped,
    Unavailable,
    Full,
    Timeout,
    Cooling(u64),
    Model,
    Policy,
    RateLimited(u64),
}
pub struct Budget {
    pub traffic: Option<super::freeze::Ticket>,
    pub handoff_owner: Option<String>,
    pub capacity_owner: Option<String>,
    pub reconnect_from: Option<String>,
    remaining: Duration,
    protected_capacity: bool,
    /// The request waits for its providers without a queue deadline.
    endless: bool,
    fixed_provider: bool,
    intake: Option<(super::compaction::Intake, Option<String>)>,
    /// The abilities the request needs of its provider.
    needs: Needs,
}
impl Admission {
    /// Marks the request as sent; an unsent admission returns its RPM budget on drop.
    pub fn commit_rpm(&mut self) {
        if let Some(rpm) = self.rpm.as_mut() {
            rpm.sent = true;
        }
    }
}
impl Drop for RpmReservation {
    fn drop(&mut self) {
        if self.sent {
            return;
        }
        let target = {
            let mut s = self.scheduler.0.state.lock();
            s.rpm.refund(&self.id, self.token);
            s.head_waiter(&self.id)
        };
        if let Some(wake) = target {
            wake.notify_one();
        }
        let _ = self.scheduler.0.events.send(());
    }
}
impl Budget {
    /// A thread that follows its owner may only move to a handoff receiver.
    pub fn follow(&mut self, lease: Option<&super::compaction::Lease>) {
        if let Some(lease) = lease.filter(|lease| lease.follows_owner()) {
            self.handoff_owner = lease.handoff.then(|| lease.owner.clone()).flatten();
        }
    }

    pub(super) fn set_intake(&mut self, intake: super::compaction::Intake, owner: Option<String>) {
        self.intake = Some((intake, owner));
    }
    pub fn protect_capacity(&mut self) {
        self.protected_capacity = true;
    }
    pub(super) fn set_endless(&mut self, endless: bool) {
        self.endless = endless;
    }
    /// Admits the request only to a provider that may serve `needs`.
    pub(super) fn set_needs(&mut self, needs: Needs) {
        self.needs = needs;
    }
    /// Starts the queue wait over; what the request is bound to stays.
    pub(super) fn restart(&mut self, seconds: u64) {
        self.remaining = Duration::from_secs(seconds);
    }
    pub fn pin_provider(&mut self) {
        self.fixed_provider = true;
        self.capacity_owner = None;
        self.reconnect_from = None;
        self.intake = None;
    }
    /// Fixes the request to its provider while requiring live mode eligibility.
    pub fn hold_provider(&mut self) {
        self.pin_provider();
    }
    pub fn new(seconds: u64) -> Self {
        Self {
            traffic: None,
            handoff_owner: None,
            capacity_owner: None,
            reconnect_from: None,
            remaining: Duration::from_secs(seconds),
            protected_capacity: false,
            endless: false,
            fixed_provider: false,
            intake: None,
            needs: Needs::NONE,
        }
    }
}
pub(super) struct ViewData {
    pub active: HashMap<String, usize>,
    pub waiting: usize,
    pub rpm: Vec<(usize, u64, bool)>,
    pub capacity: Vec<CapacityRetry>,
    pub websocket: Vec<CapacityRetry>,
    pub transient: Vec<CapacityRetry>,
}
impl Scheduler {
    pub fn new(events: broadcast::Sender<()>) -> Self {
        Self(Arc::new(Shared {
            state: Mutex::new(State {
                // Tests keep exact waits unless they set a share themselves.
                fixed_share: cfg!(test).then_some(0.0),
                ..State::default()
            }),
            wake: Notify::new(),
            events,
            learned: Learned::default(),
        }))
    }
    /// What the providers were seen not to serve.
    pub(super) fn learned(&self) -> &Learned {
        &self.0.learned
    }
    /// A provider removed from the configuration has no slot to give.
    fn available(s: &State, id: &str) -> bool {
        s.limits.get(id).is_some_and(|limit| {
            *limit == 0 || s.active.get(id).copied().unwrap_or(0) < *limit as usize
        })
    }

    pub(super) fn configure_store(&self, store: &super::model::Store, running: bool) {
        self.configure_mode(
            &store.providers,
            &store.mode,
            store.selected.as_deref(),
            running,
        );
    }

    #[cfg(test)]
    pub fn configure(&self, providers: &[Provider], running: bool) {
        self.configure_mode(providers, "auto", None, running);
    }

    pub(super) fn configure_mode(
        &self,
        providers: &[Provider],
        mode: &str,
        selected: Option<&str>,
        running: bool,
    ) {
        let mut s = self.0.state.lock();
        let manual = mode == "manual";
        let next_queued: std::collections::HashSet<_> = providers
            .iter()
            .filter(|p| p.queued)
            .map(|p| p.id.clone())
            .collect();
        let next_eligible = |id: &str| {
            if manual {
                selected == Some(id)
            } else {
                next_queued.contains(id)
            }
        };
        // A provider whose connection alone changed keeps its retries spaced;
        // losing mode/queue/selection eligibility advances resets immediately.
        let changed: Vec<_> = s
            .versions
            .iter()
            .filter_map(|(id, version)| {
                let provider = providers.iter().find(|p| &p.id == id);
                let kept = provider.is_some_and(|p| {
                    p.queued == s.queued.contains(id) && s.mode_eligible(id) == next_eligible(id)
                });
                (!kept || provider.is_some_and(|p| p.version != *version))
                    .then(|| (id.clone(), kept))
            })
            .collect();
        // What a provider was seen not to serve is forgotten when it is
        // edited: its version or the abilities it is set to change, or it
        // is taken away.
        for (id, modes) in &s.abilities {
            if providers
                .iter()
                .find(|p| &p.id == id)
                .is_none_or(|p| &p.abilities != modes || s.versions.get(id) != Some(&p.version))
            {
                self.0.learned.clear(id);
            }
        }
        s.abilities = providers
            .iter()
            .map(|p| (p.id.clone(), p.abilities.clone()))
            .collect();
        let mut respaced = Vec::new();
        for (id, kept) in changed {
            *s.resets.entry(id.clone()).or_default() += 1;
            if kept {
                respaced.push(id);
            }
        }
        s.manual = manual;
        s.selected = selected.map(str::to_owned);
        s.versions = providers
            .iter()
            .map(|p| (p.id.clone(), p.version.clone()))
            .collect();
        s.rpm
            .retain_providers(|id| providers.iter().any(|p| p.id == id));
        if s.running != running {
            s.epoch += 1;
            s.limited.clear();
        }
        s.running = running;
        s.limits = providers
            .iter()
            .map(|p| (p.id.clone(), p.max_concurrency))
            .collect();
        s.rpm_limits = providers
            .iter()
            .map(|p| (p.id.clone(), p.max_rpm))
            .collect();
        s.models = providers
            .iter()
            .map(|p| (p.id.clone(), p.allowed_models.clone()))
            .collect();
        s.intake = providers
            .iter()
            .map(|p| {
                (
                    p.id.clone(),
                    (p.handoff_after_compaction, p.take_new_threads),
                )
            })
            .collect();
        s.order = providers
            .iter()
            .enumerate()
            .map(|(i, p)| (p.id.clone(), i))
            .collect();
        s.queued = next_queued;
        let paces: HashMap<_, _> = providers
            .iter()
            .map(|p| (p.id.clone(), Pace::of(p)))
            .collect();
        let repaced: Vec<_> = paces
            .iter()
            .filter(|(id, pace)| s.paces.get(*id).is_some_and(|old| old != *pace))
            .map(|(id, _)| id.clone())
            .collect();
        s.limited.retain(|id, _| paces.contains_key(id));
        s.active.retain(|_, n| *n > 0);
        s.resets.retain(|id, _| paces.contains_key(id));
        s.paces = paces;
        let now = Instant::now();
        for id in repaced {
            Self::repace(&mut s, &id, now, true);
        }
        for id in respaced {
            Self::respace(&mut s, &id, now);
        }
        drop(s);
        self.signal();
    }
    /// When the provider's rest after its last rate limit is over.
    fn rested(s: &State, id: &str) -> Option<Instant> {
        Some(*s.limited.get(id)? + Duration::from_secs(s.paces.get(id)?.rest))
    }
    /// How much longer the provider is sent nothing.
    fn resting(s: &State, id: &str, now: Instant) -> Option<Duration> {
        Self::rested(s, id)
            .filter(|rested| *rested > now)
            .map(|rested| rested - now)
    }
    /// Requests pressing on the provider: the ones it is serving and the ones
    /// waiting out an endless retry. A provider that rejects more often has
    /// more of them waiting, so the count follows how often it pushes back.
    fn load(s: &State, id: &str) -> usize {
        let waiting = s
            .capacity_waits
            .values()
            .filter(|wait| wait.provider == id && wait.hit.is_some())
            .count();
        s.active.get(id).copied().unwrap_or(0) + waiting
    }
    /// When the retry of `hit` goes out.
    ///
    /// A risk-control or rate-limit retry waits its paced delay and then
    /// takes the first opening that is a share of that delay away from every
    /// such retry the provider has `scheduled` (in ascending order): a crowd
    /// does not return at once, and a short interval is not held behind a
    /// long one. Any other retry waits the normal interval.
    ///
    /// None goes out before the provider has rested from the rate limit at
    /// `limited`. The retry's own stretch lengthens its wait and its rest
    /// alike; intensity 0 keeps the plain intervals.
    fn release(
        pace: Pace,
        hit: Hit,
        load: usize,
        limited: Option<Instant>,
        now: Instant,
        scheduled: &[Instant],
    ) -> Instant {
        let stretch = pace.stretch(hit.share);
        let rested = limited.map(|limited| pace.rested(limited, hit.share));
        let rested = |release: Instant| rested.map_or(release, |rested| release.max(rested));
        if hit.class == RetryClass::Normal {
            return rested(hit.at + Duration::from_secs(pace.normal).mul_f64(stretch));
        }
        let delay = pace.paced_delay(hit.class, load).mul_f64(stretch);
        // A retry overdue under an edited pace still takes its turn.
        let mut release = rested((hit.at + delay).max(now));
        if pace.intensity == 0 {
            return release;
        }
        let gap = delay.div_f64(load.max(1) as f64);
        for other in scheduled {
            if *other >= release + gap {
                break;
            }
            if *other + gap > release {
                release = *other + gap;
            }
        }
        release
    }
    /// Recomputes when the endless retries waiting on `id` go out, in the
    /// order they were hit: `all` of them after a change of pace, or else
    /// only the ones due before the provider has rested from a rate limit.
    /// The others keep their time, and the moved ones their distance to it.
    fn repace(s: &mut State, id: &str, now: Instant, all: bool) {
        let Some(pace) = s.paces.get(id).copied() else {
            return;
        };
        let load = Self::load(s, id);
        let limited = s.limited.get(id).copied();
        let mut waits: Vec<_> = s
            .capacity_waits
            .iter_mut()
            .filter_map(|(ticket, wait)| {
                let hit = wait.hit.filter(|_| wait.provider == id)?;
                Some((hit, *ticket, wait))
            })
            .collect();
        waits.sort_by_key(|(hit, ticket, _)| (hit.at, *ticket));
        let moved = |hit: Hit, until: Instant| {
            all || limited.is_some_and(|limited| until < pace.rested(limited, hit.share))
        };
        let mut scheduled: Vec<_> = waits
            .iter()
            .filter(|(hit, _, wait)| wait.paced() && !moved(*hit, wait.until))
            .map(|(_, _, wait)| wait.until)
            .collect();
        scheduled.sort_unstable();
        for (hit, _, wait) in waits {
            if !moved(hit, wait.until) {
                continue;
            }
            wait.until = Self::release(pace, hit, load, limited, now, &scheduled);
            if wait.paced() {
                let place = scheduled.partition_point(|other| *other <= wait.until);
                scheduled.insert(place, wait.until);
            }
        }
    }
    /// The provider's connection changed, so its risk-control and rate-limit
    /// retries need not wait their failures out: they go out from `now` in
    /// the order they were hit, each its usual gap after the one before.
    /// Intensity 0 spaces nothing, and every retry is sent at once.
    fn respace(s: &mut State, id: &str, now: Instant) {
        let Some(pace) = s.paces.get(id).copied().filter(|pace| pace.intensity > 0) else {
            return;
        };
        let load = Self::load(s, id);
        let generation = s.resets.get(id).copied().unwrap_or(0);
        let mut waits: Vec<_> = s
            .capacity_waits
            .iter_mut()
            .filter(|(_, wait)| wait.provider == id && wait.paced())
            .filter_map(|(ticket, wait)| Some((wait.hit?, *ticket, wait)))
            .collect();
        waits.sort_by_key(|(hit, ticket, _)| (hit.at, *ticket));
        let mut release = now;
        for (hit, _, wait) in waits {
            wait.until = release;
            wait.spaced = Some(generation);
            release += pace
                .paced_delay(hit.class, load)
                .mul_f64(pace.stretch(hit.share))
                .div_f64(load.max(1) as f64);
        }
    }
    /// Registers an endless retry on `source`'s provider and returns its place
    /// with the wait before it goes out. The caller still holds its slot, so
    /// the request itself counts towards the load. A retry the provider
    /// `limited` starts its rest over, for every retry already waiting too.
    pub(super) fn retry(
        &self,
        source: &CapacitySource,
        class: RetryClass,
        limited: bool,
    ) -> (Retry, Duration) {
        let mut s = self.0.state.lock();
        let now = Instant::now();
        let id = &source.provider_id;
        let pace = s.paces.get(id).copied().unwrap_or(Pace {
            risk: super::model::DEFAULT_UPSTREAM_RETRY_SECONDS,
            limit: super::model::DEFAULT_UPSTREAM_RETRY_SECONDS,
            normal: super::model::DEFAULT_NORMAL_RETRY_SECONDS,
            intensity: 0,
            rest: 0,
        });
        if limited && pace.rest > 0 {
            s.limited.insert(id.clone(), now);
            Self::repace(&mut s, id, now, false);
        }
        let hit = Hit {
            at: now,
            class,
            share: s.fixed_share.unwrap_or_else(random_share),
        };
        let load = Self::load(&s, id);
        let mut scheduled: Vec<_> = s
            .capacity_waits
            .values()
            .filter(|wait| wait.provider == *id && wait.paced())
            .map(|wait| wait.until)
            .collect();
        scheduled.sort_unstable();
        let until = Self::release(pace, hit, load, s.limited.get(id).copied(), now, &scheduled);
        s.next += 1;
        let ticket = s.next;
        s.capacity_waits.insert(
            ticket,
            Wait {
                provider: id.clone(),
                until,
                kind: WaitKind::Transient,
                hit: Some(hit),
                spaced: None,
            },
        );
        let epoch = s.epoch;
        drop(s);
        self.signal();
        (
            Retry {
                place: CapacityWait {
                    scheduler: self.clone(),
                    ticket,
                },
                source: source.clone(),
                epoch,
            },
            until.saturating_duration_since(now),
        )
    }
    pub(super) fn view_data(&self, providers: &[Provider]) -> ViewData {
        let mut s = self.0.state.lock();
        let active = s.active.clone();
        let waiting = s.waiting.len() + s.capacity_waits.len();
        let rpm = providers
            .iter()
            .map(|p| {
                let used = if p.max_rpm == 0 { 0 } else { s.rpm.used(&p.id) };
                let gate = s.rpm.gate(&p.id, p.max_rpm);
                (used, gate.map_or(0, seconds), gate.is_some())
            })
            .collect();
        let now = Instant::now();
        let collect_retries = |kinds: &[WaitKind]| -> Vec<CapacityRetry> {
            let mut result: Vec<_> = s
                .capacity_waits
                .values()
                .filter(|wait| kinds.contains(&wait.kind))
                .map(|wait| CapacityRetry {
                    provider_id: wait.provider.clone(),
                    existing_owner: wait.kind == WaitKind::ExistingCapacity,
                    retry_in: wait
                        .until
                        .saturating_duration_since(now)
                        .as_millis()
                        .div_ceil(1000) as u64,
                })
                .collect();
            result.sort_by(|a, b| {
                a.provider_id
                    .cmp(&b.provider_id)
                    .then(a.retry_in.cmp(&b.retry_in))
            });
            result
        };
        let capacity = collect_retries(&[WaitKind::Capacity, WaitKind::ExistingCapacity]);
        let websocket = collect_retries(&[WaitKind::Websocket]);
        let transient = collect_retries(&[WaitKind::Transient]);
        ViewData {
            active,
            waiting,
            rpm,
            capacity,
            websocket,
            transient,
        }
    }
    /// Sends counted in the current window and seconds until the next one fits.
    #[cfg(test)]
    pub fn rpm_status(&self, id: &str, limit: u32) -> (usize, u64, bool) {
        let mut s = self.0.state.lock();
        let used = if limit == 0 { 0 } else { s.rpm.used(id) };
        let gate = s.rpm.gate(id, limit);
        (used, gate.map_or(0, seconds), gate.is_some())
    }
    pub fn counts(&self) -> (HashMap<String, usize>, usize) {
        let s = self.0.state.lock();
        (s.active.clone(), s.waiting.len() + s.capacity_waits.len())
    }
    fn gate(s: &mut State, route: &Route, requirement: &Requirement) -> Gate {
        Self::gate_of(s, route, &route.health_for(requirement))
    }
    /// As `gate`, where the circuits of `route` were already read as `health`.
    fn gate_of(s: &mut State, route: &Route, health: &Health) -> Gate {
        let id = &route.provider.id;
        if !health.available {
            return Gate::Health(health.retry_seconds());
        }
        if !Self::available(s, id) {
            return Gate::Capacity;
        }
        let limit = s.rpm_limits.get(id).copied().unwrap_or_default();
        let rest = Self::resting(s, id, Instant::now());
        match s.rpm.gate(id, limit) {
            Some(delay) if rest.is_none_or(|rest| rest <= delay) => Gate::Rpm(delay),
            _ => rest.map_or(Gate::Ready, Gate::Rest),
        }
    }
    /// The gates of `routes` under one lock. It reserves nothing: a later
    /// admission checks again before it takes a slot.
    pub(super) fn peek(&self, routes: &[&Route], requirement: &Requirement) -> Vec<Gate> {
        let mut s = self.0.state.lock();
        routes
            .iter()
            .map(|route| Self::gate(&mut s, route, requirement))
            .collect()
    }
    #[cfg(test)]
    pub fn websocket_retries(&self) -> Vec<CapacityRetry> {
        self.retries(WaitKind::Websocket)
    }
    #[cfg(test)]
    pub fn transient_retries(&self) -> Vec<CapacityRetry> {
        self.retries(WaitKind::Transient)
    }
    #[cfg(test)]
    fn retries(&self, kind: WaitKind) -> Vec<CapacityRetry> {
        let s = self.0.state.lock();
        let mut result: Vec<_> = s
            .capacity_waits
            .values()
            .filter(|wait| wait.kind == kind)
            .map(|wait| CapacityRetry {
                provider_id: wait.provider.clone(),
                existing_owner: kind == WaitKind::ExistingCapacity,
                retry_in: wait
                    .until
                    .saturating_duration_since(Instant::now())
                    .as_millis()
                    .div_ceil(1000) as u64,
            })
            .collect();
        result.sort_by(|a, b| {
            a.provider_id
                .cmp(&b.provider_id)
                .then(a.retry_in.cmp(&b.retry_in))
        });
        result
    }
    pub async fn wait_capacity(
        &self,
        sources: &[CapacitySource],
        delay: Duration,
        max_waiting: usize,
    ) -> Result<(), Rejected> {
        self.wait_kind(sources, delay, max_waiting, WaitKind::Capacity)
            .await
    }
    pub fn capacity_source(&self, id: &str) -> CapacitySource {
        CapacitySource {
            provider_id: id.into(),
            reset_generation: self.0.state.lock().resets.get(id).copied().unwrap_or(0),
        }
    }
    pub async fn wait_owner_capacity(
        &self,
        sources: &[CapacitySource],
        delay: Duration,
        max_waiting: usize,
    ) -> Result<(), Rejected> {
        self.wait_kind(sources, delay, max_waiting, WaitKind::ExistingCapacity)
            .await
    }
    pub async fn wait_transient(
        &self,
        source: CapacitySource,
        delay: Duration,
        max_waiting: usize,
    ) -> Result<(), Rejected> {
        self.wait_kind(&[source], delay, max_waiting, WaitKind::Transient)
            .await
    }
    pub async fn wait_websocket(
        &self,
        id: &str,
        delay: Duration,
        max_waiting: usize,
    ) -> Result<(), Rejected> {
        let generation = self.0.state.lock().resets.get(id).copied().unwrap_or(0);
        self.wait_kind(
            &[CapacitySource {
                provider_id: id.into(),
                reset_generation: generation,
            }],
            delay,
            max_waiting,
            WaitKind::Websocket,
        )
        .await
    }
    async fn wait_kind(
        &self,
        sources: &[CapacitySource],
        delay: Duration,
        max_waiting: usize,
        kind: WaitKind,
    ) -> Result<(), Rejected> {
        let Some(until) = Instant::now().checked_add(delay) else {
            return Err(Rejected::Unavailable);
        };
        let (ticket, epoch, initial_mode) = {
            let mut s = self.0.state.lock();
            if !s.running {
                return Err(Rejected::Stopped);
            }
            if Self::was_reset(&s, sources) {
                return Ok(());
            }
            let ineligible = if kind == WaitKind::Capacity {
                !sources.is_empty() && sources.iter().all(|src| !s.mode_eligible(&src.provider_id))
            } else {
                sources.iter().any(|src| !s.mode_eligible(&src.provider_id))
            };
            if ineligible {
                return Ok(());
            }
            if s.waiting.len() + s.capacity_waits.len() >= max_waiting {
                return Err(Rejected::Full);
            }
            s.next += 1;
            let ticket = s.next;
            s.capacity_waits.insert(
                ticket,
                Wait {
                    provider: sources
                        .last()
                        .map(|s| s.provider_id.clone())
                        .unwrap_or_default(),
                    until,
                    kind,
                    hit: None,
                    spaced: None,
                },
            );
            (
                ticket,
                s.epoch,
                (s.manual, s.selected.clone(), s.queued.clone()),
            )
        };
        let _wait = CapacityWait {
            scheduler: self.clone(),
            ticket,
        };
        self.signal();
        loop {
            let notified = self.0.wake.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            {
                let s = self.0.state.lock();
                if !s.running || s.epoch != epoch {
                    return Err(Rejected::Stopped);
                }
                if Self::was_reset(&s, sources) {
                    return Ok(());
                }
                let release_early = if kind == WaitKind::Capacity {
                    (!sources.is_empty()
                        && sources.iter().all(|src| !s.mode_eligible(&src.provider_id)))
                        || s.manual != initial_mode.0
                        || s.selected != initial_mode.1
                        || s.queued != initial_mode.2
                } else {
                    sources.iter().any(|src| !s.mode_eligible(&src.provider_id))
                };
                if release_early {
                    return Ok(());
                }
            }
            tokio::select! {
                _ = notified => {},
                _ = tokio::time::sleep_until(until) => return Ok(()),
            }
        }
    }
    pub(super) fn capacity_current(&self, sources: &[CapacitySource]) -> bool {
        let s = self.0.state.lock();
        s.running && !Self::was_reset(&s, sources)
    }
    fn was_reset(state: &State, sources: &[CapacitySource]) -> bool {
        sources.iter().any(|source| {
            !state.paces.contains_key(&source.provider_id)
                || state.resets.get(&source.provider_id).copied().unwrap_or(0)
                    != source.reset_generation
        })
    }
    pub fn reset_provider(&self, id: &str, circuits: &[Circuit]) {
        // Same lock order as admission: slot state, then circuit. Capture the
        // reset generation with each reservation so a reset during an upstream
        // attempt cannot be lost before that attempt registers its wait.
        let mut state = self.0.state.lock();
        for circuit in circuits {
            circuit.reset();
        }
        state.limited.remove(id);
        *state.resets.entry(id.to_owned()).or_default() += 1;
        drop(state);
        self.signal();
    }
    pub fn signal(&self) {
        self.0.wake.notify_waiters();
        let _ = self.0.events.send(());
    }
    /// The permits of a request admitted to `id` are back. While a recovery
    /// probe is out its provider takes nothing else and gives no time to wait
    /// for, so the requests held out of it look again now: they queue for no
    /// provider that is not available, and a freed slot would not wake them.
    pub(super) fn settled(&self, id: &str) {
        let held: Vec<_> = self
            .0
            .state
            .lock()
            .waiting
            .iter()
            .filter(|entry| {
                entry.routes.iter().any(|route| route == id)
                    && !entry.providers.iter().any(|provider| provider == id)
            })
            .map(|entry| entry.wake.clone())
            .collect();
        for wake in held {
            wake.notify_one();
        }
    }
    /// Completes at the next signal, which every provider edit sends. Enabled
    /// before the caller reads what an edit changes, it misses none made
    /// between that reading and the wait.
    pub(super) fn signalled(&self) -> tokio::sync::futures::Notified<'_> {
        self.0.wake.notified()
    }
    pub async fn acquire_live(
        &self,
        routes: &[Route],
        max_waiting: usize,
        budget: &mut Budget,
        requirement: &Requirement,
        immediate: bool,
    ) -> Result<Admission, Rejected> {
        self.acquire_inner(
            routes,
            false,
            true,
            max_waiting,
            budget,
            requirement,
            immediate,
        )
        .await
    }
    #[cfg(test)]
    pub async fn acquire_for_immediate(
        &self,
        routes: &[Route],
        manual: bool,
        max_waiting: usize,
        budget: &mut Budget,
        requirement: &Requirement,
        immediate: bool,
    ) -> Result<Admission, Rejected> {
        self.acquire_inner(
            routes,
            manual,
            false,
            max_waiting,
            budget,
            requirement,
            immediate,
        )
        .await
    }
    #[allow(clippy::too_many_arguments)]
    async fn acquire_inner(
        &self,
        routes: &[Route],
        manual: bool,
        live_mode: bool,
        max_waiting: usize,
        budget: &mut Budget,
        requirement: &Requirement,
        immediate: bool,
    ) -> Result<Admission, Rejected> {
        let started = Instant::now();
        if let Some(traffic) = &budget.traffic {
            traffic.waiting();
        }
        let paused_before = budget
            .traffic
            .as_ref()
            .map_or(Duration::ZERO, |t| t.paused_for());
        let mut paused = Duration::ZERO;
        // Only a freeze or a thaw: other requests moving along change none of
        // the gates, and the circuits wake whoever they hold out themselves.
        let mut freeze_changes = budget.traffic.as_ref().map(|t| t.subscribe_control());
        let epoch = self.0.state.lock().epoch;
        let waiter_wake = Arc::new(Notify::new());
        let mut waiting: Option<Waiting> = None;
        // A wait the clock cannot hold has no deadline: it may be as long as
        // the cooldown of a provider, which the provider itself sets.
        let mut deadline = Instant::now().checked_add(budget.remaining);
        let mut cooling;
        let mut rate_retry;
        let result = 'admission: loop {
            if let Some(traffic) = &budget.traffic {
                let next = traffic.paused_for().saturating_sub(paused_before);
                deadline = deadline.and_then(|at| at.checked_add(next.saturating_sub(paused)));
                paused = next;
            }
            let next_wake;
            let notified = self.0.wake.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            let targeted = waiter_wake.notified();
            tokio::pin!(targeted);
            targeted.as_mut().enable();
            if budget.traffic.as_ref().is_some_and(|t| t.paused()) {
                {
                    let mut s = self.0.state.lock();
                    if !s.running || s.epoch != epoch {
                        break Err(Rejected::Stopped);
                    }
                    if waiting.is_none() {
                        if s.waiting.len() + s.capacity_waits.len() >= max_waiting {
                            break Err(Rejected::Full);
                        }
                        s.next += 1;
                        let ticket = s.next;
                        let ids: Vec<_> = routes.iter().map(|r| r.provider.id.clone()).collect();
                        s.waiting.push_back(WaitingEntry {
                            ticket,
                            providers: ids.clone(),
                            routes: ids,
                            wake: waiter_wake.clone(),
                        });
                        waiting = Some(Waiting {
                            scheduler: self.clone(),
                            ticket,
                        });
                        let _ = self.0.events.send(());
                    }
                }
                tokio::select! {
                    _ = notified => {},
                    _ = targeted => {},
                    _ = super::freeze::changed(&mut freeze_changes) => {},
                }
                continue;
            }
            {
                let mut s = self.0.state.lock();
                if !s.running || s.epoch != epoch {
                    break Err(Rejected::Stopped);
                }
                let is_manual = if live_mode { s.manual } else { manual };
                let matching: Vec<_> = routes
                    .iter()
                    .filter(|r| {
                        s.limits.contains_key(&r.provider.id)
                            && s.versions.get(&r.provider.id) == Some(&r.provider.version)
                            && if live_mode {
                                s.mode_eligible(&r.provider.id)
                            } else if is_manual {
                                s.selected.as_deref().is_none_or(|sel| sel == r.provider.id)
                            } else {
                                s.queued.contains(&r.provider.id)
                            }
                    })
                    .collect();
                if matching.is_empty() {
                    break Err(Rejected::Unavailable);
                }
                let matching: Vec<_> = matching
                    .into_iter()
                    .filter(|r| {
                        requirement.allows(s.models.get(&r.provider.id).and_then(|m| m.as_deref()))
                    })
                    .collect();
                if matching.is_empty() {
                    break Err(Rejected::Model);
                }
                // Read with the abilities each is set to now: an edit of
                // them leaves the provider's version as it was.
                let able = std::time::SystemTime::now();
                let matching: Vec<_> = matching
                    .into_iter()
                    .filter(|r| {
                        budget.needs.is_empty()
                            || s.abilities.get(&r.provider.id).is_some_and(|modes| {
                                self.0
                                    .learned
                                    .admits_as(&r.provider, modes, budget.needs, able)
                            })
                    })
                    .collect();
                if matching.is_empty() {
                    break Err(Rejected::Unavailable);
                }
                let mut eligible = matching;
                if let Some((intake, owner)) = &budget.intake {
                    eligible.retain(|r| {
                        owner.as_deref() == Some(&r.provider.id)
                            || s.intake.get(&r.provider.id).is_some_and(|(compact, new)| {
                                super::compaction::accepts_flags(*compact, *new, *intake)
                            })
                    });
                    if eligible.is_empty() {
                        break Err(Rejected::Policy);
                    }
                }
                if let Some(owner) = budget
                    .handoff_owner
                    .as_ref()
                    .filter(|_| !budget.fixed_provider)
                {
                    eligible.retain(|r| {
                        r.provider.id == *owner
                            || (s.order.get(&r.provider.id) < s.order.get(owner)
                                && s.intake
                                    .get(&r.provider.id)
                                    .is_some_and(|(compact, _)| *compact))
                    });
                    if eligible.is_empty() {
                        break Err(Rejected::Policy);
                    }
                }
                if (budget.protected_capacity || budget.handoff_owner.is_some())
                    && !budget.fixed_provider
                    && !is_manual
                {
                    eligible.sort_by_key(|r| {
                        let preferred =
                            budget.intake.as_ref().is_some_and(|(intake, _)| {
                                *intake == super::compaction::Intake::NewThread
                            }) && s.intake.get(&r.provider.id).is_some_and(|(_, new)| *new);
                        (
                            !preferred,
                            s.order.get(&r.provider.id).copied().unwrap_or(usize::MAX),
                        )
                    });
                }
                if let Some(owner) = &budget.capacity_owner {
                    eligible.retain(|r| {
                        r.provider.id == *owner
                            || s.order
                                .get(&r.provider.id)
                                .zip(s.order.get(owner))
                                .is_some_and(|(candidate, owner)| candidate > owner)
                    });
                    let Some(route) = eligible.iter().find(|r| r.provider.id == *owner) else {
                        break Err(Rejected::Unavailable);
                    };
                    let rpm_limit = s.rpm_limits.get(owner).copied().unwrap_or_default();
                    let rpm_blocked = s.rpm.gate(owner, rpm_limit).is_some()
                        || Self::resting(&s, owner, Instant::now()).is_some();
                    if !route.health_for(requirement).available
                        || rpm_blocked
                        || Self::available(&s, owner)
                    {
                        eligible.retain(|r| r.provider.id == *owner);
                    }
                }
                // The circuits are read once: the timer, the queue entry and
                // the gates of this round all go by the same reading.
                let healths: Vec<Health> = eligible
                    .iter()
                    .map(|route| route.health_for(requirement))
                    .collect();
                let healthy = || {
                    eligible
                        .iter()
                        .zip(&healths)
                        .filter(|(_, health)| health.available)
                        .map(|(route, _)| &route.provider.id)
                };
                let mut any_ready = false;
                let now = Instant::now();
                let rested = eligible
                    .iter()
                    .filter_map(|r| Self::rested(&s, &r.provider.id))
                    .filter(|rested| *rested > now)
                    .min();
                next_wake = healths
                    .iter()
                    .filter_map(|health| {
                        health
                            .retry_seconds()
                            .filter(|seconds| *seconds > 0)
                            .and_then(|seconds| now.checked_add(Duration::from_secs(seconds)))
                    })
                    .chain(
                        eligible
                            .iter()
                            .filter_map(|r| s.rpm.next_change(&r.provider.id)),
                    )
                    .chain(rested)
                    .min();
                let mut retry_in: Option<u64> = None;
                rate_retry = None;
                let ticket = waiting.as_ref().map(|w| w.ticket);
                let mut released_wakes: Vec<Arc<Notify>> = Vec::new();
                if let Some(ticket) = ticket {
                    if let Some(pos) = s.waiting.iter().position(|e| e.ticket == ticket) {
                        let unchanged = {
                            let mut avail = healthy();
                            let current = &s.waiting[pos].providers;
                            current.iter().all(|id| avail.next() == Some(id))
                                && avail.next().is_none()
                        };
                        if !unchanged {
                            let next_providers: Vec<String> = healthy().cloned().collect();
                            let prev =
                                std::mem::replace(&mut s.waiting[pos].providers, next_providers);
                            for dropped in prev {
                                if !s.waiting[pos].providers.contains(&dropped) {
                                    if let Some(wake) = s.head_waiter(&dropped) {
                                        released_wakes.push(wake);
                                    }
                                }
                            }
                        }
                    }
                }
                let mut accepted = None;
                let mut capacity_blocked = false;
                let mut intake_skip = None;
                let first_turn = budget
                    .intake
                    .as_ref()
                    .is_some_and(|(intake, _)| *intake == super::compaction::Intake::NewThread);
                for (route, health) in eligible.iter().zip(&healths) {
                    let id = &route.provider.id;
                    let gate = Self::gate_of(&mut s, route, health);
                    if let Gate::Health(recovers_in) = gate {
                        if first_turn && route.provider.take_new_threads {
                            intake_skip = Some(if route.provider_circuit.health().available {
                                crate::usage::model::RoutingDecision::NewThreadModelCooling
                            } else {
                                crate::usage::model::RoutingDecision::NewThreadProviderUnavailable
                            });
                        }
                        // One shut until it is reset gives no time to wait for.
                        if let Some(seconds) = recovers_in.map(|seconds| seconds.max(1)) {
                            retry_in = Some(retry_in.map_or(seconds, |least| least.min(seconds)));
                        }
                        continue;
                    }
                    any_ready = true;
                    if gate == Gate::Capacity {
                        if first_turn && route.provider.take_new_threads {
                            intake_skip =
                                Some(crate::usage::model::RoutingDecision::NewThreadCapacityFull);
                        }
                        capacity_blocked |= budget
                            .handoff_owner
                            .as_ref()
                            .is_some_and(|owner| owner != id);
                        continue;
                    }
                    // A waiter pinned to another provider never blocks this provider.
                    if s.waiting
                        .iter()
                        .take_while(|entry| Some(entry.ticket) != ticket)
                        .any(|entry| entry.providers.contains(id))
                    {
                        // A FIFO follower also waits for this provider's RPM
                        // budget. It must not time out before the head waiter
                        // gets a chance to send when the minute rolls forward.
                        if let Gate::Rpm(delay) | Gate::Rest(delay) = gate {
                            rate_retry = Some(rate_retry.unwrap_or(0).max(seconds(delay)));
                        }
                        if first_turn && route.provider.take_new_threads {
                            intake_skip =
                                Some(crate::usage::model::RoutingDecision::NewThreadQueueWaiting);
                        }
                        continue;
                    }
                    if let Gate::Rpm(delay) | Gate::Rest(delay) = gate {
                        rate_retry = Some(seconds(delay));
                        break;
                    }
                    if budget
                        .reconnect_from
                        .as_ref()
                        .is_some_and(|current| current != id)
                    {
                        // Re-enter connection selection before reserving a
                        // slot or RPM; the next admission rechecks all gates.
                        drop(s);
                        for wake in released_wakes {
                            wake.notify_one();
                        }
                        break 'admission Err(Rejected::Reconnect);
                    }
                    if let Some(mut permits) = Permits::acquire_for(route, requirement) {
                        if budget.traffic.as_ref().is_some_and(|t| !t.dispatch()) {
                            drop(permits);
                            drop(s);
                            for wake in released_wakes {
                                wake.notify_one();
                            }
                            continue 'admission;
                        }
                        // Only from here on: the permits dropped above went
                        // back under this lock, which `settled` takes.
                        permits.admitted_by(self.clone(), id.clone());
                        let limited = s.rpm_limits.get(id).is_some_and(|limit| *limit > 0);
                        let rpm = limited.then(|| RpmReservation {
                            scheduler: self.clone(),
                            id: id.clone(),
                            token: s.rpm.charge(id),
                            sent: false,
                        });
                        *s.active.entry(id.clone()).or_default() += 1;
                        accepted = Some(Admission {
                            handoff_wait: (capacity_blocked
                                && budget.handoff_owner.as_deref() == Some(id))
                            .then_some(crate::usage::model::RoutingDecision::ReceiverCapacityFull)
                            .or(intake_skip),
                            route: (**route).clone(),
                            permits,
                            rpm,
                            reset_generation: s.resets.get(id).copied().unwrap_or(0),
                            slot: Slot {
                                scheduler: self.clone(),
                                id: id.clone(),
                            },
                        });
                        break;
                    }
                }
                // With every provider shut until a reset the caller is still
                // asked back in a second: a reset may come at any time, and
                // the rejection has no way to say otherwise.
                cooling = (!any_ready).then_some(retry_in.unwrap_or(1));
                if let Some(admission) = accepted {
                    drop(s);
                    for wake in released_wakes {
                        wake.notify_one();
                    }
                    break Ok(admission);
                }
                if let Some(retry) = rate_retry {
                    if immediate {
                        drop(s);
                        for wake in released_wakes {
                            wake.notify_one();
                        }
                        break Err(Rejected::RateLimited(retry));
                    }
                }
                if immediate {
                    drop(s);
                    for wake in released_wakes {
                        wake.notify_one();
                    }
                    break Err(cooling.map_or(Rejected::Timeout, Rejected::Cooling));
                }
                if waiting.is_none() {
                    if s.waiting.len() + s.capacity_waits.len() >= max_waiting {
                        break Err(Rejected::Full);
                    }
                    s.next += 1;
                    let ticket = s.next;
                    s.waiting.push_back(WaitingEntry {
                        ticket,
                        providers: healthy().cloned().collect(),
                        routes: routes.iter().map(|r| r.provider.id.clone()).collect(),
                        wake: waiter_wake.clone(),
                    });
                    waiting = Some(Waiting {
                        scheduler: self.clone(),
                        ticket,
                    });
                    let _ = self.0.events.send(());
                }
                drop(s);
                for wake in released_wakes {
                    wake.notify_one();
                }
            }
            tokio::select! {
                biased;
                _ = super::freeze::changed(&mut freeze_changes) => {},
                _ = notified => {},
                _ = targeted => {},
                // RPM waits share the request's waiting budget with every other wait.
                _ = async {
                    match deadline {
                        Some(at) => tokio::time::sleep_until(at).await,
                        None => std::future::pending().await,
                    }
                }, if !budget.protected_capacity && !budget.endless => break Err(match (rate_retry, cooling) {
                    (Some(retry), _) => Rejected::RateLimited(retry),
                    (None, Some(retry)) => Rejected::Cooling(retry),
                    (None, None) => Rejected::Timeout,
                }),
                _ = async {
                    if let Some(at) = next_wake { tokio::time::sleep_until(at).await; }
                    else { std::future::pending::<()>().await; }
                } => {},
            }
        };
        if waiting.is_some() {
            budget.remaining = budget
                .remaining
                .saturating_sub(started.elapsed().saturating_sub(paused));
            drop(waiting);
        } else if result.is_ok() {
            let _ = self.0.events.send(());
        }
        result
    }
}
impl Retry {
    /// Sends the retry at once.
    pub(super) fn release(&self) {
        let scheduler = &self.place.scheduler;
        if let Some(wait) = scheduler
            .0
            .state
            .lock()
            .capacity_waits
            .get_mut(&self.place.ticket)
        {
            // A later change of pace or a rest must not push it back.
            wait.hit = None;
            wait.until = Instant::now();
        }
        scheduler.signal();
    }
    /// Waits until the retry may go out. The release time is read again on
    /// every wake, so an edited interval applies to a retry already waiting.
    pub(super) async fn wait(self) -> Result<(), Rejected> {
        let shared = &self.place.scheduler.0;
        loop {
            let notified = shared.wake.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            let until = {
                let s = shared.state.lock();
                if !s.running || s.epoch != self.epoch {
                    return Err(Rejected::Stopped);
                }
                let Some(wait) = s.capacity_waits.get(&self.place.ticket) else {
                    return Ok(());
                };
                if !s.mode_eligible(&self.source.provider_id) {
                    return Ok(());
                }
                // A reset sends the retry at once, unless it was spaced out
                // for that very reset.
                let generation = s.resets.get(&self.source.provider_id).copied();
                if generation.unwrap_or(0) != self.source.reset_generation
                    && wait.spaced != generation
                {
                    return Ok(());
                }
                if wait.until <= Instant::now() {
                    return Ok(());
                }
                wait.until
            };
            tokio::select! {
                _ = notified => {},
                _ = tokio::time::sleep_until(until) => {},
            }
        }
    }
}
impl Drop for Slot {
    fn drop(&mut self) {
        let target = {
            let mut s = self.scheduler.0.state.lock();
            if let Some(n) = s.active.get_mut(&self.id) {
                *n = n.saturating_sub(1);
                if *n == 0 {
                    s.active.remove(&self.id);
                }
            }
            s.head_waiter(&self.id)
        };
        if let Some(wake) = target {
            wake.notify_one();
        }
        let _ = self.scheduler.0.events.send(());
    }
}
impl Drop for Waiting {
    fn drop(&mut self) {
        let targets: Vec<Arc<Notify>> = {
            let mut s = self.scheduler.0.state.lock();
            let removed = s
                .waiting
                .iter()
                .position(|entry| entry.ticket == self.ticket)
                .and_then(|idx| s.waiting.remove(idx));
            if let Some(entry) = removed {
                entry
                    .providers
                    .iter()
                    .filter_map(|id| s.head_waiter(id))
                    .collect()
            } else {
                Vec::new()
            }
        };
        for wake in targets {
            wake.notify_one();
        }
        let _ = self.scheduler.0.events.send(());
    }
}
impl Drop for CapacityWait {
    fn drop(&mut self) {
        self.scheduler
            .0
            .state
            .lock()
            .capacity_waits
            .remove(&self.ticket);
        let _ = self.scheduler.0.events.send(());
    }
}

/// Whole seconds a caller should wait, never less than one.
fn seconds(delay: Duration) -> u64 {
    delay.as_millis().div_ceil(1000).max(1) as u64
}
/// A fraction in [0, 1) from the 48 random bits a version 4 UUID leads with.
fn random_share() -> f64 {
    (uuid::Uuid::new_v4().as_u128() >> 80) as f64 / (1u64 << 48) as f64
}

#[cfg(test)]
#[path = "admission_tests.rs"]
mod tests;

#[cfg(test)]
mod test_support {
    use super::*;
    impl Scheduler {
        /// The share every retry registered from now on takes of its stretch;
        /// `None` draws one at random, as outside the tests.
        pub fn set_share(&self, share: Option<f64>) {
            self.0.state.lock().fixed_share = share;
        }
        pub async fn acquire(
            &self,
            routes: &[Route],
            manual: bool,
            max_waiting: usize,
            budget: &mut Budget,
        ) -> Result<Admission, Rejected> {
            self.acquire_for(routes, manual, max_waiting, budget, &Requirement::Resource)
                .await
        }
        pub async fn acquire_for(
            &self,
            routes: &[Route],
            manual: bool,
            max_waiting: usize,
            budget: &mut Budget,
            requirement: &Requirement,
        ) -> Result<Admission, Rejected> {
            self.acquire_for_immediate(routes, manual, max_waiting, budget, requirement, false)
                .await
        }
    }
}
