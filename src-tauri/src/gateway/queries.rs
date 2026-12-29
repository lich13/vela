//! What the providers are asked besides the client's requests: their quota
//! and their models.
use super::*;

impl Gateway {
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
    pub(super) fn query_input(&self, id: &str) -> Result<quota::Query> {
        self.query_snapshot(id, true).map(|(query, _)| query)
    }
    /// The kind and version of the provider `id`, where it is an account.
    pub(super) fn account_kind(&self, id: &str) -> Option<(model::ProviderKind, String)> {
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
    pub(super) fn query_snapshot(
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
}
/// The host an address names, in lower case. Providers are on one host where
/// it is the same, whatever the scheme, port and path beside it, and on
/// another where it differs at all, by a subdomain as much as by a domain.
/// None where the address names no host.
pub(super) fn host(address: &str) -> Option<String> {
    url::Url::parse(address)
        .ok()
        .and_then(|u| u.host_str().map(str::to_ascii_lowercase))
}
