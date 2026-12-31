//! What Vela has to tell of as it happens: a fault and its end, what is left
//! of a provider's quota, a request that went another way. It is a stream of
//! its own beside the journal, whose file an earlier Vela must still be able
//! to read. A notice holds fields and codes alone, never what an upstream
//! wrote nor a credential; whoever shows it has the words for it.
//!
//! The latest notice of each condition is kept, so that a desktop that was
//! away is told of what it missed as it stands by then.
use crate::{
    errors::code,
    events::{Action, ErrorBasis, Phase, Reason as Told, Record},
    gateway::ClientId,
    storage::{now_secs, AppError},
};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, VecDeque},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::{Duration, Instant},
};
use tokio::sync::broadcast;

/// What a count counts: how often in the last five minutes. A request that is
/// tried again and again without an answer is told of once that goes on for as
/// long, for its client knows of no failure.
pub(crate) const WINDOW: Duration = Duration::from_secs(5 * 60);
/// A condition that goes on is told of again at most this often.
const AGAIN: Duration = Duration::from_secs(30);
/// A request answered well ends what stood against its provider once this
/// long has gone by without another failure: one of many working requests is
/// no news of a provider that fails every other one.
const WELL_FOR: Duration = Duration::from_secs(60);
/// How long a client goes without a single answer before that is told of.
/// Answered by then, there is nothing to know.
const LASTING: Duration = Duration::from_secs(60);
/// A response that is being received may yet be the answer, and what failed
/// waits for it, though no longer than this from the first failure on.
const LATEST: Duration = Duration::from_secs(10 * 60);
/// A provider that has no quota left is asked when it has some again, and
/// this long is waited for the answer.
const ASKED: Duration = Duration::from_secs(5);
/// A limit that is over sooner has no time of day to tell.
const LONG_LIMIT: u64 = 5 * 60;
/// The conditions kept. The one told of longest ago makes room.
const KEPT: usize = 256;
/// Failures counted of one condition; more only say there are many.
const COUNTED: usize = 999;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Category {
    Fault,
    Quota,
    Routing,
    /// Of the desktop's own making.
    Instances,
    Updates,
    /// What the user froze here, which they are always told of.
    Freeze,
    /// One a newer Vela tells of.
    #[serde(other)]
    Unknown,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum State {
    Raised,
    Cleared,
}
/// What a notice is about; with the platform and the provider it names the
/// condition. A provider the gateway leaves alone for a while is none: where
/// another answers, the user has nothing to know.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Reason {
    /// The provider did not complete a request.
    RequestFailed,
    NoProvider,
    /// The network is down and a request waits for it.
    NetworkHold,
    KeyRejected,
    /// The gateway did not come back with Vela.
    ResumeFailed,
    PortInUse,
    /// The client's own files no longer send it to its gateway.
    ConfigTaken,
    /// What a provider has left. Whether that is little is for each desktop
    /// to say.
    QuotaReading,
    /// A request was turned down for want of quota.
    QuotaExhausted,
    LoginExpired,
    ThreadHandedOver,
    ProviderSwitched,
    /// Of the desktop's own making.
    InstanceUnreachable,
    InstanceRefused,
    UpdateAvailable,
    /// What was under way has ended, and the machine may sleep.
    FreezeDone,
    /// A request has waited for the thaw for long.
    StillFrozen,
    #[serde(other)]
    Unknown,
}
impl Reason {
    pub fn category(self) -> Category {
        match self {
            Self::RequestFailed
            | Self::NoProvider
            | Self::NetworkHold
            | Self::KeyRejected
            | Self::ResumeFailed
            | Self::PortInUse
            | Self::ConfigTaken => Category::Fault,
            Self::QuotaReading | Self::QuotaExhausted | Self::LoginExpired => Category::Quota,
            Self::ThreadHandedOver | Self::ProviderSwitched => Category::Routing,
            Self::InstanceUnreachable | Self::InstanceRefused => Category::Instances,
            Self::UpdateAvailable => Category::Updates,
            Self::FreezeDone | Self::StillFrozen => Category::Freeze,
            Self::Unknown => Category::Unknown,
        }
    }
    /// The client's requests are not answered, by whichever provider.
    fn of_requests(self) -> bool {
        matches!(
            self,
            Self::RequestFailed | Self::NoProvider | Self::NetworkHold
        )
    }
    /// A request the provider answers well shows the condition is over.
    fn ends_with_success(self) -> bool {
        self.of_requests() || matches!(self, Self::KeyRejected | Self::QuotaExhausted)
    }
}
/// Why, in a word each.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Cause {
    Authentication,
    Permission,
    Balance,
    RateLimit,
    UsageLimit,
    Capacity,
    ModelUnavailable,
    Service,
    Connection,
    Timeout,
    Interrupted,
    Protocol,
    /// The client's settings changed while Vela was not running.
    Changed,
    #[serde(other)]
    Unknown,
}
/// The period a quota is counted over.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Window {
    FiveHours,
    Day,
    Week,
    Month,
    #[serde(other)]
    Unknown,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Provider {
    pub id: String,
    pub name: String,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Notice {
    /// Counts up with every notice of one run.
    pub seq: u64,
    pub at: u64,
    pub category: Category,
    pub state: State,
    pub reason: Reason,
    pub platform: Option<ClientId>,
    pub provider: Option<Provider>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cause: Option<Cause>,
    /// How often in the last five minutes.
    pub count: u32,
    /// The client was given no failure so far: its request is tried again, or
    /// went on to another provider.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub waiting: bool,
    /// The request the provider turned down went on to another one.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub passed_on: bool,
    /// Of an end: the provider was removed, and nothing is well again.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub gone: bool,
    /// When the quota starts over or the limit ends, in Unix seconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retry_at: Option<u64>,
    /// Which quota it is that has run out or has the least left.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window: Option<Window>,
    /// What is left of the quota that is nearest its end, in percent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub percent: Option<f64>,
    /// What is left of a balance kept in US dollars.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usd: Option<f64>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub exhausted: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub port: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
}
impl Notice {
    pub fn new(reason: Reason, platform: Option<ClientId>) -> Self {
        Self {
            seq: 0,
            at: now_secs(),
            category: reason.category(),
            state: State::Raised,
            reason,
            platform,
            provider: None,
            cause: None,
            count: 1,
            waiting: false,
            passed_on: false,
            gone: false,
            retry_at: None,
            window: None,
            percent: None,
            usd: None,
            exhausted: false,
            port: None,
            version: None,
        }
    }
    /// Of the provider `id`, whose name whoever sends the notice on fills in.
    fn of(mut self, id: Option<&str>) -> Self {
        self.provider = id.map(|id| Provider {
            id: id.into(),
            name: String::new(),
        });
        self
    }
    pub fn key(&self) -> Key {
        Key {
            reason: self.reason,
            platform: self.platform,
            provider: self.provider.as_ref().map(|p| p.id.clone()),
        }
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct Key {
    pub reason: Reason,
    pub platform: Option<ClientId>,
    pub provider: Option<String>,
}

/// A notice as it is sent: the run it is counted in tells one start of Vela
/// from the next.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct Sent {
    pub run: String,
    #[serde(flatten)]
    pub notice: Notice,
}
/// What a desktop that comes back asks to be told from.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Since {
    #[serde(default)]
    pub run: Option<String>,
    #[serde(default)]
    pub seq: u64,
}
/// The answer to it. The notices are read one by one by whoever asked, who
/// may be older than what one of them tells of.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub(crate) struct Missed {
    pub run: String,
    pub latest: u64,
    pub notices: Vec<serde_json::Value>,
}

/// A condition that stands.
struct Standing {
    notice: Notice,
    /// When it was met with within the last five minutes, in Unix seconds.
    met: VecDeque<u64>,
    /// When it began, and when it was last met with.
    first: Instant,
    last: Instant,
    /// The journal's record it was last met with in, which a later record of
    /// the same request names as its cause.
    record: Option<String>,
    sent: Option<Instant>,
    /// When it is sent next, where there is anything new to send.
    due: Option<Instant>,
    /// Whoever answers the client's requests ends it, not its provider alone.
    any_answer: bool,
    /// Such a request was answered well since.
    well: bool,
}
/// What the requests of a client are at while its notices are settled.
#[derive(Clone, Copy, Debug)]
pub(crate) struct UnderWay {
    pub client: ClientId,
    /// One of them is receiving its response.
    pub receiving: bool,
}
#[derive(Default)]
struct Kept {
    seq: u64,
    standing: HashMap<Key, Standing>,
    latest: HashMap<Key, Notice>,
    /// The names the providers of each client go by in a notice.
    providers: HashMap<ClientId, HashMap<String, String>>,
}
struct Shared {
    run: String,
    /// Whether anything stands, for the requests that are answered well while
    /// nothing does.
    any: AtomicBool,
    kept: Mutex<Kept>,
    stream: broadcast::Sender<Notice>,
}
#[derive(Clone)]
pub(crate) struct Notices(Arc<Shared>);
impl Default for Notices {
    fn default() -> Self {
        Self(Arc::new(Shared {
            run: uuid::Uuid::new_v4().to_string(),
            any: AtomicBool::new(false),
            kept: Mutex::default(),
            stream: broadcast::channel(256).0,
        }))
    }
}
impl Notices {
    pub fn run(&self) -> &str {
        &self.0.run
    }
    pub fn subscribe(&self) -> broadcast::Receiver<Notice> {
        self.0.stream.subscribe()
    }
    /// The providers `client` has now. What stood against one that is gone
    /// went with it, and is told to be over for that. That requests fail is
    /// not: it is over as another answers them.
    pub fn providers<'a>(
        &self,
        client: ClientId,
        providers: impl Iterator<Item = (&'a str, &'a str)>,
    ) {
        let known: HashMap<_, _> = providers
            .map(|(id, name)| {
                let name = crate::events::safe_message(name).unwrap_or_default();
                (id.to_owned(), name)
            })
            .collect();
        let mut kept = self.0.kept.lock();
        let gone = |key: &Key| {
            key.platform == Some(client)
                && key
                    .provider
                    .as_ref()
                    .is_some_and(|id| !known.contains_key(id))
        };
        kept.standing.retain(|key, standing| {
            let gone = gone(key);
            standing.any_answer |= gone;
            !gone || (key.reason.of_requests() && standing.sent.is_some())
        });
        let over: Vec<_> = kept
            .latest
            .iter()
            .filter(|(key, told)| {
                let lasts = matches!(
                    key.reason,
                    Reason::KeyRejected | Reason::QuotaExhausted | Reason::QuotaReading
                );
                lasts && told.state == State::Raised && gone(key)
            })
            .map(|(_, told)| Notice {
                state: State::Cleared,
                gone: true,
                ..told.clone()
            })
            .collect();
        kept.latest
            .retain(|key, _| !gone(key) || key.reason.of_requests());
        for notice in over {
            self.send(&mut kept, notice);
        }
        kept.providers.insert(client, known);
        self.0
            .any
            .store(!kept.standing.is_empty(), Ordering::Relaxed);
    }
    /// Whether anything stands that may yet end or be told of again.
    pub fn any(&self) -> bool {
        self.0.any.load(Ordering::Relaxed)
    }
    /// Sends `notice` whatever was sent of its condition before.
    pub fn tell(&self, notice: Notice) {
        self.send(&mut self.0.kept.lock(), notice);
    }
    /// The condition `notice` tells of was met with.
    pub fn raise(&self, notice: Notice) {
        self.met(notice, None, Some(Duration::ZERO));
    }
    /// It is told of once it has stood for `wait`; without one, only where
    /// another of the kind is.
    fn met(&self, mut notice: Notice, record: Option<&Record>, wait: Option<Duration>) {
        let (now, at) = (Instant::now(), now_secs());
        let mut kept = self.0.kept.lock();
        let key = notice.key();
        let any_answer = matches!(key.reason, Reason::RequestFailed | Reason::NoProvider);
        let standing = kept
            .standing
            .entry(key.clone())
            .or_insert_with(|| Standing {
                notice: notice.clone(),
                met: VecDeque::new(),
                first: now,
                last: now,
                record: None,
                sent: None,
                due: None,
                any_answer,
                well: false,
            });
        // The same request, told of again as it ends.
        let again = record.is_some_and(|record| {
            standing.record.is_some() && standing.record == record.details.cause_id
        });
        if let Some(record) = record {
            standing.record = Some(record.id.clone());
        }
        // Requests are answered by now, be it by another provider or at a
        // second try: one more that is does not show otherwise.
        if standing.well && notice.waiting {
            return;
        }
        if !again {
            if standing.met.len() == COUNTED {
                standing.met.pop_front();
            }
            standing.met.push_back(at);
        }
        let held = &standing.notice;
        // A client that was given a failure has one, whatever goes on.
        notice.waiting &= held.waiting;
        if notice.retry_at.is_none() && notice.cause == held.cause {
            let ahead = held.retry_at.filter(|ends| *ends > at);
            (notice.retry_at, notice.window) = (ahead, held.window.filter(|_| ahead.is_some()));
        }
        // What was over, or was not met with for long, begins once more.
        let anew = standing.well || now.saturating_duration_since(standing.last) >= WINDOW;
        let news = notice.waiting != held.waiting;
        standing.notice = notice;
        standing.last = now;
        standing.well = false;
        standing.any_answer = any_answer;
        self.0.any.store(true, Ordering::Relaxed);
        if again && standing.sent.is_some() && standing.due.is_none() && !news {
            return;
        }
        let earliest = match standing.sent {
            Some(sent) if !anew => sent + AGAIN,
            sent => {
                let Some(wait) = wait else { return };
                if sent.is_some() {
                    standing.first = now;
                }
                sent.map_or(now + wait, |sent| (now + wait).max(sent + AGAIN))
            }
        };
        let due = standing.due.map_or(earliest, |due| due.min(earliest));
        standing.due = Some(due);
        if due <= now {
            self.send_standing(&mut kept, &key, now);
        }
    }
    /// Sends what stands under `key`, as often as it was met with by now.
    fn send_standing(&self, kept: &mut Kept, key: &Key, now: Instant) {
        let Some(standing) = kept.standing.get_mut(key) else {
            return;
        };
        standing.sent = Some(now);
        standing.due = None;
        let oldest = now_secs().saturating_sub(WINDOW.as_secs());
        while standing.met.front().is_some_and(|at| *at < oldest) {
            standing.met.pop_front();
        }
        let mut notice = standing.notice.clone();
        notice.count = standing.met.len().max(1) as u32;
        self.send(kept, notice);
    }
    fn send(&self, kept: &mut Kept, mut notice: Notice) {
        kept.seq += 1;
        notice.seq = kept.seq;
        notice.at = now_secs();
        if let (Some(client), Some(provider)) = (notice.platform, notice.provider.as_mut()) {
            if let Some(name) = kept
                .providers
                .get(&client)
                .and_then(|p| p.get(&provider.id))
            {
                provider.name.clone_from(name);
            }
        }
        let key = notice.key();
        if kept.latest.len() >= KEPT && !kept.latest.contains_key(&key) {
            let oldest = kept.latest.iter().min_by_key(|(_, held)| held.seq);
            if let Some(oldest) = oldest.map(|(key, _)| key.clone()) {
                kept.latest.remove(&oldest);
            }
        }
        kept.latest.insert(key, notice.clone());
        let _ = self.0.stream.send(notice);
    }
    /// The condition is over. One nobody was told of ends unsaid.
    pub fn clear(&self, key: &Key) {
        if self.any() {
            self.end(&mut self.0.kept.lock(), key);
        }
    }
    /// Drops the condition where nobody was told of it yet. One that was told
    /// of stands until it is over.
    fn unsaid(&self, key: &Key) {
        let mut kept = self.0.kept.lock();
        if kept.standing.get(key).is_some_and(|s| s.sent.is_none()) {
            kept.standing.remove(key);
        }
        self.0
            .any
            .store(!kept.standing.is_empty(), Ordering::Relaxed);
    }
    fn stands(&self, key: &Key) -> bool {
        self.0.kept.lock().standing.contains_key(key)
    }
    /// No request waits for the network to the provider `id` any more, which
    /// is not back: that is no news where it has not been told of. Where it
    /// has, it is over as another provider answers.
    pub fn released(&self, client: ClientId, id: &str) {
        let key = Notice::new(Reason::NetworkHold, Some(client))
            .of(Some(id))
            .key();
        self.unsaid(&key);
        if let Some(told) = self.0.kept.lock().standing.get_mut(&key) {
            told.any_answer = true;
        }
    }
    fn end(&self, kept: &mut Kept, key: &Key) {
        let Some(standing) = kept.standing.remove(key) else {
            return;
        };
        self.0
            .any
            .store(!kept.standing.is_empty(), Ordering::Relaxed);
        if standing.sent.is_some() {
            let mut notice = standing.notice;
            notice.state = State::Cleared;
            self.send(kept, notice);
        }
    }
    /// What the journal is told of, where it is something to give notice of.
    /// It is on the way of a request: nothing is waited for or read.
    pub fn follow(&self, record: &Record) {
        let Some(client) = record.client_id.and_then(|c| c.active()) else {
            return;
        };
        let provider = record.provider_id.as_deref();
        let new = |reason| Notice {
            cause: cause(record),
            ..Notice::new(reason, Some(client)).of(provider)
        };
        match record.reason {
            // How the gateway spares a provider is its own affair.
            Told::CircuitOpen => {}
            Told::NetworkHold => {
                // The request that could not connect waits rather than fails.
                self.unsaid(&new(Reason::RequestFailed).key());
                self.met(new(Reason::NetworkHold), None, Some(LASTING));
            }
            Told::NetworkRestored => self.clear(&new(Reason::NetworkHold).key()),
            Told::Failover => self.raise(new(Reason::ProviderSwitched)),
            _ => {
                let Some(refused) = refused(record) else {
                    // With the network down one more that cannot connect
                    // waits like the first, which alone is told of.
                    let hold = new(Reason::NetworkHold).key();
                    if !connection_failed(record) || !self.stands(&hold) {
                        self.failed(client, record, record.action);
                    }
                    return;
                };
                let wait = if refused == Reason::QuotaExhausted {
                    ASKED
                } else {
                    Duration::ZERO
                };
                let notice = Notice {
                    passed_on: record.action == Action::TryingNext,
                    ..new(refused)
                };
                self.met(notice, Some(record), Some(wait));
            }
        }
    }
    /// The failure `record` tells of was followed by `action`.
    fn failed(&self, client: ClientId, record: &Record, action: Action) {
        let (waiting, wait) = match action {
            Action::Returned | Action::NotRetried => (false, Some(LASTING)),
            Action::RetryingSame | Action::Waiting | Action::Reconnecting => (true, Some(WINDOW)),
            // Told of only where the next failed as well.
            Action::TryingNext => (true, None),
            Action::Stopped | Action::Routed => return,
        };
        if own_fault(record) {
            return;
        }
        let unserved = record.details.local_code.as_deref() == Some(code::NO_ELIGIBLE_PROVIDER);
        let notice = if unserved {
            Notice::new(Reason::NoProvider, Some(client))
        } else {
            let cause = cause(record);
            let wait = record.details.wait_seconds;
            let limit = wait.filter(|w| cause == Some(Cause::UsageLimit) && *w >= LONG_LIMIT);
            Notice {
                cause,
                waiting,
                retry_at: limit.map(|wait| now_secs().saturating_add(wait)),
                ..Notice::new(Reason::RequestFailed, Some(client)).of(record.provider_id.as_deref())
            }
        };
        self.met(notice, Some(record), wait);
    }
    /// A request ended with the failure `record`, which the journal has: one
    /// told of there as the client's answer was counted then, but for a
    /// connection that failed, which might still have been waited for.
    pub fn gave_up(&self, record: &Record) {
        let Some(client) = record.client_id.and_then(|c| c.active()) else {
            return;
        };
        if let Some(refused) = refused(record) {
            let key = Notice::new(refused, Some(client))
                .of(record.provider_id.as_deref())
                .key();
            let mut kept = self.0.kept.lock();
            let Some(standing) = kept.standing.get_mut(&key) else {
                return;
            };
            // No other provider completed the request after all.
            let news = std::mem::take(&mut standing.notice.passed_on);
            if news && standing.sent.is_some() {
                self.send_standing(&mut kept, &key, Instant::now());
            }
            return;
        }
        let answered = matches!(record.action, Action::Returned | Action::NotRetried);
        if answered && !connection_failed(record) {
            return;
        }
        let mut ended = record.clone();
        ended.details.cause_id = Some(record.id.clone());
        self.failed(client, &ended, Action::Returned);
    }
    /// The provider `id` answered a request well.
    pub fn succeeded(&self, client: ClientId, id: &str) {
        if !self.any() {
            return;
        }
        let mut kept = self.0.kept.lock();
        kept.standing.retain(|key, standing| {
            let own = key.provider.as_deref().is_none_or(|own| own == id);
            if key.platform != Some(client)
                || !(standing.any_answer || (key.reason.ends_with_success() && own))
            {
                return true;
            }
            standing.well = true;
            if key.reason.of_requests() {
                standing.due = None;
            }
            // That one failed, with another answered since, is no news.
            !standing.any_answer || standing.sent.is_some()
        });
        self.0
            .any
            .store(!kept.standing.is_empty(), Ordering::Relaxed);
    }
    /// Sends what has waited its time and ends what is over by now, as
    /// `under_way`, the clients with requests that are not answered yet, has
    /// it. Called round after round.
    pub fn settle(&self, under_way: &[UnderWay]) {
        if self.any() {
            self.settle_at(Instant::now(), under_way);
        }
    }
    fn settle_at(&self, now: Instant, under_way: &[UnderWay]) {
        let mut kept = self.0.kept.lock();
        let rested =
            |standing: &Standing, time| now.saturating_duration_since(standing.last) >= time;
        let over: Vec<_> = kept
            .standing
            .iter()
            .filter(|(_, standing)| standing.well && rested(standing, WELL_FOR))
            .map(|(key, _)| key.clone())
            .collect();
        for key in over {
            self.end(&mut kept, &key);
        }
        let mut due = Vec::new();
        for (key, standing) in &mut kept.standing {
            if standing.due.is_none_or(|due| due > now) {
                continue;
            }
            let of_client = |at: &&UnderWay| key.platform == Some(at.client);
            let at = under_way.iter().find(of_client);
            if standing.notice.waiting && at.is_none() {
                // Its client gave up on the request that was tried again.
                standing.due = None;
                continue;
            }
            let answering = key.reason.of_requests() && at.is_some_and(|at| at.receiving);
            if !answering || now.saturating_duration_since(standing.first) >= LATEST {
                due.push(key.clone());
            }
        }
        // Whoever else failed the client is told of along with the last.
        let failed: Vec<_> = due
            .iter()
            .filter(|key| key.reason == Reason::RequestFailed)
            .map(|key| key.platform)
            .collect();
        for (key, standing) in &kept.standing {
            if key.reason == Reason::RequestFailed
                && failed.contains(&key.platform)
                && standing.sent.is_none()
                && !rested(standing, WINDOW)
                && !due.contains(key)
            {
                due.push(key.clone());
            }
        }
        due.sort_by_key(|key| kept.standing.get(key).map(|standing| standing.first));
        for key in due {
            self.send_standing(&mut kept, &key, now);
        }
        kept.standing.retain(|key, standing| {
            // What went another way is no state that ends, and what nobody is
            // to be told of is none that matters any more.
            let passes = key.reason.category() == Category::Routing
                || (standing.sent.is_none() && standing.due.is_none());
            !passes || !rested(standing, WINDOW)
        });
        self.0
            .any
            .store(!kept.standing.is_empty(), Ordering::Relaxed);
    }
    /// The conversations of `from` go to `to` from here on.
    pub fn handed_over(&self, client: ClientId, to: &str) {
        self.raise(Notice::new(Reason::ThreadHandedOver, Some(client)).of(Some(to)));
    }
    /// `client`'s gateway did not come back with Vela. One the user turns on
    /// has the window say why.
    pub fn not_started(&self, client: ClientId, error: &AppError, port: u16) {
        let reason = match error.code.as_str() {
            code::PORT => Reason::PortInUse,
            _ => Reason::ResumeFailed,
        };
        self.raise(Notice {
            port: (reason == Reason::PortInUse).then_some(port),
            cause: matches!(error.code.as_str(), code::CONFLICT | code::RESUME_CONFLICT)
                .then_some(Cause::Changed),
            ..Notice::new(reason, Some(client))
        });
    }
    /// `client`'s gateway runs.
    pub fn started(&self, client: ClientId) {
        for reason in [Reason::PortInUse, Reason::ResumeFailed] {
            self.clear(&Notice::new(reason, Some(client)).key());
        }
    }
    /// Has `reason` stand for `client`, and the provider `id` where it is of
    /// one, or end.
    pub fn stand(&self, client: ClientId, id: Option<&str>, reason: Reason, stands: bool) {
        let notice = Notice::new(reason, Some(client)).of(id);
        if !stands {
            self.clear(&notice.key());
        } else if !self.stands(&notice.key()) {
            self.raise(notice);
        }
    }
    /// What is left of the quota of the provider `id`.
    pub fn reading(&self, client: ClientId, id: &str, reading: Reading) {
        self.tell(Notice {
            percent: reading.percent,
            usd: reading.usd,
            exhausted: reading.exhausted,
            retry_at: reading.resets,
            window: reading.window,
            ..Notice::new(Reason::QuotaReading, Some(client)).of(Some(id))
        });
    }
    /// The provider `id` was asked for its quota: every period of it that
    /// counts is spent until `spent` says, or else there is some left.
    pub fn quota_window(&self, client: ClientId, id: &str, spent: Option<(u64, Option<Window>)>) {
        if !self.any() {
            return;
        }
        let key = Notice::new(Reason::QuotaExhausted, Some(client))
            .of(Some(id))
            .key();
        let mut kept = self.0.kept.lock();
        let Some(standing) = kept.standing.get_mut(&key) else {
            return;
        };
        let notice = &mut standing.notice;
        let Some((at, window)) = spent else {
            // One that no period was found spent for goes on as it is.
            if notice.retry_at.is_some() {
                self.end(&mut kept, &key);
            }
            return;
        };
        if (notice.retry_at, notice.window) == (Some(at), window) {
            return;
        }
        (notice.retry_at, notice.window) = (Some(at), window);
        let now = Instant::now();
        match standing.sent {
            None => self.send_standing(&mut kept, &key, now),
            Some(sent) => {
                let again = sent + AGAIN;
                standing.due = Some(standing.due.map_or(again, |due| due.min(again)));
            }
        }
    }
    /// What came after `since`, oldest first. Of another run, or one that is
    /// not known to have been listened to at all, nothing was missed but what
    /// happened in this one. Only a server is asked, and Windows has none.
    #[cfg(any(unix, test))]
    pub fn missed(&self, since: &Since) -> Missed {
        let kept = self.0.kept.lock();
        let from = match since.run.as_deref() {
            Some(run) if run == self.run() => since.seq,
            Some(_) => 0,
            None => kept.seq,
        };
        let mut missed: Vec<_> = kept.latest.values().filter(|n| n.seq > from).collect();
        missed.sort_by_key(|notice| notice.seq);
        Missed {
            run: self.run().to_owned(),
            latest: kept.seq,
            notices: missed
                .into_iter()
                .filter_map(|notice| serde_json::to_value(notice).ok())
                .collect(),
        }
    }
}

/// What a provider has left, as far as it can be compared.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Reading {
    pub percent: Option<f64>,
    pub usd: Option<f64>,
    pub exhausted: bool,
    /// The period the share is of, and when it starts over in Unix seconds.
    pub window: Option<Window>,
    pub resets: Option<u64>,
}

/// The provider's key or balance was turned down, whatever became of the
/// request.
fn refused(record: &Record) -> Option<Reason> {
    record.provider_id.as_ref()?;
    match record.details.error_basis? {
        ErrorBasis::Authentication | ErrorBasis::Permission => Some(Reason::KeyRejected),
        ErrorBasis::Billing | ErrorBasis::QuotaExhausted => Some(Reason::QuotaExhausted),
        _ => None,
    }
}
/// The gateway could not connect at all, which may be waited out.
fn connection_failed(record: &Record) -> bool {
    record.reason == Told::Network
        && matches!(
            record.details.phase,
            Some(Phase::Connect | Phase::WsHandshake)
        )
}
/// The request itself was at fault, and says nothing of whoever refused it.
fn own_fault(record: &Record) -> bool {
    match record.details.error_basis {
        Some(
            ErrorBasis::InvalidRequest
            | ErrorBasis::RequestTooLarge
            | ErrorBasis::SafetyRejection
            | ErrorBasis::Unsupported
            | ErrorBasis::SearchSkipped,
        ) => true,
        Some(_) => false,
        None => {
            matches!(
                record.reason,
                Told::ConfigConflict
                    | Told::StartupRecovery
                    | Told::AccountSync
                    | Told::ThreadHandoff
                    | Told::ThreadRouting
                    | Told::RequestInterrupted
                    | Told::InstanceLink
            ) || record.status.is_some_and(|s| {
                matches!(s, 400..=499) && !matches!(s, 401..=403 | 408 | 425 | 429)
            })
        }
    }
}
fn cause(record: &Record) -> Option<Cause> {
    let details = &record.details;
    let named = details.error_basis.and_then(|basis| {
        Some(match basis {
            ErrorBasis::Authentication => Cause::Authentication,
            ErrorBasis::Permission => Cause::Permission,
            ErrorBasis::Billing => Cause::Balance,
            ErrorBasis::QuotaExhausted | ErrorBasis::UsageLimit | ErrorBasis::SpendingRate => {
                Cause::UsageLimit
            }
            ErrorBasis::Capacity => Cause::Capacity,
            ErrorBasis::ModelUnavailable => Cause::ModelUnavailable,
            ErrorBasis::ServiceError => Cause::Service,
            ErrorBasis::Rpm
            | ErrorBasis::Rps
            | ErrorBasis::Tpm
            | ErrorBasis::InputTokens
            | ErrorBasis::OutputTokens
            | ErrorBasis::Concurrency
            | ErrorBasis::Acceleration
            | ErrorBasis::UnknownRateLimit
            | ErrorBasis::RiskControl
            | ErrorBasis::LimitRetry => Cause::RateLimit,
            _ => return None,
        })
    });
    let local = || {
        Some(match details.local_code.as_deref()? {
            code::CONNECT_TIMEOUT
            | code::WS_HANDSHAKE_TIMEOUT
            | code::FIRST_BYTE_TIMEOUT
            | code::STREAM_TIMEOUT => Cause::Timeout,
            code::STREAM_INTERRUPTED => Cause::Interrupted,
            _ => return None,
        })
    };
    named.or_else(local).or(match record.reason {
        Told::Authentication => Some(Cause::Authentication),
        Told::ModelUnavailable => Some(Cause::ModelUnavailable),
        Told::UpstreamService => Some(Cause::Service),
        Told::Network => Some(Cause::Connection),
        Told::RateLimit => Some(Cause::RateLimit),
        Told::Capacity => Some(Cause::Capacity),
        Told::ProtocolError => Some(Cause::Protocol),
        _ => None,
    })
}

#[cfg(test)]
#[path = "notice_tests.rs"]
mod tests;
