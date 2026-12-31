//! What this desktop was told of, by instance and what is the matter there,
//! and what of it is still to be shown. A matter has one notification however
//! many platforms and providers have a part in it, and each word of it is put
//! in place of the last one. It makes itself heard when requests stop getting
//! through, is changed in silence while that lasts, and says so when it ends,
//! where the user heard of it at all.
use crate::{
    core::NoticePreferences,
    gateway::ClientId,
    notice::{self, Category, Notice, Reason, Sent, State},
};
use std::{
    collections::HashMap,
    time::{Duration, Instant},
};

/// More than these at once are shown as one.
const ALONE: usize = 3;
/// How many of those the one tells: the first in its title, each other in a
/// line of its own.
const TOLD: usize = 4;
/// A failure met with again after a rest, with nothing answered well since,
/// is news once more when the user was last told this long ago. An answer that
/// comes this long after the last failure is none.
const AFRESH: Duration = Duration::from_secs(30 * 60);
/// Seconds without a failure that make a rest, of whichever provider.
const REST: u64 = 5 * 60;
/// How far above the limit a quota must be to be well again, so that one
/// that moves about the limit is told of once.
const WELL_ABOVE: f64 = 5.;
const WELL_TIMES: f64 = 1.2;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Loudness {
    /// Changed where it stands among the notifications.
    Quiet,
    /// Shown as it arrives, without a sound.
    Banner,
    Sound,
}
/// How much a provider has left, by the limits the user set.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Left {
    #[default]
    Enough,
    Little,
    Nothing,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Shown {
    #[default]
    No,
    /// Among others in one notification.
    Summed,
    /// By a notification of its own.
    Own,
}

/// What one notification is about, the gravest first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(super) enum Matter {
    /// Requests are not answered, for want of a connection or of a provider
    /// or whatever else.
    Requests,
    /// Gateways that did not come back.
    Gateway,
    Key,
    Quota,
    /// Clients that go around their gateway.
    Config,
    Login,
    /// The connection to the instance itself.
    Machine,
    Freeze,
    Routing,
    Update,
}
impl Matter {
    fn of(reason: Reason) -> Option<Self> {
        Some(match reason {
            Reason::RequestFailed | Reason::NoProvider | Reason::NetworkHold => Self::Requests,
            Reason::ResumeFailed | Reason::PortInUse => Self::Gateway,
            Reason::KeyRejected => Self::Key,
            Reason::QuotaReading | Reason::QuotaExhausted => Self::Quota,
            Reason::ConfigTaken => Self::Config,
            Reason::LoginExpired => Self::Login,
            Reason::InstanceUnreachable | Reason::InstanceRefused => Self::Machine,
            Reason::FreezeDone | Reason::StillFrozen => Self::Freeze,
            Reason::ThreadHandedOver | Reason::ProviderSwitched => Self::Routing,
            Reason::UpdateAvailable => Self::Update,
            Reason::Unknown => return None,
        })
    }
    /// It has the last notice of it alone to tell, whatever came before.
    fn latest_alone(self) -> bool {
        matches!(
            self,
            Self::Machine | Self::Freeze | Self::Routing | Self::Update
        )
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(super) struct Key {
    pub instance: String,
    pub matter: Matter,
    /// Which one of the matter it is, where there may be several at once.
    reason: Option<Reason>,
    platform: Option<ClientId>,
    /// By its name, which it has on every platform it is used on.
    provider: Option<String>,
}
impl Key {
    fn of(instance: &str, notice: &Notice) -> Option<Self> {
        let matter = Matter::of(notice.reason)?;
        let each = matches!(matter, Matter::Freeze | Matter::Routing);
        Some(Self {
            instance: instance.into(),
            matter,
            reason: each.then_some(notice.reason),
            platform: (notice.platform).filter(|_| each || matter == Matter::Login),
            provider: matches!(matter, Matter::Key | Matter::Quota)
                .then(|| notice.provider.as_ref())
                .flatten()
                .map(|p| if p.name.is_empty() { &p.id } else { &p.name }.clone()),
        })
    }
    /// The notification's own name, short enough for Windows.
    fn id(&self) -> String {
        let mut id = crate::storage::digest(format!("{self:?}").as_bytes());
        id.truncate(32);
        id
    }
}

/// What one platform or provider has to do with a matter.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Part {
    pub notice: Notice,
    /// Of a quota.
    pub left: Left,
}
/// A matter as a notification tells of it.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Told {
    pub key: Key,
    pub stands: bool,
    /// Those that have a part in it now or, once it is over, that had one.
    pub parts: Vec<Part>,
    /// When it was last heard of, and when it began.
    pub at: u64,
    pub since: u64,
}
impl Told {
    /// Whether `other` says the same, whenever each was sent and however
    /// often it was met with by then.
    fn says(&self, other: &Self) -> bool {
        let words = |told: &Self| -> Vec<_> {
            let parts = told.parts.iter().cloned();
            parts
                .map(|mut part| {
                    (part.notice.seq, part.notice.at, part.notice.count) = (0, 0, 0);
                    part
                })
                .collect()
        };
        self.stands == other.stands && words(self) == words(other)
    }
}
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Post {
    pub id: String,
    pub loudness: Loudness,
    /// What it tells of: one matter, or several.
    pub told: Vec<Told>,
}
impl Post {
    /// Those of several that it has words for; of the rest it says how many.
    pub fn listed(&self) -> &[Told] {
        &self.told[..self.told.len().min(TOLD)]
    }
}

/// A part as it is kept.
struct Held {
    part: Part,
    stands: bool,
    /// It has stood at some time since the matter began.
    stood: bool,
    /// Of a quota, what was last read of it, and that requests are refused for
    /// want of it, whatever is read.
    read: Option<Notice>,
    refused: Option<Notice>,
}
impl Held {
    /// Whether `notice` is of the same. A quota read and one refused for are
    /// one quota.
    fn is(&self, notice: &Notice) -> bool {
        let (own, other) = (self.part.notice.key(), notice.key());
        let quota = |reason| Matter::of(reason) == Some(Matter::Quota);
        own == other
            || (quota(own.reason) && quota(other.reason))
                && (own.platform, own.provider) == (other.platform, other.provider)
    }
    fn take_in(&mut self, notice: Notice, rules: &NoticePreferences) {
        match notice.reason {
            Reason::QuotaReading => self.read = Some(notice),
            Reason::QuotaExhausted if notice.state == State::Raised => self.refused = Some(notice),
            Reason::QuotaExhausted => {
                self.refused = None;
                self.part.notice = notice;
                // Requests are answered again: what was read as spent was
                // read before that.
                self.read.take_if(|read| read.exhausted);
            }
            _ => {
                self.stands = notice.state == State::Raised;
                self.part.notice = notice;
                return;
            }
        }
        // While requests are refused it is spent, whatever is read. What was
        // read last may know when it starts over.
        self.part.left = if let Some(refused) = &self.refused {
            let mut notice = refused.clone();
            if let Some(read) = self.read.as_ref().filter(|read| read.exhausted) {
                if notice.retry_at.is_none() {
                    (notice.retry_at, notice.window) = (read.retry_at, read.window);
                }
                (notice.percent, notice.usd) = (read.percent, read.usd);
            }
            self.part.notice = notice;
            Left::Nothing
        } else if let Some(read) = &self.read {
            self.part.notice = read.clone();
            left(read, self.part.left, rules)
        } else {
            Left::Enough
        };
        self.stands = self.part.left != Left::Enough;
    }
    /// No request gets through for it.
    fn blocks(&self) -> bool {
        match Matter::of(self.part.notice.reason) {
            Some(Matter::Requests | Matter::Gateway) => true,
            Some(Matter::Key) => !self.part.notice.passed_on,
            Some(Matter::Quota) => self.refused.as_ref().is_some_and(|r| !r.passed_on),
            _ => false,
        }
    }
}
/// What is kept of a matter.
#[derive(Default)]
struct Entry {
    held: Vec<Held>,
    at: u64,
    since: u64,
    /// When a request was last known to fail.
    failed: u64,
    shown: Shown,
    /// Of what stands since `since`: that the user heard it, and the
    /// platforms they know it is of.
    sounded: bool,
    platforms: Vec<ClientId>,
    /// When it last made itself heard or seen.
    heard: Option<Instant>,
    due: Option<Loudness>,
    /// Its place among those that wait to be shown.
    order: u64,
}
impl Entry {
    fn stands(&self) -> bool {
        self.held.iter().any(|held| held.stands)
    }
    fn blocks(&self) -> bool {
        self.held.iter().any(|held| held.stands && held.blocks())
    }
    fn left(&self) -> Left {
        let left = self.held.iter().map(|held| held.part.left);
        left.max().unwrap_or_default()
    }
    fn told(&self, key: &Key) -> Told {
        let stands = self.stands();
        let parts = self.held.iter();
        Told {
            key: key.clone(),
            stands,
            parts: parts
                .filter(|held| if stands { held.stands } else { held.stood })
                .map(|held| held.part.clone())
                .collect(),
            at: self.at,
            since: self.since,
        }
    }
    /// What stands from here on has nothing to do with what did before.
    fn begin(&mut self, at: u64) {
        (self.since, self.shown, self.sounded) = (at, Shown::No, false);
        self.platforms.clear();
        self.held.retain(|held| held.stands || held.read.is_some());
        for held in &mut self.held {
            held.stood = held.stands;
        }
    }
    /// The end of requests that failed is no news once nobody can be waiting
    /// for it. Those that waited went on by themselves just now.
    fn over_long_ago(&self) -> bool {
        let failed = |held: &Held| {
            let notice = &held.part.notice;
            !notice.waiting && matches!(notice.reason, Reason::RequestFailed | Reason::NoProvider)
        };
        self.held.iter().filter(|held| held.stood).all(failed)
            && self.at.saturating_sub(self.failed) > AFRESH.as_secs()
    }
}

/// The run of an instance's Vela that was last heard of, and the last notice
/// of each condition it told of.
#[derive(Default)]
struct Run {
    id: String,
    last: HashMap<notice::Key, u64>,
}
#[derive(Default)]
pub(super) struct Book {
    entries: HashMap<Key, Entry>,
    runs: HashMap<String, Run>,
    order: u64,
}
impl Book {
    /// Takes in what `instance` tells of. Whether there is anything to show.
    pub fn hear(
        &mut self,
        instance: &str,
        sent: Sent,
        rules: &NoticePreferences,
        now: Instant,
    ) -> bool {
        let Sent { run, notice } = sent;
        self.drop_unwanted(rules);
        let Some(key) = Key::of(instance, &notice).filter(|_| wanted(&notice, rules)) else {
            return false;
        };
        if notice.seq > 0 {
            let heard = self.runs.entry(instance.into()).or_default();
            // That Vela started over and tells of nothing that was before, nor
            // of the end of a refusal. What was read of a quota is the
            // provider's all the same.
            if heard.id != run {
                self.entries.retain(|key, entry| {
                    if key.instance == instance {
                        entry.held.retain_mut(|held| {
                            held.refused = None;
                            held.part.notice.seq == 0 || held.read.is_some()
                        });
                    }
                    !entry.held.is_empty()
                });
                (heard.id, heard.last) = (run, HashMap::new());
            }
            // One that came both ways, as it happened and among those missed,
            // or after what was told of the same later on. Where requests go
            // by now is one condition, whichever provider that is.
            let mut own = notice.key();
            own.provider.take_if(|_| key.matter == Matter::Routing);
            let last = heard.last.entry(own).or_default();
            if notice.seq <= *last {
                return false;
            }
            *last = notice.seq;
        }
        // The provider may go by another name since.
        let known = self.entries.iter().find(|(held, entry)| {
            held.instance == key.instance
                && held.matter == key.matter
                && entry.held.iter().any(|held| held.is(&notice))
        });
        let key = known.map_or(key, |(known, _)| known.clone());
        let entry = self.entries.entry(key.clone()).or_default();
        let at = entry
            .held
            .iter()
            .position(|held| key.matter.latest_alone() || held.is(&notice));
        let before = entry.told(&key);
        let left = entry.left();
        let raised = notice.state == State::Raised;
        // Each is news of its own, and so is each version. A machine out of
        // reach that then refuses is dialed no more.
        let afresh = raised
            && match notice.reason {
                Reason::ThreadHandedOver
                | Reason::ProviderSwitched
                | Reason::FreezeDone
                | Reason::StillFrozen => true,
                Reason::InstanceUnreachable | Reason::InstanceRefused | Reason::UpdateAvailable => {
                    at.is_some_and(|at| {
                        let held = &entry.held[at].part.notice;
                        (held.reason, &held.version) != (notice.reason, &notice.version)
                    })
                }
                Reason::RequestFailed | Reason::NoProvider => {
                    notice.at.saturating_sub(entry.failed) >= REST
                        && entry
                            .heard
                            .is_some_and(|heard| now.saturating_duration_since(heard) >= AFRESH)
                }
                _ => false,
            };
        // That a quota is low for one more platform, or that the port is in
        // use for it as well, is the same news.
        let spreads = !matches!(notice.reason, Reason::QuotaReading | Reason::PortInUse);
        let (platform, gone) = (notice.platform, notice.gone);
        entry.at = notice.at;
        if raised {
            entry.failed = notice.at;
        }
        if gone {
            let Some(at) = at else { return false };
            entry.held.remove(at);
        } else {
            let mut held = at.map_or_else(
                || Held {
                    part: Part {
                        notice: notice.clone(),
                        left: Left::Enough,
                    },
                    stands: false,
                    stood: false,
                    read: None,
                    refused: None,
                },
                |at| entry.held.remove(at),
            );
            let stood = held.stands;
            held.take_in(notice, rules);
            held.stood |= held.stands;
            // They are told in the order they joined.
            let at = at.filter(|_| stood || !held.stands);
            entry.held.insert(at.unwrap_or(entry.held.len()), held);
        }
        let stands = entry.stands();
        // One whose end was not shown yet has not ended for the user.
        if stands && !before.stands && entry.due.is_none() {
            entry.begin(entry.at);
        }
        let joins = platform.filter(|own| {
            let of = |held: &Held| held.stands && held.part.notice.platform == Some(*own);
            entry.held.iter().any(of) && !entry.platforms.contains(own)
        });
        entry.platforms.extend(joins);
        let due = if stands {
            let blocks = entry.blocks();
            let worse = entry.left() > left && !entry.sounded;
            let louder = if entry.shown == Shown::No || afresh || worse {
                Some(if blocks || key.matter == Matter::Freeze {
                    Loudness::Sound
                } else {
                    Loudness::Banner
                })
            } else if blocks && !entry.sounded {
                Some(Loudness::Sound)
            } else if joins.is_some() && spreads {
                Some(Loudness::Banner)
            } else {
                // One summed up with others has nothing to be changed in.
                let news = entry.shown == Shown::Own && !entry.told(&key).says(&before);
                news.then_some(Loudness::Quiet)
            };
            louder.max(entry.due)
        } else if before.stands {
            // The user ended the freeze and knows, and nothing is well again
            // for a provider that is gone.
            let ended = key.matter != Matter::Freeze && !gone;
            if entry.shown == Shown::No || !ended {
                None
            } else if entry.sounded && rules.recovery && !entry.over_long_ago() {
                Some(Loudness::Banner)
            } else {
                (entry.shown == Shown::Own).then_some(Loudness::Quiet)
            }
        } else {
            entry.due
        };
        if entry.due.is_none() && due.is_some() {
            self.order += 1;
            entry.order = self.order;
        }
        entry.due = due;
        due.is_some()
    }

    /// What is to be shown now, of what the user still wants to be told.
    pub fn take(&mut self, rules: &NoticePreferences, now: Instant) -> Vec<Post> {
        self.drop_unwanted(rules);
        let mut due: Vec<_> = self
            .entries
            .iter_mut()
            .filter_map(|(key, entry)| Some((entry.due.take()?, key, entry)))
            .filter(|(_, key, entry)| !entry.told(key).parts.is_empty())
            .collect();
        due.sort_by_key(|(loudness, key, entry)| {
            (std::cmp::Reverse(*loudness), key.matter, entry.order)
        });
        let aloud = due
            .iter()
            .filter(|(loudness, ..)| *loudness > Loudness::Quiet)
            .count();
        let summed = if aloud > ALONE { aloud } else { 0 };
        let mut posts = Vec::new();
        let mut summary = None;
        for (at, (loudness, key, entry)) in due.into_iter().enumerate() {
            if loudness > Loudness::Quiet {
                entry.heard = Some(now);
            }
            entry.sounded |= loudness == Loudness::Sound;
            if at >= summed {
                entry.shown = Shown::Own;
                posts.push(Post {
                    id: key.id(),
                    loudness,
                    told: vec![entry.told(key)],
                });
                continue;
            }
            // One that is only counted has not been shown.
            entry.shown = if at < TOLD { Shown::Summed } else { Shown::No };
            let summary = summary.get_or_insert_with(|| Post {
                id: uuid::Uuid::new_v4().simple().to_string(),
                loudness,
                told: Vec::new(),
            });
            summary.told.push(entry.told(key));
        }
        posts.splice(0..0, summary);
        posts
    }

    /// What of `post` the user is to be told by now, if anything: not what is
    /// over, nor that something is which has begun again.
    pub fn still(&self, post: &Post, rules: &NoticePreferences) -> Option<Post> {
        let mut post = post.clone();
        let ends = rules.recovery || post.loudness == Loudness::Quiet;
        post.told.retain_mut(|told| {
            let stands = self.entries.get(&told.key).map(Entry::stands);
            told.parts.retain(|part| wanted(&part.notice, rules));
            stands == Some(told.stands) && !told.parts.is_empty() && (told.stands || ends)
        });
        (!post.told.is_empty()).then_some(post)
    }

    /// The user never saw `post`: what it told of is told again when it is
    /// next met with. Where that was while `post` was on its way, it is told
    /// as loud as that would have been, and what ended by now not at all.
    pub fn unseen(&mut self, post: &Post) {
        for told in &post.told {
            if let Some(entry) = self.entries.get_mut(&told.key) {
                (entry.shown, entry.sounded) = (Shown::No, false);
                let due = entry.due.filter(|_| entry.stands());
                entry.due = due.map(|due| due.max(post.loudness));
            }
        }
    }

    /// Nothing more is told of `instance`, which is gone.
    pub fn forget(&mut self, instance: &str) {
        self.entries.retain(|key, _| key.instance != instance);
        self.runs.remove(instance);
    }

    /// Forgets what the user no longer wants to be told of.
    fn drop_unwanted(&mut self, rules: &NoticePreferences) {
        self.entries.retain(|_, entry| {
            entry.held.retain_mut(|held| {
                held.read = held.read.take().filter(|_| rules.quota);
                wanted(&held.part.notice, rules)
            });
            !entry.held.is_empty()
        });
    }
}

fn wanted(notice: &Notice, rules: &NoticePreferences) -> bool {
    match notice.category {
        // Requests fail for it as well, where no other provider has them.
        Category::Quota if notice.reason == Reason::QuotaExhausted => {
            let fails = notice.state != State::Raised || !notice.passed_on;
            rules.quota || (rules.faults && fails)
        }
        Category::Fault => rules.faults,
        Category::Quota => rules.quota,
        Category::Routing => rules.routing,
        Category::Instances => rules.instances,
        Category::Updates => rules.updates,
        Category::Freeze => true,
        Category::Unknown => false,
    }
}
fn left(read: &Notice, had: Left, rules: &NoticePreferences) -> Left {
    if read.exhausted {
        return Left::Nothing;
    }
    let (mut percent, mut usd) = (f64::from(rules.quota_percent), f64::from(rules.balance_usd));
    if had != Left::Enough {
        percent = (percent + WELL_ABOVE).min(100.);
        usd *= WELL_TIMES;
    }
    if read.percent.is_some_and(|left| left < percent) || read.usd.is_some_and(|l| l < usd) {
        Left::Little
    } else {
        Left::Enough
    }
}

#[cfg(test)]
#[path = "book_tests.rs"]
mod tests;
