//! pi linked to other platforms' gateways. A link is the user's wish that pi
//! reach one other gateway; that gateway hands out a key of its own for it,
//! with a new id each time, and pi's gateway writes a node of its own for it
//! into `models.json` while it runs. Requests that come in with the key are
//! pi's: they are answered and kept as pi's own are.
//!
//! The key is made before the link is kept and taken back after the link
//! goes: what a change cut off in between leaves is put right as pi's
//! gateway starts or stops, or as Vela opens. A key no link names goes; a
//! link whose key is gone is handed a new one; a node waiting to be written
//! with a key taken back since is not written.
use super::files::Mode;
use super::models::{escape, Node};
use super::*;
use serde::Deserialize;

/// One link: the gateway pi reaches, and the id of the key it was handed.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Link {
    pub(in crate::gateway) client: ClientId,
    pub(in crate::gateway) key_id: String,
}

/// A key a gateway handed out for a link of pi's, and when.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Issued {
    pub(in crate::gateway) client: ClientId,
    pub(in crate::gateway) key_id: String,
    /// Milliseconds since the epoch.
    pub(in crate::gateway) at: i64,
}

/// When a link's node was in pi's `models.json` as the gateway wrote it:
/// from the first time it was written with the key the link was handed to
/// when the link went or was handed another key. What pi asked through a
/// node of the link's name meanwhile went through the gateway, a node pi
/// still holds after the gateway stopped included; at any other time it was
/// someone else's.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Span {
    pub(in crate::gateway) client: ClientId,
    pub(in crate::gateway) key_id: String,
    /// Milliseconds since the epoch.
    pub(in crate::gateway) from: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(in crate::gateway) until: Option<i64>,
}

/// pi's links, kept in its store.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Links {
    /// The links that are on, in the order they were made.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(in crate::gateway) on: Vec<Link>,
    /// Every key handed out for a link, kept after the link and the key are
    /// gone, so that what was asked with it stays pi's.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(in crate::gateway) issued: Vec<Issued>,
    /// When each link's node was written; none in what was kept before
    /// this was, where each key counts from when it was handed out.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(in crate::gateway) written: Option<Vec<Span>>,
}
impl Links {
    pub(in crate::gateway) fn is_empty(&self) -> bool {
        self.on.is_empty()
            && self.issued.is_empty()
            && self.written.as_ref().is_none_or(Vec::is_empty)
    }
    pub(in crate::gateway) fn get(&self, client: ClientId) -> Option<&Link> {
        self.on.iter().find(|link| link.client == client)
    }
    /// When each link's node was written: in what was kept before that was,
    /// each key from when it was handed out on.
    fn spans(&self) -> Vec<Span> {
        self.written.clone().unwrap_or_else(|| {
            self.issued
                .iter()
                .map(|issued| Span {
                    client: issued.client,
                    key_id: issued.key_id.clone(),
                    from: issued.at,
                    until: None,
                })
                .collect()
        })
    }
    /// Brings when each link's node was written up to `nodes`, pi's nodes
    /// as now written, at `now`: a link whose node is written is from now
    /// on, where it was not already, and one that went or was handed
    /// another key ends now. Of what was kept before this was, a link
    /// whose node is not written now ends too.
    pub(in crate::gateway) fn track(&mut self, nodes: &BTreeMap<String, Node>, now: i64) {
        let before = self.written.is_none();
        let mut spans = self.spans();
        let on = |span: &Span| {
            self.on
                .iter()
                .any(|link| link.client == span.client && link.key_id == span.key_id)
        };
        for span in spans.iter_mut().filter(|span| span.until.is_none()) {
            if !on(span) || (before && !nodes.contains_key(span.client.pi_node())) {
                span.until = Some(now);
            }
        }
        for link in &self.on {
            let open = spans.iter().any(|span| {
                span.until.is_none() && span.client == link.client && span.key_id == link.key_id
            });
            if !open && nodes.contains_key(link.client.pi_node()) {
                spans.push(Span {
                    client: link.client,
                    key_id: link.key_id.clone(),
                    from: now,
                    until: None,
                });
            }
        }
        self.written = Some(spans);
    }
}

/// pi's links as pi's gateway keeps them under `data_dir`, Vela's own
/// directory, whether or not the gateway runs.
fn kept_links(data_dir: &Path) -> Links {
    #[derive(Default, Deserialize)]
    #[serde(default, rename_all = "camelCase")]
    struct Kept {
        pi_links: Links,
    }
    std::fs::read(data_dir.join("pi").join("gateway.json"))
        .ok()
        .and_then(|raw| serde_json::from_slice::<Kept>(&raw).ok())
        .map(|kept| kept.pi_links)
        .unwrap_or_default()
}

/// Every key handed out for a link of pi's, by the gateway that handed it
/// out, as kept under `data_dir`.
pub fn issued_link_keys(data_dir: &Path) -> Vec<(ClientId, String)> {
    kept_links(data_dir)
        .issued
        .into_iter()
        .map(|issued| (issued.client, issued.key_id))
        .collect()
}

/// When each link's node was written, as kept under `data_dir`: the client
/// linked to, from when, and until when where it is over.
pub fn link_spans(data_dir: &Path) -> Vec<(ClientId, i64, Option<i64>)> {
    kept_links(data_dir)
        .spans()
        .into_iter()
        .map(|span| (span.client, span.from, span.until))
        .collect()
}

/// One link as the view has it.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PiLinkInfo {
    pub client_id: ClientId,
    /// The node's name in pi's `models.json`, its provider in pi.
    pub node_name: String,
    pub enabled: bool,
    pub node: PiNodeState,
    /// `auth.json` holds a login of the node's name, which pi would use in
    /// place of the node's key.
    pub auth_conflict: bool,
    /// The models last written into the node, in order.
    pub models: Vec<PiNodeModel>,
    /// The gateway linked to runs: pi's requests are refused while it does
    /// not, and pi does not ask again.
    pub target_running: bool,
    /// The link is on and its gateway has no longer the key it was handed;
    /// a new one is handed out as pi's gateway next starts or stops.
    pub key_missing: bool,
}

/// What stands of a link's node in pi's files.
#[derive(Default)]
pub(in crate::gateway) struct PiLinkNode {
    pub node: PiNodeState,
    pub auth_conflict: bool,
    pub models: Vec<PiNodeModel>,
}

/// Whether this Vela links pi to `client`: a server has no Antigravity.
fn listed(client: ClientId) -> bool {
    cfg!(feature = "desktop") || client != ClientId::Agy
}

fn stopped() -> AppError {
    AppError::new(code::GATEWAY_STOPPED, "请先启用 pi 网关")
}

impl Gateway {
    /// Hands out a key for a link of pi's to this gateway.
    fn issue_link_key(&self) -> Result<model::EntryKey> {
        let _mutation = self.0.registry.mutation.lock();
        let mut s = self.0.inner.lock();
        if let Some(error) = &s.recovery_error {
            return Err(error.clone());
        }
        if s.running {
            takeover::check_pending_store(&self.0.data)?;
        }
        let mut next = s.store.clone();
        let key = next.issue_linked_key(self.0.client, ClientId::Pi);
        s.revision = next.persist(&self.0.data.join("gateway.json"), &s.revision)?;
        self.replace_store(&mut s, next);
        Ok(key)
    }
    /// Takes back the keys this gateway handed out for pi's links, but
    /// those of `keep`.
    fn revoke_link_keys(&self, keep: &[String]) -> Result<()> {
        let _mutation = self.0.registry.mutation.lock();
        let mut s = self.0.inner.lock();
        let mut next = s.store.clone();
        if !next.revoke_linked_keys(ClientId::Pi, keep) {
            return Ok(());
        }
        if let Some(error) = &s.recovery_error {
            return Err(error.clone());
        }
        if s.running {
            takeover::check_pending_store(&self.0.data)?;
        }
        s.revision = next.persist(&self.0.data.join("gateway.json"), &s.revision)?;
        self.replace_store(&mut s, next);
        Ok(())
    }
    /// The token of the key `id`, where this gateway has it.
    fn link_token(&self, id: &str) -> Option<String> {
        let s = self.0.inner.lock();
        let key = s.store.entry_keys.iter().find(|key| key.id == id)?;
        Some(key.token.clone())
    }
    /// Tells pi's gateway that what this one serves may have changed: where
    /// pi is linked to it, its node is written again. Called with no lock of
    /// the gateway's held.
    pub(in crate::gateway) fn pi_link_models_changed(&self) {
        if self.0.client == ClientId::Pi {
            return;
        }
        let Some(pi) = self.0.registry.gateway(ClientId::Pi) else {
            return;
        };
        let linked =
            pi.0.inner
                .lock()
                .store
                .pi_links
                .get(self.0.client)
                .is_some();
        if linked {
            pi.schedule_catalog_sync_if_enabled();
        }
    }

    /// Keeps `links` in the store, and on disk; with `forget`, the default
    /// model of that node goes too.
    fn save_links(&self, s: &mut Inner, links: Links, forget: Option<&str>) -> Result<()> {
        let mut next = s.store.clone();
        next.pi_links = links;
        next.pi_links.track(&next.pi.nodes, storage::now_ms());
        if let Some(node) = forget {
            if next
                .pi
                .default_model
                .as_ref()
                .is_some_and(|chosen| chosen.provider == node)
            {
                next.pi.default_model = None;
            }
        }
        s.revision = next.persist(&self.0.data.join("gateway.json"), &s.revision)?;
        let editable = s.editable_mut();
        editable.store.pi_links = next.pi_links;
        editable.store.pi = next.pi;
        Ok(())
    }
    /// The nodes of the links whose gateway is there and has the link's key,
    /// by name. Read with no lock of the gateway's held; a gateway whose
    /// models cannot be read leaves its node as it is.
    pub(in crate::gateway) fn link_nodes(&self, port: u16) -> BTreeMap<String, Node> {
        let links = self.0.inner.lock().store.pi_links.on.clone();
        links
            .into_iter()
            .filter_map(|link| {
                let target = self.0.registry.gateway(link.client)?;
                let token = target.link_token(&link.key_id)?;
                let models = target.pi_models(port).ok()?;
                let node = Node::link(link.client, port, &token, models);
                Some((link.client.pi_node().to_owned(), node))
            })
            .collect()
    }
    /// Whether `node`, made with no lock held, is still that of a link that
    /// is on and of the key its gateway has for it; pi's own always is.
    pub(in crate::gateway) fn link_current(&self, s: &Inner, name: &str, node: &Node) -> bool {
        match pi_node_client(name) {
            Some(ClientId::Pi) => true,
            Some(client) => {
                s.store.pi_links.get(client).is_some()
                    && self
                        .0
                        .registry
                        .keys_for(client, ClientId::Pi)
                        .iter()
                        .any(|token| escape(token) == node.api_key)
            }
            None => false,
        }
    }
    /// Brings each gateway's keys for pi's links to what the links are: a
    /// key no link names goes, and a link whose key is gone is handed a new
    /// one. Called with no lock of the gateway's held; the first failure is
    /// answered once every gateway was seen to.
    pub(in crate::gateway) fn reconcile_links(&self) -> Result<()> {
        let mut failure = None;
        for client in PI_LINKABLE {
            let Some(target) = self.0.registry.gateway(client) else {
                continue;
            };
            let link = self.0.inner.lock().store.pi_links.get(client).cloned();
            let keep: Vec<_> = link.iter().map(|link| link.key_id.clone()).collect();
            if let Err(error) = target.revoke_link_keys(&keep) {
                failure.get_or_insert(error);
                continue;
            }
            let Some(link) = link else {
                continue;
            };
            if target.link_token(&link.key_id).is_some() {
                continue;
            }
            let handed = target.issue_link_key().and_then(|key| {
                let saved = {
                    let mut s = self.0.inner.lock();
                    let mut links = s.store.pi_links.clone();
                    if let Some(on) = links.on.iter_mut().find(|on| on.client == client) {
                        on.key_id = key.id.clone();
                    }
                    links.issued.push(Issued {
                        client,
                        key_id: key.id.clone(),
                        at: storage::now_ms(),
                    });
                    self.save_links(&mut s, links, None)
                };
                if saved.is_err() {
                    let _ = target.revoke_link_keys(&[]);
                }
                saved
            });
            if let Err(error) = handed {
                failure.get_or_insert(error);
            }
        }
        self.0.registry.changed();
        failure.map_or(Ok(()), Err)
    }

    /// Links pi to `client`'s gateway, or takes the link back. Linking hands
    /// out the key first and keeps the link, then writes the node where pi's
    /// gateway runs; a node that cannot be written takes the link and its key
    /// back with it. Unlinking takes the node out with the link, and the
    /// default model with them where it was one of the node's, then the key:
    /// a key that cannot be taken back is told, and stays until it can.
    pub async fn set_pi_link(
        &self,
        client: ClientId,
        enabled: bool,
        expected: &str,
    ) -> Result<View> {
        if self.0.client != ClientId::Pi {
            return Err(AppError::new(code::CLIENT, "只有 pi 网关可以接入其他平台"));
        }
        if !PI_LINKABLE.contains(&client) || !listed(client) {
            return Err(AppError::new(code::CLIENT, "不能把 pi 接入该平台"));
        }
        let _listener = self.0.registry.lifecycle.lock().await;
        let _lifecycle = self.0.lifecycle.lock().await;
        {
            let s = self.0.inner.lock();
            if self.view_revision(&s)? != expected {
                return Err(AppError::new(code::CONFLICT, "网关设置已变化，请重试"));
            }
            if let Some(error) = &s.recovery_error {
                return Err(error.clone());
            }
        }
        let target =
            self.0.registry.gateway(client).ok_or_else(|| {
                AppError::new(code::CLIENT, &format!("{} 网关不可用", client.name()))
            })?;
        let result = if enabled {
            self.link_on(client, &target)
        } else {
            self.link_off(client, &target)
        };
        self.0.registry.changed();
        result?;
        self.try_view()
    }
    fn link_on(&self, client: ClientId, target: &Gateway) -> Result<()> {
        if let Some(link) = self.0.inner.lock().store.pi_links.get(client) {
            if target.link_token(&link.key_id).is_some() {
                return Ok(());
            }
        }
        // A key left by a link cut off before goes first.
        target.revoke_link_keys(&[])?;
        let key = target.issue_link_key()?;
        {
            let mut s = self.0.inner.lock();
            let mut links = s.store.pi_links.clone();
            links.on.retain(|link| link.client != client);
            links.on.push(Link {
                client,
                key_id: key.id.clone(),
            });
            links.issued.push(Issued {
                client,
                key_id: key.id.clone(),
                at: storage::now_ms(),
            });
            if let Err(error) = self.save_links(&mut s, links, None) {
                drop(s);
                let _ = target.revoke_link_keys(&[]);
                return Err(error);
            }
        }
        if !self.0.inner.lock().running {
            return Ok(());
        }
        let written = (|| {
            let port = self.try_listener_view()?.port;
            let node = Node::link(client, port, &key.token, target.pi_models(port)?);
            let _settings = self.pi_guard(None, false)?;
            let mut s = self.0.inner.lock();
            if !s.running {
                return Ok(());
            }
            self.settle_pi(&mut s)?;
            let home = s.store.pi.home.clone().ok_or_else(stopped)?;
            let name = client.pi_node();
            let wanted = BTreeMap::from([(name.to_owned(), Some(node))]);
            match self
                .align_pi(&mut s, &home, wanted, Mode::Sync, Mode::Sync)?
                .first()
            {
                Some((_, why)) => Err(why.error(name)),
                None => Ok(()),
            }
        })();
        if let Err(error) = written {
            // The link goes back off, and its key with it.
            let mut s = self.0.inner.lock();
            let mut links = s.store.pi_links.clone();
            links.on.retain(|link| link.client != client);
            let _ = self.save_links(&mut s, links, None);
            drop(s);
            let _ = target.revoke_link_keys(&[]);
            return Err(error);
        }
        Ok(())
    }
    fn link_off(&self, client: ClientId, target: &Gateway) -> Result<()> {
        let name = client.pi_node();
        let running = self.0.inner.lock().running;
        {
            let _settings = if running {
                self.pi_guard(None, true)?
            } else {
                None
            };
            // The node goes with the link under one hold of the lock: a sync
            // in between would find the link on and its key there, and write
            // the node back for the key to be taken back under it.
            let mut s = self.0.inner.lock();
            if running {
                self.settle_pi(&mut s)?;
                if let Some(home) = s.store.pi.home.clone().filter(|_| s.running) {
                    let wanted = BTreeMap::from([(name.to_owned(), None)]);
                    self.align_pi(&mut s, &home, wanted, Mode::Sync, Mode::Sync)?;
                }
            }
            let mut links = s.store.pi_links.clone();
            links.on.retain(|link| link.client != client);
            self.save_links(&mut s, links, Some(name))?;
        }
        #[cfg(test)]
        if let Some(meanwhile) = UNLINKED.take() {
            meanwhile();
        }
        if let Err(error) = target.revoke_link_keys(&[]) {
            self.0.inner.lock().error = Some(format!(
                "已断开接入，但未能删除 {} 网关中的 pi 接入 Key：{}；将在 pi 网关下次启停时重试",
                client.name(),
                error.message
            ));
        }
        Ok(())
    }

    /// The links as the view lists them, each with what `node_of` tells of
    /// its node. Called with no lock of the gateway's held.
    pub(in crate::gateway) fn links_view(
        &self,
        links: &Links,
        node_of: impl Fn(ClientId) -> PiLinkNode,
    ) -> Vec<PiLinkInfo> {
        PI_LINKABLE
            .into_iter()
            .filter(|client| listed(*client))
            .map(|client| {
                let link = links.get(client);
                let (target_running, held) = self
                    .0
                    .registry
                    .gateway(client)
                    .map(|target| {
                        let held =
                            link.is_some_and(|link| target.link_token(&link.key_id).is_some());
                        (target.0.inner.lock().running, held)
                    })
                    .unwrap_or_default();
                let PiLinkNode {
                    node,
                    auth_conflict,
                    models,
                } = node_of(client);
                PiLinkInfo {
                    client_id: client,
                    node_name: client.pi_node().into(),
                    enabled: link.is_some(),
                    node,
                    auth_conflict,
                    models,
                    target_running,
                    key_missing: link.is_some() && !held,
                }
            })
            .collect()
    }
}

#[cfg(test)]
thread_local! {
    /// What a test does once a link was taken out and before its key is
    /// taken back.
    static UNLINKED: std::cell::RefCell<Option<Box<dyn FnOnce()>>> =
        const { std::cell::RefCell::new(None) };
}

#[cfg(test)]
#[path = "links_tests.rs"]
mod tests;
