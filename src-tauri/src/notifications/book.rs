//! What this desktop was told of, by instance and condition, and what of it
//! is still to be shown. Each condition has one notification, which is put in
//! place of the last one: it makes itself heard when the condition begins or
//! gets worse, counts on in silence while it lasts, and says so when it ends,
//! where the user was told of it at all.
use crate::{
    core::NoticePreferences,
    gateway::ClientId,
    notice::{Category, Notice, Reason, Sent, State},
};
use std::{
    collections::HashMap,
    time::{Duration, Instant},
};

/// More than these at once are shown as one.
const ALONE: usize = 3;
/// The lines of one that sums others up.
const LINES: usize = 4;
/// A failure met with again after a rest, with nothing answered well since,
/// is news once more when the user was last told this long ago.
const AFRESH: Duration = Duration::from_secs(30 * 60);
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

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(super) struct Key {
    instance: String,
    about: Reason,
    platform: Option<ClientId>,
    provider: Option<String>,
    model: Option<String>,
}
impl Key {
    fn of(instance: &str, notice: &Notice) -> Self {
        Self {
            instance: instance.into(),
            // A quota read and one refused for are the same quota, and a
            // machine that refuses is as little connected as one out of reach.
            about: match notice.reason {
                Reason::QuotaExhausted => Reason::QuotaReading,
                Reason::InstanceRefused => Reason::InstanceUnreachable,
                reason => reason,
            },
            platform: notice.platform,
            provider: notice.provider.as_ref().map(|p| p.id.clone()),
            model: notice.model.clone(),
        }
    }
    /// The notification's own name, short enough for Windows.
    fn id(&self) -> String {
        let mut id = crate::storage::digest(format!("{self:?}").as_bytes());
        id.truncate(32);
        id
    }
}

/// A condition as a notification tells of it.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Told {
    pub instance: String,
    pub notice: Notice,
    pub stands: bool,
    pub left: Left,
}
impl Told {
    fn key(&self) -> Key {
        Key::of(&self.instance, &self.notice)
    }
    /// Whether `other` says the same, whenever each was sent.
    fn says(&self, other: &Self) -> bool {
        let (seq, at) = (self.notice.seq, self.notice.at);
        let mut other = other.clone();
        (other.notice.seq, other.notice.at) = (seq, at);
        *self == other
    }
}
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Post {
    pub id: String,
    pub loudness: Loudness,
    /// What it tells of: one condition, or several.
    pub told: Vec<Told>,
}
impl Post {
    /// Those of several that have a line each; of the rest it says how many.
    pub fn listed(&self) -> &[Told] {
        &self.told[..self.told.len().min(LINES)]
    }
    /// What of it the user wants to be told of by now, if anything.
    pub fn still(&self, rules: &NoticePreferences) -> Option<Self> {
        let mut post = self.clone();
        post.told.retain(|told| {
            wanted(&told.notice, rules) && (told.stands || may_end(&told.notice, rules))
        });
        (!post.told.is_empty()).then_some(post)
    }
}

struct Entry {
    run: String,
    seq: u64,
    told: Told,
    /// Of a quota, what was last read of it, and whether requests are refused
    /// for want of it, whatever is read.
    read: Option<Notice>,
    refused: bool,
    shown: Shown,
    /// When it last made itself heard.
    heard: Option<Instant>,
    due: Option<Loudness>,
    /// Its place among those that wait to be shown.
    order: u64,
}

impl Entry {
    /// Takes in a quota read or refused for. While requests are refused it is
    /// spent, whatever is read. Once they are answered again, something is
    /// left of what was read as spent before.
    fn quota(&mut self, notice: Notice, rules: &NoticePreferences) {
        if notice.reason == Reason::QuotaReading {
            self.read = Some(notice);
        } else {
            self.refused = notice.state == State::Raised;
            self.told.notice = notice;
            if let Some(read) = &mut self.read {
                read.exhausted = false;
            }
        }
        self.told.left = if self.refused {
            Left::Nothing
        } else if let Some(read) = &self.read {
            self.told.notice = read.clone();
            left(read, self.told.left, rules)
        } else {
            Left::Enough
        };
        self.told.stands = self.told.left != Left::Enough;
    }
}

#[derive(Default)]
pub(super) struct Book {
    entries: HashMap<Key, Entry>,
    /// The run of each instance's Vela that was last heard of.
    runs: HashMap<String, String>,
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
        let key = Key::of(instance, &notice);
        if !wanted(&notice, rules) {
            self.entries.remove(&key);
            return false;
        }
        // That Vela started over and tells of nothing that was before, nor
        // of the end of a refusal. What was read of a quota is the
        // provider's all the same.
        if notice.seq > 0 && self.runs.get(instance) != Some(&run) {
            self.entries.retain(|key, entry| {
                if key.instance != instance || entry.seq == 0 {
                    return true;
                }
                entry.refused = false;
                entry.read.is_some()
            });
            self.runs.insert(instance.into(), run.clone());
        }
        let entry = self.entries.entry(key).or_insert_with(|| Entry {
            run: String::new(),
            seq: 0,
            told: Told {
                instance: instance.into(),
                notice: notice.clone(),
                stands: false,
                left: Left::Enough,
            },
            read: None,
            refused: false,
            shown: Shown::No,
            heard: None,
            due: None,
            order: 0,
        });
        // One that came both ways, as it happened and among those missed.
        if notice.seq > 0 && entry.run == run && notice.seq <= entry.seq {
            return false;
        }
        (entry.run, entry.seq) = (run, notice.seq);
        let (loudness, reason) = (loudness(&notice), notice.reason);
        let may_end = may_end(&notice, rules);
        let before = entry.told.clone();
        let worse = if matches!(reason, Reason::QuotaReading | Reason::QuotaExhausted) {
            entry.quota(notice, rules);
            entry.told.left > before.left
        } else {
            entry.told.stands = notice.state == State::Raised;
            let rested = notice.count == 1
                && match reason {
                    // Each is news of its own, and so is each version.
                    Reason::ThreadHandedOver
                    | Reason::ProviderSwitched
                    | Reason::FreezeDone
                    | Reason::StillFrozen => true,
                    Reason::UpdateAvailable => entry.told.notice.version != notice.version,
                    Reason::RequestFailed | Reason::NoProvider => entry
                        .heard
                        .is_none_or(|heard| now.saturating_duration_since(heard) >= AFRESH),
                    _ => false,
                };
            entry.told.notice = notice;
            // A machine out of reach that then refuses is dialed no more.
            !before.stands || rested || before.notice.reason != reason
        };
        let due = if entry.told.stands {
            let louder = if worse || entry.shown == Shown::No {
                Some(loudness)
            } else {
                // One summed up with others has no count to go on with.
                let news = entry.shown == Shown::Own && !entry.told.says(&before);
                news.then_some(Loudness::Quiet)
            };
            louder.max(entry.due)
        } else if before.stands {
            (may_end && entry.shown != Shown::No).then_some(Loudness::Banner)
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
        self.entries
            .retain(|_, entry| wanted(&entry.told.notice, rules));
        let mut due: Vec<_> = self
            .entries
            .iter_mut()
            .filter_map(|(key, entry)| Some((entry.due.take()?, key, entry)))
            .collect();
        due.sort_by_key(|(loudness, _, entry)| (std::cmp::Reverse(*loudness), entry.order));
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
            if at >= summed {
                entry.shown = Shown::Own;
                posts.push(Post {
                    id: key.id(),
                    loudness,
                    told: vec![entry.told.clone()],
                });
                continue;
            }
            entry.shown = Shown::Summed;
            let summary = summary.get_or_insert_with(|| Post {
                id: uuid::Uuid::new_v4().simple().to_string(),
                loudness,
                told: Vec::new(),
            });
            summary.told.push(entry.told.clone());
        }
        posts.splice(0..0, summary);
        posts
    }

    /// The user never saw `post`: what it told of is told again when it is
    /// next met with. Where that was while `post` was on its way, it is told
    /// as loud as that would have been, and what ended by now not at all.
    pub fn unseen(&mut self, post: &Post) {
        for told in &post.told {
            if let Some(entry) = self.entries.get_mut(&told.key()) {
                entry.shown = Shown::No;
                let due = entry.due.filter(|_| entry.told.stands);
                entry.due = due.map(|due| due.max(post.loudness));
            }
        }
    }

    /// Nothing more is told of `instance`, which is gone.
    pub fn forget(&mut self, instance: &str) {
        self.entries.retain(|key, _| key.instance != instance);
        self.runs.remove(instance);
    }
}

fn wanted(notice: &Notice, rules: &NoticePreferences) -> bool {
    let kind = match notice.category {
        Category::Fault => rules.faults,
        Category::Quota => rules.quota,
        Category::Routing => rules.routing,
        Category::Instances => rules.instances,
        Category::Updates => rules.updates,
        Category::Freeze => true,
        Category::Unknown => false,
    };
    kind && notice.reason != Reason::Unknown
}
/// Whether the user is told that it is over.
fn may_end(notice: &Notice, rules: &NoticePreferences) -> bool {
    rules.recovery || notice.category != Category::Fault
}
fn loudness(notice: &Notice) -> Loudness {
    match notice.category {
        Category::Routing | Category::Updates => Loudness::Banner,
        _ => Loudness::Sound,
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
