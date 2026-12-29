//! The queue's models in the client's own picker.
use super::*;

/// What the client's picker is to list, as a sync found the gateway.
#[derive(PartialEq)]
struct Wanted {
    enabled: bool,
    /// Codex's lists OpenAI's own catalog.
    official: bool,
    /// A gateway run for pi alone publishes nothing to the client's picker.
    taken_over: bool,
    home: PathBuf,
}
impl Wanted {
    fn of(s: &Inner) -> Option<Self> {
        Some(Self {
            enabled: s.store.model_catalog,
            official: s.store.model_catalog_official,
            taken_over: s.taken_over(),
            home: s.home.clone()?,
        })
    }
    /// Whether it is so still. A state that moved on while this one was
    /// prepared has a sync of its own queued.
    fn still(&self, s: &Inner) -> bool {
        Self::of(s).as_ref() == Some(self)
    }
}

impl Gateway {
    pub(crate) fn schedule_catalog_sync_if_enabled(&self) {
        let publishes = self.publishes_models(&self.0.inner.lock());
        if publishes {
            self.schedule_catalog_sync();
        }
    }
    /// Whether the client's own picker lists the gateway's models: where the
    /// user turned that on, and for pi whenever its gateway runs.
    pub(super) fn publishes_models(&self, s: &Inner) -> bool {
        s.store.model_catalog || (self.0.client == ClientId::Pi && s.running)
    }
    /// Publishes the queue's models to the client's own picker, or withdraws
    /// them. Never part of a start, stop or edit: a failure is only reported.
    pub(super) fn schedule_catalog_sync(&self) {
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
    pub(super) fn official_source(&self) -> String {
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
    pub(super) async fn official_catalog(&self) -> Result<Vec<u8>> {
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
    pub(super) async fn sync_catalog(&self) -> Result<bool> {
        let _guard = self.0.catalog_sync.lock().await;
        // A change from here on needs another pass.
        self.0.catalog_pending.store(false, Ordering::Release);
        let Some(wanted) = Wanted::of(&self.0.inner.lock()) else {
            return Ok(false);
        };
        match self.0.client {
            ClientId::Codex => self.sync_codex(wanted).await,
            ClientId::Grok => self.sync_grok(wanted),
            ClientId::Pi => self.sync_pi(),
            _ => Ok(false),
        }
    }
    async fn sync_codex(&self, wanted: Wanted) -> Result<bool> {
        // Without OpenAI's catalog the queue's models stand in, and the reason is reported.
        let mut unavailable = None;
        let mut catalog = None;
        if wanted.enabled && wanted.taken_over {
            if wanted.official {
                match self.official_catalog().await {
                    Ok(official) => catalog = Some(official),
                    Err(e) => unavailable = Some(e),
                }
            }
            if catalog.is_none() {
                let previous = codex_catalog::previous(&wanted.home);
                catalog = catalog::codex_file(self, previous.as_deref()).await;
            }
        }
        let s = self.0.inner.lock();
        if !wanted.still(&s) {
            return Ok(false);
        }
        let written = match catalog {
            Some(catalog) => codex_catalog::apply(&wanted.home, &catalog),
            None => codex_catalog::clear(&wanted.home, !wanted.enabled),
        }?;
        match unavailable {
            Some(e) => Err(AppError::new(
                &e.code,
                &format!("{}，已改用队列模型", e.message),
            )),
            None => Ok(written),
        }
    }
    fn sync_grok(&self, wanted: Wanted) -> Result<bool> {
        let models = if !wanted.enabled {
            Some(vec![])
        } else if wanted.taken_over {
            let protocol = grok_config::api_profile(&grok_config::read(&wanted.home)?.1)?
                .connection
                .protocol;
            let usage = self.0.usage.lock().clone();
            let prices = usage.as_ref().and_then(|u| u.prices().ok());
            let (choices, _) = self.0.model_list.snapshot();
            let describe = |model: model_list::Model| {
                let source = model.source.as_deref();
                let meta = prices
                    .as_ref()
                    .and_then(|p| p.models_dev.metadata_from(&model.id, source));
                let meta = choices.describe(&model.id, meta);
                grok_config::CatalogModel {
                    name: meta.as_ref().and_then(|m| m.name.clone()),
                    context: meta.as_ref().and_then(|m| m.context),
                    id: model.id,
                }
            };
            let union = self.union_models(Some(protocol), Store::queue);
            Some(union.into_iter().map(describe).collect())
        } else {
            None
        };
        let s = self.0.inner.lock();
        if !wanted.still(&s) {
            return Ok(false);
        }
        grok_config::sync_catalog(&self.0.client.config(&wanted.home), models.as_deref())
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
}
