//! What the pages are shown of a gateway.
use super::*;

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct ProviderView {
    pub protocol: Option<grok_config::Protocol>,
    /// How a Messages provider is sent its key; only pi's and Grok's keep
    /// one, and none is the protocol's way.
    pub messages_auth: Option<provider_protocol::MessagesAuth>,
    pub id: String,
    pub name: String,
    pub(super) base_url: String,
    pub(super) extra_base_urls: Vec<String>,
    pub(super) endpoint_measurements: Vec<endpoints::Measurement>,
    pub(super) preferred_base_url: String,
    pub(crate) queued: bool,
    pub(crate) health: Health,
    pub(crate) model_health: Vec<model_health::ModelHealth>,
    pub(crate) quota_version: String,
    pub(super) has_quota_access_token: bool,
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
type CachedConfigPair = Result<(String, takeover::Pair)>;
/// What the file that names a client's address and token tells.
pub(super) struct ConnectionFile {
    pub(super) connection: CachedConfigPair,
    /// It names no address of anyone's: the client talks to its own vendor.
    official: bool,
    warning: Option<String>,
}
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
pub(super) struct ViewConfigCache {
    claude: crate::auth_cache::Cache<(CachedConfigPair, Option<String>)>,
    /// The pair, and whether Codex has no `custom` connection yet.
    pub(super) codex_bearer: crate::auth_cache::Cache<(CachedConfigPair, bool)>,
    pub(super) codex_api_toml: (String, crate::auth_cache::Cache<codex_api::CachedToml>),
    pub(super) codex_api_auth: crate::auth_cache::Cache<codex_api::CachedAuth>,
    pub(super) grok: crate::auth_cache::Cache<(Option<Vec<u8>>, CachedConfigPair)>,
    grok_status: Option<GrokStatusCache>,
    dsh_status: Option<DshStatusCache>,
    /// pi's nodes of the gateway's, whether `models.json` holds a block
    /// comment, and its revision.
    pub(super) pi_models: crate::auth_cache::Cache<pi::files::ModelsFound>,
    /// The logins of pi's `auth.json` named as one of the gateway's nodes.
    pub(super) pi_auth: crate::auth_cache::Cache<std::collections::BTreeSet<String>>,
    /// pi's `defaultProvider` and `defaultModel`, and whether pi-web-access
    /// is among its packages.
    pub(super) pi_settings: crate::auth_cache::Cache<pi::files::SettingsFound>,
    /// pi-web-access's `web-search.json`, and its revision.
    pub(super) pi_web: crate::auth_cache::Cache<Result<(Option<serde_json::Value>, String)>>,
    /// The variables each shell startup file exports, of those
    /// pi-web-access reads.
    pub(super) pi_shell:
        BTreeMap<PathBuf, crate::auth_cache::Cache<std::collections::BTreeSet<String>>>,
}
impl Gateway {
    /// The revision a view carries, without the view.
    pub fn revision(&self) -> String {
        self.view_revision(&self.request_state())
    }
    pub(super) fn view_revision(&self, s: &Inner) -> String {
        self.view_revision_with_listener(s, &self.listener_view().revision)
    }
    pub(super) fn view_revision_with_listener(&self, s: &Inner, listener_revision: &str) -> String {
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
    /// Whether a request is receiving its response, without the view that
    /// shows how much of it.
    pub fn receiving_response(&self) -> bool {
        self.0
            .pending_requests
            .view()
            .iter()
            .any(|request| request.received_bytes.is_some())
    }
    /// Whether a circuit counts down to when it may recover. One that only a
    /// reset opens has no end to count down to.
    pub fn has_health_wait(&self) -> bool {
        let state = self.0.inner.lock();
        let counts = |c: &Circuit| c.health().retry_seconds().is_some_and(|left| left > 0);
        state.circuits.values().any(counts)
            || state
                .model_circuits
                .values()
                .any(|models| models.circuits().iter().any(counts))
    }
    pub fn try_view(&self) -> Result<View> {
        self.try_view_read(Self::read_view_config)
    }
    /// Reads the view and has `tell` pass it on, one at a time: whoever tells
    /// it next reads it after that, and an older view never follows a newer.
    pub fn tell_view(&self, tell: impl FnOnce(Result<View>)) {
        let _telling = self.0.telling.lock();
        tell(self.try_view());
    }
    pub(super) fn try_view_read(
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
    /// The view as the gateway's own state has it, with what the client's
    /// files are read for once that state is let go.
    fn view_snapshot(&self) -> (View, Option<PathBuf>, Store) {
        self.follow_keys();
        let listener = self.0.registry.listener.view();
        let s = self.request_state();
        let admission::ViewData {
            active,
            waiting: waiting_requests,
            rpm,
            capacity: capacity_retries,
            websocket: websocket_retries,
            transient: transient_retries,
        } = self.0.admission.view_data(&s.store.providers);
        let official = self.0.official.lock().clone();
        let store = &s.store;
        let mut view = View {
            revision: self.view_revision_with_listener(&s, &listener.revision),
            client_id: self.0.client,
            running: s.taken_over(),
            pi_only: s.pi_only(),
            address: self.shown_address(store, listener.port),
            mode: store.mode.clone(),
            selected: store.selected.clone(),
            last_successful: s.last_successful.clone(),
            connection_mode: match &store.connection {
                codex_api::Connection::Bearer => "bearer",
                _ => "apiKey",
            }
            .into(),
            settings: Settings {
                port: listener.port,
                ..store.settings.clone()
            },
            listener,
            providers: self.provider_views(&s, &active, &rpm),
            entry_keys: store.entry_keys.iter().map(EntryKeyView::from).collect(),
            active_connections: self.0.active.load(Ordering::Relaxed),
            waiting_requests,
            pending_requests: self.0.pending_requests.view(),
            capacity_retries,
            websocket_retries,
            transient_retries,
            handoff_waiting: if self.0.client.hands_over_compacted() && store.mode == "auto" {
                let queue: Vec<_> = store.queue().into_iter().cloned().collect();
                self.0.compaction.waiting_policy(&queue, &self.0.admission)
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
            grok_managed: store.grok_api_model.is_some(),
            dsh_profile: store.dsh.as_ref().map(|d| d.options.clone()),
            dsh_web_tools: dsh::web::view(store.dsh.as_ref()),
            agy_shell: self.agy_shell(s.taken_over()),
            pi: self.pi_info(),
            official_login: (self.0.client == ClientId::Claude).then_some(store.official_login),
            model_catalog: store.model_catalog,
            model_catalog_official: store.model_catalog_official,
            model_catalog_official_status: official.0,
            model_catalog_official_error: official.1,
            model_catalog_error: self.0.catalog_error.lock().clone(),
            // Told by files, read with the state unlocked.
            accounts: None,
            current: current::Current::unknown("尚未找到客户端配置"),
            config_revision: None,
            config_provider: None,
            config_error: None,
            config_warning: None,
            dsh_routes: None,
        };
        // Selection readers need only connection identity and provider matching data.
        let mut config = Store::view_skeleton(
            store.connection.clone(),
            store.providers.clone(),
            store.local_token.clone(),
            store.settings.clone(),
        );
        // pi's part of the view is read against what its gateway wrote.
        config.pi = store.pi.clone();
        config.pi_links = store.pi_links.clone();
        config.pi_web = store.pi_web.clone();
        let home = s.home.clone();
        drop(s);
        // For the home and the providers this view was made of.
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
    /// The address the client is reached at: a DSH whose profile speaks
    /// Messages is given the bare host, as Claude Code is.
    fn shown_address(&self, store: &Store, port: u16) -> String {
        let profile = store
            .dsh
            .as_ref()
            .filter(|_| self.0.client == ClientId::Dsh);
        if profile.is_some_and(|d| d.options.protocol == grok_config::Protocol::Messages) {
            format!("http://127.0.0.1:{port}")
        } else {
            self.0.client.address(port)
        }
    }
    /// The rows of the providers of `s`, in its order, with how many requests
    /// each has in flight (`active`) and how each stands by its RPM (`rpm`).
    fn provider_views(
        &self,
        s: &Inner,
        active: &HashMap<String, usize>,
        rpm: &[(usize, u64, bool)],
    ) -> Vec<ProviderView> {
        let store = &s.store;
        let versions: Vec<(String, String)> = store
            .providers
            .iter()
            .map(|p| (p.id.clone(), s.cached_quota_version(p)))
            .collect();
        let quotas = self.0.quota.view_batch(&versions);
        let addresses: Vec<(&Provider, Vec<String>)> = store
            .providers
            .iter()
            .map(|p| (p, Self::endpoint_urls(store, p)))
            .collect();
        let endpoints = self.0.endpoints.view_batch(&addresses);
        let now = std::time::SystemTime::now();
        let mut rows = Vec::with_capacity(store.providers.len());
        let told = versions.into_iter().zip(quotas).zip(endpoints).zip(rpm);
        for (p, (((version, quota), endpoint), rpm)) in store.providers.iter().zip(told) {
            let (_, quota_version) = version;
            let (quota, quota_checking, quota_check) = quota;
            let (endpoint_measurements, preferred_base_url) = endpoint;
            let (rpm_used, rpm_retry_in, rpm_limited) = *rpm;
            let key = pkey(p);
            let circuit = s.circuits.get(&key).cloned().unwrap_or_default();
            let models = s.model_circuits.get(&key);
            let connection = store.connection(self.0.client, &p.id);
            let delegate = store.delegates.get(&p.id).cloned().unwrap_or_default();
            rows.push(ProviderView {
                id: p.id.clone(),
                name: p.name.clone(),
                kind: p.kind,
                key_from: p.key_from,
                // Told by files, read with the state unlocked.
                account: None,
                protocol: connection.as_ref().map(|c| c.protocol),
                messages_auth: connection
                    .filter(|_| matches!(self.0.client, ClientId::Grok | ClientId::Pi))
                    .and_then(|c| c.messages_auth),
                base_url: p.base_url.clone(),
                direct_base_url: p
                    .kind
                    .is_none()
                    .then(|| self.0.client.direct_base(&p.base_url))
                    .filter(|direct| *direct != p.base_url),
                extra_base_urls: store
                    .provider_endpoints
                    .get(&p.id)
                    .cloned()
                    .unwrap_or_default(),
                endpoint_measurements,
                preferred_base_url,
                queued: p.queued,
                special_only: p.special_only,
                health: circuit.health(),
                model_health: models.map(|m| m.states()).unwrap_or_default(),
                has_quota_access_token: store.quota_access_tokens.contains_key(&p.id),
                quota_off: p.quota_off,
                quota_version,
                quota,
                quota_checking,
                quota_check,
                max_concurrency: p.max_concurrency,
                active_requests: active.get(&p.id).copied().unwrap_or(0),
                max_rpm: p.max_rpm,
                rpm_used,
                rpm_retry_in,
                rpm_limited,
                rpm_wait_reason: rpm_limited.then_some(crate::events::RpmWaitReason::SendWindow),
                allowed_models: p.allowed_models.clone(),
                dsh_models: (self.0.client == ClientId::Dsh)
                    .then(|| store.dsh_models.get(&p.id).cloned().unwrap_or_default()),
                model_map: store.model_maps.get(&p.id).cloned().unwrap_or_default(),
                abilities: ability::view(self.0.admission.learned(), p, now),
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
            });
        }
        rows
    }
    pub(super) fn read_view_config(&self, view: &mut View, home: Option<&Path>, store: &Store) {
        let current = self.read_current(view, home, store);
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
    /// Where the client's own files send it. What else they tell goes into
    /// `view` on the way.
    pub(super) fn read_current(
        &self,
        view: &mut View,
        home: Option<&Path>,
        store: &Store,
    ) -> current::Current {
        let ports = [view.listener.port, store.settings.port];
        match (self.0.client, home) {
            (ClientId::Grok, Some(home)) => return self.read_grok(view, home, store, ports),
            (ClientId::Dsh, Some(home)) => return self.read_dsh(view, home, store, ports),
            _ => {}
        }
        let file = home.and_then(|home| self.read_connection_file(home, store));
        view.config_revision = file
            .as_ref()
            .and_then(|file| file.connection.as_ref().ok())
            .map(|(revision, _)| revision.clone());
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
        let mut current = match (self.0.client, &file) {
            (ClientId::Agy, _) => agy::current(view.running),
            (ClientId::Pi, _) => pi::current(view.running),
            (_, None) => current::Current::unknown("尚未找到客户端配置"),
            // While the gateway runs the client's file names it: where it
            // does not, its values were removed, and that stays an error.
            (_, Some(file)) if file.official && !view.running => {
                current::Current::new(current::Kind::Official)
            }
            (_, Some(file)) => match &file.connection {
                Ok((_, pair)) => current::pair(self.0.client, pair, store, &ports),
                Err(e) => current::Current::unknown(&e.message),
            },
        };
        if self.0.client == ClientId::Claude {
            current.warning = file.and_then(|file| file.warning);
        }
        if self.0.client == ClientId::Pi {
            current.warning = pi_warning;
        }
        current
    }
    /// The file Codex or Claude Code is told its address and token in, read
    /// again only once it has changed.
    pub(super) fn read_connection_file(
        &self,
        home: &Path,
        store: &Store,
    ) -> Option<ConnectionFile> {
        let path = self.0.client.config(home);
        let mut cache = self.0.view_config_cache.lock();
        let cache = &mut *cache;
        let (connection, official, warning) = match (self.0.client, &store.connection) {
            (ClientId::Claude, _) => {
                let read = cache.claude.read_user(&path, |bytes| {
                    (
                        takeover::read_raw(ClientId::Claude, bytes.as_deref()),
                        bytes.as_deref().and_then(claude_config::warning),
                    )
                });
                match read {
                    // Claude Code whose settings name no address, or that has
                    // no settings yet, talks to Anthropic.
                    Ok(entry) => {
                        let (connection, warning) = &*entry;
                        let official = connection
                            .as_ref()
                            .is_ok_and(|(_, pair)| pair.base_url.is_none());
                        (connection.clone(), official, warning.clone())
                    }
                    Err(e) => (Err(e), false, None),
                }
            }
            (ClientId::Codex, codex_api::Connection::ApiKey { provider }) => {
                let connection = codex_api::read_cached(
                    home,
                    provider,
                    &mut cache.codex_api_toml,
                    &mut cache.codex_api_auth,
                );
                (connection, false, None)
            }
            (ClientId::Codex, codex_api::Connection::Bearer) => {
                let read = cache.codex_bearer.read_user(&path, |bytes| {
                    (
                        takeover::read_raw(ClientId::Codex, bytes.as_deref()),
                        takeover::lacks_custom(bytes.as_deref()),
                    )
                });
                match read {
                    // Without a `custom` connection Codex talks to its
                    // built-in provider.
                    Ok(entry) => (entry.0.clone(), entry.1, None),
                    Err(e) => (Err(e), false, None),
                }
            }
            _ => return None,
        };
        Some(ConnectionFile {
            connection,
            official,
            warning,
        })
    }
    /// `read_current` for Grok, whose connection is laid over several files
    /// and variables: read again once any of them has changed.
    fn read_grok(
        &self,
        view: &mut View,
        home: &Path,
        store: &Store,
        ports: [u16; 2],
    ) -> current::Current {
        let resolve = |name: &str| std::env::var(name).ok();
        let mut paths = vec![
            home.join("config.toml"),
            home.join("endpoint.env"),
            home.join("managed_config.toml"),
            home.join("requirements.toml"),
        ];
        if cfg!(all(unix, not(test))) {
            let sys = Path::new("/etc/grok");
            paths.push(sys.join("managed_config.toml"));
            paths.push(sys.join("requirements.toml"));
        }
        let before = Self::collect_path_stamps(&paths);
        if let Some(stamps) = &before {
            let cache = self.0.view_config_cache.lock();
            if let Some(hit) = cache.grok_status.as_ref().filter(|c| {
                c.home == home
                    && c.ports == ports
                    && c.store_key == view.revision
                    && c.stamps == *stamps
                    && c.envs.iter().all(|(name, value)| resolve(name) == *value)
            }) {
                view.config_revision = hit.config_revision.clone();
                return hit.current.clone();
            }
        }
        let asked = std::cell::RefCell::new(Vec::<(String, Option<String>)>::new());
        let tracking = |name: &str| {
            let value = resolve(name);
            let mut asked = asked.borrow_mut();
            if !asked.iter().any(|(known, _)| known == name) {
                asked.push((name.to_owned(), value.clone()));
            }
            value
        };
        let raw =
            self.0
                .view_config_cache
                .lock()
                .grok
                .read_user(&self.0.client.config(home), |bytes| {
                    let parsed = takeover::read_raw(ClientId::Grok, bytes.as_deref());
                    (bytes, parsed)
                });
        view.config_revision = raw
            .as_ref()
            .ok()
            .and_then(|entry| entry.1.as_ref().ok())
            .map(|(revision, _)| revision.clone());
        let effective = raw
            .as_ref()
            .map_err(Clone::clone)
            .and_then(|entry| grok_layers::read_with_config(home, &tracking, &entry.0));
        let current = match effective {
            Ok(effective) => current::grok_effective(&effective, store, &ports, &tracking),
            Err(error) => current::Current::unknown(&error.message),
        };
        if let Some(stamps) = before {
            // Changed while it was read: the next view reads it again.
            if Self::collect_path_stamps(&paths).as_ref() == Some(&stamps) {
                self.0.view_config_cache.lock().grok_status = Some(GrokStatusCache {
                    home: home.to_owned(),
                    ports,
                    store_key: view.revision.clone(),
                    stamps,
                    envs: asked.into_inner(),
                    config_revision: view.config_revision.clone(),
                    current: current.clone(),
                });
            }
        }
        current
    }
    /// `read_current` for DeepSeek Harness, each of whose profiles is read
    /// again once a file or variable it was told by has changed.
    fn read_dsh(
        &self,
        view: &mut View,
        home: &Path,
        store: &Store,
        ports: [u16; 2],
    ) -> current::Current {
        let resolve = |name: &str| std::env::var(name).ok();
        let names = dsh::profile_names(home);
        {
            let cache = self.0.view_config_cache.lock();
            if let Some(hit) = cache.dsh_status.as_ref().filter(|c| {
                c.home == home
                    && c.ports == ports
                    && c.store_key == view.revision
                    && c.profiles == names
                    && c.stamps.iter().all(|(path, saved)| {
                        crate::auth_cache::user_path_state(path) == Some(*saved)
                    })
                    && c.envs.iter().all(|(name, value)| resolve(name) == *value)
            }) {
                view.dsh_routes = Some(hit.states.clone());
                return hit.current.clone();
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
        watched.current
    }
    fn collect_path_stamps(
        paths: &[PathBuf],
    ) -> Option<Vec<(PathBuf, crate::auth_cache::PathState)>> {
        paths
            .iter()
            .map(|path| Some((path.clone(), crate::auth_cache::user_path_state(path)?)))
            .collect()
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
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_older_view_is_not_told_after_a_newer_one() {
        let dir = tempfile::tempdir().unwrap();
        let gateway = Gateway::new(dir.path().join("data")).unwrap();
        let mode = |mode: &str| {
            gateway.request_state().editable_mut().store.mode = mode.to_owned();
        };
        let told = Mutex::new(Vec::new());
        let (gateway, tell) = (&gateway, &|view: Result<View>| {
            told.lock().push(view.unwrap().mode);
        });
        mode("manual");
        std::thread::scope(|scope| {
            let (read, was_read) = std::sync::mpsc::channel();
            let (newer, was_told) = std::sync::mpsc::channel();
            scope.spawn(move || {
                gateway.tell_view(|view| {
                    read.send(()).unwrap();
                    // As long as a newer view could overtake it.
                    let _ = was_told.recv_timeout(Duration::from_millis(100));
                    tell(view);
                });
            });
            was_read.recv().unwrap();
            mode("auto");
            gateway.tell_view(tell);
            let _ = newer.send(());
        });
        assert_eq!(*told.lock(), ["manual", "auto"]);
    }
}
