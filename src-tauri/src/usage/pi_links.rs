//! pi's requests that Vela hands to another client's providers. pi asks
//! them through a node of its own for each client (`vela-codex` and the
//! like), with a gateway key Vela issued for that client alone; the gateway
//! records each such request as one of that client's, under the key. The
//! same request is in pi's session file, and is counted once: as the
//! client's, and on pi's own page as pi's through the node.
use super::model::Record;
use crate::gateway::ClientId;
use std::{collections::BTreeMap, path::Path};

/// pi's node for the client `client`, as usage records name it.
pub(crate) fn node_of(client: &str) -> Option<&'static str> {
    crate::gateway::PI_LINKABLE
        .iter()
        .find(|of| of.usage_name() == client)
        .map(|of| of.pi_node())
}

/// The client whose providers pi's provider `node` reaches, where it is a
/// node of Vela's for one.
pub(crate) fn node_client(node: &str) -> Option<ClientId> {
    crate::gateway::pi_node_client(node).filter(|client| *client != ClientId::Pi)
}

/// The keys Vela issued for pi to reach another client's providers, ever:
/// the client of each and the key's id.
fn issued_link_keys(data_dir: &Path) -> Vec<(ClientId, String)> {
    crate::gateway::pi::issued_link_keys(data_dir)
}

/// When the gateway had written pi's node for each client, by the node's
/// name: from, and until where that is over, in milliseconds.
pub(crate) type Written = BTreeMap<&'static str, Vec<(i64, Option<i64>)>>;

/// When the gateway had written pi's node for each client, as `data_dir`
/// keeps it; none where there is no directory.
pub(crate) fn written(data_dir: Option<&Path>) -> Written {
    let mut out = Written::new();
    for (client, from, until) in data_dir
        .map(crate::gateway::pi::link_spans)
        .unwrap_or_default()
    {
        out.entry(client.pi_node()).or_default().push((from, until));
    }
    out
}

/// The keys pi reached other clients' providers with, by id, with the
/// client of each as usage records name it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Links(BTreeMap<String, &'static str>);
impl Links {
    /// The keys issued in `data_dir`; none where there is no directory.
    pub(crate) fn load(data_dir: Option<&Path>) -> Self {
        #[cfg(test)]
        if let Some(keys) = ISSUED.with(|issued| issued.borrow().clone()) {
            return Self::of(keys);
        }
        Self::of(data_dir.map(issued_link_keys).unwrap_or_default())
    }
    pub(crate) fn of(keys: impl IntoIterator<Item = (ClientId, String)>) -> Self {
        Self(
            keys.into_iter()
                .map(|(client, id)| (id, client.usage_name()))
                .collect(),
        )
    }
    /// Whether the gateway's record `r` is of a request pi made through a
    /// node for its client.
    pub(crate) fn linked(&self, r: &Record) -> bool {
        r.source == "proxy"
            && r.entry_key
                .as_deref()
                .and_then(|key| self.0.get(key))
                .is_some_and(|client| *client == r.client)
    }
    /// The ids of the keys, as a JSON list for SQLite's `json_each`.
    pub(crate) fn json(&self) -> String {
        serde_json::to_string(&self.0.keys().collect::<Vec<_>>()).unwrap_or_else(|_| "[]".into())
    }
    /// The ids of the keys issued for `client`, as usage records name it, as
    /// `json` gives them.
    pub(crate) fn json_of(&self, client: &str) -> String {
        let keys: Vec<_> = self
            .0
            .iter()
            .filter(|(_, owner)| **owner == client)
            .map(|(id, _)| id)
            .collect();
        serde_json::to_string(&keys).unwrap_or_else(|_| "[]".into())
    }
    /// The clients keys were issued for, as usage records name them.
    pub(crate) fn clients(&self) -> Vec<&'static str> {
        let mut clients: Vec<_> = self.0.values().copied().collect();
        clients.sort_unstable();
        clients.dedup();
        clients
    }
}

/// The client whose providers pi's record `r` was asked of through Vela,
/// where it went through a node for one.
pub(crate) fn target(r: &Record) -> Option<&'static str> {
    let attempt = r.attempts.first()?;
    if r.source != "pi" {
        return None;
    }
    through(&attempt.transport, attempt.api_provider.as_deref())
}

/// The client whose providers a line of pi's read as having gone by
/// `transport` to its provider `node` reached, where it went through Vela's
/// node for one.
pub(crate) fn through(transport: &str, node: Option<&str>) -> Option<&'static str> {
    if transport != super::pi_sessions::THROUGH_VELA {
        return None;
    }
    node_client(node?).map(ClientId::usage_name)
}

#[cfg(test)]
#[path = "pi_links_tests.rs"]
mod tests;
#[cfg(test)]
thread_local! {
    /// The keys a test says were issued, in place of those of its directory.
    static ISSUED: std::cell::RefCell<Option<Vec<(ClientId, String)>>> =
        const { std::cell::RefCell::new(None) };
}
/// Has `Links::load` give `keys` on this thread from now on.
#[cfg(test)]
pub(crate) fn issue_for_test(keys: Vec<(ClientId, String)>) {
    ISSUED.with(|issued| *issued.borrow_mut() = Some(keys));
}
