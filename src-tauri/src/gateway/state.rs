//! What the gateway holds under its lock, and what keeps the rest in step
//! with it.
use super::*;
use std::{ops::Deref, sync::OnceLock};
use tokio::sync::watch;

pub(super) struct EditableState {
    pub(super) store: Store,
    pub(super) running: bool,
    pub(super) recovery_error: Option<AppError>,
    pub(super) home: Option<PathBuf>,
}

impl EditableState {
    /// The gateway runs as the client's own: what it took over of the
    /// client's files is its to keep and give back.
    pub(super) fn taken_over(&self) -> bool {
        self.running && !self.store.pi_only
    }
    /// The gateway runs for pi alone: nothing of the client's is taken
    /// over, and only the keys of pi's links are served.
    pub(super) fn pi_only(&self) -> bool {
        self.running && self.store.pi_only
    }
}

pub(super) struct Inner {
    editable: EditableState,
    editable_digest: OnceLock<String>,
    quota_versions: OnceLock<HashMap<String, String>>,
    pair_hashes: OnceLock<HashMap<(String, String), String>>,
    pub(super) routes_cache: Option<(u16, Arc<HashMap<String, Route>>)>,
    pub(super) revision: String,
    pub(super) shutdown: Option<watch::Sender<bool>>,
    pub(super) error: Option<String>,
    /// What stopped the client coming back as it was left when Vela
    /// started. It is kept apart from `error`, which whatever else fails
    /// writes and whatever else succeeds clears.
    resume_error: Option<String>,
    pub(super) circuits: HashMap<String, Circuit>,
    pub(super) model_circuits: HashMap<String, model_health::Models>,
    pub(super) affinity: HashMap<[u8; 32], (String, Option<String>, Instant)>,
    pub(super) affinity_last_trim: Option<Instant>,
    pub(super) last_successful: Option<String>,
    /// The targets whose recovery checkpoint could not be written, with
    /// when an answer of their provider may try it again. One is not
    /// tried for every answer, but once that time has come, or as soon as
    /// what is edited or another checkpoint has changed.
    pub(super) failed_checkpoints: HashMap<String, Instant>,
    pub(super) pending_business_identity: Option<super::testing::BusinessIdentity>,
}

impl Deref for Inner {
    type Target = EditableState;
    fn deref(&self) -> &Self::Target {
        &self.editable
    }
}

impl Inner {
    pub(super) fn new(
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

    pub(super) fn compute_editable_digest(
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
        storage::digest(&serde_json::to_vec(&editable).expect("serializable gateway configuration"))
    }

    /// What stopped the client coming back as it was left when Vela
    /// started, until its gateway is started or stopped. A gateway that
    /// runs has been started, by whichever of the ways there are to
    /// start one, and has nothing of the kind to say.
    pub(super) fn resume_error(&self) -> Option<&String> {
        self.resume_error
            .as_ref()
            .filter(|_| !self.editable.running)
    }

    /// Keeps what stopped the client coming back, or forgets it, and
    /// returns what was kept until now.
    pub(super) fn set_resume_error(&mut self, notice: Option<String>) -> Option<String> {
        std::mem::replace(&mut self.resume_error, notice)
    }

    pub(super) fn editable_mut(&mut self) -> &mut EditableState {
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
    pub(super) fn cached_quota_version(&self, p: &super::model::Provider) -> String {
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

    pub(super) fn effective_user_agent(&self) -> Option<&[u8]> {
        self.pending_business_identity
            .as_ref()
            .map(|id| id.user_agent.as_slice())
            .or(self.editable.store.successful_user_agent.as_deref())
    }

    pub(super) fn effective_codex_identity(&self) -> Option<&super::testing::CodexIdentity> {
        self.pending_business_identity
            .as_ref()
            .and_then(|id| id.codex.as_ref())
            .filter(|id| id.matches_home(self.editable.home.as_deref()))
            .or(self.editable.store.successful_codex_identity.as_ref())
    }

    /// The fingerprint of `p` as `client`'s own file is given it.
    pub(super) fn cached_pair_hash(&self, client: ClientId, p: &super::model::Provider) -> String {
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

    pub(super) fn invalidate_routes(&mut self) {
        self.routes_cache = None;
    }

    /// What the client sent with its last successful request: its user
    /// agent, and for Codex the whole identity. No route and no digest
    /// is made of either, so that, as with a checkpoint, changing them
    /// discards neither.
    pub(super) fn business_identity_mut(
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
    pub(super) fn save_resume_checkpoint(
        &mut self,
        resume: Option<model::Resume>,
        revision: String,
    ) {
        self.editable.store.resume = resume;
        self.revision = revision;
        self.failed_checkpoints.clear();
    }

    pub(super) fn editable_digest(&self, client: ClientId) -> &str {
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
impl Gateway {
    /// `gateway.json` as it stands, for a transaction to replace: refused
    /// where it is not the one `s` holds any more.
    pub(super) fn stored_text(&self, s: &Inner) -> Result<Option<String>> {
        let raw = storage::read_optional(&self.0.data.join("gateway.json"))?;
        if storage::revision(raw.as_deref()) != s.revision {
            return Err(AppError::new(code::CONFLICT, "网关存储已被外部修改"));
        }
        raw.map(String::from_utf8)
            .transpose()
            .map_err(|_| AppError::new(code::UTF8, "网关存储必须使用 UTF-8 编码"))
    }
    pub(super) fn replace_store(&self, state: &mut Inner, mut store: Store) {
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
    /// Has everything kept beside the providers follow them as `s` holds them
    /// now. What was kept of one under a version it no longer goes by is let
    /// go, and what is still on its way for that version is not taken in.
    pub(super) fn settle_providers(&self, s: &mut Inner) {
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
    pub(super) fn sync_single_protection(&self, state: &Inner) {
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
}
