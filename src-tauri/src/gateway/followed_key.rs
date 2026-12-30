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

impl Gateway {
    /// DeepSeek's own key as DSH holds it now, or why there is none to send.
    pub(super) fn dsh_key(&self) -> std::result::Result<dsh::official::ApiKey, &'static str> {
        let home = self.0.registry.dsh_home.lock().clone();
        match home {
            Some(home) => self.0.accounts.api_key(&home),
            None => Err(dsh::official::NO_KEY),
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
        let _look = self.0.accounts.look.lock();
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
