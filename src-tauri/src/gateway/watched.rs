//! What is looked at round after round, whether or not anyone is watching, to
//! give notice of: whether the client's own files still send it to its
//! gateway, how the logins stand its account providers send, and what is
//! left of its providers' quotas. The files are only read.
use super::*;
use crate::notice::{Reading, Reason};

/// Whether the last look found the client's files changed. One look may fall
/// on a file half written, so a change is told of when two in a row find it.
#[derive(Default)]
pub(crate) struct Taken(bool);

impl Gateway {
    /// Gives notice of what stands against the client, or no longer does.
    pub(crate) fn watch_client(&self, before: &mut Taken) {
        let Some(events) = self.0.diagnostics.lock().clone() else {
            return;
        };
        let notices = events.notices();
        let client = self.0.client;
        if self.request_state().running {
            notices.started(client);
        }
        if let Some(taken) = self.client_taken() {
            if taken == before.0 || !taken {
                notices.stand(client, None, Reason::ConfigTaken, taken);
            }
            before.0 = taken;
        }
        for (id, available) in self.logins() {
            notices.stand(client, Some(&id), Reason::LoginExpired, !available);
        }
    }
    /// Whether the client's own files no longer send it to the gateway that
    /// took them over, by each client's own rule of what is the gateway's.
    /// `None` where nothing is taken over, or a file cannot be told now.
    fn client_taken(&self) -> Option<bool> {
        let (store, home) = {
            let s = self.0.inner.lock();
            (s.store.clone(), s.home.clone().filter(|_| s.taken_over())?)
        };
        match self.0.client {
            ClientId::Codex | ClientId::Claude => {
                match self.read_connection_file(&home, &store)?.connection {
                    Ok((_, pair)) => {
                        let ports = [self.listener_view().port, store.settings.port];
                        Some(!pair.is_gateway(self.0.client, &store.local_token, &ports))
                    }
                    // Codex was given another provider, which is no pair to
                    // read; a file nobody can read says nothing.
                    Err(error) => (matches!(error.code.as_str(), code::CUSTOM | code::CODEX_AUTH)
                        && self
                            .config_text(&home)
                            .parse::<toml_edit::DocumentMut>()
                            .is_ok())
                    .then_some(true),
                }
            }
            ClientId::Grok => takeover::grok_unchanged(&self.0.data, &self.config_text(&home))
                .ok()
                .map(|kept| !kept),
            ClientId::Dsh => store.dsh.as_ref()?.taken(&home),
            ClientId::Pi => {
                let (info, _) =
                    self.read_pi_view(&home, &store.pi, &store.pi_links, &store.pi_web, true);
                // Each platform pi is linked to has a node of its own.
                let mut nodes = info.links.iter().map(|link| link.node);
                let changed = pi::PiNodeState::Modified;
                Some(info.node == changed || nodes.any(|node| node == changed))
            }
            ClientId::Agy => {
                let wrote = self.0.agy_profiles.lock().clone();
                let held = agy_shell::holding(&agy_shell::Shells::detect(&home));
                Some(wrote.iter().any(|profile| !held.contains(profile)))
            }
        }
    }
    fn config_text(&self, home: &Path) -> String {
        storage::read_user_optional(&self.0.client.config(home))
            .ok()
            .flatten()
            .and_then(|raw| String::from_utf8(raw).ok())
            .unwrap_or_default()
    }
    /// The account providers requests go to, and whether the login each
    /// sends still stands, by what is kept of it on this machine.
    fn logins(&self) -> Vec<(String, bool)> {
        let accounts: Vec<_> = {
            let s = self.request_state();
            if !s.running {
                return Vec::new();
            }
            let accounts = s.store.providers.iter().filter(|p| p.kind.is_some());
            accounts.filter(|p| s.store.serves(p)).cloned().collect()
        };
        let home = self.0.registry.dsh_home.lock().clone();
        accounts
            .iter()
            .filter_map(|provider| {
                let status =
                    account::status(provider, &self.0.accounts, &self.0.data, home.as_deref())?;
                Some((provider.id.clone(), status.available))
            })
            .collect()
    }
    /// Reads the quota of every provider requests go to, as a look at one
    /// does: one read lately, turned off or told to wait is not asked again.
    pub(crate) async fn read_quotas(&self) {
        for id in self.asked_for_quota() {
            let Ok(view) = self.query_quota(&id, false).await else {
                continue;
            };
            // It may have gone, been frozen or been turned off meanwhile.
            if !self.asked_for_quota().contains(&id) {
                continue;
            }
            let events = self.0.diagnostics.lock().clone();
            if let (Some(events), Some(reading)) = (events, view.reading()) {
                events.notices().reading(self.0.client, &id, reading);
            }
        }
    }
    fn asked_for_quota(&self) -> Vec<String> {
        if self.0.quota.interval() == 0 || self.freeze_gate().is_frozen(self.0.client) {
            return Vec::new();
        }
        let s = self.request_state();
        if !s.running {
            return Vec::new();
        }
        let asked = s.store.providers.iter().filter(|p| s.store.serves(p));
        asked
            .filter(|p| p.kind.is_none() && !p.quota_off && !p.keyless())
            .map(|p| p.id.clone())
            .collect()
    }
}
impl quota::QuotaView {
    /// What is left, where it was read just now and can be compared: a share
    /// of what one period allows, and a balance in US dollars. A balance in
    /// any other currency, or in units of a site's own, is compared to
    /// nothing.
    pub(super) fn reading(&self) -> Option<Reading> {
        if self.state != "ok" || self.stale {
            return None;
        }
        let spent = matches!(self.key_status.as_deref(), Some("额度用尽" | "余额不足"));
        let limited = || self.plans.iter().filter(|p| !p.unlimited);
        let percent = limited()
            .filter_map(|p| Some((p.used?, p.total.filter(|total| *total > 0.)?)))
            .map(|(used, total)| ((total - used) / total * 100.).clamp(0., 100.))
            .reduce(f64::min);
        let mut balances = limited()
            .filter(|p| p.total.is_none())
            .filter_map(|p| Some((p.unit.as_str(), p.remaining?)))
            .filter(|(unit, left)| *unit == "USD" || *left > 0.)
            .peekable();
        let usd = balances
            .peek()
            .is_some()
            .then(|| {
                balances.try_fold(f64::INFINITY, |least, (unit, left)| {
                    (unit == "USD").then(|| least.min(left))
                })
            })
            .flatten();
        let reading = Reading {
            percent,
            usd,
            exhausted: spent || percent == Some(0.) || usd.is_some_and(|left| left <= 0.),
        };
        (reading != Reading::default()).then_some(reading)
    }
}

#[cfg(test)]
#[path = "watched_tests.rs"]
mod tests;
