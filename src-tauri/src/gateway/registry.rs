//! Shared gateway ports prevent self-routing and cross-client loops.
use super::{listener::Listener, model::EntryKey, ClientId, Gateway, Shared};
use crate::storage::Result;
use parking_lot::{Mutex, RwLock};
use std::path::PathBuf;
use std::sync::{Arc, Weak};

#[derive(Clone)]
pub(super) struct TokenEntry {
    pub client: ClientId,
    pub token: String,
    /// The keys the client handed out besides `token`, each with the client
    /// whose requests it carries where that is another's: pi's, for the key
    /// of a link of pi's. A client stays one entry however many it has.
    pub keys: Vec<(String, Option<ClientId>)>,
    pub shared: Weak<Shared>,
}
fn tokens(keys: &[EntryKey]) -> Vec<(String, Option<ClientId>)> {
    keys.iter()
        .map(|key| (key.token.clone(), key.origin))
        .collect()
}

pub struct Registry {
    pub mutation: Mutex<()>,
    tokens: RwLock<Arc<Vec<TokenEntry>>>,
    pub port: Arc<std::sync::atomic::AtomicU16>,
    pub lifecycle: tokio::sync::Mutex<()>,
    pub listener: Listener,
    pub freeze: super::freeze::Gate,
    /// DSH's home, whose key a provider of any of the gateways may follow.
    pub dsh_home: Mutex<Option<PathBuf>>,
}
impl Registry {
    pub fn new(data: PathBuf, port: Option<u16>) -> Result<Self> {
        let listener = Listener::load(data.join("gateway-listener.json"), port)?;
        let port = listener.view().port;
        Ok(Self {
            mutation: Mutex::new(()),
            tokens: RwLock::new(Arc::new(Vec::new())),
            port: Arc::new(std::sync::atomic::AtomicU16::new(port)),
            lifecycle: tokio::sync::Mutex::new(()),
            listener,
            freeze: super::freeze::Gate::default(),
            dsh_home: Mutex::default(),
        })
    }
    pub fn gateway(&self, client: ClientId) -> Option<Gateway> {
        self.tokens_snapshot()
            .iter()
            .filter_map(|entry| entry.shared.upgrade())
            .find(|g| g.client == client)
            .map(Gateway)
    }
    pub(super) fn gateways(&self) -> Vec<Arc<Shared>> {
        self.tokens_snapshot()
            .iter()
            .filter_map(|entry| entry.shared.upgrade())
            .collect()
    }
    pub(super) fn tokens_snapshot(&self) -> Arc<Vec<TokenEntry>> {
        self.tokens.read().clone()
    }
    /// The keys `client` holds for the requests of `caller`, as published.
    pub(super) fn keys_for(&self, client: ClientId, caller: ClientId) -> Vec<String> {
        self.tokens_snapshot()
            .iter()
            .filter(|entry| entry.client == client && entry.shared.strong_count() > 0)
            .flat_map(|entry| &entry.keys)
            .filter(|(_, origin)| *origin == Some(caller))
            .map(|(token, _)| token.clone())
            .collect()
    }
    fn update_tokens(&self, edit: impl FnOnce(&mut Vec<TokenEntry>)) {
        let mut current = self.tokens.write();
        let mut next = current.as_ref().clone();
        // Do not upgrade and drop a final Shared while holding this write lock:
        // Shared::drop unregisters itself. A weak entry never keeps it alive.
        next.retain(|entry| entry.shared.strong_count() > 0);
        edit(&mut next);
        *current = Arc::new(next);
    }
    /// Called under the shared lifecycle lock before an activation transaction.
    /// Never rotate a peer's credential or publish this value outside that transaction.
    pub fn unique_local_token(&self, client: ClientId, current: &str) -> String {
        let snapshot = self.tokens_snapshot();
        let mut candidate = current.to_owned();
        while candidate.is_empty()
            || snapshot.iter().any(|entry| {
                entry.client != client
                    && entry.shared.strong_count() > 0
                    && entry.token == candidate
            })
        {
            candidate = super::model::new_local_token();
        }
        candidate
    }
    pub fn changed(&self) {
        for gateway in self.gateways() {
            let _ = gateway.events.send(());
        }
    }
    pub(super) fn register(&self, shared: &Arc<Shared>, token: &str, keys: &[EntryKey]) {
        self.update_ports();
        self.update_tokens(|entries| {
            entries.retain(|entry| entry.client != shared.client);
            entries.push(TokenEntry {
                client: shared.client,
                token: token.to_owned(),
                keys: tokens(keys),
                shared: Arc::downgrade(shared),
            });
            // Whichever was opened first, they are gone through in one order.
            entries.sort_by_key(|entry| entry.client as u8);
        });
    }
    /// Publish only after the private store transaction has committed or reloaded.
    pub(super) fn publish_token(&self, shared: &Arc<Shared>, token: &str, keys: &[EntryKey]) {
        let identity = Arc::as_ptr(shared);
        self.update_tokens(|entries| {
            if let Some(entry) = entries
                .iter_mut()
                .find(|entry| entry.shared.as_ptr() == identity)
            {
                entry.token = token.to_owned();
                entry.keys = tokens(keys);
            }
        });
    }
    pub(super) fn unregister(&self, shared: &Shared) {
        self.update_tokens(|entries| {
            entries.retain(|entry| !std::ptr::eq(entry.shared.as_ptr(), shared));
        });
    }
    pub fn update_ports(&self) {
        // Published as a whole after a listener transaction; never mutate in place.
        let port = self.listener.view().port;
        self.port.store(port, std::sync::atomic::Ordering::Relaxed);
    }
}
