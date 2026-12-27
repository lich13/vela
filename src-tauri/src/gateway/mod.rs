mod account;
mod agy;
mod agy_shell;
pub mod gemini;
pub(crate) mod pi;
mod pi_only;
mod response_decoder;
pub mod vertex;
use crate::errors::code;
#[cfg(test)]
mod api_login_tests;
pub(crate) mod claude_config;
mod codex_api;
mod codex_catalog;
mod codex_official;
pub(crate) mod current;
pub(crate) mod dsh;
pub(crate) mod grok_config;
mod grok_import;
mod grok_layers;
mod held_stream;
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
mod protocol;
#[cfg(test)]
mod protocol_tests;
pub(crate) mod quota;
#[cfg(test)]
mod quota_probe_routing_tests;
#[cfg(test)]
mod quota_routing_tests;
mod quota_wait;
mod replay;
#[cfg(test)]
mod replay_boundary_tests;
mod resources;
mod routing;
mod routing_log;
mod rpm;
mod special;
pub(crate) mod testing;
#[cfg(test)]
mod token_reveal_tests;
#[cfg(test)]
mod tool_use_tests;
#[cfg(test)]
mod upstream_error_tests;
#[cfg(test)]
mod usage_stream_tests;
pub(crate) mod wait_budget;
mod websocket;
mod wire_progress;
pub use quota::QuotaView;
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
use tokio::sync::{broadcast, watch};
type HttpClient = Client<Connector, WireBody>;
/// How long a recovery checkpoint that could not be written waits before an
/// answer of its provider tries it again, unless something changes first.
const CHECKPOINT_RETRY: Duration = Duration::from_secs(60);
#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct ProviderView {
    pub protocol: Option<grok_config::Protocol>,
    /// How a Messages provider is sent its key; only pi's and Grok's keep
    /// one, and none is the protocol's way.
    pub messages_auth: Option<provider_protocol::MessagesAuth>,
    pub id: String,
    pub name: String,
    base_url: String,
    extra_base_urls: Vec<String>,
    endpoint_measurements: Vec<endpoints::Measurement>,
    preferred_base_url: String,
    pub(crate) queued: bool,
    pub(crate) health: Health,
    pub(crate) model_health: Vec<model_health::ModelHealth>,
    pub(crate) quota_version: String,
    has_quota_access_token: bool,
    pub(crate) quota: Option<QuotaView>,
    pub(crate) quota_checking: bool,
    pub(crate) quota_check: Option<crate::events::QuotaCheck>,
    pub max_concurrency: u32,
    pub max_rpm: u32,
    pub active_requests: usize,
    pub rpm_used: usize,
    pub rpm_retry_in: u64,
    pub rpm_limited: bool,
    pub rpm_wait_reason: Option<crate::events::RpmWaitReason>,
    pub allowed_models: Option<Vec<String>>,
    pub dsh_models: Option<dsh::ModelMapping>,
    pub model_map: BTreeMap<String, String>,
    pub handoff_after_compaction: bool,
    pub take_new_threads: bool,
    pub take_compaction: bool,
    pub compaction_model: String,
    pub compaction_effort: String,
    pub take_auxiliary: bool,
    pub auxiliary_model: String,
    pub auxiliary_effort: String,
    pub auxiliary_skips_review: bool,
    pub take_web_search: bool,
    pub web_search_model: String,
    pub web_search_effort: String,
    pub take_web_fetch: bool,
    pub end_on_message_stop: bool,
    pub filter_count_tokens: bool,
    pub buffer_complete_response: bool,
    pub endless_mode: bool,
    pub upstream_retry_seconds: u64,
    pub normal_retry_seconds: u64,
    pub risk_codes: Vec<u16>,
    pub retry_intensity: u8,
    pub limit_retry_seconds: u64,
    pub limit_rest_seconds: u64,
    /// How it stands toward each special endpoint or hosted tool.
    pub abilities: BTreeMap<model::Ability, ability::AbilityView>,
    /// What it is, where it is an account rather than an address and a key.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kind: Option<model::ProviderKind>,
    /// How the login an account provider sends as stands.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub account: Option<account::AccountStatus>,
    /// The program whose key it sends, where the key is not its own. How that
    /// key stands is told in `account`, its last characters as the label.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub key_from: Option<model::KeySource>,
    /// It takes no ordinary request, only what it takes over.
    pub special_only: bool,
    /// Its quota is neither asked for nor refreshed.
    pub quota_off: bool,
    /// The address as the client itself is given it, where that is not
    /// `base_url`: Claude Code's, which adds `/v1` on its own.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub direct_base_url: Option<String>,
}
#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct View {
    pub listener: ListenerView,
    pub grok_managed: bool,
    pub dsh_profile: Option<dsh::Options>,
    /// How DSH's two web tools stand in the attached profiles; only DSH's,
    /// while a profile is attached.
    pub dsh_web_tools: Option<dsh::web::View>,
    /// How a terminal's `agy` reaches the gateway; only Antigravity's, while it runs.
    pub agy_shell: Option<agy::ShellView>,
    /// What stands of the gateway in pi's own files; only pi's.
    pub pi: Option<pi::PiGatewayInfo>,
    pub client_id: ClientId,
    pub revision: String,
    /// The gateway runs as the client's own, having taken it over.
    pub running: bool,
    /// The gateway runs for pi alone: it took nothing of the client's over
    /// and serves only the keys of pi's links.
    pub pi_only: bool,
    pub address: String,
    pub mode: String,
    pub selected: Option<String>,
    pub last_successful: Option<String>,
    pub config_revision: Option<String>,
    pub config_provider: Option<String>,
    pub current: current::Current,
    pub config_error: Option<String>,
    pub config_warning: Option<String>,
    pub connection_mode: String,
    pub providers: Vec<ProviderView>,
    pub settings: Settings,
    pub active_connections: usize,
    pub waiting_requests: usize,
    pub pending_requests: Vec<wait_budget::PendingRequest>,
    pub capacity_retries: Vec<admission::CapacityRetry>,
    pub websocket_retries: Vec<admission::CapacityRetry>,
    pub transient_retries: Vec<admission::CapacityRetry>,
    pub handoff_waiting: Vec<compaction::HandoffWaiting>,
    pub error: Option<String>,
    /// What stopped the client coming back as it was left when Vela started,
    /// until it is started or stopped again. Told on the client's own page
    /// and, for a moment, in its tab of the quick panel: no error that lasts,
    /// and none of `error`, which is told beside it.
    pub resume_error: Option<String>,
    pub recovery_pending: bool,
    pub model_catalog: bool,
    pub model_catalog_official: bool,
    /// What OpenAI's catalog holds as downloaded, and how the last download went.
    pub model_catalog_official_status: Option<codex_official::Status>,
    pub model_catalog_official_error: Option<String>,
    pub model_catalog_error: Option<String>,
    /// The keys handed out besides the client's own, never the keys themselves.
    pub entry_keys: Vec<EntryKeyView>,
    /// What may be added as an account provider; only Codex and DSH have one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub accounts: Option<account::AccountsView>,
    /// Claude Code is left signed in to Anthropic wherever the gateway does
    /// not hold it; only Claude's.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub official_login: Option<bool>,
    /// Where each profile of DSH sends a new conversation; only DSH's.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dsh_routes: Option<Vec<dsh::ProfileCurrent>>,
}
#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct EntryKeyView {
    pub id: String,
    pub name: String,
    /// The client a key carries the requests of, where that is another's:
    /// the key is then a link's, and changes with the link alone.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub origin: Option<ClientId>,
}
impl From<&model::EntryKey> for EntryKeyView {
    fn from(key: &model::EntryKey) -> Self {
        Self {
            id: key.id.clone(),
            name: key.name.clone(),
            origin: key.origin,
        }
    }
}
#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct DirectoryClientView {
    pub providers: Vec<EntryKeyView>,
    pub entry_keys: Vec<EntryKeyView>,
}
mod inner_state {
    use super::{model, model_health, storage, AppError, Circuit, ClientId, Route, Store};
    use std::{
        collections::HashMap,
        ops::Deref,
        path::{Path, PathBuf},
        sync::{Arc, OnceLock},
        time::Instant,
    };
    use tokio::sync::watch;

    pub(in crate::gateway) struct EditableState {
        pub(in crate::gateway) store: Store,
        pub(in crate::gateway) running: bool,
        pub(in crate::gateway) recovery_error: Option<AppError>,
        pub(in crate::gateway) home: Option<PathBuf>,
    }

    impl EditableState {
        /// The gateway runs as the client's own: what it took over of the
        /// client's files is its to keep and give back.
        pub(in crate::gateway) fn taken_over(&self) -> bool {
            self.running && !self.store.pi_only
        }
        /// The gateway runs for pi alone: nothing of the client's is taken
        /// over, and only the keys of pi's links are served.
        pub(in crate::gateway) fn pi_only(&self) -> bool {
            self.running && self.store.pi_only
        }
    }

    pub(in crate::gateway) struct Inner {
        editable: EditableState,
        editable_digest: OnceLock<String>,
        quota_versions: OnceLock<HashMap<String, String>>,
        pair_hashes: OnceLock<HashMap<(String, String), String>>,
        pub(in crate::gateway) routes_cache: Option<(u16, Arc<HashMap<String, Route>>)>,
        pub(in crate::gateway) revision: String,
        pub(in crate::gateway) shutdown: Option<watch::Sender<bool>>,
        pub(in crate::gateway) error: Option<String>,
        /// What stopped the client coming back as it was left when Vela
        /// started. It is kept apart from `error`, which whatever else fails
        /// writes and whatever else succeeds clears.
        resume_error: Option<String>,
        pub(in crate::gateway) circuits: HashMap<String, Circuit>,
        pub(in crate::gateway) model_circuits: HashMap<String, model_health::Models>,
        pub(in crate::gateway) affinity: HashMap<[u8; 32], (String, Option<String>, Instant)>,
        pub(in crate::gateway) affinity_last_trim: Option<Instant>,
        pub(in crate::gateway) last_successful: Option<String>,
        /// The targets whose recovery checkpoint could not be written, with
        /// when an answer of their provider may try it again. One is not
        /// tried for every answer, but once that time has come, or as soon as
        /// what is edited or another checkpoint has changed.
        pub(in crate::gateway) failed_checkpoints: HashMap<String, Instant>,
        pub(in crate::gateway) pending_business_identity: Option<super::testing::BusinessIdentity>,
    }

    impl Deref for Inner {
        type Target = EditableState;
        fn deref(&self) -> &Self::Target {
            &self.editable
        }
    }

    impl Inner {
        pub(in crate::gateway) fn new(
            store: Store,
            revision: String,
            recovery_error: Option<AppError>,
            error: Option<String>,
        ) -> Self {
            Self {
                editable: EditableState {
                    store,
                    running: false,
                    recovery_error,
                    home: None,
                },
                editable_digest: OnceLock::new(),
                quota_versions: OnceLock::new(),
                pair_hashes: OnceLock::new(),
                routes_cache: None,
                revision,
                shutdown: None,
                error,
                resume_error: None,
                circuits: HashMap::new(),
                model_circuits: HashMap::new(),
                affinity: HashMap::new(),
                affinity_last_trim: None,
                last_successful: None,
                failed_checkpoints: HashMap::new(),
                pending_business_identity: None,
            }
        }

        pub(in crate::gateway) fn compute_editable_digest(
            client: ClientId,
            store: &Store,
            running: bool,
            home: Option<&Path>,
            has_recovery_error: bool,
        ) -> String {
            let editable = (
                client,
                (&store.providers, &store.quota_access_tokens),
                &store.provider_endpoints,
                &store.grok_connections,
                (&store.dsh_models, &store.model_maps, &store.delegates),
                &store.grok_api_model,
                (store.model_catalog, store.model_catalog_official),
                &store.connection,
                &store.settings,
                &store.mode,
                &store.selected,
                (&store.local_token, &store.entry_keys),
                (running, store.pi_only, store.official_login),
                home,
                has_recovery_error,
            );
            storage::digest(
                &serde_json::to_vec(&editable).expect("serializable gateway configuration"),
            )
        }

        /// What stopped the client coming back as it was left when Vela
        /// started, until its gateway is started or stopped. A gateway that
        /// runs has been started, by whichever of the ways there are to
        /// start one, and has nothing of the kind to say.
        pub(in crate::gateway) fn resume_error(&self) -> Option<&String> {
            self.resume_error
                .as_ref()
                .filter(|_| !self.editable.running)
        }

        /// Keeps what stopped the client coming back, or forgets it, and
        /// returns what was kept until now.
        pub(in crate::gateway) fn set_resume_error(
            &mut self,
            notice: Option<String>,
        ) -> Option<String> {
            std::mem::replace(&mut self.resume_error, notice)
        }

        pub(in crate::gateway) fn editable_mut(&mut self) -> &mut EditableState {
            // Whether the gateway runs is changed through here alone: what
            // stopped one that runs now is forgotten before the gateway can
            // be stopped, and so does not come up again with that.
            if self.editable.running {
                self.resume_error = None;
            }
            self.editable_digest.take();
            self.quota_versions.take();
            self.pair_hashes.take();
            self.routes_cache = None;
            self.failed_checkpoints.clear();
            &mut self.editable
        }

        /// What a provider's quota is kept under: whom it is asked of and
        /// with what, and whether it is asked at all. A quota kept under
        /// another version is dropped, here and wherever it is shown.
        pub(in crate::gateway) fn cached_quota_version(
            &self,
            p: &super::model::Provider,
        ) -> String {
            let version = |prov: &super::model::Provider| {
                storage::digest(
                    &serde_json::to_vec(&(
                        &prov.version,
                        &prov.base_url,
                        self.editable.store.quota_access_tokens.get(&prov.id),
                        prov.quota_off,
                    ))
                    .expect("quota credentials serialize"),
                )
            };
            let map = self.quota_versions.get_or_init(|| {
                self.editable
                    .store
                    .providers
                    .iter()
                    .map(|prov| (prov.id.clone(), version(prov)))
                    .collect()
            });
            map.get(&p.id).cloned().unwrap_or_else(|| version(p))
        }

        pub(in crate::gateway) fn effective_user_agent(&self) -> Option<&[u8]> {
            self.pending_business_identity
                .as_ref()
                .map(|id| id.user_agent.as_slice())
                .or(self.editable.store.successful_user_agent.as_deref())
        }

        pub(in crate::gateway) fn effective_codex_identity(
            &self,
        ) -> Option<&super::testing::CodexIdentity> {
            self.pending_business_identity
                .as_ref()
                .and_then(|id| id.codex.as_ref())
                .filter(|id| id.matches_home(self.editable.home.as_deref()))
                .or(self.editable.store.successful_codex_identity.as_ref())
        }

        /// The fingerprint of `p` as `client`'s own file is given it.
        pub(in crate::gateway) fn cached_pair_hash(
            &self,
            client: ClientId,
            p: &super::model::Provider,
        ) -> String {
            let map = self.pair_hashes.get_or_init(|| {
                self.editable
                    .store
                    .providers
                    .iter()
                    .map(|prov| {
                        let hash = super::takeover::Pair::direct(client, prov).fingerprint();
                        ((prov.id.clone(), prov.version.clone()), hash)
                    })
                    .collect()
            });
            map.get(&(p.id.clone(), p.version.clone()))
                .cloned()
                .unwrap_or_else(|| super::takeover::Pair::direct(client, p).fingerprint())
        }

        pub(in crate::gateway) fn invalidate_routes(&mut self) {
            self.routes_cache = None;
        }

        /// What the client sent with its last successful request: its user
        /// agent, and for Codex the whole identity. No route and no digest
        /// is made of either, so that, as with a checkpoint, changing them
        /// discards neither.
        pub(in crate::gateway) fn business_identity_mut(
            &mut self,
        ) -> (
            &mut Option<Vec<u8>>,
            &mut Option<super::testing::CodexIdentity>,
        ) {
            let store = &mut self.editable.store;
            (
                &mut store.successful_user_agent,
                &mut store.successful_codex_identity,
            )
        }

        // Auto-routing checkpoints only record the recovery target on disk; they do
        // not alter editable provider/listener configuration or require endpoint re-probing.
        pub(in crate::gateway) fn save_resume_checkpoint(
            &mut self,
            resume: Option<model::Resume>,
            revision: String,
        ) {
            self.editable.store.resume = resume;
            self.revision = revision;
            self.failed_checkpoints.clear();
        }

        pub(in crate::gateway) fn editable_digest(&self, client: ClientId) -> &str {
            self.editable_digest.get_or_init(|| {
                Self::compute_editable_digest(
                    client,
                    &self.editable.store,
                    self.editable.running,
                    self.editable.home.as_deref(),
                    self.editable.recovery_error.is_some(),
                )
            })
        }
    }
    #[cfg(test)]
    mod test_support {
        use super::*;
        impl Inner {
            pub(in crate::gateway) fn has_cached_editable_digest(&self) -> bool {
                self.editable_digest.get().is_some()
            }
        }
    }
}
use inner_state::Inner;

type CachedConfigPair = Result<(String, takeover::Pair)>;

struct GrokStatusCache {
    home: PathBuf,
    ports: [u16; 2],
    store_key: String,
    stamps: Vec<(PathBuf, crate::auth_cache::PathState)>,
    envs: Vec<(String, Option<String>)>,
    config_revision: Option<String>,
    current: current::Current,
}

struct DshStatusCache {
    home: PathBuf,
    ports: [u16; 2],
    store_key: String,
    profiles: Vec<String>,
    stamps: Vec<(PathBuf, crate::auth_cache::PathState)>,
    envs: Vec<(String, Option<String>)>,
    current: current::Current,
    states: Vec<dsh::ProfileCurrent>,
}

#[derive(Default)]
struct ViewConfigCache {
    claude: crate::auth_cache::Cache<(CachedConfigPair, Option<String>)>,
    /// The pair, and whether Codex has no `custom` connection yet.
    codex_bearer: crate::auth_cache::Cache<(CachedConfigPair, bool)>,
    codex_api_toml: (String, crate::auth_cache::Cache<codex_api::CachedToml>),
    codex_api_auth: crate::auth_cache::Cache<codex_api::CachedAuth>,
    grok: crate::auth_cache::Cache<(Option<Vec<u8>>, CachedConfigPair)>,
    grok_status: Option<GrokStatusCache>,
    dsh_status: Option<DshStatusCache>,
    /// pi's nodes of the gateway's, whether `models.json` holds a block
    /// comment, and its revision.
    pi_models: crate::auth_cache::Cache<pi::files::ModelsFound>,
    /// The logins of pi's `auth.json` named as one of the gateway's nodes.
    pi_auth: crate::auth_cache::Cache<std::collections::BTreeSet<String>>,
    /// pi's `defaultProvider` and `defaultModel`, and whether pi-web-access
    /// is among its packages.
    pi_settings: crate::auth_cache::Cache<pi::files::SettingsFound>,
    /// pi-web-access's `web-search.json`, and its revision.
    pi_web: crate::auth_cache::Cache<Result<(Option<serde_json::Value>, String)>>,
    /// The variables each shell startup file exports, of those
    /// pi-web-access reads.
    pi_shell: BTreeMap<PathBuf, crate::auth_cache::Cache<std::collections::BTreeSet<String>>>,
}
struct LazySpool {
    data: PathBuf,
    dir: std::sync::OnceLock<storage::PrivateTempDir>,
}
impl LazySpool {
    fn new(data: PathBuf) -> Self {
        Self {
            data,
            dir: std::sync::OnceLock::new(),
        }
    }
    pub(in crate::gateway) fn path(&self) -> &Path {
        self.dir
            .get_or_init(|| {
                storage::private_tempdir(&self.data, "gateway-spool-")
                    .expect("gateway spool tempdir")
            })
            .path()
    }
}

struct Shared {
    // Scripted routing fixtures have no discovery endpoint. Catalog tests opt in
    // explicitly so automatic metadata requests cannot consume business scripts.
    #[cfg(test)]
    discover_new_providers: std::sync::atomic::AtomicBool,
    grok_import: grok_import::Service,
    pi_import: pi::import::Service,
    client: ClientId,
    diagnostics: Mutex<Option<crate::events::Service>>,
    usage: Mutex<Option<crate::usage::Service>>,
    registry: Arc<registry::Registry>,
    inner: Mutex<Inner>,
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
    spool: LazySpool,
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
impl Route {
    /// The protocol this provider speaks: its own where the client keeps one
    /// for each provider, the client's otherwise.
    fn protocol(&self) -> provider_protocol::Protocol {
        self.grok
            .as_ref()
            .map_or_else(|| self.client_id.default_protocol(), |c| c.protocol)
    }
    /// Whether this provider speaks Gemini's protocol, whose requests say in
    /// their address what the others say in the body.
    fn gemini(&self) -> bool {
        self.protocol() == provider_protocol::Protocol::GeminiNative
    }
    /// Whether this provider is Claude on Vertex AI.
    fn vertex(&self) -> bool {
        vertex::anthropic_provider(self.client_id, self.protocol(), &self.provider.base_url)
    }
    fn accepts_protocol(&self, path: &str) -> bool {
        // An account serves what its vendor was seen to serve with it, and
        // nothing else.
        if let Some(account) = &self.account {
            return account.accepts(path);
        }
        if self.vertex() {
            return vertex::accepts(path);
        }
        // A provider of DeepSeek Harness answers the client's tools and
        // DeepSeek's files too, at addresses beside those of its protocol.
        if self.client_id == ClientId::Dsh && deepseek::accepts(path) {
            return true;
        }
        if self.client_id == ClientId::Pi {
            return self.protocol().accepts_pi(path);
        }
        self.grok.as_ref().is_none_or(|c| c.protocol.accepts(path))
    }
    fn target(
        &self,
        incoming: &hyper::Uri,
    ) -> std::result::Result<hyper::Uri, Box<dyn std::error::Error + Send + Sync>> {
        if let Some(account) = &self.account {
            return account.target(incoming).map_err(Into::into);
        }
        let uri = if self.gemini() {
            gemini::target(&self.provider.base_url, incoming)?
        } else if self.client_id == ClientId::Dsh && deepseek::accepts(incoming.path()) {
            special::tool_target(&self.provider.base_url, incoming)?
        } else {
            forward::target(&self.provider.base_url, incoming)?
        };
        if let Some(c) = &self.grok {
            c.query_uri(uri).map_err(|e| e.message.into())
        } else {
            Ok(uri)
        }
    }

    /// The circuit beside the provider's own that a request is judged by: its
    /// model's, or its tool's. A tool has limits and faults of its own, so
    /// each has a circuit under its name among those of the models.
    fn model_circuit(&self, requirement: &routing::Requirement) -> Option<Circuit> {
        let model = match requirement {
            routing::Requirement::Model(model) | routing::Requirement::Endpoint(model) => {
                model.as_str()
            }
            routing::Requirement::Tool(tool) => delegation::tool_name(*tool)?,
            routing::Requirement::App(app) => app.name(),
            _ => return None,
        };
        let circuit = self.model_circuits.circuit(model);
        circuit.set_single_provider_protection(self.provider_circuit.protection());
        Some(circuit)
    }
    /// The login an account provider sends as now, or why it has none, as one
    /// that follows a key while there is none to follow; `None` for any other
    /// provider.
    fn login(&self) -> Option<std::result::Result<account::Login, &'static str>> {
        if self.provider.keyless() {
            return Some(Err(dsh::official::NO_KEY));
        }
        self.account.as_ref().map(account::Source::login)
    }
    /// Whether what is sent here is paid for by a subscription: a ChatGPT
    /// login's. DeepSeek's account pays by the call.
    fn subscription(&self) -> bool {
        self.account
            .as_ref()
            .is_some_and(|a| a.kind() == model::ProviderKind::ChatgptAccount)
    }
    fn endless(&self) -> bool {
        self.provider.endless_mode
    }
    /// The statuses this provider's endless mode treats as risk control.
    fn risk_codes(&self) -> &[u16] {
        self.provider
            .risk_codes
            .as_deref()
            .unwrap_or_else(|| self.client_id.default_risk_codes())
    }
    fn health_for(&self, requirement: &routing::Requirement) -> Health {
        let available = |mut health: Health| {
            if self.endless() && health.cooldown_reason.as_deref() != Some("hard_rejection") {
                health.available = true;
            }
            health
        };
        let provider = available(self.provider_circuit.health());
        if !provider.available {
            return provider;
        }
        self.model_circuit(requirement)
            .map(|c| available(c.health()))
            .unwrap_or(provider)
    }
}
fn pkey(p: &Provider) -> String {
    format!("provider:{}:{}", p.id, p.version)
}
/// The host an address names, in lower case. Providers are on one host where
/// it is the same, whatever the scheme, port and path beside it, and on
/// another where it differs at all, by a subdomain as much as by a domain.
/// None where the address names no host.
fn host(address: &str) -> Option<String> {
    url::Url::parse(address)
        .ok()
        .and_then(|u| u.host_str().map(str::to_ascii_lowercase))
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
    /// `entry_key` is the id of the handed-out key the request came in with,
    /// and `None` for the client's own.
    fn usage_operation(
        &self,
        model: Option<&str>,
        operation: crate::usage::model::Operation,
        entry_key: Option<&str>,
    ) -> Option<crate::usage::Trace> {
        self.0
            .usage
            .lock()
            .as_ref()
            .map(|s| s.begin_operation(self.0.client.usage_name(), model, operation, entry_key))
    }

    pub fn report_diagnostics(&self) {
        let circuits: Vec<_> = {
            let state = self.request_state();
            state
                .circuits
                .values()
                .cloned()
                .chain(
                    state
                        .model_circuits
                        .values()
                        .flat_map(model_health::Models::circuits),
                )
                .collect()
        };
        let mut pending = Vec::new();
        for circuit in circuits {
            if let Some(event) = circuit.take_open_event() {
                pending.push(event);
            }
        }
        if pending.is_empty() {
            return;
        }
        {
            let state = self.0.inner.lock();
            for event in &mut pending {
                event.notification_provider = state
                    .store
                    .providers
                    .iter()
                    .find(|p| Some(&p.id) == event.provider_id.as_ref())
                    .and_then(|p| crate::events::safe_message(&p.name));
            }
        }
        if let Some(events) = self.0.diagnostics.lock().as_ref() {
            for event in pending {
                events.emit(event);
            }
        }
    }
    pub fn set_diagnostics(&self, events: crate::events::Service) {
        self.0.endpoints.diagnostics(self.0.client, events.clone());
        self.0
            .compaction
            .notifications(self.0.client, events.clone());
        self.0
            .compaction
            .provider_names(&self.0.inner.lock().store.providers);
        *self.0.diagnostics.lock() = Some(events);
    }
    fn record(
        &self,
        provider: Option<&str>,
        model: Option<&str>,
        reason: crate::events::Reason,
        action: crate::events::Action,
        status: Option<u16>,
        attempt: Option<u32>,
    ) {
        if let Some(events) = self.0.diagnostics.lock().as_ref() {
            events.emit(crate::events::Record::new(
                Some(self.0.client),
                provider,
                model,
                reason,
                action,
                status,
                attempt,
            ));
        }
    }

    fn record_final(
        &self,
        cause: Option<&health_settlement::Reported>,
        reported: bool,
        provider: Option<&str>,
        model: Option<&str>,
        status: Option<u16>,
        attempt: usize,
    ) {
        use crate::events::{Action, Reason};
        if reported && cause.is_some_and(|cause| cause.queued) {
            return;
        }
        let mut event = crate::events::Record::new(
            Some(self.0.client),
            provider,
            model,
            Reason::FailoverExhausted,
            Action::Returned,
            cause.and_then(|c| c.status).or(status),
            Some(attempt.min(u32::MAX as usize) as u32),
        );
        if let Some(cause) = cause {
            event.details = cause.details.clone();
            event.details.cause_id = Some(cause.id.clone());
        }
        if cause.is_none() {
            event.details.local_code = Some(code::NO_ELIGIBLE_PROVIDER.into());
            event.details.message = Some("没有符合当前路由条件的可用供应商".into());
        }
        if let Some(service) = self.0.diagnostics.lock().as_ref() {
            service.emit(event);
        }
    }
    fn record_policy_rejection(&self, model: Option<&str>, websocket: bool, message: &'static str) {
        use crate::events::{Action, Details, Phase, Reason, Record};
        let mut event = Record::new(
            Some(self.0.client),
            None,
            model,
            Reason::ProtocolError,
            Action::Returned,
            (!websocket).then_some(503),
            Some(0),
        );
        event.details = Details {
            local_code: Some(code::NO_ELIGIBLE_PROVIDER.into()),
            message: Some(message.into()),
            phase: Some(Phase::Admission),
            counted_failure: Some(false),
            ..Default::default()
        };
        if let Some(service) = self.0.diagnostics.lock().as_ref() {
            service.emit(event);
        }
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
        let spool = LazySpool::new(data.clone());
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
            usage: Mutex::new(None),
            registry: registry.clone(),
            inner: Mutex::new(Inner::new(store, revision, recovery_error, error)),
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
            data,
            spool,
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
    fn replace_store(&self, state: &mut Inner, mut store: Store) {
        if store.follows() {
            // The key as it was last read: this is done under the lock, and
            // whoever routes a request or makes a view looks again.
            store.follow(self.0.accounts.held_key().as_deref());
        }
        let added: Vec<_> = store
            .providers
            .iter()
            .filter(|p| !state.store.providers.iter().any(|old| old.id == p.id))
            .map(|p| p.id.clone())
            .collect();
        let removed: Vec<_> = state
            .store
            .providers
            .iter()
            .filter(|p| !store.providers.iter().any(|new| new.id == p.id))
            .map(|p| p.id.clone())
            .collect();
        if let Err(e) = self.0.catalog.remove(&removed) {
            state.error = Some(e.message);
        }
        if let Err(e) = self.0.model_list.forget(&removed) {
            state.error = Some(e.message);
        }
        state.editable_mut().store = store;
        self.0
            .registry
            .publish_token(&self.0, &state.store.local_token, &state.store.entry_keys);
        self.wake_endpoint_prober();
        #[cfg(test)]
        if !self.0.discover_new_providers.load(Ordering::Relaxed) {
            return;
        }
        if !added.is_empty() {
            let gateway = self.clone();
            tokio::spawn(async move {
                if let Err(e) = gateway.backfill_models().await {
                    gateway.0.inner.lock().error = Some(e.message);
                    gateway.changed();
                }
            });
        }
    }

    pub fn import_initial(&self, home: &Path) -> Result<()> {
        let _guard = self.0.registry.mutation.lock();
        let mut s = self.0.inner.lock();
        s.editable_mut().home = Some(home.to_owned());
        // Grok discovery is read-only. Its explicit import preview owns migration.
        if matches!(
            self.0.client,
            ClientId::Agy | ClientId::Grok | ClientId::Dsh | ClientId::Pi
        ) {
            return Ok(());
        }
        if let Some(error) = &s.recovery_error {
            return Err(error.clone());
        }
        if s.store.initialized {
            return Ok(());
        }
        let mut next = s.store.clone();
        if self.0.client == ClientId::Codex {
            // Existing stores keep their historical Bearer behavior. Only a new
            // install imports the authentication route already in use.
            if s.revision != "missing" {
                return Ok(());
            }
            let Ok(connection) = codex_api::detect(home) else {
                return Ok(());
            };
            next.connection = connection;
        }
        let initial_import = next.providers.is_empty();
        if initial_import {
            if !self.0.client.config(home).exists() {
                return Ok(());
            }
            let (_, pair) = takeover::read_connection(self.0.client, home, &next.connection)?;
            if pair.base_url.as_deref().is_none_or(str::is_empty)
                && pair.token.as_deref().is_none_or(str::is_empty)
            {
                return Ok(());
            }
            let (base_url, token) = Self::import_pair(self.0.client, home, &next.connection)?;
            model::base_url(
                &base_url,
                self.0
                    .registry
                    .port
                    .load(std::sync::atomic::Ordering::Relaxed),
            )?;
            let delegate = self.new_provider_delegate(&base_url);
            next.edit(Edit::new_provider(base_url, token, None, delegate), false)?;
        }
        next.initialized = true;
        s.revision = next.persist(&self.0.data.join("gateway.json"), &s.revision)?;
        self.replace_store(&mut s, next);
        self.0.admission.configure_store(&s.store, false);
        self.0.compaction.provider_names(&s.store.providers);
        Ok(())
    }
    fn import_pair(
        client: ClientId,
        home: &Path,
        connection: &codex_api::Connection,
    ) -> Result<(String, String)> {
        if let (ClientId::Codex, codex_api::Connection::ApiKey { provider }) = (client, connection)
        {
            let (_, pair) = codex_api::read(home, provider)?;
            let base = pair
                .base_url
                .filter(|s| !s.is_empty())
                .ok_or_else(|| AppError::new(code::IMPORT, "配置缺少供应商地址"))?;
            let token = pair
                .token
                .filter(|s| !s.is_empty())
                .ok_or_else(|| AppError::new(code::IMPORT, "auth.json 缺少 API Key"))?;
            if token.starts_with("gs_") && client::loopback_address(&base) {
                return Err(AppError::new(code::MANAGED, "不能导入网关的本地凭据"));
            }
            Ok((base, token))
        } else {
            takeover::import_for(client, home)
        }
    }
    pub fn client_id(&self) -> ClientId {
        self.0.client
    }
    #[cfg(any(feature = "desktop", test))]
    pub fn reveal_provider_token(
        &self,
        window_label: &str,
        provider_id: &str,
        expected_revision: &str,
    ) -> Result<String> {
        self.reveal(window_label, expected_revision, |store| {
            store
                .providers
                .iter()
                .find(|provider| provider.id == provider_id)
                .ok_or_else(|| AppError::new(code::PROVIDER, "供应商不存在"))
                .and_then(|provider| match provider.key_from {
                    Some(_) => Err(AppError::new(
                        code::TOKEN,
                        "该供应商使用 DeepSeek Harness 的 Key，请在 DeepSeek Harness 中查看",
                    )),
                    None => Ok(provider.token.clone()),
                })
        })
    }
    /// The token a provider's account balance is asked with, for the form
    /// that edits it.
    #[cfg(any(feature = "desktop", test))]
    pub fn reveal_quota_access_token(
        &self,
        window_label: &str,
        provider_id: &str,
        expected_revision: &str,
    ) -> Result<String> {
        self.reveal(window_label, expected_revision, |store| {
            store
                .quota_access_tokens
                .get(provider_id)
                .cloned()
                .ok_or_else(|| AppError::new(code::PROVIDER, "供应商没有账号访问令牌"))
        })
    }
    /// Reads a credential for the main window's provider form, which must
    /// have been opened on the configuration as it now is.
    #[cfg(any(feature = "desktop", test))]
    fn reveal(
        &self,
        window_label: &str,
        expected_revision: &str,
        read: impl FnOnce(&model::Store) -> Result<String>,
    ) -> Result<String> {
        if window_label != "main" {
            return Err(AppError::new(code::FORBIDDEN, "仅主窗口可查看供应商凭据"));
        }
        let state = self.0.inner.lock();
        if expected_revision != self.view_revision(&state)
            || storage::revision(
                storage::read_optional(&self.0.data.join("gateway.json"))?.as_deref(),
            ) != state.revision
        {
            return Err(AppError::new(
                code::CONFLICT,
                "供应商配置已变化，请重新打开编辑",
            ));
        }
        read(&state.store)
    }
    /// The revision a view carries, without the view.
    pub fn revision(&self) -> String {
        self.view_revision(&self.request_state())
    }
    /// Whether a request is receiving its response, without the view that
    /// shows how much of it.
    pub fn receiving_response(&self) -> bool {
        self.0
            .pending_requests
            .view()
            .iter()
            .any(|request| request.received_bytes.is_some())
    }
    fn view_revision(&self, s: &Inner) -> String {
        self.view_revision_with_listener(s, &self.listener_view().revision)
    }
    fn view_revision_with_listener(&self, s: &Inner, listener_revision: &str) -> String {
        // File revisions also include resume checkpoints, which change after successful
        // auto-routing. Only configuration/lifecycle changes invalidate an editor.
        // Keep s.revision separate for the on-disk transaction checks below.
        let editable_digest = s.editable_digest(self.0.client);
        let mut buf = Vec::with_capacity(editable_digest.len() + 1 + listener_revision.len());
        buf.extend_from_slice(editable_digest.as_bytes());
        buf.push(b':');
        buf.extend_from_slice(listener_revision.as_bytes());
        storage::digest(&buf)
    }
    pub fn subscribe(&self) -> broadcast::Receiver<()> {
        self.0.events.subscribe()
    }
    pub fn has_health_wait(&self) -> bool {
        let state = self.0.inner.lock();
        state.circuits.values().any(|c| c.health().retry_in > 0)
            || state
                .model_circuits
                .values()
                .any(|models| models.circuits().iter().any(|c| c.health().retry_in > 0))
    }
    fn changed(&self) {
        let _ = self.0.events.send(());
    }
    pub fn listener_view(&self) -> ListenerView {
        self.0.registry.listener.view()
    }
    fn view_snapshot(&self) -> (View, Option<PathBuf>, Store) {
        self.follow_keys();
        let listener = self.0.registry.listener.view();
        let s = self.request_state();
        let admission::ViewData {
            active: occupied,
            waiting,
            rpm: rpm_rows,
            capacity: capacity_retries,
            websocket: websocket_retries,
            transient: transient_retries,
        } = self.0.admission.view_data(&s.store.providers);
        let quota_keys: Vec<(String, String)> = s
            .store
            .providers
            .iter()
            .map(|p| (p.id.clone(), s.cached_quota_version(p)))
            .collect();
        let quota_rows = self.0.quota.view_batch(&quota_keys);
        let endpoint_inputs: Vec<(&Provider, Vec<String>)> = s
            .store
            .providers
            .iter()
            .map(|p| (p, Self::endpoint_urls(&s.store, p)))
            .collect();
        let endpoint_rows = self.0.endpoints.view_batch(&endpoint_inputs);
        let health = |key: &str| s.circuits.get(key).cloned().unwrap_or_default().health();
        let official = self.0.official.lock().clone();
        let mut view = View {
            listener: listener.clone(),
            grok_managed: s.store.grok_api_model.is_some(),
            dsh_profile: s.store.dsh.as_ref().map(|d| d.options.clone()),
            dsh_web_tools: dsh::web::view(s.store.dsh.as_ref()),
            agy_shell: self.agy_shell(s.taken_over()),
            pi: self.pi_info(),
            client_id: self.0.client,
            config_revision: None,
            config_provider: None,
            config_error: None,
            connection_mode: match &s.store.connection {
                codex_api::Connection::Bearer => "bearer",
                _ => "apiKey",
            }
            .into(),
            config_warning: None,
            current: current::Current::unknown("尚未找到客户端配置"),
            last_successful: s.last_successful.clone(),
            revision: self.view_revision_with_listener(&s, &listener.revision),
            running: s.taken_over(),
            pi_only: s.pi_only(),
            address: if self.0.client == ClientId::Dsh
                && s.store
                    .dsh
                    .as_ref()
                    .is_some_and(|d| d.options.protocol == grok_config::Protocol::Messages)
            {
                format!("http://127.0.0.1:{}", listener.port)
            } else {
                self.0.client.address(listener.port)
            },
            mode: s.store.mode.clone(),
            selected: s.store.selected.clone(),
            settings: Settings {
                port: listener.port,
                ..s.store.settings.clone()
            },
            providers: s
                .store
                .providers
                .iter()
                .enumerate()
                .map(|(idx, p)| {
                    let (rpm_used, rpm_retry_in, rpm_limited) = rpm_rows[idx];
                    let quota_version = quota_keys[idx].1.clone();
                    let key = pkey(p);
                    let (quota, quota_checking, quota_check) = quota_rows[idx].clone();
                    let (endpoint_measurements, preferred_base_url) = endpoint_rows[idx].clone();
                    let delegate = s.store.delegates.get(&p.id).cloned().unwrap_or_default();
                    ProviderView {
                        protocol: (matches!(
                            self.0.client,
                            ClientId::Agy | ClientId::Grok | ClientId::Dsh | ClientId::Pi
                        ))
                        .then(|| {
                            s.store
                                .grok_connections
                                .get(&p.id)
                                .map(|c| c.protocol)
                                .unwrap_or_else(|| self.0.client.default_protocol())
                        }),
                        messages_auth: matches!(self.0.client, ClientId::Grok | ClientId::Pi)
                            .then(|| {
                                s.store
                                    .grok_connections
                                    .get(&p.id)
                                    .and_then(|c| c.messages_auth)
                            })
                            .flatten(),
                        id: p.id.clone(),
                        has_quota_access_token: s.store.quota_access_tokens.contains_key(&p.id),
                        name: p.name.clone(),
                        base_url: p.base_url.clone(),
                        extra_base_urls: s
                            .store
                            .provider_endpoints
                            .get(&p.id)
                            .cloned()
                            .unwrap_or_default(),
                        endpoint_measurements,
                        preferred_base_url,
                        queued: p.queued,
                        health: health(&key),
                        model_health: s
                            .model_circuits
                            .get(&key)
                            .map(|m| m.states())
                            .unwrap_or_default(),
                        quota_version,
                        max_concurrency: p.max_concurrency,
                        max_rpm: p.max_rpm,
                        allowed_models: p.allowed_models.clone(),
                        dsh_models: (self.0.client == ClientId::Dsh)
                            .then(|| s.store.dsh_models.get(&p.id).cloned().unwrap_or_default()),
                        model_map: s.store.model_maps.get(&p.id).cloned().unwrap_or_default(),
                        handoff_after_compaction: p.handoff_after_compaction,
                        take_new_threads: p.take_new_threads,
                        take_compaction: delegate.compaction,
                        compaction_model: delegate.compaction_model.unwrap_or_default(),
                        compaction_effort: delegate.compaction_effort.unwrap_or_default(),
                        take_auxiliary: delegate.auxiliary,
                        auxiliary_model: delegate.auxiliary_model.unwrap_or_default(),
                        auxiliary_effort: delegate.auxiliary_effort.unwrap_or_default(),
                        auxiliary_skips_review: delegate.auxiliary_skips_review,
                        take_web_search: delegate.web_search,
                        web_search_model: delegate.web_search_model.unwrap_or_default(),
                        web_search_effort: delegate.web_search_effort.unwrap_or_default(),
                        take_web_fetch: delegate.web_fetch,
                        end_on_message_stop: p.end_on_message_stop,
                        filter_count_tokens: p.filter_count_tokens,
                        buffer_complete_response: p.buffer_complete_response,
                        endless_mode: p.endless_mode,
                        upstream_retry_seconds: p.upstream_retry_seconds,
                        normal_retry_seconds: p.normal_retry_seconds,
                        risk_codes: p
                            .risk_codes
                            .clone()
                            .unwrap_or_else(|| self.0.client.default_risk_codes().to_vec()),
                        retry_intensity: p.retry_intensity(),
                        limit_retry_seconds: p.limit_retry_seconds(),
                        limit_rest_seconds: p.limit_rest_seconds(),
                        active_requests: occupied.get(&p.id).copied().unwrap_or(0),
                        quota_checking,
                        quota_check,
                        rpm_used,
                        rpm_retry_in,
                        rpm_limited,
                        rpm_wait_reason: rpm_limited
                            .then_some(crate::events::RpmWaitReason::SendWindow),
                        quota,
                        abilities: ability::view(
                            self.0.admission.learned(),
                            p,
                            std::time::SystemTime::now(),
                        ),
                        kind: p.kind,
                        account: None,
                        key_from: p.key_from,
                        special_only: p.special_only,
                        quota_off: p.quota_off,
                        direct_base_url: p
                            .kind
                            .is_none()
                            .then(|| self.0.client.direct_base(&p.base_url))
                            .filter(|direct| *direct != p.base_url),
                    }
                })
                .collect(),
            active_connections: self.0.active.load(Ordering::Relaxed),
            waiting_requests: waiting,
            pending_requests: self.0.pending_requests.view(),
            capacity_retries,
            websocket_retries,
            transient_retries,
            handoff_waiting: if matches!(self.0.client, ClientId::Codex | ClientId::Claude)
                && s.store.mode == "auto"
            {
                self.0.compaction.waiting_policy(
                    &s.store
                        .providers
                        .iter()
                        .filter(|p| p.ordinary())
                        .cloned()
                        .collect::<Vec<_>>(),
                    &self.0.admission,
                )
            } else {
                vec![]
            },
            error: s
                .error
                .clone()
                .or_else(|| self.0.compaction.error())
                .or_else(|| self.0.endpoints.error()),
            resume_error: s.resume_error().cloned(),
            recovery_pending: s.recovery_error.is_some(),
            model_catalog: s.store.model_catalog,
            model_catalog_official: s.store.model_catalog_official,
            model_catalog_official_status: official.0,
            model_catalog_official_error: official.1,
            model_catalog_error: self.0.catalog_error.lock().clone(),
            entry_keys: s.store.entry_keys.iter().map(EntryKeyView::from).collect(),
            accounts: None,
            official_login: (self.0.client == ClientId::Claude).then_some(s.store.official_login),
            dsh_routes: None,
        };
        // Selection readers need only connection identity and provider matching data.
        let mut config = Store::view_skeleton(
            s.store.connection.clone(),
            s.store.providers.clone(),
            s.store.local_token.clone(),
            s.store.settings.clone(),
        );
        // pi's part of the view is read against what its gateway wrote.
        config.pi = s.store.pi.clone();
        config.pi_links = s.store.pi_links.clone();
        config.pi_web = s.store.pi_web.clone();
        let home = s.home.clone();
        drop(s);
        // The logins are files, read with the state unlocked: for the home
        // and the providers this view was made of.
        view.accounts = account::view(
            self.0.client,
            &self.0.accounts,
            &self.0.data,
            home.as_deref(),
        );
        for (row, provider) in view.providers.iter_mut().zip(&config.providers) {
            row.account = match provider.key_from {
                Some(model::KeySource::Dsh) => Some(account::followed(provider, self.dsh_key())),
                None => account::status(provider, &self.0.accounts, &self.0.data, home.as_deref()),
            };
        }
        (view, home, config)
    }
    fn collect_path_stamps(
        paths: &[PathBuf],
    ) -> Option<Vec<(PathBuf, crate::auth_cache::PathState)>> {
        let mut out = Vec::with_capacity(paths.len());
        for path in paths {
            out.push((path.clone(), crate::auth_cache::user_path_state(path)?));
        }
        Some(out)
    }
    fn read_view_config(&self, view: &mut View, home: Option<&Path>, store: &Store) {
        let resolve = |name: &str| std::env::var(name).ok();
        let ports = [view.listener.port, store.settings.port];
        if let (ClientId::Grok, Some(home)) = (self.0.client, home) {
            let mut grok_paths = vec![
                home.join("config.toml"),
                home.join("endpoint.env"),
                home.join("managed_config.toml"),
                home.join("requirements.toml"),
            ];
            if cfg!(all(unix, not(test))) {
                let sys = Path::new("/etc/grok");
                grok_paths.push(sys.join("managed_config.toml"));
                grok_paths.push(sys.join("requirements.toml"));
            }
            let before_stamps = Self::collect_path_stamps(&grok_paths);
            if let Some(stamps) = &before_stamps {
                let cache_guard = self.0.view_config_cache.lock();
                if let Some(hit) = cache_guard.grok_status.as_ref().filter(|c| {
                    c.home == home
                        && c.ports == ports
                        && c.store_key == view.revision
                        && c.stamps == *stamps
                        && c.envs
                            .iter()
                            .all(|(k, v)| resolve(k).as_ref() == v.as_ref())
                }) {
                    view.config_revision = hit.config_revision.clone();
                    let current = hit.current.clone();
                    drop(cache_guard);
                    view.config_provider = match &current.state {
                        current::Kind::Provider { id, .. } => Some(id.clone()),
                        _ => None,
                    };
                    view.config_error = match &current.state {
                        current::Kind::Unknown { reason } => Some(reason.clone()),
                        _ => None,
                    };
                    view.config_warning = current.warning.clone();
                    view.current = current;
                    view.recovery_pending |= self.0.data.join("gateway-recovery.json").exists();
                    return;
                }
            }
            let tracked_envs = std::cell::RefCell::new(Vec::<(String, Option<String>)>::new());
            let tracking_resolve = |name: &str| {
                let val = resolve(name);
                let mut log = tracked_envs.borrow_mut();
                if !log.iter().any(|(k, _)| k == name) {
                    log.push((name.to_owned(), val.clone()));
                }
                val
            };
            let grok_raw = {
                let mut cache_guard = self.0.view_config_cache.lock();
                cache_guard
                    .grok
                    .read_user(&self.0.client.config(home), |bytes| {
                        let parsed = takeover::read_raw(ClientId::Grok, bytes.as_deref());
                        (bytes, parsed)
                    })
            };
            view.config_revision = grok_raw
                .as_ref()
                .ok()
                .and_then(|entry| entry.1.as_ref().ok())
                .map(|(r, _)| r.clone());
            let effective = grok_raw
                .as_ref()
                .map_err(Clone::clone)
                .and_then(|entry| grok_layers::read_with_config(home, &tracking_resolve, &entry.0));
            let current = match effective {
                Ok(effective) => {
                    current::grok_effective(&effective, store, &ports, &tracking_resolve)
                }
                Err(error) => current::Current::unknown(&error.message),
            };
            if let Some(before) = before_stamps {
                if Self::collect_path_stamps(&grok_paths).as_ref() == Some(&before) {
                    self.0.view_config_cache.lock().grok_status = Some(GrokStatusCache {
                        home: home.to_owned(),
                        ports,
                        store_key: view.revision.clone(),
                        stamps: before,
                        envs: tracked_envs.into_inner(),
                        config_revision: view.config_revision.clone(),
                        current: current.clone(),
                    });
                }
            }
            view.config_provider = match &current.state {
                current::Kind::Provider { id, .. } => Some(id.clone()),
                _ => None,
            };
            view.config_error = match &current.state {
                current::Kind::Unknown { reason } => Some(reason.clone()),
                _ => None,
            };
            view.config_warning = current.warning.clone();
            view.current = current;
            view.recovery_pending |= self.0.data.join("gateway-recovery.json").exists();
            return;
        }
        if let (ClientId::Dsh, Some(home)) = (self.0.client, home) {
            let names = dsh::profile_names(home);
            {
                let cache_guard = self.0.view_config_cache.lock();
                if let Some(hit) = cache_guard.dsh_status.as_ref().filter(|c| {
                    c.home == home
                        && c.ports == ports
                        && c.store_key == view.revision
                        && c.profiles == names
                        && c.stamps
                            .iter()
                            .all(|(p, saved)| crate::auth_cache::user_path_state(p) == Some(*saved))
                        && c.envs
                            .iter()
                            .all(|(k, v)| resolve(k).as_ref() == v.as_ref())
                }) {
                    let current = hit.current.clone();
                    view.dsh_routes = Some(hit.states.clone());
                    drop(cache_guard);
                    view.config_provider = match &current.state {
                        current::Kind::Provider { id, .. } => Some(id.clone()),
                        _ => None,
                    };
                    view.config_error = match &current.state {
                        current::Kind::Unknown { reason } => Some(reason.clone()),
                        _ => None,
                    };
                    view.config_warning = current.warning.clone();
                    view.current = current;
                    view.recovery_pending |= self.0.data.join("gateway-recovery.json").exists();
                    return;
                }
            }
            let watched = dsh::watched_status(home, store, &ports, &resolve);
            if watched.cacheable {
                if let Some(stamps) = Self::collect_path_stamps(&watched.paths) {
                    self.0.view_config_cache.lock().dsh_status = Some(DshStatusCache {
                        home: home.to_owned(),
                        ports,
                        store_key: view.revision.clone(),
                        profiles: watched.profiles,
                        stamps,
                        envs: watched.envs,
                        current: watched.current.clone(),
                        states: watched.states.clone(),
                    });
                }
            }
            view.dsh_routes = Some(watched.states);
            let current = watched.current;
            view.config_provider = match &current.state {
                current::Kind::Provider { id, .. } => Some(id.clone()),
                _ => None,
            };
            view.config_error = match &current.state {
                current::Kind::Unknown { reason } => Some(reason.clone()),
                _ => None,
            };
            view.config_warning = current.warning.clone();
            view.current = current;
            view.recovery_pending |= self.0.data.join("gateway-recovery.json").exists();
            return;
        }
        let mut lacks_custom = false;
        let (config, claude_warning) = {
            let mut cache_guard = self.0.view_config_cache.lock();
            let cache = &mut *cache_guard;
            match (self.0.client, home) {
                (ClientId::Claude, Some(home)) => {
                    match cache
                        .claude
                        .read_user(&self.0.client.config(home), |bytes| {
                            (
                                takeover::read_raw(ClientId::Claude, bytes.as_deref()),
                                bytes.as_deref().and_then(claude_config::warning),
                            )
                        }) {
                        Ok(entry) => (Some(entry.0.clone()), entry.1.clone()),
                        Err(e) => (Some(Err(e)), None),
                    }
                }
                (ClientId::Codex, Some(home)) => {
                    let parsed = match &store.connection {
                        codex_api::Connection::ApiKey { provider } => codex_api::read_cached(
                            home,
                            provider,
                            &mut cache.codex_api_toml,
                            &mut cache.codex_api_auth,
                        ),
                        codex_api::Connection::Bearer => {
                            match cache.codex_bearer.read_user(
                                &self.0.client.config(home),
                                |bytes| {
                                    (
                                        takeover::read_raw(ClientId::Codex, bytes.as_deref()),
                                        takeover::lacks_custom(bytes.as_deref()),
                                    )
                                },
                            ) {
                                Ok(entry) => {
                                    lacks_custom = entry.1;
                                    entry.0.clone()
                                }
                                Err(e) => Err(e),
                            }
                        }
                    };
                    (Some(parsed), None)
                }
                _ => (None, None),
            }
        };
        view.config_revision = config
            .as_ref()
            .and_then(|r| r.as_ref().ok())
            .map(|(r, _)| r.clone());
        if let (Some(shell), Some(home)) = (view.agy_shell.as_mut(), home) {
            // A file of `agy`'s is read: here no lock of the gateway's is held.
            self.agy_saved_model(shell, home);
        }
        let mut pi_warning = None;
        if let Some(info) = view.pi.as_mut() {
            match home {
                Some(home) => {
                    (*info, pi_warning) = self.read_pi_view(
                        home,
                        &store.pi,
                        &store.pi_links,
                        &store.pi_web,
                        view.running,
                    );
                }
                // Before pi's gateway first ran there is nothing of pi's files to tell.
                None => info.links = self.links_view(&store.pi_links, |_| Default::default()),
            }
        }
        let mut current = match (self.0.client, home) {
            (ClientId::Agy, _) => agy::current(view.running),
            (ClientId::Pi, _) => pi::current(view.running),
            // Without a `custom` connection Codex talks to its built-in provider.
            // While the gateway runs that means its values were removed, which
            // stays an error.
            _ if lacks_custom && !view.running => current::Current::new(current::Kind::Official),
            _ => match &config {
                // Claude Code whose settings name no address, or that has no
                // settings yet, talks to Anthropic, under the same rule.
                Some(Ok((_, pair)))
                    if self.0.client == ClientId::Claude
                        && !view.running
                        && pair.base_url.is_none() =>
                {
                    current::Current::new(current::Kind::Official)
                }
                Some(Ok((_, pair))) => current::pair(self.0.client, pair, store, &ports),
                Some(Err(e)) => current::Current::unknown(&e.message),
                None => current::Current::unknown("尚未找到客户端配置"),
            },
        };
        if self.0.client == ClientId::Claude {
            current.warning = claude_warning;
        }
        if self.0.client == ClientId::Pi {
            current.warning = pi_warning;
        }
        view.config_provider = match &current.state {
            current::Kind::Provider { id, .. } => Some(id.clone()),
            _ => None,
        };
        view.config_error = match &current.state {
            current::Kind::Unknown { reason } => Some(reason.clone()),
            _ => None,
        };
        view.config_warning = current.warning.clone();
        view.current = current;
        view.recovery_pending |= self.0.data.join("gateway-recovery.json").exists();
    }
    pub fn try_view(&self) -> Result<View> {
        self.try_view_read(Self::read_view_config)
    }
    fn try_view_read(
        &self,
        read: impl Fn(&Self, &mut View, Option<&Path>, &Store),
    ) -> Result<View> {
        for _ in 0..2 {
            let (mut view, home, store) = self.view_snapshot();
            read(self, &mut view, home.as_deref(), &store);
            if self.revision() == view.revision {
                return Ok(view);
            }
        }
        Err(AppError::new(
            code::CONFLICT,
            "网关配置已变化，请重新读取后再操作",
        ))
    }
    pub fn observe_home(&self, home: &Path) {
        if self.0.client == ClientId::Dsh {
            *self.0.registry.dsh_home.lock() = Some(home.to_owned());
        }
        let mut state = self.0.inner.lock();
        if state
            .store
            .successful_codex_identity
            .as_ref()
            .is_some_and(|identity| !identity.matches_home(Some(home)))
        {
            let mut next = state.store.clone();
            next.successful_codex_identity = None;
            match next.persist(&self.0.data.join("gateway.json"), &state.revision) {
                Ok(revision) => {
                    *state.business_identity_mut().1 = None;
                    state.revision = revision;
                }
                Err(e) => {
                    state.error = Some(format!("客户端身份失效状态保存失败：{}", e.message));
                }
            }
        }
        if state.home.as_deref() != Some(home) {
            state.editable_mut().home = Some(home.to_owned());
        }
    }
    pub fn read_config(&self, home: &Path) -> Result<crate::configuration::Document> {
        Self::client_file(self.0.client)?;
        crate::configuration::read(self.0.client, home, &self.0.data, self.config_guarded())
    }
    /// Whether the client has one file that the gateway page edits as text.
    pub(crate) fn client_file(client: ClientId) -> Result<()> {
        match client {
            ClientId::Dsh => Err(AppError::new(code::CONFIG, "请在 DSH 接入面板选择 profile")),
            ClientId::Agy => Err(AppError::new(
                code::CONFIG,
                "Antigravity 的配置文件请在配置页编辑",
            )),
            // pi has three files, each opened by its key on the configuration page.
            ClientId::Pi => Err(AppError::new(
                code::UNSUPPORTED,
                "pi 的配置文件请在配置页编辑",
            )),
            ClientId::Codex | ClientId::Claude | ClientId::Grok => Ok(()),
        }
    }
    fn config_guarded(&self) -> bool {
        let taken_over = self.0.inner.lock().taken_over();
        taken_over || self.0.data.join("gateway-recovery.json").exists()
    }
    pub(crate) fn config_stamp(
        &self,
        home: &Path,
        cache: &mut crate::auth_cache::Cache<Result<String>>,
    ) -> Result<(String, String, bool)> {
        Self::client_file(self.0.client)?;
        let path = self.0.client.config(home);
        let revision = cache.read_user(&path, |raw| {
            if let Some(bytes) = &raw {
                std::str::from_utf8(bytes)
                    .map_err(|_| AppError::new(code::UTF8, "配置必须使用 UTF-8 编码"))?;
            }
            Ok(storage::revision(raw.as_deref()))
        })?;
        Ok((
            path.to_string_lossy().into(),
            revision.as_ref().clone()?,
            self.config_guarded(),
        ))
    }
    pub fn previous_config(&self) -> Result<String> {
        crate::configuration::previous(self.0.client, &self.0.data)
    }
    pub fn save_config(
        &self,
        home: &Path,
        text: &str,
        expected: &str,
    ) -> Result<crate::configuration::Document> {
        let s = self.0.inner.lock();
        Self::client_file(self.0.client)?;
        crate::configuration::validate(self.0.client, text)?;
        let guarded = s.taken_over() || self.0.data.join("gateway-recovery.json").exists();
        if guarded {
            let current = takeover::read_connection(self.0.client, home, &s.store.connection)?.1;
            let unchanged = if let (ClientId::Codex, codex_api::Connection::ApiKey { provider }) =
                (self.0.client, &s.store.connection)
            {
                codex_api::base(text, provider)? == current.base_url
            } else if self.0.client == ClientId::Grok {
                takeover::grok_unchanged(&self.0.data, text)?
            } else {
                current == takeover::pair_for(self.0.client, text)?
            };
            if !unchanged {
                return Err(AppError::new(
                    code::GATEWAY_ACTIVE,
                    "请先停用网关并处理恢复事务，再修改连接地址或 Token",
                ));
            }
        }
        let result =
            crate::configuration::save(self.0.client, home, &self.0.data, text, expected, guarded)?;
        drop(s);
        self.observe_home(home);
        self.changed();
        Ok(result)
    }
    /// The provider stopping writes back to the client: the selected one, or
    /// in auto mode the last to answer and otherwise the head of the queue.
    /// There may be none; stopping then puts back what the takeover replaced.
    /// One Vela keeps no address and key of is never it (`Provider::stored`):
    /// there is nothing the client could be pointed at.
    fn exit_provider<'a>(store: &'a Store, last: Option<&str>) -> Option<&'a Provider> {
        let direct = |p: &&Provider| p.stored();
        if store.mode == "manual" {
            store
                .providers
                .iter()
                .find(|p| Some(&p.id) == store.selected.as_ref())
                .filter(direct)
        } else {
            last.and_then(|id| {
                store
                    .providers
                    .iter()
                    .find(|p| p.id == id && p.ordinary())
                    .filter(direct)
            })
            .or_else(|| store.providers.iter().filter(direct).find(|p| p.ordinary()))
        }
    }
    pub fn directory_view(&self) -> DirectoryClientView {
        let s = self.0.inner.lock();
        DirectoryClientView {
            providers: s
                .store
                .providers
                .iter()
                .map(|p| EntryKeyView {
                    id: p.id.clone(),
                    name: p.name.clone(),
                    origin: None,
                })
                .collect(),
            entry_keys: s.store.entry_keys.iter().map(EntryKeyView::from).collect(),
        }
    }
    pub fn guarded_home(&self) -> bool {
        self.request_state().running || self.0.data.join("gateway-recovery.json").exists()
    }
    /// The edit a client's provider form sends, with a new provider that
    /// names nothing to take over set to take every kind the client has.
    pub fn with_new_provider_defaults(&self, mut edit: Edit) -> Edit {
        match &mut edit {
            Edit::SaveProvider {
                delegate,
                id: None,
                base_url,
                ..
            }
            | Edit::SaveGrokProvider {
                delegate,
                id: None,
                base_url,
                ..
            } => {
                *delegate = std::mem::take(delegate)
                    .or_everything(self.0.client, deepseek::official(base_url));
            }
            Edit::SaveDshProvider {
                take_web_search,
                take_web_fetch,
                id: None,
                base_url,
                kind,
                ..
            } => {
                let named = model::DelegateEdit {
                    take_web_search: *take_web_search,
                    take_web_fetch: *take_web_fetch,
                    ..Default::default()
                };
                let own = *kind == Some(model::ProviderKind::DeepseekAccount)
                    || deepseek::official(base_url);
                let taken = named.or_everything(self.0.client, own);
                (*take_web_search, *take_web_fetch) = (taken.take_web_search, taken.take_web_fetch);
            }
            _ => {}
        }
        edit
    }
    /// What a provider made from an address and a key alone takes over: one
    /// that comes through no form, where the user would say.
    fn new_provider_delegate(&self, base_url: &str) -> model::DelegateEdit {
        model::DelegateEdit::default().or_everything(self.0.client, deepseek::official(base_url))
    }
    /// The provider `id` with its tokens, for another instance to add.
    pub fn provider_copy(&self, id: &str) -> Result<ProviderCopy> {
        Ok(self.0.inner.lock().store.provider_copy(id)?.1)
    }
    /// A handed-out key itself, for the clipboard of the machine its owner is at.
    pub fn entry_key_token(&self, id: &str) -> Result<String> {
        self.0
            .inner
            .lock()
            .store
            .entry_keys
            .iter()
            .find(|key| key.id == id)
            .map(|key| key.token.clone())
            .ok_or_else(|| AppError::new(code::MISSING, "Key 不存在，请刷新后重试"))
    }
    #[cfg(any(feature = "desktop", test))]
    pub fn edit(&self, edit: Edit, expected: &str, home: &Path) -> Result<View> {
        self.edit_checked(edit, expected, home, None)
    }
    pub fn edit_checked(
        &self,
        edit: Edit,
        expected: &str,
        home: &Path,
        config_revision: Option<&str>,
    ) -> Result<View> {
        // pi's default model and node go into pi's own files.
        if self.0.client == ClientId::Pi {
            match &edit {
                Edit::SetPiDefault { model, provider } => {
                    let chosen = model.clone().map(|model| pi::Chosen {
                        provider: provider
                            .clone()
                            .unwrap_or_else(|| ClientId::Pi.pi_node().into()),
                        model,
                    });
                    return self.set_pi_default(chosen, expected);
                }
                Edit::RewritePiNode { nodes, models, web } => {
                    let confirmed = nodes.clone().map(|nodes| pi::files::Confirmed {
                        nodes,
                        models: models.clone(),
                        web: web.clone(),
                    });
                    return self.rewrite_pi_node(expected, confirmed);
                }
                Edit::SetPiWeb { enabled, models } => {
                    let wish = pi::WebWish {
                        on: *enabled,
                        models: models.clone(),
                    };
                    return self.set_pi_web(wish, expected);
                }
                _ => {}
            }
        }
        // Edit::Settings updates the shared listener file first; it remains
        // authoritative even if the later client state save fails.
        let port_change = match &edit {
            Edit::Settings { settings } if settings.port != self.listener_view().port => {
                Some(settings.port)
            }
            _ => None,
        };
        let _port_lifecycle =
            if port_change.is_some() {
                Some(
                    self.0.registry.lifecycle.try_lock().map_err(|_| {
                        AppError::new(code::GATEWAY_ACTIVE, "网关正在启停，请稍后再试")
                    })?,
                )
            } else {
                None
            };
        let _network_guard = self.0.registry.mutation.lock();
        let mut s = self.0.inner.lock();
        if expected != self.view_revision(&s) {
            return Err(AppError::new(
                code::CONFLICT,
                "网关设置已变化，请使用最新状态重试",
            ));
        }
        let threads = matches!(self.0.client, ClientId::Codex | ClientId::Claude);
        if self.0.client == ClientId::Pi {
            // pi's providers take new conversations but no compacted ones:
            // its summaries name no conversation. Nor does a Gemini request.
            let (id, handoff, take) = match &edit {
                Edit::TakeoverProvider {
                    id,
                    handoff_after_compaction,
                    take_new_threads,
                }
                | Edit::PolicyProvider {
                    id,
                    handoff_after_compaction,
                    take_new_threads,
                    ..
                } => (Some(id), *handoff_after_compaction, *take_new_threads),
                _ => (None, None, None),
            };
            if handoff == Some(true) {
                return Err(AppError::new(code::SETTINGS, "pi 不适用压缩后接管"));
            }
            if take == Some(true)
                && id
                    .and_then(|id| s.store.grok_connections.get(id))
                    .is_some_and(|c| c.protocol == provider_protocol::Protocol::GeminiNative)
            {
                return Err(AppError::new(
                    code::SETTINGS,
                    "Gemini 协议的请求不带会话标识，不能接收新线程",
                ));
            }
        } else if !threads && matches!(&edit, Edit::TakeoverProvider { .. }) {
            return Err(AppError::new(
                code::SETTINGS,
                "接管策略仅适用于 Codex 和 Claude Code",
            ));
        }
        if !threads
            && self.0.client != ClientId::Pi
            && matches!(
                &edit,
                Edit::PolicyProvider {
                    handoff_after_compaction: Some(true),
                    ..
                } | Edit::PolicyProvider {
                    take_new_threads: Some(true),
                    ..
                }
            )
        {
            return Err(AppError::new(
                code::SETTINGS,
                "接管策略仅适用于 Codex 和 Claude Code",
            ));
        }
        if !matches!(self.0.client, ClientId::Codex | ClientId::Grok)
            && matches!(&edit, Edit::ModelCatalog { .. })
        {
            return Err(AppError::new(
                code::CLIENT,
                "接管模型列表仅适用于 Codex 和 Grok Build",
            ));
        }
        if self.0.client != ClientId::Codex && matches!(&edit, Edit::ModelCatalogSource { .. }) {
            return Err(AppError::new(code::CLIENT, "官方模型列表仅适用于 Codex"));
        }
        if self.0.client != ClientId::Claude && matches!(&edit, Edit::OfficialLogin { .. }) {
            return Err(AppError::new(code::CLIENT, "官方登录仅适用于 Claude Code"));
        }
        if self.0.client != ClientId::Grok && matches!(&edit, Edit::SaveGrokProvider { .. }) {
            return Err(AppError::new(code::CLIENT, "此操作仅适用于 Grok Build"));
        }
        if self.0.client != ClientId::Dsh
            && matches!(
                &edit,
                Edit::SaveDshProvider { .. } | Edit::DshModelsProvider { .. }
            )
        {
            return Err(AppError::new(code::CLIENT, "此操作仅适用于 DSH"));
        }
        let pi_edit = matches!(
            &edit,
            Edit::SavePiProvider { .. }
                | Edit::SetPiDefault { .. }
                | Edit::RewritePiNode { .. }
                | Edit::SetPiWeb { .. }
        );
        if self.0.client != ClientId::Pi && pi_edit {
            return Err(AppError::new(code::CLIENT, "此操作仅适用于 pi"));
        }
        if self.0.client != ClientId::Claude && matches!(&edit, Edit::ModelMapProvider { .. }) {
            return Err(AppError::new(code::CLIENT, "此操作仅适用于 Claude Code"));
        }
        // An account provider is only of the client its account is for, and
        // is bound only to a login the account list holds.
        let (kinds, bound): (Vec<_>, _) = match &edit {
            Edit::SaveProvider { kind, account, .. } => (vec![*kind], account.as_deref()),
            Edit::SaveDshProvider { kind, .. } => (vec![*kind], None),
            Edit::ImportCopy { copy } => (vec![copy.provider.kind], None),
            Edit::ImportCopies { copies } => {
                (copies.iter().map(|c| c.provider.kind).collect(), None)
            }
            _ => (vec![], None),
        };
        if kinds
            .into_iter()
            .flatten()
            .any(|kind| kind.client() != self.0.client)
        {
            return Err(AppError::new(code::CLIENT, "所选账号类型不适用于此客户端"));
        }
        if let Some(id) = bound.filter(|id| !id.is_empty()) {
            if !account::saved(&self.0.accounts, &self.0.data, id) {
                return Err(AppError::new(
                    code::ACCOUNT,
                    "所选 ChatGPT 账号不在账号列表中，请刷新后重试",
                ));
            }
        }
        {
            use model::Delegated;
            // What the form asks the provider to take over: its conversations'
            // side work, searches, fetches.
            let (side, search, fetch) = match &edit {
                Edit::SaveProvider { delegate, .. } | Edit::SaveGrokProvider { delegate, .. } => (
                    delegate.enables(Delegated::Compaction)
                        || delegate.enables(Delegated::Auxiliary),
                    delegate.enables(Delegated::WebSearch),
                    delegate.enables(Delegated::WebFetch),
                ),
                Edit::SaveDshProvider {
                    take_web_search,
                    take_web_fetch,
                    ..
                } => (
                    false,
                    *take_web_search == Some(true),
                    *take_web_fetch == Some(true),
                ),
                _ => (false, false, false),
            };
            if side && !matches!(self.0.client, ClientId::Codex | ClientId::Claude) {
                return Err(AppError::new(
                    code::CLIENT,
                    "压缩与辅助请求接管仅适用于 Codex 和 Claude Code",
                ));
            }
            if search
                && !matches!(
                    self.0.client,
                    ClientId::Codex
                        | ClientId::Claude
                        | ClientId::Grok
                        | ClientId::Dsh
                        | ClientId::Agy
                )
            {
                return Err(AppError::new(
                    code::CLIENT,
                    "网络搜索请求接管仅适用于 Codex、Claude Code、Antigravity、Grok Build 和 DSH",
                ));
            }
            if fetch && self.0.client != ClientId::Dsh {
                return Err(AppError::new(code::CLIENT, "网页抓取请求接管仅适用于 DSH"));
            }
        }
        if self.0.client == ClientId::Dsh
            && matches!(&edit, Edit::SaveProvider { .. } | Edit::Import)
        {
            return Err(AppError::new(
                code::CLIENT,
                "请在 DSH 供应商表单添加 Chat Completions 连接",
            ));
        }
        // Antigravity has no connection of its own to take a provider from.
        if self.0.client == ClientId::Agy && matches!(&edit, Edit::Import) {
            return Err(AppError::new(code::CLIENT, "请添加 Antigravity API 供应商"));
        }
        // Nor has pi: its providers each are a node of their own.
        if self.0.client == ClientId::Pi && matches!(&edit, Edit::Import) {
            return Err(AppError::new(code::CLIENT, "请添加 pi 供应商"));
        }
        if let Edit::Reset { id } = &edit {
            if !s.store.providers.iter().any(|p| &p.id == id) {
                return Err(AppError::new(code::PROVIDER, "供应商不存在"));
            }
            let prefix = format!("provider:{id}:");
            let circuits: Vec<_> = s
                .circuits
                .iter()
                .filter(|(key, _)| key.starts_with(&prefix))
                .map(|(_, circuit)| circuit.clone())
                .chain(
                    s.model_circuits
                        .iter()
                        .filter(|(key, _)| key.starts_with(&prefix))
                        .flat_map(|(_, models)| models.circuits()),
                )
                .collect();
            self.0.admission.reset_provider(id, &circuits);
            drop(s);
            self.changed();
            return self.try_view();
        }
        if !s.running && self.0.data.join("gateway-recovery.json").exists() {
            return Err(AppError::new(code::RECOVERY, "请先处理未完成的配置事务"));
        }
        if let Some(error) = &s.recovery_error {
            return Err(error.clone());
        }
        if let Edit::ImportLink { protocol, .. } = &edit {
            if !self.0.client.accepts_protocol(*protocol) {
                return Err(AppError::new(code::CLIENT, "所选平台不支持此协议"));
            }
        }

        let direct_select = !s.running && matches!(&edit, Edit::Select { .. });
        // Claude Code's settings follow the switch at once wherever the
        // gateway does not hold them, run for pi alone or not at all.
        let direct_official = !s.taken_over() && matches!(&edit, Edit::OfficialLogin { .. });
        if direct_select
            && self.0.client == ClientId::Codex
            && crate::official::blocks_gateway(&self.0.data)
        {
            return Err(AppError::new(
                code::OFFICIAL_MODE,
                "官方账号连接期间不能切换网关供应商",
            ));
        }
        let sync_dsh_models = self.0.client == ClientId::Dsh
            && matches!(
                &edit,
                Edit::DshModelsProvider { .. } | Edit::Settings { .. }
            );
        let catalog_edit = matches!(
            &edit,
            Edit::ModelCatalog { .. } | Edit::ModelCatalogSource { .. }
        );
        let key_edit = matches!(
            &edit,
            Edit::SaveEntryKey { .. } | Edit::DeleteEntryKey { .. }
        );
        // Selecting a provider or editing one's connection picks a protocol on
        // purpose; any other edit may leave Grok on a provider of another one.
        let protocol_choice = matches!(
            &edit,
            Edit::Select { .. } | Edit::SaveGrokProvider { id: Some(_), .. }
        );
        let mut next = s.store.clone();
        if self.0.client == ClientId::Grok && matches!(&edit, Edit::ImportLink { .. }) {
            for provider in &next.providers {
                next.grok_connections
                    .entry(provider.id.clone())
                    .or_default();
            }
        }
        if direct_select && self.0.client == ClientId::Grok {
            next.grok_api_model = Some(grok_config::MANAGED.into());
        }
        next.settings.port = self.listener_view().port;
        match edit {
            Edit::Connection { mode } => {
                if self.0.client != ClientId::Codex || s.taken_over() {
                    return Err(AppError::new(
                        code::GATEWAY_ACTIVE,
                        "请先关闭 Codex 网关再修改连接方式",
                    ));
                }
                if crate::official::blocks_gateway(&self.0.data) {
                    return Err(AppError::new(code::OFFICIAL_MODE, "请先关闭官方账号连接"));
                }
                next.connection = match mode.as_str() {
                    "auto" => codex_api::detect(home)?,
                    "apiKey" => codex_api::binding(home)?,
                    "bearer" => {
                        takeover::read_for(ClientId::Codex, home)?;
                        codex_api::Connection::Bearer
                    }
                    _ => return Err(AppError::new(code::SETTINGS, "连接方式无效")),
                };
            }
            Edit::Import => {
                if self.0.client == ClientId::Grok {
                    return Err(AppError::new(
                        code::GROK_CONFIG,
                        "请先预览 Grok 配置，再确认导入",
                    ));
                }
                let (base_url, token) = Self::import_pair(self.0.client, home, &next.connection)?;
                let delegate = self.new_provider_delegate(&base_url);
                next.edit(
                    Edit::new_provider(base_url, token, None, delegate),
                    s.running,
                )?;
            }
            // A link is confirmed with nothing said of what its provider
            // takes over, and comes through no form that would say it.
            Edit::ImportLink {
                base_url,
                token,
                display_name,
                protocol,
                delegate,
            } => {
                // Grok's searches are Responses requests, which a provider
                // on another protocol is never sent: as in its form, it
                // takes none.
                let unsearched = self.0.client == ClientId::Grok
                    && protocol != provider_protocol::Protocol::Responses;
                let delegate = if unsearched {
                    delegate
                } else {
                    delegate.or_everything(self.0.client, deepseek::official(&base_url))
                };
                let link = Edit::ImportLink {
                    base_url,
                    token,
                    display_name,
                    protocol,
                    delegate,
                };
                next.edit(link, s.running)?;
            }
            edit => next.edit(edit, s.running)?,
        }
        if self.0.client == ClientId::Grok && s.taken_over() && protocol_choice {
            let active_protocol = grok_config::api_profile(&grok_config::read(home)?.1)?
                .connection
                .protocol;
            let selected_protocol =
                Self::exit_provider(&next, s.last_successful.as_deref()).map(|p| {
                    next.grok_connections
                        .get(&p.id)
                        .map(|c| c.protocol)
                        .unwrap_or_default()
                });
            if selected_protocol.is_some_and(|protocol| protocol != active_protocol) {
                return Err(AppError::new(
                    code::GROK_PROTOCOL,
                    "请先停用 Grok 网关，再切换 API 协议",
                ));
            }
        }
        if let Some(port) = port_change {
            self.0
                .registry
                .listener
                .set_port(port, &self.listener_view().revision)?;
        }
        // A Codex config without a `custom` connection is only written by a
        // start: choosing a provider while stopped leaves the file alone.
        // Nor is a provider written there that Vela keeps no address and key
        // of (`Provider::stored`), nor any at all for a Claude Code that is
        // left signed in to Anthropic.
        let selected_elsewhere = next
            .selected
            .as_ref()
            .is_some_and(|id| next.providers.iter().any(|p| &p.id == id && !p.stored()));
        let select_only = direct_select
            && (selected_elsewhere
                || next.official_login
                || (self.0.client == ClientId::Codex
                    && next.connection == codex_api::Connection::Bearer
                    && takeover::codex_lacks_custom(home)?));
        let switched = if direct_official {
            self.official_switch(&s, &next, home, config_revision)?
        } else {
            None
        };
        // DSH, Antigravity and pi keep no connection in a client file to follow the choice,
        // and a gateway run for pi alone has taken no client file over.
        // Nor does any client's file say anything of a handed-out key, so what
        // became of that file cannot stand in the way of revoking one.
        let revision = if !key_edit
            && !matches!(self.0.client, ClientId::Agy | ClientId::Dsh | ClientId::Pi)
            && (s.taken_over() || direct_select || switched.is_some())
            && !select_only
        {
            // The settings the switch was decided by are the ones written.
            let (target, config_revision) = match &switched {
                Some((target, revision)) => (target.clone(), Some(revision.as_str())),
                // Taken over, a Claude Code left signed in to Anthropic is
                // given no provider back, whichever the edit leaves chosen.
                None if next.official_login => {
                    (takeover::official_exit(&self.0.data)?, config_revision)
                }
                None => (
                    match Self::exit_provider(&next, s.last_successful.as_deref()) {
                        Some(p) => takeover::Pair::direct(self.0.client, p),
                        None => takeover::unprovided_exit(&self.0.data)?,
                    },
                    config_revision,
                ),
            };
            let resume_target = if self.0.client == ClientId::Grok && s.taken_over() {
                takeover::exit_pair(&self.0.data)?
                    .ok_or_else(|| AppError::new(code::RECOVERY, "缺少 Grok 恢复目标"))?
            } else {
                target.clone()
            };
            next.resume = Some(model::Resume {
                home: home.to_owned(),
                desired: s.taken_over(),
                pair_hash: resume_target.fingerprint(),
            });
            let path = self.0.data.join("gateway.json");
            let old = storage::read_optional(&path)?;
            if storage::revision(old.as_deref()) != s.revision {
                return Err(AppError::new(code::CONFLICT, "网关存储已被外部修改"));
            }
            let after = serde_json::to_string_pretty(&next)
                .map_err(|_| AppError::new(code::STORE, "无法写入网关设置"))?;
            let before_text = old
                .map(String::from_utf8)
                .transpose()
                .map_err(|_| AppError::new(code::UTF8, "网关存储必须使用 UTF-8 编码"))?;
            takeover::commit_store_for(
                self.0.client,
                &self.0.data,
                home,
                before_text,
                after.clone(),
                target,
                s.taken_over(),
                config_revision,
            )?;
            storage::digest(after.as_bytes())
        } else if sync_dsh_models
            || (!key_edit && self.0.client == ClientId::Dsh && dsh::web::stale(&next, home))
        {
            // The attached profiles also follow which of the two web tools a
            // provider takes, whatever kind of edit changed that. A key is
            // nothing of that: it is kept whatever became of DSH's files.
            dsh::commit_mapping(&self.0.data, home, &mut next, &s.revision)?
        } else {
            if key_edit && s.running {
                takeover::check_pending_store(&self.0.data)?;
            }
            next.persist(&self.0.data.join("gateway.json"), &s.revision)?
        };
        if s.last_successful.as_ref().is_some_and(|id| {
            !next
                .providers
                .iter()
                .any(|p| &p.id == id && next.routes_to(p))
        }) {
            s.last_successful = None;
        }
        self.replace_store(&mut s, next);
        s.revision = revision;
        s.editable_mut().home = Some(home.to_owned());
        self.settle_providers(&mut s);
        // A key is nothing of how a provider is reached or of what it serves:
        // the connections kept to the providers and the list of models in the
        // client's own file stay as they are.
        let catalog = !key_edit && (catalog_edit || self.publishes_models(&s));
        let connect_seconds = s.store.settings.connect_seconds;
        let has_providers = !s.store.providers.is_empty();
        drop(s);
        self.0.registry.update_ports();
        if !key_edit {
            if port_change.is_some() {
                self.0.clients.lock().clear();
            } else {
                let mut valid_client_keys = std::collections::HashSet::with_capacity(4);
                let port = self.listener_view().port;
                if has_providers {
                    valid_client_keys.insert(format!("route:{connect_seconds}:{port}"));
                }
                valid_client_keys.insert(format!("query:{port}"));
                valid_client_keys.insert(format!("probe:{port}"));
                self.0
                    .clients
                    .lock()
                    .retain(|key, _| valid_client_keys.contains(key));
            }
        }
        self.0.registry.changed();
        if catalog {
            self.schedule_catalog_sync();
        }
        if !key_edit {
            self.pi_link_models_changed();
        }
        self.try_view()
    }
    /// Has everything kept beside the providers follow them as `s` holds them
    /// now. What was kept of one under a version it no longer goes by is let
    /// go, and what is still on its way for that version is not taken in.
    fn settle_providers(&self, s: &mut Inner) {
        let keys: std::collections::HashSet<_> = s.store.providers.iter().map(pkey).collect();
        s.circuits.retain(|key, _| keys.contains(key));
        s.model_circuits.retain(|key, _| keys.contains(key));
        s.invalidate_routes();
        self.sync_single_protection(s);
        self.0.admission.configure_store(&s.store, s.running);
        self.0.compaction.provider_names(&s.store.providers);
        self.0.endpoints.retain(&s.store.providers);
        self.0.resources.retain(&s.store.providers);
        self.0.quota.retain(
            &s.store
                .providers
                .iter()
                .map(|p| (p.id.clone(), s.cached_quota_version(p)))
                .collect(),
        );
    }
    /// What throwing the switch that leaves Claude Code signed in to
    /// Anthropic leaves in its settings while the gateway does not hold them,
    /// with the revision they were read at; nothing where they stand so
    /// already. Turned on, the address and key are taken out, where they are
    /// ones Vela knows: the gateway's own, or a provider's, however its
    /// address was written. Any other address is the user's, and refuses the
    /// switch. Turned off, the provider stopping would write is written, if
    /// there is one.
    fn official_switch(
        &self,
        s: &Inner,
        next: &Store,
        home: &Path,
        expected: Option<&str>,
    ) -> Result<Option<(takeover::Pair, String)>> {
        let (revision, current) = takeover::read_connection(self.0.client, home, &next.connection)?;
        if expected.is_some_and(|expected| expected != revision) {
            return Err(AppError::new(code::CONFLICT, "配置已变化，请刷新后重试"));
        }
        let target = if next.official_login {
            let known = current.base_url.as_deref().is_none_or(|base| {
                current.is_gateway(
                    self.0.client,
                    &next.local_token,
                    &[next.settings.port, s.store.settings.port],
                ) || current.token.as_deref().is_some_and(|token| {
                    next.holds(base, token, provider_protocol::Protocol::Messages, None)
                })
            });
            if !known {
                return Err(AppError::new(
                    code::CONFLICT,
                    "settings.json 里的连接地址不属于 Vela 的供应商，已保留；请先移除后再开启官方登录",
                ));
            }
            takeover::official(&current)
        } else {
            match Self::exit_provider(next, s.last_successful.as_deref()) {
                Some(provider) => takeover::Pair::direct(self.0.client, provider),
                None => return Ok(None),
            }
        };
        Ok((target != current).then_some((target, revision)))
    }
    pub async fn start(&self, expected: &str, home: &Path) -> Result<View> {
        self.start_checked(expected, home, None).await
    }
    pub async fn start_checked(
        &self,
        expected: &str,
        home: &Path,
        config_revision: Option<&str>,
    ) -> Result<View> {
        if self.0.client == ClientId::Agy {
            return self.start_agy(home, expected).await;
        }
        if self.0.client == ClientId::Pi {
            return self.start_pi(home, expected).await;
        }
        if self.0.client == ClientId::Dsh {
            return self.restart_dsh(home, expected).await;
        }
        if self.0.client == ClientId::Codex && crate::official::blocks_gateway(&self.0.data) {
            return Err(AppError::new(
                code::OFFICIAL_MODE,
                "请先关闭官方账号连接，再启动 Codex 网关",
            ));
        }
        let _listener_guard = self.0.registry.lifecycle.lock().await;
        let _guard = self.0.lifecycle.lock().await;
        let token = {
            let s = self.0.inner.lock();
            if expected != self.view_revision(&s) {
                return Err(AppError::new(code::CONFLICT, "网关设置已变化，请重试"));
            }
            // A run for pi alone is taken over where it runs.
            if s.taken_over() {
                drop(s);
                return self.try_view();
            }
            if let Some(error) = &s.recovery_error {
                return Err(error.clone());
            }
            s.store.local_token.clone()
        };
        let listener = self.0.registry.listener.prepare().await?;
        self.0.registry.update_ports();
        self.0.registry.listener.check_revision()?;
        let token = self.0.registry.unique_local_token(self.0.client, &token);
        let (tx, _rx) = watch::channel(false);
        {
            let mut s = self.0.inner.lock();
            if self.view_revision_with_listener(&s, &listener.revision) != expected {
                return Err(AppError::new(
                    code::CONFLICT,
                    "绑定端口期间设置已变化，请重试",
                ));
            }
            let (current, original_pair) =
                takeover::read_connection(self.0.client, home, &s.store.connection)?;
            let exit = if s.store.official_login {
                takeover::official(&original_pair)
            } else {
                match Self::exit_provider(&s.store, None) {
                    Some(p) => takeover::Pair::direct(self.0.client, p),
                    None => takeover::unprovided(
                        self.0.client,
                        &s.store.connection,
                        &original_pair,
                        &takeover::Pair::new(&self.0.client.address(listener.port), &token),
                    ),
                }
            };
            let grok_text = if self.0.client == ClientId::Grok {
                Some(grok_config::read(home)?.1)
            } else {
                None
            };
            if let Some(text) = &grok_text {
                if original_pair.is_gateway(
                    self.0.client,
                    &s.store.local_token,
                    &[listener.port, s.store.settings.port],
                ) {
                    return Err(grok_config::missing_recovery(text));
                }
            }
            let mut next = s.store.clone();
            next.local_token.clone_from(&token);
            next.pi_only = false;
            if let Some(text) = &grok_text {
                next.grok_resume = Some(grok_config::fingerprint(text)?);
            }
            next.resume = Some(model::Resume {
                home: home.to_owned(),
                desired: true,
                pair_hash: if self.0.client == ClientId::Grok {
                    original_pair.fingerprint()
                } else {
                    exit.fingerprint()
                },
            });
            let before = storage::read_optional(&self.0.data.join("gateway.json"))?;
            if storage::revision(before.as_deref()) != s.revision {
                return Err(AppError::new(code::CONFLICT, "网关存储已被外部修改"));
            }
            let after = serde_json::to_string_pretty(&next)
                .map_err(|_| AppError::new(code::STORE, "无法生成网关启动事务"))?;
            self.0.registry.listener.activate_with(
                self.0.client,
                listener.socket,
                self.0.registry.clone(),
                || {
                    let before_text = before
                        .map(String::from_utf8)
                        .transpose()
                        .map_err(|_| AppError::new(code::UTF8, "网关存储必须使用 UTF-8 编码"))?;
                    takeover::attach_store_for(
                        self.0.client,
                        &self.0.data,
                        home,
                        listener.port,
                        &token,
                        exit,
                        config_revision.unwrap_or(&current),
                        Some((before_text, after.clone())),
                    )?;
                    let was_running = s.running;
                    self.replace_store(&mut s, next);
                    s.revision = storage::digest(after.as_bytes());
                    {
                        let editable = s.editable_mut();
                        editable.home = Some(home.to_owned());
                        editable.running = true;
                    }
                    s.last_successful = None;
                    // A run for pi alone keeps its stop signal: pi's requests
                    // in flight go on.
                    if !was_running {
                        s.shutdown = Some(tx);
                    }
                    s.error = None;
                    self.0.admission.configure_store(&s.store, true);
                    self.0.compaction.provider_names(&s.store.providers);
                    self.wake_endpoint_prober();
                    Ok(())
                },
            )?;
        }
        self.0.registry.changed();
        self.schedule_catalog_sync_if_enabled();
        self.pi_link_models_changed();
        self.try_view()
    }
    pub async fn stop_checked(&self, expected_config: Option<&str>) -> Result<View> {
        self.stop_internal(expected_config, false).await
    }
    pub async fn stop_for_exit(&self) -> Result<View> {
        self.stop_internal(None, true).await
    }
    /// Brings the client back as it was left when Vela last ran.
    pub async fn resume(&self, home: &Path) -> Result<()> {
        self.resumed(self.resume_as_left(home).await)
    }
    /// Keeps what stopped the client coming back as its own notice, for its
    /// page and its tab of the quick panel: it is no error of the whole app,
    /// and none of the gateway's that lasts, whose place it neither takes nor
    /// shares. One that came back has none.
    pub fn resumed(&self, result: Result<()>) -> Result<()> {
        let mut s = self.0.inner.lock();
        // A transaction still to be finished is a state that lasts, and is
        // told as one.
        let notice = result
            .as_ref()
            .err()
            .filter(|_| s.recovery_error.is_none())
            .map(|error| error.message.clone());
        let told = notice.is_some();
        s.set_resume_error(notice);
        drop(s);
        if told {
            self.changed();
        }
        result
    }
    async fn resume_as_left(&self, home: &Path) -> Result<()> {
        if self.0.inner.lock().running {
            return Ok(());
        }
        let (revision, intent, connection, pi_only) = {
            let s = self.0.inner.lock();
            if let Some(error) = &s.recovery_error {
                return Err(error.clone());
            }
            (
                self.view_revision(&s),
                s.store.resume.clone(),
                s.store.connection.clone(),
                s.store.pi_only,
            )
        };
        if pi_only {
            // Nothing of the client's was taken over to find as it was left.
            return self.start_pi_only(&revision, home).await.map(|_| ());
        }
        let Some(intent) = intent.filter(|i| i.desired) else {
            return Ok(());
        };
        if intent.home != home {
            return Err(AppError::new(
                code::RESUME_CONFLICT,
                "客户端目录已变化，自动恢复已停止",
            ));
        }
        if matches!(self.0.client, ClientId::Agy | ClientId::Dsh | ClientId::Pi) {
            return self.start(&revision, home).await.map(|_| ());
        }
        let (config_revision, pair) = takeover::read_connection(self.0.client, home, &connection)?;
        if self.0.client == ClientId::Grok {
            let expected = self.0.inner.lock().store.grok_resume.clone();
            if expected.as_deref() != Some(&grok_config::fingerprint(&grok_config::read(home)?.1)?)
            {
                return Err(AppError::new(
                    code::RESUME_CONFLICT,
                    "Grok 原生模型或连接已变化，自动恢复已停止",
                ));
            }
        }
        let gateway_after_unclean_exit = {
            let state = self.0.inner.lock();
            self.0.client != ClientId::Grok
                && pair.is_gateway(
                    self.0.client,
                    &state.store.local_token,
                    &[self.listener_view().port, state.store.settings.port],
                )
                // The target may have been recorded by a version that wrote
                // Claude Code the address as it is kept, `/v1` and all.
                && state.store.providers.iter().filter(|p| p.stored()).any(|provider| {
                    takeover::Pair::direct(self.0.client, provider).fingerprint()
                        == intent.pair_hash
                        || takeover::Pair::new(&provider.base_url, &provider.token).fingerprint()
                            == intent.pair_hash
                })
        };
        if pair.fingerprint() != intent.pair_hash && !gateway_after_unclean_exit {
            return Err(AppError::new(
                code::RESUME_CONFLICT,
                "受管地址或 Token 在退出后已被修改，自动恢复已停止",
            ));
        }
        self.start_checked(&revision, home, Some(&config_revision))
            .await
            .map(|_| ())
    }
    async fn stop_internal(
        &self,
        expected_config: Option<&str>,
        preserve_intent: bool,
    ) -> Result<View> {
        let mut view = match self.0.client {
            ClientId::Agy => self.stop_agy(preserve_intent).await,
            ClientId::Pi => self.stop_pi(preserve_intent).await,
            ClientId::Dsh => self.stop_dsh(preserve_intent).await,
            _ => self.stop_taken_over(expected_config, preserve_intent).await,
        }?;
        // Stopped, the gateway is as the user would have it: what stopped it
        // coming back when Vela started is dealt with. A gateway that ran had
        // none left; one that was off and is now told to stay off still had.
        if self.0.inner.lock().set_resume_error(None).is_some() {
            view.resume_error = None;
            self.changed();
        }
        Ok(view)
    }
    /// Stops the gateway of a client whose connection it took over in the
    /// client's own configuration file.
    async fn stop_taken_over(
        &self,
        expected_config: Option<&str>,
        preserve_intent: bool,
    ) -> Result<View> {
        let _listener_guard = self.0.registry.lifecycle.lock().await;
        let _guard = self.0.lifecycle.lock().await;
        {
            let mut s = self.0.inner.lock();
            let intent = (!preserve_intent).then_some(false);
            if let Err(e) = self.hand_back(&mut s, expected_config, intent) {
                drop(s);
                self.changed();
                return Err(e);
            }
            if let Some(tx) = s.shutdown.take() {
                let _ = tx.send(true);
            }
            {
                let editable = s.editable_mut();
                editable.running = false;
                editable.recovery_error = None;
            }
            self.0.admission.configure_store(&s.store, false);
            self.0.compaction.provider_names(&s.store.providers);
            self.wake_endpoint_prober();
            s.error = None;
        };
        let stopped = self.0.registry.listener.deactivate(self.0.client).await;
        self.0.clients.lock().clear();
        if self.0.client == ClientId::Codex {
            catalog::prune_codex_upstream();
        }
        self.0.registry.changed();
        self.schedule_catalog_sync_if_enabled();
        self.pi_link_models_changed();
        stopped?;
        self.try_view()
    }
    /// Gives the client back what the gateway took over of its files, as
    /// stopping does, and finishes a change of them cut off before. With
    /// `pi_only` the wish to come back as the client's own is given up, and
    /// whether the gateway goes on running for pi alone is kept with that;
    /// without it, as Vela quits, the wish stays for the next start. An
    /// error is also left in `s.error` where the files may be half given back.
    fn hand_back(
        &self,
        s: &mut Inner,
        expected_config: Option<&str>,
        pi_only: Option<bool>,
    ) -> Result<()> {
        let was_running = s.running;
        if let (Some(expected), Some(home)) = (expected_config, &s.home) {
            if takeover::read_connection(self.0.client, home, &s.store.connection)?.0 != expected {
                return Err(AppError::new(code::CONFLICT, "配置已变化，请刷新后重试"));
            }
        }
        if let Some(pi_only) = pi_only {
            let mut next = s.store.clone();
            next.pi_only = pi_only;
            if let Some(intent) = next.resume.as_mut().filter(|r| r.desired) {
                intent.desired = false;
                if s.running {
                    let home = s
                        .home
                        .as_ref()
                        .ok_or_else(|| AppError::new(code::STATE, "缺少运行目录"))?;
                    let exit = takeover::exit_pair(&self.0.data)?;
                    let target = match exit.as_ref() {
                        Some(pair) => pair.clone(),
                        None => {
                            let (_, pair) = takeover::read_connection(
                                self.0.client,
                                home,
                                &s.store.connection,
                            )?;
                            if pair.fingerprint() != intent.pair_hash {
                                return Err(AppError::new(
                                    code::RECOVERY,
                                    "缺少停止目标且配置未恢复",
                                ));
                            }
                            pair
                        }
                    };
                    intent.pair_hash = target.fingerprint();
                    let before = storage::read_optional(&self.0.data.join("gateway.json"))?;
                    if storage::revision(before.as_deref()) != s.revision {
                        return Err(AppError::new(code::CONFLICT, "网关存储已被外部修改"));
                    }
                    let after = serde_json::to_string_pretty(&next)
                        .map_err(|_| AppError::new(code::STORE, "无法生成停止事务"))?;
                    if exit.is_some() {
                        let before_text =
                            before.map(String::from_utf8).transpose().map_err(|_| {
                                AppError::new(code::UTF8, "网关存储必须使用 UTF-8 编码")
                            })?;
                        takeover::commit_store_for(
                            self.0.client,
                            &self.0.data,
                            home,
                            before_text,
                            after.clone(),
                            target,
                            true,
                            expected_config,
                        )?;
                    } else {
                        storage::atomic_write(
                            &self.0.data.join("gateway.json"),
                            after.as_bytes(),
                            Some(&s.revision),
                        )?;
                    }
                    s.revision = storage::digest(after.as_bytes());
                } else {
                    s.revision = next.persist(&self.0.data.join("gateway.json"), &s.revision)?;
                }
                self.replace_store(s, next);
            } else if next.pi_only != s.store.pi_only {
                s.revision = next.persist(&self.0.data.join("gateway.json"), &s.revision)?;
                self.replace_store(s, next);
            }
        }
        // Recovery can complete a store/config transaction interrupted by I/O.
        if was_running && s.recovery_error.is_none() {
            if let Err(e) = recover_transactions(&self.0.data) {
                s.error = Some(e.message.clone());
                return Err(e);
            }
        } else {
            let (store, revision) = match crate::migrations::gateway(&self.0.data) {
                Ok(loaded) => loaded,
                Err(e) => {
                    s.error = Some(e.message.clone());
                    return Err(e);
                }
            };
            self.replace_store(s, store);
            s.revision = revision;
        }
        Ok(())
    }
    async fn persist_success(&self, provider: &Provider) {
        {
            let mut s = self.request_state();
            let Some(canonical) = s
                .store
                .providers
                .iter()
                .find(|p| p.id == provider.id && p.version == provider.version)
            else {
                return;
            };
            if !s.running || !s.store.routes_to(canonical) {
                return;
            }
            // A gateway run for pi alone has no client file to follow the
            // answer, nor is there an address and key to write there of a
            // provider that is not `stored`, nor is any written for a Claude
            // Code left signed in to Anthropic.
            let needs_disk =
                s.store.mode == "auto"
                    && !s.store.pi_only
                    && !s.store.official_login
                    && canonical.stored()
                    && !matches!(
                        self.0.client,
                        ClientId::Agy | ClientId::Grok | ClientId::Dsh | ClientId::Pi
                    )
                    && !s.store.resume.as_ref().is_some_and(|r| {
                        r.pair_hash == s.cached_pair_hash(self.0.client, canonical)
                    });
            if needs_disk
                && s.failed_checkpoints
                    .get(&s.cached_pair_hash(self.0.client, canonical))
                    .is_some_and(|again| Instant::now() < *again)
            {
                // It was refused for this target a moment ago and nothing has
                // changed since.
                return;
            }
            if !needs_disk {
                if s.last_successful.as_deref() != Some(provider.id.as_str()) {
                    s.last_successful = Some(provider.id.clone());
                    drop(s);
                    self.changed();
                }
                return;
            }
        }
        let gateway = self.clone();
        let provider = provider.clone();
        // Recovery writes happen after response delivery, outside async socket
        // polling. Await this bounded per-request job so shutdown keeps its order.
        let _ = tokio::task::spawn_blocking(move || gateway.successful_response(&provider)).await;
    }
    fn successful_response(&self, provider: &Provider) {
        let mut s = self.request_state();
        let Some(canonical) = s
            .store
            .providers
            .iter()
            .find(|p| p.id == provider.id && p.version == provider.version)
            .cloned()
        else {
            return;
        };
        if !s.running || !s.store.routes_to(&canonical) {
            return;
        }
        let mut changed = false;
        if s.store.mode == "auto"
            && !s.store.pi_only
            && !s.store.official_login
            && canonical.stored()
            && !matches!(
                self.0.client,
                ClientId::Agy | ClientId::Grok | ClientId::Dsh | ClientId::Pi
            )
        {
            // Routes may use an auxiliary URL. Client configuration and recovery
            // always restore the canonical primary URL saved by the user.
            let target = takeover::Pair::direct(self.0.client, &canonical);
            let pair_hash = target.fingerprint();
            let update = (|| -> Result<bool> {
                if s.store
                    .resume
                    .as_ref()
                    .is_some_and(|r| r.pair_hash == pair_hash)
                {
                    return Ok(false);
                }
                let home = s
                    .home
                    .as_ref()
                    .ok_or_else(|| AppError::new(code::STATE, "缺少运行目录"))?;
                let mut next = s.store.clone();
                next.resume = Some(model::Resume {
                    home: home.clone(),
                    desired: true,
                    pair_hash: pair_hash.clone(),
                });
                let before = storage::read_optional(&self.0.data.join("gateway.json"))?;
                if storage::revision(before.as_deref()) != s.revision {
                    return Err(AppError::new(code::CONFLICT, "网关存储已被外部修改"));
                }
                let before_text = before
                    .map(String::from_utf8)
                    .transpose()
                    .map_err(|_| AppError::new(code::UTF8, "网关存储必须使用 UTF-8 编码"))?;
                let after = serde_json::to_string_pretty(&next)
                    .map_err(|_| AppError::new(code::STORE, "无法记录最近供应商"))?;
                takeover::commit_store_for(
                    self.0.client,
                    &self.0.data,
                    home,
                    before_text,
                    after.clone(),
                    target,
                    true,
                    None,
                )?;
                s.save_resume_checkpoint(next.resume, storage::digest(after.as_bytes()));
                Ok(true)
            })();
            match update {
                Ok(wrote) => changed |= wrote,
                Err(e) => {
                    s.error = Some(e.message);
                    s.failed_checkpoints
                        .insert(pair_hash, Instant::now() + CHECKPOINT_RETRY);
                    drop(s);
                    self.changed();
                    return;
                }
            }
        }
        if s.last_successful.as_deref() != Some(provider.id.as_str()) {
            s.last_successful = Some(provider.id.clone());
            changed = true;
        }
        drop(s);
        if changed {
            self.changed();
        }
    }
    pub fn quota_events(&self) -> broadcast::Receiver<QuotaView> {
        self.0.quota.subscribe()
    }
    pub async fn query_quota(&self, id: &str, force: bool) -> Result<QuotaView> {
        if let Some(view) = self.account_quota(id) {
            return Ok(view);
        }
        let input = self.query_input(id)?;
        let version = input.version.clone();
        if !force && self.freeze_gate().is_frozen(self.client_id()) {
            return Ok(self
                .0
                .quota
                .cached(id, &version)
                .unwrap_or_else(|| QuotaView::empty(id, &version)));
        }
        let result = self.0.quota.query(input, force).await?;
        let s = self.0.inner.lock();
        if !s
            .store
            .providers
            .iter()
            .any(|p| p.id == id && s.cached_quota_version(p) == version)
        {
            return Err(AppError::new(
                code::STALE,
                "供应商配置已变化，已丢弃旧额度结果",
            ));
        }
        Ok(result)
    }
    fn query_input(&self, id: &str) -> Result<quota::Query> {
        self.query_snapshot(id, true).map(|(query, _)| query)
    }
    /// The kind and version of the provider `id`, where it is an account.
    fn account_kind(&self, id: &str) -> Option<(model::ProviderKind, String)> {
        let s = self.0.inner.lock();
        let p = s.store.providers.iter().find(|p| p.id == id)?;
        p.kind.map(|kind| (kind, p.version.clone()))
    }
    /// What an account provider's quota is asked for: nothing. Its login is
    /// no key a provider's balance is asked with; the account's own limits
    /// are the account list's to show. Nor is anything asked for a provider
    /// whose quota is turned off.
    fn account_quota(&self, id: &str) -> Option<QuotaView> {
        let s = self.0.inner.lock();
        let p = s
            .store
            .providers
            .iter()
            .find(|p| p.id == id && (p.kind.is_some() || p.quota_off))?;
        Some(QuotaView {
            state: "unsupported".into(),
            checked_at: Some(quota::now()),
            ..QuotaView::empty(id, &s.cached_quota_version(p))
        })
    }
    /// An account provider's models: for a ChatGPT login OpenAI's own
    /// catalog, which is what its backend serves, fetched only when asked
    /// to; none for DeepSeek's, which takes tools alone.
    async fn account_models(
        &self,
        id: &str,
        kind: model::ProviderKind,
        version: &str,
        force: bool,
    ) -> Result<catalog::View> {
        let mut view = self.0.catalog.cached(id, version);
        view.version = version.into();
        view.retry_at = None;
        view.stale = false;
        view.error = None;
        match kind {
            model::ProviderKind::ChatgptAccount => {
                let models = match codex_official::models(&self.0.data) {
                    Some(models) => Ok(models),
                    None if force => self
                        .official_catalog()
                        .await
                        .map(|bytes| catalog::codex_models(&bytes).unwrap_or_default().into()),
                    None => return Ok(view),
                };
                match models {
                    Ok(models) => {
                        view.models = models
                            .iter()
                            .filter_map(|m| m["slug"].as_str().map(str::to_owned))
                            .collect();
                        view.checked_at = Some(quota::now());
                    }
                    Err(e) => view.error = Some(e.message),
                }
            }
            model::ProviderKind::DeepseekAccount => view.models = vec![],
        }
        Ok(view)
    }
    /// What the provider `id` is asked with: its quota where `quota`, its
    /// models otherwise. Every request for a quota, shown or probed after a
    /// usage limit, takes its input from here, so one whose quota is turned
    /// off is sent none.
    fn query_snapshot(
        &self,
        id: &str,
        quota: bool,
    ) -> Result<(quota::Query, Option<grok_config::Connection>)> {
        self.follow_keys();
        Ok({
            let s = self.0.inner.lock();
            let p = s
                .store
                .providers
                .iter()
                .find(|p| p.id == id)
                .ok_or_else(|| AppError::new(code::PROVIDER, "供应商不存在"))?;
            // An account has no address and key to ask anything with.
            if p.kind.is_some() {
                return Err(AppError::new(
                    code::PROVIDER,
                    "账号型供应商不按地址和 Key 查询",
                ));
            }
            if p.keyless() {
                return Err(AppError::new(code::ACCOUNT, dsh::official::NO_KEY));
            }
            if quota && p.quota_off {
                return Err(AppError::new(code::QUOTA, "该供应商已关闭额度查询"));
            }
            let connection = (matches!(
                self.client_id(),
                ClientId::Agy | ClientId::Grok | ClientId::Dsh | ClientId::Pi
            ))
            .then(|| {
                s.store
                    .grok_connections
                    .get(id)
                    .cloned()
                    .unwrap_or_else(|| provider_protocol::Connection {
                        protocol: self.0.client.default_protocol(),
                        ..Default::default()
                    })
            });
            let query = quota::Query {
                client_id: self.0.client,
                id: p.id.clone(),
                version: if quota {
                    s.cached_quota_version(p)
                } else {
                    p.version.clone()
                },
                base: p.base_url.clone(),
                token: p.token.clone(),
                quota_access_token: if quota {
                    s.store.quota_access_tokens.get(id).cloned()
                } else {
                    None
                },
                client: {
                    let port = self.listener_view().port;
                    let key = format!("query:{port}");
                    self.0
                        .clients
                        .lock()
                        .entry(key)
                        .or_insert_with(|| {
                            Client::builder(TokioExecutor::new())
                                .pool_idle_timeout(Duration::from_secs(60))
                                .pool_max_idle_per_host(2)
                                .retry_canceled_requests(false)
                                .build(
                                    Connector::new(Duration::from_secs(10), port)
                                        .with_shared_port(self.0.registry.port.clone()),
                                )
                        })
                        .clone()
                },
            };
            (query, connection)
        })
    }
    /// Ids of this client's providers on the same host as the given provider,
    /// or as the address of one that is not saved yet.
    pub fn same_host_providers(&self, id: Option<&str>, base_url: Option<&str>) -> Vec<String> {
        let s = self.0.inner.lock();
        let providers = &s.store.providers;
        let Some(target) = id
            .and_then(|id| providers.iter().find(|p| p.id == id))
            .map(|p| p.base_url.as_str())
            .or(base_url)
            .and_then(host)
        else {
            return Vec::new();
        };
        providers
            .iter()
            .filter(|p| host(&p.base_url).as_ref() == Some(&target))
            .map(|p| p.id.clone())
            .collect()
    }
    /// The host each of this client's providers is on, by the provider's id.
    /// One whose address names no host is left out.
    pub fn provider_hosts(&self) -> BTreeMap<String, String> {
        let s = self.0.inner.lock();
        s.store
            .providers
            .iter()
            .filter_map(|p| Some((p.id.clone(), host(&p.base_url)?)))
            .collect()
    }
    pub async fn list_models(&self, id: &str, force: bool) -> Result<catalog::View> {
        let (version, mut result) = match self.account_kind(id) {
            Some((kind, version)) => {
                let result = self.account_models(id, kind, &version, force).await?;
                (version, result)
            }
            None => {
                let (input, connection) = self.query_snapshot(id, false)?;
                let version = input.version.clone();
                let result = self
                    .0
                    .catalog
                    .query_with_connection(input, force, connection.as_ref())
                    .await?;
                (version, result)
            }
        };
        let s = self.0.inner.lock();
        if !s
            .store
            .providers
            .iter()
            .any(|p| p.id == id && p.version == version)
        {
            self.0.catalog.discard_version(id, &version);
            return Err(AppError::new(
                code::STALE,
                "供应商配置已变化，已丢弃旧模型列表",
            ));
        }
        if force {
            self.0.catalog.commit(&result)?;
            if self.publishes_models(&s) {
                self.schedule_catalog_sync();
            }
        }
        if let Some(usage) = self.0.usage.lock().as_ref() {
            if let Ok(prices) = usage.prices() {
                let (choices, _) = self.0.model_list.snapshot();
                result.metadata = result
                    .models
                    .iter()
                    .filter_map(|id| {
                        prices
                            .models_dev
                            .metadata_from(id, choices.source(id))
                            .map(|m| (id.clone(), m))
                    })
                    .collect();
            }
        }
        drop(s);
        if force {
            self.pi_link_models_changed();
        }
        Ok(result)
    }
    pub(crate) fn schedule_catalog_sync_if_enabled(&self) {
        let publishes = self.publishes_models(&self.0.inner.lock());
        if publishes {
            self.schedule_catalog_sync();
        }
    }
    /// Whether the client's own picker lists the gateway's models: where the
    /// user turned that on, and for pi whenever its gateway runs.
    fn publishes_models(&self, s: &Inner) -> bool {
        s.store.model_catalog || (self.0.client == ClientId::Pi && s.running)
    }
    /// Publishes the queue's models to the client's own picker, or withdraws
    /// them. Never part of a start, stop or edit: a failure is only reported.
    fn schedule_catalog_sync(&self) {
        if !matches!(
            self.0.client,
            ClientId::Codex | ClientId::Grok | ClientId::Pi
        ) || self.0.catalog_pending.swap(true, Ordering::AcqRel)
        {
            return;
        }
        let gateway = self.clone();
        tokio::spawn(async move {
            let result = gateway.sync_catalog().await;
            let written = result.as_ref().is_ok_and(|written| *written);
            let error = result.err().map(|e| e.message);
            let reported = std::mem::replace(&mut *gateway.0.catalog_error.lock(), error.clone());
            if written || reported != error {
                gateway.0.registry.changed();
            }
        });
    }
    fn official_source(&self) -> String {
        #[cfg(test)]
        if let Some(source) = self.0.official_source.lock().clone() {
            return source;
        }
        codex_official::SOURCE.into()
    }
    /// Keeps OpenAI's catalog a day fresh while it is what Codex's picker
    /// lists, or downloads it at once when asked by hand. Reports whether the
    /// content changed.
    pub(crate) async fn refresh_official_catalog(&self, force: bool) -> Result<bool> {
        let chosen = {
            let s = self.0.inner.lock();
            s.store.model_catalog && s.store.model_catalog_official
        };
        if self.0.client != ClientId::Codex || !chosen {
            return if force {
                Err(AppError::new(code::CLIENT, "尚未选用官方模型列表"))
            } else {
                Ok(false)
            };
        }
        let _refresh = self.0.official_refresh.lock().await;
        // A failed download keeps the catalog fetched before; the next round retries.
        let result = codex_official::refresh(&self.0.data, &self.official_source(), force).await;
        self.official_observed(Some(&result));
        if let Ok(true) = result {
            self.schedule_catalog_sync();
        }
        result
    }
    /// Notes what OpenAI's catalog holds now and, after a download, how it went.
    fn official_observed(&self, download: Option<&Result<bool>>) {
        let status = codex_official::status(&self.0.data);
        let mut held = self.0.official.lock();
        let error = match download {
            Some(result) => result.as_ref().err().map(|e| e.message.clone()),
            None => held.1.clone(),
        };
        if *held != (status.clone(), error.clone()) {
            *held = (status, error);
            drop(held);
            self.0.registry.changed();
        }
    }
    /// OpenAI's catalog as last downloaded, fetched now when there is none yet.
    async fn official_catalog(&self) -> Result<Vec<u8>> {
        if let Some(catalog) = codex_official::cached(&self.0.data) {
            if self.0.official.lock().0.is_none() {
                self.official_observed(None);
            }
            return Ok(catalog);
        }
        let _refresh = self.0.official_refresh.lock().await;
        if let Some(catalog) = codex_official::cached(&self.0.data) {
            if self.0.official.lock().0.is_none() {
                self.official_observed(None);
            }
            return Ok(catalog);
        }
        let result = codex_official::refresh(&self.0.data, &self.official_source(), false).await;
        self.official_observed(Some(&result));
        result?;
        codex_official::cached(&self.0.data)
            .ok_or_else(|| AppError::new(code::MODELS, "官方模型列表不可用"))
    }
    /// Returns whether a client file was rewritten.
    async fn sync_catalog(&self) -> Result<bool> {
        let _guard = self.0.catalog_sync.lock().await;
        // A change from here on needs another pass.
        self.0.catalog_pending.store(false, Ordering::Release);
        // A gateway run for pi alone publishes nothing to the client's picker.
        let state = || {
            let s = self.0.inner.lock();
            (
                s.store.model_catalog,
                s.store.model_catalog_official,
                s.taken_over(),
                s.home.clone(),
            )
        };
        let (enabled, official, running, home) = state();
        let Some(home) = home else {
            return Ok(false);
        };
        let live = enabled && running;
        // A state that moved on while this one was prepared has its own sync queued.
        let current = |s: &Inner| {
            (
                s.store.model_catalog,
                s.store.model_catalog_official,
                s.taken_over(),
                s.home.as_deref(),
            ) == (enabled, official, running, Some(&*home))
        };
        match self.0.client {
            ClientId::Codex => {
                // Without OpenAI's catalog the queue's models stand in, and the reason is reported.
                let mut unavailable = None;
                let catalog = if !live {
                    None
                } else if let Some(catalog) = match official {
                    true => self
                        .official_catalog()
                        .await
                        .map_err(|e| unavailable = Some(e))
                        .ok(),
                    false => None,
                } {
                    Some(catalog)
                } else {
                    let previous = codex_catalog::previous(&home);
                    catalog::codex_file(self, previous.as_deref()).await
                };
                let s = self.0.inner.lock();
                if !current(&s) {
                    return Ok(false);
                }
                let written = match catalog {
                    Some(catalog) => codex_catalog::apply(&home, &catalog),
                    None => codex_catalog::clear(&home, !enabled),
                }?;
                match unavailable {
                    Some(e) => Err(AppError::new(
                        &e.code,
                        &format!("{}，已改用队列模型", e.message),
                    )),
                    None => Ok(written),
                }
            }
            ClientId::Grok => {
                let path = self.0.client.config(&home);
                let models = if !enabled {
                    Some(vec![])
                } else if running {
                    let protocol = grok_config::api_profile(&grok_config::read(&home)?.1)?
                        .connection
                        .protocol;
                    let usage = self.0.usage.lock().clone();
                    let prices = usage.as_ref().and_then(|u| u.prices().ok());
                    let (choices, _) = self.0.model_list.snapshot();
                    Some(
                        self.union_models(Some(protocol), Store::queue)
                            .into_iter()
                            .map(|model| {
                                let meta = prices.as_ref().and_then(|p| {
                                    p.models_dev
                                        .metadata_from(&model.id, model.source.as_deref())
                                });
                                let meta = choices.describe(&model.id, meta);
                                grok_config::CatalogModel {
                                    name: meta.as_ref().and_then(|m| m.name.clone()),
                                    context: meta.as_ref().and_then(|m| m.context),
                                    id: model.id,
                                }
                            })
                            .collect(),
                    )
                } else {
                    None
                };
                let s = self.0.inner.lock();
                if !current(&s) {
                    return Ok(false);
                }
                grok_config::sync_catalog(&path, models.as_deref())
            }
            ClientId::Pi => self.sync_pi(),
            _ => Ok(false),
        }
    }
    pub(crate) fn model_union(&self, protocol: Option<grok_config::Protocol>) -> Vec<String> {
        if self.client_id() == ClientId::Dsh {
            return dsh::models::for_store(&self.0.inner.lock().store)
                .iter()
                .filter_map(|m| m["id"].as_str().map(str::to_owned))
                .collect();
        }

        self.union_models(protocol, Store::queue)
            .into_iter()
            .map(|m| m.id)
            .collect()
    }

    fn sync_single_protection(&self, state: &Inner) {
        let mut queue = state.store.providers.iter().filter(|p| p.ordinary());
        let first = queue.next();
        let single = if self.0.client == ClientId::Codex
            && state.store.mode == "auto"
            && queue.next().is_none()
        {
            first.map(|p| format!("provider:{}:", p.id))
        } else {
            None
        };
        for (key, circuit) in &state.circuits {
            circuit.set_single_provider_protection(
                single
                    .as_ref()
                    .filter(|prefix| key.starts_with(prefix.as_str()))
                    .map(|_| Duration::from_secs(state.store.settings.capacity_retry_seconds)),
            );
        }
        for (key, models) in &state.model_circuits {
            let protection = single
                .as_ref()
                .filter(|prefix| key.starts_with(prefix.as_str()))
                .map(|_| Duration::from_secs(state.store.settings.capacity_retry_seconds));
            for circuit in models.circuits() {
                circuit.set_single_provider_protection(protection);
            }
        }
    }
    fn request_state(&self) -> parking_lot::MutexGuard<'_, Inner> {
        self.0.inner.lock()
    }
    /// Copies the providers' current endless settings into `routes`. A
    /// request keeps the address, token and version it started with.
    fn refresh_endless(&self, routes: &mut HashMap<String, Route>) {
        let s = self.0.inner.lock();
        for p in &s.store.providers {
            if let Some(route) = routes.get_mut(&p.id) {
                route.provider.endless_mode = p.endless_mode;
                route.provider.upstream_retry_seconds = p.upstream_retry_seconds;
                route.provider.normal_retry_seconds = p.normal_retry_seconds;
                route.provider.risk_codes.clone_from(&p.risk_codes);
                route.provider.retry_intensity = p.retry_intensity;
                route.provider.limit_retry_seconds = p.limit_retry_seconds;
                route.provider.limit_rest_seconds = p.limit_rest_seconds;
            }
        }
    }
    /// What the providers were seen not to serve.
    pub(super) fn abilities(&self) -> &ability::Learned {
        self.0.admission.learned()
    }
    /// Whether `route`'s provider may have a request that needs `needs`:
    /// the one rule of `ability`, as of now.
    /// An account provider without a login to send has none.
    fn admits(&self, route: &Route, needs: ability::Needs) -> bool {
        route.login().is_none_or(|login| login.is_ok())
            && (needs.is_empty()
                || self
                    .abilities()
                    .admits(&route.provider, needs, std::time::SystemTime::now()))
    }
    /// Whether ordinary requests may go to the provider `id` as the mode
    /// stands (`Store::routes_to`).
    pub(super) fn is_mode_eligible(&self, id: &str) -> bool {
        let s = self.0.inner.lock();
        s.store
            .providers
            .iter()
            .any(|p| p.id == id && s.store.routes_to(p))
    }
    /// Whether the provider `id` is sent anything as the mode stands, a
    /// request it takes over included (`Store::serves`).
    pub(super) fn serves(&self, id: &str) -> bool {
        let s = self.0.inner.lock();
        s.store
            .providers
            .iter()
            .any(|p| p.id == id && s.store.serves(p))
    }
    /// The providers a request may be handed to as the mode stands, in the
    /// order they are asked (`Store::takers`).
    fn taker_ids(&self) -> Vec<String> {
        let s = self.0.inner.lock();
        s.store.takers().into_iter().map(|p| p.id.clone()).collect()
    }
    fn routing_ids(&self, pinned: Option<&str>) -> Vec<String> {
        let s = self.0.inner.lock();
        s.store
            .providers
            .iter()
            .filter(|p| s.store.routes_to(p) && pinned.is_none_or(|id| p.id == id))
            .map(|p| p.id.clone())
            .collect()
    }
    fn remember_business_identity(&self, identity: testing::BusinessIdentity) {
        let raw = identity.user_agent.as_slice();
        if raw.is_empty() || raw.len() > 8192 {
            return;
        }
        {
            let mut s = self.request_state();
            let codex = identity
                .codex
                .as_ref()
                .filter(|id| id.matches_home(s.home.as_deref()));
            if s.effective_user_agent() == Some(raw) {
                let known = s.effective_codex_identity();
                if codex.is_none_or(|id| known == Some(id)) {
                    return;
                }
                // With nothing waiting to be saved, the identity known is the
                // saved one, and another conversation of the same program is
                // kept beside it without a write: see where it is saved.
                if s.pending_business_identity.is_none()
                    && known.is_some_and(|known| codex.is_some_and(|id| id.same_client(known)))
                {
                    *s.business_identity_mut().1 = codex.cloned();
                    return;
                }
            }
            s.pending_business_identity = Some(identity);
        }
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            let gateway = self.clone();
            handle.spawn_blocking(move || gateway.flush_business_identity());
        } else {
            self.flush_business_identity();
        }
    }
    fn flush_business_identity(&self) {
        let mut s = self.request_state();
        let Some(identity) = s.pending_business_identity.take() else {
            return;
        };
        self.persist_business_identity_locked(&mut s, identity);
    }
    #[cfg(test)]
    fn persist_business_identity(&self, identity: testing::BusinessIdentity) {
        let mut s = self.request_state();
        s.pending_business_identity = None;
        self.persist_business_identity_locked(&mut s, identity);
    }
    fn persist_business_identity_locked(&self, s: &mut Inner, identity: testing::BusinessIdentity) {
        let raw = identity.user_agent.as_slice();
        if raw.is_empty() || raw.len() > 8192 {
            return;
        }
        let codex = identity
            .codex
            .filter(|identity| identity.matches_home(s.home.as_deref()));
        if s.store.successful_user_agent.as_deref() == Some(raw) {
            let known = s.store.successful_codex_identity.as_ref();
            if codex.as_ref().is_none_or(|id| known == Some(id)) {
                return;
            }
            // The file is written for another program or directory, not for
            // another conversation of the same one. Its session and thread
            // are kept for the tests of this run and reach the file with
            // whatever is saved next: a restart before that tests as the
            // conversation saved last, which is one request's whole identity.
            if known.is_some_and(|known| codex.as_ref().is_some_and(|id| id.same_client(known))) {
                *s.business_identity_mut().1 = codex;
                return;
            }
        }
        let mut next = s.store.clone();
        next.successful_user_agent = Some(raw.to_vec());
        if let Some(codex) = codex {
            next.successful_codex_identity = Some(codex);
        }
        match next.persist(&self.0.data.join("gateway.json"), &s.revision) {
            Ok(revision) => {
                let (user_agent, codex) = s.business_identity_mut();
                *user_agent = next.successful_user_agent;
                *codex = next.successful_codex_identity;
                s.revision = revision;
            }
            Err(e) => {
                s.error = Some(format!("最近成功请求的客户端身份保存失败：{}", e.message));
            }
        }
    }
    fn all_routes_arc(&self) -> Arc<HashMap<String, Route>> {
        self.follow_keys();
        let mut s = self.request_state();
        let port = self.0.registry.listener.request_port();
        if let Some((cached_port, cached)) = &s.routes_cache {
            if *cached_port == port {
                return cached.clone();
            }
        }
        let connect_seconds = s.store.settings.connect_seconds;
        let selected = s.store.providers.clone();
        for provider in &selected {
            let key = pkey(provider);
            s.circuits.entry(key.clone()).or_default();
            s.model_circuits.entry(key).or_default();
        }
        self.sync_single_protection(&s);
        let mut clients = self.0.clients.lock();
        let client_key = format!("route:{connect_seconds}:{port}");
        let shared_client = (!selected.is_empty()).then(|| {
            clients
                .entry(client_key)
                .or_insert_with(|| {
                    Client::builder(TokioExecutor::new())
                        .pool_idle_timeout(Duration::from_secs(60))
                        .pool_max_idle_per_host(8)
                        .retry_canceled_requests(false)
                        .build(
                            Connector::new(Duration::from_secs(connect_seconds), port)
                                .with_shared_port(self.0.registry.port.clone()),
                        )
                })
                .clone()
        });
        drop(clients);
        let mut out = HashMap::with_capacity(selected.len());
        for mut provider in selected {
            let id = provider.id.clone();
            let dsh_models = (self.0.client == ClientId::Dsh)
                .then(|| Arc::new(s.store.dsh_models.get(&id).cloned().unwrap_or_default()));
            if let Some(mapping) = &dsh_models {
                provider.allowed_models = Some(mapping.allowed());
            }
            let circuit_key = pkey(&provider);
            let provider_circuit = s.circuits[&circuit_key].clone();
            let model_circuits = s.model_circuits[&circuit_key].clone();
            let client = shared_client.clone().expect("shared gateway client");
            let model_map = Arc::new(s.store.model_maps.get(&id).cloned().unwrap_or_default());
            let delegate = s.store.delegates.get(&id).cloned().unwrap_or_default();
            let grok = matches!(
                self.0.client,
                ClientId::Agy | ClientId::Grok | ClientId::Dsh | ClientId::Pi
            )
            .then(|| {
                Arc::new(
                    s.store
                        .grok_connections
                        .get(&id)
                        .cloned()
                        .unwrap_or_else(|| provider_protocol::Connection {
                            protocol: self.0.client.default_protocol(),
                            ..Default::default()
                        }),
                )
            });
            let account =
                account::Source::of(&provider, &self.0.data, s.home.as_deref(), &self.0.accounts);
            out.insert(
                id,
                Route {
                    dsh_models,
                    model_map,
                    delegate,
                    grok,
                    account,
                    client_id: self.0.client,
                    provider,
                    client,
                    provider_circuit,
                    model_circuits,
                },
            );
        }
        let shared = Arc::new(out);
        s.routes_cache = Some((port, shared.clone()));
        shared
    }
    fn routes_snapshot(&self, only: Option<&[String]>) -> HashMap<String, Route> {
        let all = self.all_routes_arc();
        match only {
            None => (*all).clone(),
            Some(ids) => {
                let mut out = HashMap::with_capacity(ids.len());
                for id in ids {
                    if let Some(route) = all.get(id) {
                        out.insert(id.clone(), route.clone());
                    }
                }
                out
            }
        }
    }
    fn route(&self, id: &str) -> Option<Route> {
        self.all_routes_arc().get(id).cloned()
    }
    pub(super) fn remembered_affinity(
        &self,
        id: &str,
    ) -> Option<(String, Option<String>, Instant)> {
        if id.is_empty() || id.len() > 1024 {
            return None;
        }
        let key = storage::digest_bytes(id.as_bytes());
        self.request_state()
            .affinity
            .get(&key)
            .filter(|(_, _, at)| at.elapsed() < Duration::from_secs(3600))
            .cloned()
    }
    fn remember_model(&self, id: &str, provider: &str, model: Option<&str>) {
        if id.is_empty() || id.len() > 1024 {
            return;
        }
        let key = storage::digest_bytes(id.as_bytes());
        let mut s = self.request_state();
        let now = Instant::now();
        if s.affinity.len() >= 4096
            || s.affinity_last_trim
                .is_none_or(|t| now.saturating_duration_since(t) >= Duration::from_secs(60))
        {
            s.affinity.retain(|_, (_, _, at)| {
                now.saturating_duration_since(*at) < Duration::from_secs(3600)
            });
            s.affinity_last_trim = Some(now);
        }
        if !s.affinity.contains_key(&key) && s.affinity.len() >= 4096 {
            if let Some(old) = s
                .affinity
                .iter()
                .min_by_key(|(_, (_, _, at))| *at)
                .map(|(k, _)| *k)
            {
                s.affinity.remove(&old);
            }
        }
        s.affinity
            .insert(key, (provider.into(), model.map(str::to_owned), now));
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
