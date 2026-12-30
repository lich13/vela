//! A key followed elsewhere: a provider that sends DeepSeek the key DeepSeek
//! Harness is set up with, whichever that is at the time (`Provider::key_from`).
//!
//! The key is read from DSH's own files into the providers held in memory and
//! goes no further: what is saved, copied to another instance or written into
//! a client's files never has it. DSH's files are looked at as requests are
//! routed, as a view is made and by the poll, and read again once one of them
//! changed. A provider goes by another version with each key, so that what
//! was learned with the last one is neither kept nor added to.
use super::*;
use crate::auth_cache::PathState;
use dsh::official::{self, ApiKey};

/// Why such a provider is sent no key where its address is not DeepSeek's own.
pub(super) const FOLLOWED_AWAY: &str =
    "使用 DeepSeek Harness 的 Key 的供应商只能连接 https://api.deepseek.com";

/// DeepSeek's own key as DSH at `home` last held it, with how the files that
/// say so stood then. A file that could not be looked at is read every time.
struct HeldKey {
    home: PathBuf,
    stood: Option<Vec<PathState>>,
    key: std::result::Result<ApiKey, &'static str>,
}
/// The key a gateway's providers follow, read again whenever DSH's files say
/// something else.
#[derive(Default)]
pub(super) struct Followed {
    held: Mutex<Option<HeldKey>>,
    /// Held while the providers are brought to the key DSH holds.
    look: Mutex<()>,
}
impl Followed {
    /// DeepSeek's own key as DSH at `home` holds it now, or why there is none
    /// to send (`official::api_key`).
    pub(super) fn api_key(&self, home: &Path) -> std::result::Result<ApiKey, &'static str> {
        let stand = || -> Option<Vec<PathState>> {
            let files = official::key_files(home);
            files
                .iter()
                .map(|path| crate::auth_cache::user_path_state(path))
                .collect()
        };
        let stood = stand();
        if let Some(held) = &*self.held.lock() {
            if stood.is_some() && held.home == home && held.stood == stood {
                return held.key.clone();
            }
        }
        let key = official::api_key(home);
        // Files written while they were read are read again next time.
        let stood = stood.filter(|stood| stand().as_ref() == Some(stood));
        *self.held.lock() = Some(HeldKey {
            home: home.to_owned(),
            stood,
            key: key.clone(),
        });
        key
    }
    /// The key `api_key` last answered with. Nothing is read.
    pub(super) fn held_key(&self) -> Option<String> {
        let held = self.held.lock();
        held.as_ref()?
            .key
            .as_ref()
            .ok()
            .map(|held| held.key.clone())
    }
}

/// How the key a provider follows stands, as its view shows it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct KeyStatus {
    /// Its last characters; empty while there is none.
    pub label: String,
    pub available: bool,
    /// Why there is none to send, and what the user can do.
    pub message: Option<String>,
}
impl KeyStatus {
    /// Of `provider`, `key` being the one DSH holds now.
    pub(super) fn of(provider: &Provider, key: std::result::Result<ApiKey, &'static str>) -> Self {
        if provider.token.is_empty() {
            return Self {
                label: String::new(),
                available: false,
                message: Some(key.err().unwrap_or(FOLLOWED_AWAY).into()),
            };
        }
        Self {
            label: official::tail(&provider.token).unwrap_or_default().into(),
            available: true,
            message: None,
        }
    }
}

impl Gateway {
    /// DeepSeek's own key as DSH holds it now, or why there is none to send.
    pub(super) fn dsh_key(&self) -> std::result::Result<ApiKey, &'static str> {
        let home = self.0.registry.dsh_home.lock().clone();
        match home {
            Some(home) => self.0.followed.api_key(&home),
            None => Err(official::NO_KEY),
        }
    }
    /// Brings the providers that follow DSH's key to the one it holds now.
    /// Nothing is looked at where none does. The change is kept in memory
    /// alone: what is saved is as it was, and so is the revision an open form
    /// was read at. Called with no lock held.
    pub(crate) fn follow_keys(&self) {
        if !self.request_state().store.follows() {
            return;
        }
        // One at a time: what an earlier look read is never put in the place
        // of what a later one did.
        let _look = self.0.followed.look.lock();
        let key = self.dsh_key().ok().map(|found| found.key);
        let mut s = self.request_state();
        if !s.store.behind(key.as_deref()) {
            return;
        }
        s.editable_mut().store.follow(key.as_deref());
        self.settle_providers(&mut s);
        drop(s);
        self.changed();
    }
}

#[cfg(test)]
#[path = "followed_key_tests.rs"]
pub(super) mod tests;
