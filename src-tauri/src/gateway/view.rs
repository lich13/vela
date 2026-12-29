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
                    return hit.current.clone();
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
            return current;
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
            return watched.current;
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
        current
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
