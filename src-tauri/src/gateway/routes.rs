//! The providers as a request is sent to them: which may have it, and with
//! what each is reached.
use super::*;

impl Route {
    /// The protocol this provider speaks: its own where the client keeps one
    /// for each provider, the client's otherwise.
    pub(super) fn protocol(&self) -> provider_protocol::Protocol {
        self.grok
            .as_ref()
            .map_or_else(|| self.client_id.default_protocol(), |c| c.protocol)
    }
    /// Whether this provider speaks Gemini's protocol, whose requests say in
    /// their address what the others say in the body.
    pub(super) fn gemini(&self) -> bool {
        self.protocol() == provider_protocol::Protocol::GeminiNative
    }
    /// Whether this provider is Claude on Vertex AI.
    pub(super) fn vertex(&self) -> bool {
        vertex::anthropic_provider(self.client_id, self.protocol(), &self.provider.base_url)
    }
    pub(super) fn accepts_protocol(&self, path: &str) -> bool {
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
    pub(super) fn target(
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
    pub(super) fn model_circuit(&self, requirement: &routing::Requirement) -> Option<Circuit> {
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
    pub(super) fn login(&self) -> Option<std::result::Result<account::Login, &'static str>> {
        if self.provider.keyless() {
            return Some(Err(dsh::official::NO_KEY));
        }
        self.account.as_ref().map(account::Source::login)
    }
    /// Whether what is sent here is paid for by a subscription: a ChatGPT
    /// login's. DeepSeek's account pays by the call.
    pub(super) fn subscription(&self) -> bool {
        self.account
            .as_ref()
            .is_some_and(|a| a.kind() == model::ProviderKind::ChatgptAccount)
    }
    pub(super) fn endless(&self) -> bool {
        self.provider.endless_mode
    }
    /// The statuses this provider's endless mode treats as risk control.
    pub(super) fn risk_codes(&self) -> &[u16] {
        self.provider
            .risk_codes
            .as_deref()
            .unwrap_or_else(|| self.client_id.default_risk_codes())
    }
    pub(super) fn health_for(&self, requirement: &routing::Requirement) -> Health {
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
impl Gateway {
    /// What the providers were seen not to serve.
    pub(super) fn abilities(&self) -> &ability::Learned {
        self.0.admission.learned()
    }
    /// Whether `route`'s provider may have a request that needs `needs`:
    /// the one rule of `ability`, as of now.
    /// An account provider without a login to send has none.
    pub(super) fn admits(&self, route: &Route, needs: ability::Needs) -> bool {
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
    pub(super) fn taker_ids(&self) -> Vec<String> {
        let s = self.0.inner.lock();
        s.store.takers().into_iter().map(|p| p.id.clone()).collect()
    }
    pub(super) fn routing_ids(&self, pinned: Option<&str>) -> Vec<String> {
        let s = self.0.inner.lock();
        s.store
            .providers
            .iter()
            .filter(|p| s.store.routes_to(p) && pinned.is_none_or(|id| p.id == id))
            .map(|p| p.id.clone())
            .collect()
    }
    /// Copies the providers' current endless settings into `routes`. A
    /// request keeps the address, token and version it started with.
    pub(super) fn refresh_endless(&self, routes: &mut HashMap<String, Route>) {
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
    pub(super) fn routes_snapshot(&self, only: Option<&[String]>) -> HashMap<String, Route> {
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
    pub(super) fn route(&self, id: &str) -> Option<Route> {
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
    pub(super) fn remember_model(&self, id: &str, provider: &str, model: Option<&str>) {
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
