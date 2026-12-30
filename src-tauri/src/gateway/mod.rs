mod account;
mod agy;
mod agy_shell;
mod answered;
pub mod gemini;
pub(crate) mod pi;
mod pi_only;
mod response_decoder;
pub mod vertex;
use crate::errors::code;
#[cfg(test)]
mod api_login_tests;
pub(crate) mod claude_config;
mod client_file;
mod codex_api;
mod codex_catalog;
mod codex_official;
pub(crate) mod current;
pub(crate) mod dsh;
mod edit;
#[cfg(test)]
mod edit_tests;
pub(crate) mod grok_config;
mod grok_import;
mod grok_layers;
mod held_stream;
#[cfg(test)]
mod provider_form_tests;
pub mod provider_protocol;
pub use grok_import::Preview as GrokImportPreview;
#[cfg(test)]
mod grok_config_tests;
#[cfg(test)]
mod grok_import_tests;
#[cfg(test)]
mod shared_listener_tests;
#[cfg(test)]
mod shared_transport_tests;
pub(crate) use takeover::manages_auth;
mod client;
#[cfg(test)]
mod client_cancel_tests;
mod connectivity;
pub mod freeze;
mod lifecycle;
mod listener;
pub(crate) mod registry;
pub use client::{
    claude_home, dsh_home, grok_home, pi_home, pi_node_client, ClientId, PI_LINKABLE, PI_NODES,
};
// Which of pi's providers are Vela, for reading pi's sessions.
pub(crate) use client::{loopback_address, DEFAULT_SHARED_PORT};
pub use listener::View as ListenerView;
mod ability;
#[cfg(test)]
mod ability_tests;
mod admission;
mod attempt;
#[cfg(test)]
mod attempt_characterization_tests;
#[cfg(test)]
mod business_ua_tests;
pub mod catalog;
#[cfg(test)]
mod checkpoint_tests;
pub(crate) mod circuit;
mod compaction;
#[cfg(all(test, feature = "desktop", target_os = "macos"))]
pub(crate) use admission::CapacityRetry;
#[cfg(all(test, feature = "desktop", target_os = "macos"))]
pub(crate) use compaction::HandoffWaiting;
#[cfg(test)]
mod config_poll_tests;
mod connector;
mod declared;
mod deepseek;
mod delegation;
#[cfg(test)]
mod diagnostic_test_support;
#[cfg(test)]
mod downstream_delivery_tests;
mod endpoints;
mod english;
#[cfg(test)]
mod english_tests;
#[cfg(test)]
mod error_corpus_tests;
#[cfg(test)]
mod event_policy_tests;
mod extra;
#[cfg(test)]
mod extra_tests;
pub(crate) mod failover;
mod failure_policy;
pub(crate) use failure_policy::{external_details, unavailable_429};
#[cfg(test)]
mod failure_policy_tests;
pub mod failure_rules;
#[cfg(test)]
mod first_byte_timeout_tests;
#[cfg(test)]
mod first_turn_structure_tests;
mod followed_key;
mod forward;
#[cfg(test)]
mod handoff_websocket_tests;
mod health_settlement;
#[cfg(test)]
mod health_settlement_tests;
#[cfg(test)]
mod interruption_tests;
pub(crate) mod metadata;
mod model;
pub(crate) use model::model_family;
pub(crate) mod model_health;
#[cfg(test)]
mod model_isolation_tests;
pub(crate) mod model_list;
#[cfg(test)]
mod new_thread_policy_tests;
#[cfg(test)]
mod partial_response_tests;
mod plan;
mod protocol;
#[cfg(test)]
mod protocol_tests;
mod publish;
mod queries;
pub(crate) mod quota;
#[cfg(test)]
mod quota_probe_routing_tests;
#[cfg(test)]
mod quota_routing_tests;
mod quota_wait;
mod relay;
mod replay;
#[cfg(test)]
mod replay_boundary_tests;
mod reply;
mod report;
mod resources;
mod routes;
mod routing;
mod routing_log;
mod rpm;
mod special;
mod spool;
mod state;
pub(crate) mod testing;
#[cfg(test)]
mod token_reveal_tests;
#[cfg(test)]
mod tool_use_tests;
mod upstream;
#[cfg(test)]
mod upstream_error_tests;
#[cfg(test)]
mod usage_stream_tests;
mod view;
pub(crate) mod wait_budget;
pub(crate) mod watched;
mod websocket;
mod websocket_peer;
mod wire_progress;
pub use quota::QuotaView;
pub use view::{DirectoryClientView, ProviderView, View};
mod takeover;
#[cfg(test)]
mod takeover_alias_tests;
pub(crate) fn recover_transactions(data: &Path) -> Result<()> {
    takeover::recover(data)
}
#[cfg(test)]
mod test_support;
#[cfg(test)]
pub(crate) use test_support::{form, free_port};
#[cfg(test)]
mod tests;
use crate::storage::{self, AppError, Result};
use circuit::{Circuit, Health};
use connector::Connector;
use hyper_util::{client::legacy::Client, rt::TokioExecutor};
#[cfg(test)]
pub(crate) use model::DelegateEdit;
use model::Provider;
pub(crate) use model::Store;
pub use model::{Edit, ProviderCopy, Settings};
use parking_lot::Mutex;
use replay::WireBody;
use serde::Serialize;
use std::{
    collections::{BTreeMap, HashMap},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
    time::{Duration, Instant},
};
use tokio::sync::broadcast;
type HttpClient = Client<Connector, WireBody>;
use state::Inner;
use view::ViewConfigCache;

struct Shared {
    // Scripted routing fixtures have no discovery endpoint. Catalog tests opt in
    // explicitly so automatic metadata requests cannot consume business scripts.
    #[cfg(test)]
    discover_new_providers: std::sync::atomic::AtomicBool,
    grok_import: grok_import::Service,
    pi_import: pi::import::Service,
    client: ClientId,
    diagnostics: Mutex<Option<crate::events::Service>>,
    /// The circuits notice was given of as open.
    open: Mutex<HashMap<crate::notice::Key, circuit::Circuit>>,
    usage: Mutex<Option<crate::usage::Service>>,
    registry: Arc<registry::Registry>,
    inner: Mutex<Inner>,
    /// Held from reading a view to having told it. See `Gateway::tell_view`.
    telling: Mutex<()>,
    view_config_cache: Mutex<ViewConfigCache>,
    lifecycle: tokio::sync::Mutex<()>,
    catalog_sync: tokio::sync::Mutex<()>,
    official_refresh: tokio::sync::Mutex<()>,
    catalog_pending: std::sync::atomic::AtomicBool,
    catalog_error: Mutex<Option<String>>,
    /// OpenAI's catalog as downloaded, and the last download's error.
    official: Mutex<(Option<codex_official::Status>, Option<String>)>,
    #[cfg(test)]
    official_source: Mutex<Option<String>>,
    clients: Mutex<HashMap<String, HttpClient>>,
    data: PathBuf,
    spool: spool::Spool,
    pending_requests: wait_budget::Registry,
    active: AtomicUsize,
    events: broadcast::Sender<()>,
    probe_wake: tokio::sync::Notify,
    quota: quota::Service,
    catalog: catalog::Service,
    model_list: model_list::Service,
    endpoints: endpoints::Service,
    /// Where the resources the providers keep for the client are.
    resources: resources::Registry,
    admission: admission::Scheduler,
    compaction: Arc<compaction::Registry>,
    links: connectivity::Links,
    /// Startup files that took the `agy` function at the last start.
    agy_profiles: Mutex<Vec<String>>,
    /// The logins the account providers send as.
    accounts: Arc<account::Logins>,
}
impl Drop for Shared {
    fn drop(&mut self) {
        self.registry.unregister(self);
    }
}
#[derive(Clone)]
pub struct Gateway(Arc<Shared>);
#[derive(Clone)]
struct Route {
    dsh_models: Option<Arc<dsh::ModelMapping>>,
    /// The upstream model this provider is sent in place of a requested one.
    model_map: Arc<BTreeMap<String, String>>,
    /// The kinds of request this provider takes over from the others.
    delegate: model::Delegate,
    grok: Option<Arc<grok_config::Connection>>,
    /// Where an account provider finds the login it sends.
    account: Option<account::Source>,
    client_id: ClientId,
    provider: Provider,
    client: HttpClient,
    provider_circuit: Circuit,
    model_circuits: model_health::Models,
}
fn pkey(p: &Provider) -> String {
    format!("provider:{}:{}", p.id, p.version)
}
impl Gateway {
    pub fn freeze_gate(&self) -> freeze::Gate {
        self.0.registry.freeze.clone()
    }
    pub async fn wait_endpoint_probe_wake(&self) {
        self.0.probe_wake.notified().await;
    }
    pub(super) fn wake_endpoint_prober(&self) {
        self.0.probe_wake.notify_one();
    }
    #[cfg(test)]
    pub fn cancel_wait(&self, request_id: &str) -> bool {
        self.0.pending_requests.cancel(request_id)
    }
    /// `cancel_wait`, telling a request sent again (`resent`) from one whose
    /// response had begun and was ended (`ended`) and one already over (`gone`).
    pub fn interrupt_wait(&self, request_id: &str) -> &'static str {
        match self.0.pending_requests.interrupt(request_id) {
            Some(true) => "resent",
            Some(false) => "ended",
            None => "gone",
        }
    }

    pub fn set_usage(&self, service: crate::usage::Service) {
        *self.0.usage.lock() = Some(service);
    }
    pub fn set_quota_interval(&self, seconds: u64) {
        self.0.quota.set_interval(seconds);
    }
    pub fn new(data: PathBuf) -> Result<Self> {
        Self::new_client(data, ClientId::Codex, None)
    }
    pub fn companion(&self, data: PathBuf) -> Result<Self> {
        Self::new_client(data, ClientId::Claude, Some(self.0.registry.clone()))
    }
    pub fn grok_companion(&self, data: PathBuf) -> Result<Self> {
        Self::new_client(data, ClientId::Grok, Some(self.0.registry.clone()))
    }
    pub fn dsh_companion(&self, data: PathBuf) -> Result<Self> {
        Self::new_client(data, ClientId::Dsh, Some(self.0.registry.clone()))
    }

    fn new_client(
        data: PathBuf,
        client: ClientId,
        shared: Option<Arc<registry::Registry>>,
    ) -> Result<Self> {
        storage::private_dir(&data)?;
        let recovery_error = recover_transactions(&data).err();
        let (store, revision) = Store::load(&data.join("gateway.json"))?;
        let error = recovery_error.as_ref().map(|e| e.message.clone());
        let registry = match shared {
            Some(n) => n,
            None => Arc::new(registry::Registry::new(
                data.clone(),
                (revision != "missing").then_some(store.settings.port),
            )?),
        };
        let (events, _) = broadcast::channel(32);
        let admission = admission::Scheduler::new(events.clone());
        admission.configure_store(&store, false);
        let local_token = store.local_token.clone();
        let entry_keys = store.entry_keys.clone();
        let gateway = Self(Arc::new(Shared {
            #[cfg(test)]
            discover_new_providers: std::sync::atomic::AtomicBool::new(false),
            grok_import: grok_import::Service::default(),
            pi_import: pi::import::Service::default(),
            client,
            diagnostics: Mutex::new(None),
            open: Mutex::default(),
            usage: Mutex::new(None),
            registry: registry.clone(),
            inner: Mutex::new(Inner::new(store, revision, recovery_error, error)),
            telling: Mutex::new(()),
            view_config_cache: Mutex::new(ViewConfigCache::default()),
            lifecycle: tokio::sync::Mutex::new(()),
            catalog_sync: tokio::sync::Mutex::new(()),
            official_refresh: tokio::sync::Mutex::new(()),
            catalog_pending: std::sync::atomic::AtomicBool::new(false),
            catalog_error: Mutex::new(None),
            official: Mutex::new((None, None)),
            #[cfg(test)]
            official_source: Mutex::new(None),
            clients: Mutex::new(HashMap::new()),
            compaction: compaction::Registry::new(data.join("conversation-owners.json")),
            links: connectivity::Links::default(),
            agy_profiles: Mutex::new(Vec::new()),
            accounts: Arc::default(),
            endpoints: endpoints::Service::new(data.join("endpoint-owners.json")),
            resources: resources::Registry::new(data.join("resources.json")),
            catalog: catalog::Service::new(data.join("provider-models.json")),
            model_list: model_list::Service::new(data.join("model-list.json")),
            spool: spool::Spool::new(data.clone()),
            data,
            pending_requests: wait_budget::Registry::new(events.clone()),
            active: AtomicUsize::new(0),
            events,
            probe_wake: tokio::sync::Notify::new(),
            quota: quota::Service::new(),
            admission,
        }));
        registry.register(&gateway.0, &local_token, &entry_keys);
        Ok(gateway)
    }
    pub fn client_id(&self) -> ClientId {
        self.0.client
    }
    pub fn subscribe(&self) -> broadcast::Receiver<()> {
        self.0.events.subscribe()
    }
    fn changed(&self) {
        let _ = self.0.events.send(());
    }
    pub fn listener_view(&self) -> ListenerView {
        self.0.registry.listener.view()
    }
    pub fn quota_events(&self) -> broadcast::Receiver<QuotaView> {
        self.0.quota.subscribe()
    }
    fn request_state(&self) -> parking_lot::MutexGuard<'_, Inner> {
        self.0.inner.lock()
    }
}
struct Active(Gateway);
impl Active {
    fn new(g: Gateway) -> Self {
        g.0.active.fetch_add(1, Ordering::Relaxed);
        g.changed();
        Self(g)
    }
}
impl Drop for Active {
    fn drop(&mut self) {
        self.0 .0.active.fetch_sub(1, Ordering::Relaxed);
        self.0.changed();
    }
}

#[cfg(test)]
mod usage_protocol_tests;

#[cfg(test)]
mod usage_forward_tests;

#[cfg(test)]
mod transport_delivery_tests;

#[cfg(test)]
mod failover_evidence_tests;
#[cfg(test)]
mod failure_fallback_tests;
#[cfg(test)]
mod grok_protocol_tests;
