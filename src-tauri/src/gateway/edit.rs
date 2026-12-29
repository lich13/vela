//! Changes to the providers and settings, each made whole or not at all.
use super::*;

impl Gateway {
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
    pub(super) fn new_provider_delegate(&self, base_url: &str) -> model::DelegateEdit {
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
        let s = self.0.inner.lock();
        if expected != self.view_revision(&s) {
            return Err(AppError::new(
                code::CONFLICT,
                "网关设置已变化，请使用最新状态重试",
            ));
        }
        self.edit_held(s, edit, port_change, home, config_revision)
    }
    /// Takes `provider` out of the queue where a test found its model to be
    /// another one, unless it has been changed since that `version` of it was
    /// tested. All else is as when it is taken out by hand: what stopping
    /// hands back to the client is settled anew.
    pub(crate) fn dequeue_degraded(&self, provider: &str, version: &str) -> Result<()> {
        let _network_guard = self.0.registry.mutation.lock();
        let s = self.0.inner.lock();
        let tested = |p: &Provider| p.id == provider && p.version == version;
        if !s.store.providers.iter().any(tested) {
            return Err(AppError::new(
                code::CONFLICT,
                "供应商已修改，降智标记已保留，请手动检查队列",
            ));
        }
        let home = s
            .home
            .clone()
            .ok_or_else(|| AppError::new(code::STATE, "缺少运行目录"))?;
        let edit = Edit::QueueProvider {
            id: provider.into(),
            queued: false,
        };
        self.edit_held(s, edit, None, &home, None)?;
        Ok(())
    }
    /// Makes `edit` on the state as it is locked, for a caller that has
    /// checked that it is the one the edit was meant for and holds the
    /// registry's `mutation`.
    fn edit_held(
        &self,
        mut s: parking_lot::MutexGuard<'_, Inner>,
        edit: Edit,
        port_change: Option<u16>,
        home: &Path,
        config_revision: Option<&str>,
    ) -> Result<View> {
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
}
