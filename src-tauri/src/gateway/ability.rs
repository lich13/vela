//! Which providers a request that needs a special endpoint or hosted tool may
//! go to. Every place that picks a provider asks the one rule here: the first
//! routing, admission after a wait, each attempt, a WebSocket turn and the
//! DeepSeek Harness web tools.
//!
//! A provider is set to each ability `Auto`, `On` or `Off`. `Auto` takes an
//! official host to serve it and any other to perhaps serve it, until an
//! answer shows it does not; that is remembered, in memory, for a while and
//! for the provider's version only. DeepSeek's host is taken to serve what
//! DeepSeek has and nothing else (`deepseek::serves`).
use super::model::{Ability, AbilityMode, Delegated, Provider};
use super::{deepseek, ClientId};
use parking_lot::Mutex;
use std::{
    collections::{BTreeMap, HashMap},
    sync::Arc,
    time::{Duration, SystemTime},
};

/// How long a provider is taken not to serve an ability it answered it did
/// not.
pub(crate) const LEARNED_FOR: Duration = Duration::from_secs(24 * 60 * 60);

/// The hosts of the providers' own APIs, which serve every ability of
/// theirs.
const OFFICIAL_HOSTS: [&str; 6] = [
    "api.openai.com",
    "chatgpt.com",
    "api.x.ai",
    "api.anthropic.com",
    "generativelanguage.googleapis.com",
    "api.deepseek.com",
];

/// Whether a provider serves an ability.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Availability {
    /// Set `On`, or `Auto` on an official host that has it.
    Supported,
    /// `Auto` elsewhere, and not seen to fail: it may be tried.
    Unknown,
    /// Set `Off` or `Auto` on an official host that has no such thing
    /// (`None`), or `Auto` and seen not to serve it until the time given.
    Unsupported(Option<SystemTime>),
}
impl Availability {
    /// The provider may be given a request that needs the ability.
    pub(crate) fn eligible(self) -> bool {
        !matches!(self, Self::Unsupported(_))
    }
}

/// The abilities a request needs, all of them: a set of `Ability`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Needs(u16);
impl Needs {
    /// What an ordinary request needs: nothing, and every provider has it.
    pub(crate) const NONE: Self = Self(0);
    fn bit(ability: Ability) -> u16 {
        1 << Ability::ALL
            .iter()
            .position(|a| *a == ability)
            .expect("every ability is listed")
    }
    pub(crate) fn of(abilities: &[Ability]) -> Self {
        abilities.iter().fold(Self::NONE, |needs, a| needs.with(*a))
    }
    pub(crate) fn with(self, ability: Ability) -> Self {
        Self(self.0 | Self::bit(ability))
    }
    pub(crate) fn contains(self, ability: Ability) -> bool {
        self.0 & Self::bit(ability) != 0
    }
    pub(crate) fn is_empty(self) -> bool {
        self.0 == 0
    }
    pub(crate) fn iter(self) -> impl Iterator<Item = Ability> {
        Ability::ALL.into_iter().filter(move |a| self.contains(*a))
    }
    /// What a call of one of DeepSeek Harness's web tools needs.
    pub(crate) fn of_tool(tool: Option<Delegated>) -> Self {
        match tool {
            Some(Delegated::WebSearch) => Self::of(&[Ability::ToolSearch]),
            Some(Delegated::WebFetch) => Self::of(&[Ability::ToolFetch]),
            Some(Delegated::Compaction | Delegated::Auxiliary) | None => Self::NONE,
        }
    }
}

/// Whether the provider is reached at the host of its vendor's own API, as
/// an account provider always is.
pub(crate) fn official(provider: &Provider) -> bool {
    provider.kind.is_some()
        || url::Url::parse(&provider.base_url)
            .ok()
            .and_then(|url| url.host_str().map(str::to_ascii_lowercase))
            .is_some_and(|host| OFFICIAL_HOSTS.contains(&host.as_str()))
}

/// Whether a search `client` has the provider run is the provider's own
/// service, whose model may answer without one: that of a provider at the
/// host of its vendor's own API. DeepSeek's is its own for DeepSeek Harness
/// alone: for any other client it stands in for the search of that client's
/// vendor, and is seen to have run it as a relay is.
pub(crate) fn own_search(client: ClientId, provider: &Provider) -> bool {
    official(provider) && (client == ClientId::Dsh || !deepseek::official(&provider.base_url))
}

/// What where the provider is reached says of `ability`: at the host of its
/// vendor's own API whether that serves it, which DeepSeek's does not all
/// of them, and `None` anywhere else.
fn hosted(provider: &Provider, ability: Ability) -> Option<bool> {
    official(provider).then(|| !deepseek::official(&provider.base_url) || deepseek::serves(ability))
}

/// What the provider's settings alone say of `ability`, with nothing
/// learned: `hosted` is what where it is reached says of it.
fn configured(
    modes: &BTreeMap<Ability, AbilityMode>,
    hosted: Option<bool>,
    ability: Ability,
) -> Availability {
    match (modes.get(&ability).copied().unwrap_or_default(), hosted) {
        (AbilityMode::On, _) | (AbilityMode::Auto, Some(true)) => Availability::Supported,
        (AbilityMode::Off, _) | (AbilityMode::Auto, Some(false)) => Availability::Unsupported(None),
        (AbilityMode::Auto, None) => Availability::Unknown,
    }
}

/// Whether the provider's settings let it have a request needing `needs`,
/// whatever it was learned not to serve. For what is written into a client's
/// own files, which a passing failure should not rewrite.
pub(crate) fn configured_admits(provider: &Provider, needs: Needs) -> bool {
    if needs.is_empty() {
        return true;
    }
    needs.iter().all(|ability| {
        served(provider, ability)
            && configured(&provider.abilities, hosted(provider, ability), ability).eligible()
    })
}
/// Whether what the provider is lets it serve `ability` at all: an account
/// serves only what its kind does, whatever it is set to.
fn served(provider: &Provider, ability: Ability) -> bool {
    provider.kind.is_none_or(|kind| kind.serves(ability))
}

type Key = (String, String, Ability);

/// What providers were seen not to serve, by provider id, version and
/// ability, each until when. One per gateway, shared by all that pick a
/// provider for it.
#[derive(Clone, Default)]
pub(crate) struct Learned(Arc<Mutex<HashMap<Key, SystemTime>>>);
impl Learned {
    /// Whether `provider` serves `ability` as of `now`.
    // Routing asks `admits`; only the tests ask one ability at a time.
    #[cfg(test)]
    pub(crate) fn able(
        &self,
        provider: &Provider,
        ability: Ability,
        now: SystemTime,
    ) -> Availability {
        self.able_as(provider, &provider.abilities, ability, now)
    }
    /// As `able`, with the provider set to `modes`: those it has now, where
    /// `provider` is a copy taken before.
    pub(super) fn able_as(
        &self,
        provider: &Provider,
        modes: &BTreeMap<Ability, AbilityMode>,
        ability: Ability,
        now: SystemTime,
    ) -> Availability {
        if !served(provider, ability) {
            return Availability::Unsupported(None);
        }
        if modes.get(&ability).copied().unwrap_or_default() == AbilityMode::Auto {
            if let Some(until) = self.until(provider, ability, now) {
                return Availability::Unsupported(Some(until));
            }
        }
        configured(modes, hosted(provider, ability), ability)
    }
    /// The one rule every place that picks a provider asks: whether
    /// `provider` may have a request that needs `needs`.
    pub(crate) fn admits(&self, provider: &Provider, needs: Needs, now: SystemTime) -> bool {
        self.admits_as(provider, &provider.abilities, needs, now)
    }
    /// As `admits`, with the provider set to `modes`.
    pub(super) fn admits_as(
        &self,
        provider: &Provider,
        modes: &BTreeMap<Ability, AbilityMode>,
        needs: Needs,
        now: SystemTime,
    ) -> bool {
        needs
            .iter()
            .all(|ability| self.able_as(provider, modes, ability, now).eligible())
    }
    /// Until when `provider` is taken not to serve `ability`, having
    /// answered it did not; `None` where it was not, or no longer is.
    pub(crate) fn until(
        &self,
        provider: &Provider,
        ability: Ability,
        now: SystemTime,
    ) -> Option<SystemTime> {
        self.0
            .lock()
            .get(&(provider.id.clone(), provider.version.clone(), ability))
            .copied()
            .filter(|until| *until > now)
    }
    /// `provider` answered that it does not serve `ability`: it is taken not
    /// to for `LEARNED_FOR`. Only a provider set to `Auto` learns; one set
    /// `On` or `Off` keeps what it was set to. Says until when, where it
    /// learned.
    pub(crate) fn learn_unsupported(
        &self,
        provider: &Provider,
        ability: Ability,
        now: SystemTime,
    ) -> Option<SystemTime> {
        if provider
            .abilities
            .get(&ability)
            .is_some_and(|mode| *mode != AbilityMode::Auto)
        {
            return None;
        }
        let until = now + LEARNED_FOR;
        let mut learned = self.0.lock();
        learned.retain(|_, at| *at > now);
        learned.insert(
            (provider.id.clone(), provider.version.clone(), ability),
            until,
        );
        Some(until)
    }
    /// Forgets all that was learned of the provider `id`: it was edited or
    /// taken away.
    pub(crate) fn clear(&self, id: &str) {
        self.0.lock().retain(|(provider, _, _), _| provider != id);
    }
}

/// How a provider stands toward one ability, as its view shows it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AbilityView {
    pub mode: AbilityMode,
    /// Until when (Unix milliseconds) it is taken not to serve the ability,
    /// having answered it did not.
    pub learned_unsupported_until: Option<u64>,
}
/// How `provider` stands toward every ability.
pub(super) fn view(
    learned: &Learned,
    provider: &Provider,
    now: SystemTime,
) -> BTreeMap<Ability, AbilityView> {
    Ability::ALL
        .into_iter()
        .map(|ability| {
            let mode = provider
                .abilities
                .get(&ability)
                .copied()
                .unwrap_or_default();
            let until = (mode == AbilityMode::Auto)
                .then(|| learned.until(provider, ability, now))
                .flatten()
                .and_then(|until| until.duration_since(SystemTime::UNIX_EPOCH).ok())
                .map(|since| since.as_millis() as u64);
            (
                ability,
                AbilityView {
                    mode,
                    learned_unsupported_until: until,
                },
            )
        })
        .collect()
}
