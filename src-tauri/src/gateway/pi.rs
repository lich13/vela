//! pi on the gateway. Each provider speaks its own protocol, as Grok's do,
//! and pi reaches all of them through one node, `providers.vela`, of its
//! `models.json`, written while the gateway runs; the default model the user
//! picks goes into pi's `settings.json` meanwhile. pi may also be linked to
//! other platforms' gateways, each reached through a node of its own beside
//! `vela`, with a key that gateway handed out for the link. Providers of pi's
//! own come in by hand, or are imported from pi's `models.json` and CC Switch.
use super::*;

pub(super) mod document;
pub(super) mod files;
pub(super) mod links;
pub(super) mod models;
pub(super) mod web;
pub(crate) use document::blank as blank_jsonc;
pub(crate) use files::{Chosen, Snapshot};
pub(crate) use links::Links;
pub use links::PiLinkInfo;
pub use links::{issued_link_keys, link_spans};
pub use web::PiWebInfo;
pub(crate) use web::WebWish;

/// What stands of the gateway's node in `models.json`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum PiNodeState {
    /// There is no `providers.vela`.
    #[default]
    Absent,
    /// It is the one the gateway wrote.
    Managed,
    /// The gateway wrote it and it was changed outside since.
    Modified,
    /// Someone else's is there under that name.
    Foreign,
}

/// One model the gateway wrote into the node.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PiNodeModel {
    pub id: String,
    pub protocol: provider_protocol::Protocol,
}

/// What stands of the gateway in pi's own files; only pi's gateway has it.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PiGatewayInfo {
    pub node: PiNodeState,
    /// `auth.json` holds a login named `vela`, which pi would use in place of
    /// the node's key.
    pub auth_conflict: bool,
    /// The models last written into the node, in order.
    pub models: Vec<PiNodeModel>,
    /// The node of the default model, pi's provider; `vela` for one of the
    /// gateway's own.
    pub default_provider: Option<String>,
    /// The default model written into `settings.json`; none when none was.
    pub default_model: Option<String>,
    /// That default has since been changed outside.
    pub default_modified: bool,
    /// `models.json` holds a block comment, which pi cannot read.
    pub block_comments: bool,
    /// The version of the pi found on this machine.
    pub version: Option<String>,
    /// The other platforms' gateways pi may be linked to, each with its node.
    pub links: Vec<PiLinkInfo>,
    /// pi's web search through the gateway, where pi-web-access is installed.
    pub web: Option<PiWebInfo>,
    /// The revision of `models.json` as read, which writing the nodes again
    /// holds to; none where it cannot be read.
    pub models_revision: Option<String>,
}

pub(super) fn current(running: bool) -> current::Current {
    current::Current::new(if running {
        current::Kind::Gateway
    } else {
        current::Kind::Official
    })
}

impl Gateway {
    pub fn pi_companion(&self, data: PathBuf) -> Result<Self> {
        let gateway = Self::new_client(data, ClientId::Pi, Some(self.0.registry.clone()))?;
        {
            let mut s = gateway.0.inner.lock();
            // A new gateway of pi's sends to the whole queue.
            if s.revision == "missing" {
                s.editable_mut().store.mode = "auto".into();
            }
        }
        // A change of pi's files cut off when Vela last ran is finished.
        let settled = gateway.pi_guard(None, false).and_then(|_settings| {
            let mut s = gateway.0.inner.lock();
            gateway.settle_pi(&mut s)
        });
        // So are the keys of pi's links, as the links stand.
        let settled = settled.and_then(|()| gateway.reconcile_links());
        if let Err(error) = settled {
            gateway.0.inner.lock().error = Some(error.message);
        }
        Ok(gateway)
    }

    /// pi's part of the view; `None` for every other client.
    pub(super) fn pi_info(&self) -> Option<PiGatewayInfo> {
        (self.0.client == ClientId::Pi).then(PiGatewayInfo::default)
    }

    pub(super) async fn start_pi(&self, home: &Path, expected: &str) -> Result<View> {
        let _listener = self.0.registry.lifecycle.lock().await;
        let _lifecycle = self.0.lifecycle.lock().await;
        let token = {
            let s = self.0.inner.lock();
            if self.view_revision(&s)? != expected {
                return Err(AppError::new(code::CONFLICT, "网关设置已变化，请重试"));
            }
            if s.running {
                drop(s);
                return self.try_view();
            }
            if let Some(error) = &s.recovery_error {
                return Err(error.clone());
            }
            s.store.local_token.clone()
        };
        let listener = self.0.registry.listener.prepare().await?;
        self.0.registry.update_ports()?;
        self.0.registry.listener.check_revision()?;
        let token = self.0.registry.unique_local_token(ClientId::Pi, &token);
        let port = self.try_listener_view()?.port;
        // The links' keys first, so that each node is made with its own; a
        // gateway whose keys cannot be brought to the links is told of after.
        let reconciled = self.reconcile_links();
        let models = self.pi_models(port)?;
        let mut nodes = self.link_nodes(port);
        let _settings = self.pi_guard(Some(home), true)?;
        {
            let mut s = self.0.inner.lock();
            if self.view_revision_with_listener(&s, &listener.revision) != expected {
                return Err(AppError::new(
                    code::CONFLICT,
                    "绑定端口期间设置已变化，请重试",
                ));
            }
            self.0.registry.listener.activate_with(
                ClientId::Pi,
                listener.socket,
                self.0.registry.clone(),
                || {
                    // pi's files first: a change of them cut off before is
                    // finished, and a node or login pi has of someone else's
                    // keeps the gateway off.
                    self.settle_pi(&mut s)?;
                    // The wish to run and the token the node carries go into
                    // the store with the change of pi's files, so that one
                    // cut off is finished as Vela opens again and the gateway
                    // the files name comes back with it.
                    let (revision, kept) = (s.revision.clone(), s.store.clone());
                    let mut next = kept.clone();
                    next.local_token = token;
                    next.resume = Some(model::Resume {
                        home: home.to_owned(),
                        desired: true,
                        pair_hash: String::new(),
                    });
                    self.replace_store(&mut s, next);
                    let path = self.0.data.join("gateway.json");
                    nodes.insert(
                        document::NODE.into(),
                        models::Node::new(port, &s.store.local_token, models),
                    );
                    let taken = self.take_over_pi(&mut s, home, nodes).and_then(|_held| {
                        let store = s.store.clone();
                        s.revision = store.persist(&path, &s.revision)?;
                        Ok(())
                    });
                    if let Err(error) = taken {
                        // With no change left to finish, the gateway stays
                        // off, and so it comes back.
                        if s.store.pi.pending.is_none() {
                            let mut back = kept;
                            back.pi = s.store.pi.clone();
                            back.pi_links = s.store.pi_links.clone();
                            if s.revision != revision {
                                if let Ok(saved) = back.persist(&path, &s.revision) {
                                    s.revision = saved;
                                }
                            }
                            self.replace_store(&mut s, back);
                        }
                        return Err(error);
                    }
                    {
                        let editable = s.editable_mut();
                        editable.home = Some(home.to_owned());
                        editable.running = true;
                    }
                    s.last_successful = None;
                    s.shutdown = Some(watch::channel(false).0);
                    s.error = reconciled.err().map(|error| error.message);
                    self.0.admission.configure_store(&s.store, true);
                    self.0.compaction.provider_names(&s.store.providers);
                    self.wake_endpoint_prober();
                    Ok(())
                },
            )?;
        }
        self.0.registry.changed();
        self.try_view()
    }

    /// Quitting Vela keeps the wish to come back with the next start; turning
    /// the gateway off gives it up.
    pub(super) async fn stop_pi(&self, preserve: bool) -> Result<View> {
        let _listener = self.0.registry.lifecycle.lock().await;
        let _lifecycle = self.0.lifecycle.lock().await;
        let settings = self.pi_guard(None, true);
        {
            let mut s = self.0.inner.lock();
            if !preserve {
                let mut next = s.store.clone();
                if let Some(resume) = next.resume.as_mut().filter(|r| r.desired) {
                    resume.desired = false;
                    s.revision = next.persist(&self.0.data.join("gateway.json"), &s.revision)?;
                    self.replace_store(&mut s, next);
                }
            }
            if let Some(shutdown) = s.shutdown.take() {
                let _ = shutdown.send(true);
            }
            s.editable_mut().running = false;
            // The node and the default model go back out of pi's files; what
            // keeps them there is told, and the gateway stops all the same.
            let released = match &settings {
                Ok(_) => self.release_pi(&mut s),
                Err(error) => Err(error.clone()),
            };
            s.error = released.err().map(|error| error.message);
            self.0.admission.configure_store(&s.store, false);
            self.wake_endpoint_prober();
        }
        drop(settings);
        if let Err(error) = self.reconcile_links() {
            self.0.inner.lock().error.get_or_insert(error.message);
        }
        self.0.registry.listener.deactivate(ClientId::Pi).await?;
        self.0.clients.lock().clear();
        self.0.registry.changed();
        self.try_view()
    }
}

/// The import of providers from outside Vela: pi's own, and CC Switch's.
pub(super) mod import;

/// Where an import item comes from: pi's own `models.json`, or CC Switch.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum PiImportSource {
    Pi,
    CcSwitch,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum PiImportStatus {
    /// Can be imported.
    Ready,
    /// pi's gateway has it already.
    Imported,
    /// Can be imported once a key is typed.
    NeedsKey,
    /// Cannot be one provider.
    Unsupported,
}

/// One provider an import could bring in. It names no key.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PiImportItem {
    /// Unique within the preview.
    pub id: String,
    pub source: PiImportSource,
    /// CC Switch only: the app its card is for, as `Claude Code`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub app: Option<String>,
    pub name: String,
    pub base_url: String,
    pub protocol: provider_protocol::Protocol,
    pub models: Vec<String>,
    pub status: PiImportStatus,
    /// Why it needs a key or cannot be imported.
    pub reason: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PiImportPreview {
    /// Names what the preview holds, keys with it, until it is committed or
    /// cancelled; none when there is nothing to import.
    pub token: Option<String>,
    pub revision: String,
    pub items: Vec<PiImportItem>,
    /// Why pi's own `models.json` could not be read.
    pub error: Option<String>,
    /// What stands of a source that lists nothing: not found, or why it
    /// could not be read.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub notes: BTreeMap<PiImportSource, String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum PiImportOutcome {
    Success,
    Failed,
    Skipped,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PiImportItemResult {
    pub id: String,
    pub status: PiImportOutcome,
    pub error: Option<String>,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PiImportResult {
    pub state: View,
    pub results: Vec<PiImportItemResult>,
}

#[cfg(test)]
#[path = "pi_tests.rs"]
mod tests;
