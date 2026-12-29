//! What the panel says for a while: who says it, for how long, and which of
//! them the banner has.

use super::*;

pub(super) const NOTICE_TTL: Duration = Duration::from_millis(6500);
/// How long the failure of one action stays shown, and what Vela found wrong
/// as it started; lasting states (accounts that cannot be read, an offline
/// server) are no messages.
pub(super) const ERROR_TTL: Duration = Duration::from_secs(8);

/// A client's tab, of this machine or of a server.
pub(super) type Tab = (Option<String>, ClientId);

/// Who has something to say. The banner says one thing at a time, of the
/// first three the first that has any.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Speaker {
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
pub(super) struct Messages(Vec<Message>);

impl Messages {
    fn get_mut(&mut self, speaker: &Speaker) -> Option<&mut Message> {
        self.0.iter_mut().find(|m| m.speaker == *speaker)
    }
    pub(super) fn hush(&mut self, speaker: &Speaker) {
        self.0.retain(|m| m.speaker != *speaker);
    }
    /// Says `text` until `until`, shown or not, in place of what the speaker
    /// said last.
    pub(super) fn say(&mut self, speaker: Speaker, text: String, until: Instant) {
        self.hush(&speaker);
        self.0.push(Message {
            speaker,
            text,
            until: Some(until),
        });
    }
    /// The speaker has `text` to say for as long as this is called with it.
    /// It is said once, from when the banner is first its to take.
    pub(super) fn stand(&mut self, speaker: Speaker, text: Option<&str>) {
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
    pub(super) fn said(&mut self, speaker: &Speaker, now: Instant) -> Option<String> {
        self.get_mut(speaker)
            .filter(|m| m.until.is_some_and(|until| until > now))
            .map(|m| m.text.clone())
    }
    /// The banner of `tab`, and whether it has just been put up: the panel is
    /// then to be drawn again after `ERROR_TTL`. One that waits its turn is
    /// not shown and its time does not run; one cut short by what goes before
    /// it has its time over again.
    pub(super) fn banner(&mut self, tab: Option<Tab>, now: Instant) -> (Option<String>, bool) {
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
    /// The banner was read and put away.
    pub(super) fn dismiss_banner(&mut self, now: Instant) {
        for message in &mut self.0 {
            let aside = matches!(message.speaker, Speaker::Notice | Speaker::Limit);
            if !aside && message.until.is_some() {
                message.until = Some(now);
            }
        }
    }
    /// A new action takes away what the last one failed with, and what is
    /// being said of the start.
    pub(super) fn clear_banner(&mut self, now: Instant) {
        self.hush(&Speaker::Action);
        let startup = self.get_mut(&Speaker::Startup);
        if let Some(startup) = startup.filter(|m| m.until.is_some()) {
            startup.until = Some(now);
        }
    }
}
