//! Edits made on the store: what each operation changes of it, checked before
//! anything is written.
use super::*;
use crate::gateway::{
    grok_config::Protocol,
    provider_protocol::{Connection, MessagesAuth},
};

fn fresh() -> String {
    uuid::Uuid::new_v4().to_string()
}

/// What a provider form says of its provider, whichever operation it came as.
/// A field is `None` where the form leaves it out or has none such, and the
/// provider then keeps what it had, or starts as `Provider::new` has it.
#[derive(Default)]
struct Form {
    id: Option<String>,
    base_url: String,
    /// Empty keeps the key saved.
    token: String,
    /// Empty clears the one saved.
    quota_access_token: Option<String>,
    /// Blank is the host again.
    name: Option<String>,
    kind: Option<ProviderKind>,
    account: Option<String>,
    quota_off: Option<bool>,
    end_on_message_stop: Option<bool>,
    filter_count_tokens: Option<bool>,
    buffer_complete_response: Option<bool>,
    endless: Endless,
    delegate: DelegateEdit,
}
/// The fields of endless mode, which every form has but Grok's.
#[derive(Default)]
struct Endless {
    endless_mode: Option<bool>,
    upstream_retry_seconds: Option<u64>,
    normal_retry_seconds: Option<u64>,
    risk_codes: Option<Vec<u16>>,
    retry_intensity: Option<u8>,
    limit_retry_seconds: Option<u64>,
    limit_rest_seconds: Option<u64>,
}
impl Endless {
    fn checked(self) -> Result<Self> {
        Ok(Self {
            risk_codes: self.risk_codes.map(risk_codes).transpose()?,
            retry_intensity: self.retry_intensity.map(retry_intensity).transpose()?,
            ..self
        })
    }
    fn apply(self, p: &mut Provider) {
        set(&mut p.endless_mode, self.endless_mode);
        set(&mut p.upstream_retry_seconds, self.upstream_retry_seconds);
        set(&mut p.normal_retry_seconds, self.normal_retry_seconds);
        p.risk_codes = self.risk_codes.or(p.risk_codes.take());
        p.retry_intensity = self.retry_intensity.or(p.retry_intensity);
        p.limit_retry_seconds = self.limit_retry_seconds.or(p.limit_retry_seconds);
        p.limit_rest_seconds = self.limit_rest_seconds.or(p.limit_rest_seconds);
    }
}
fn set<T>(kept: &mut T, given: Option<T>) {
    if let Some(value) = given {
        *kept = value;
    }
}

impl Store {
    pub fn edit(&mut self, edit: Edit, running: bool) -> Result<()> {
        match edit {
            Edit::SaveProvider {
                end_on_message_stop,
                filter_count_tokens,
                buffer_complete_response,
                endless_mode,
                upstream_retry_seconds,
                normal_retry_seconds,
                risk_codes,
                retry_intensity,
                limit_retry_seconds,
                limit_rest_seconds,
                delegate,
                id,
                base_url,
                token,
                quota_access_token,
                name,
                kind,
                account,
                quota_off,
            } => {
                self.save_provider(Form {
                    id,
                    base_url,
                    token,
                    quota_access_token,
                    name,
                    kind,
                    account,
                    quota_off,
                    end_on_message_stop,
                    filter_count_tokens,
                    buffer_complete_response,
                    endless: Endless {
                        endless_mode,
                        upstream_retry_seconds,
                        normal_retry_seconds,
                        risk_codes,
                        retry_intensity,
                        limit_retry_seconds,
                        limit_rest_seconds,
                    },
                    delegate,
                })?;
            }
            Edit::SaveGrokProvider {
                buffer_complete_response,
                delegate,
                id,
                base_url,
                token,
                quota_access_token,
                name,
                protocol,
                quota_off,
            } => {
                if protocol == Protocol::GeminiNative {
                    return Err(AppError::new(
                        code::PROVIDER,
                        "Grok Build 不支持 Gemini Native",
                    ));
                }
                let form = Form {
                    id,
                    base_url,
                    token,
                    quota_access_token,
                    name,
                    quota_off,
                    buffer_complete_response,
                    delegate,
                    ..Default::default()
                };
                self.save_connected(form, protocol, None)?;
            }
            Edit::SaveDshProvider {
                buffer_complete_response,
                endless_mode,
                upstream_retry_seconds,
                normal_retry_seconds,
                risk_codes,
                retry_intensity,
                limit_retry_seconds,
                limit_rest_seconds,
                take_web_search,
                take_web_fetch,
                abilities,
                id,
                base_url,
                token,
                quota_access_token,
                name,
                protocol,
                kind,
                special_only,
                quota_off,
            } => {
                if protocol != Protocol::ChatCompletions {
                    return Err(AppError::new(code::PROVIDER, "DSH 仅支持 Chat Completions"));
                }
                let new = id.is_none();
                let form = Form {
                    id,
                    base_url,
                    token,
                    quota_access_token,
                    name,
                    kind,
                    quota_off,
                    buffer_complete_response,
                    endless: Endless {
                        endless_mode,
                        upstream_retry_seconds,
                        normal_retry_seconds,
                        risk_codes,
                        retry_intensity,
                        limit_retry_seconds,
                        limit_rest_seconds,
                    },
                    delegate: DelegateEdit {
                        take_web_search,
                        take_web_fetch,
                        abilities,
                        special_only,
                        ..Default::default()
                    },
                    ..Default::default()
                };
                let id = self.save_connected(form, protocol, None)?;
                // A new provider at DeepSeek's own API serves each of
                // DeepSeek Harness's models as the model of that name: it
                // has them. One saved before keeps the mapping it was given.
                let provider = self.provider_mut(&id)?;
                if new
                    && provider.kind.is_none()
                    && crate::gateway::deepseek::official(&provider.base_url)
                {
                    let mapping = crate::gateway::deepseek::own_models();
                    provider.allowed_models = Some(mapping.allowed());
                    self.dsh_models.insert(id, mapping);
                }
            }
            Edit::SavePiProvider {
                buffer_complete_response,
                endless_mode,
                upstream_retry_seconds,
                normal_retry_seconds,
                risk_codes,
                retry_intensity,
                limit_retry_seconds,
                limit_rest_seconds,
                messages_auth,
                take_new_threads,
                abilities,
                id,
                base_url,
                token,
                quota_access_token,
                name,
                protocol,
                quota_off,
            } => {
                let form = Form {
                    id,
                    base_url,
                    token,
                    quota_access_token,
                    name,
                    quota_off,
                    buffer_complete_response,
                    endless: Endless {
                        endless_mode,
                        upstream_retry_seconds,
                        normal_retry_seconds,
                        risk_codes,
                        retry_intensity,
                        limit_retry_seconds,
                        limit_rest_seconds,
                    },
                    delegate: DelegateEdit {
                        abilities,
                        ..Default::default()
                    },
                    ..Default::default()
                };
                let id = self.save_connected(form, protocol, messages_auth)?;
                // A Gemini request carries no conversation to tell a new
                // thread by.
                let threads = match protocol {
                    Protocol::GeminiNative => Some(false),
                    _ => take_new_threads,
                };
                set(&mut self.provider_mut(&id)?.take_new_threads, threads);
            }
            // Written into pi's own files by the gateway, never into the store alone.
            Edit::SetPiDefault { .. } | Edit::RewritePiNode { .. } | Edit::SetPiWeb { .. } => {
                return Err(crate::rpc::unsupported());
            }
            Edit::DuplicateProvider { id } => {
                let (index, mut copy) = self.provider_copy(&id)?;
                // Next to the original, the name says which of the two is the copy.
                copy.provider.name = copy_name(&copy.provider.name);
                self.add_copy(copy, index + 1);
            }
            // On another instance the copy keeps the name it had.
            Edit::ImportCopy { copy } => self.import_copy(*copy)?,
            Edit::ImportCopies { copies } => {
                let first = self.providers.len();
                for copy in copies {
                    self.import_copy(copy)?;
                }
                // As a provider added by hand, the first one is chosen when
                // none was: the first that takes ordinary requests.
                if self.selected.is_none() {
                    self.selected = self.providers[first..]
                        .iter()
                        .find(|p| !p.special_only)
                        .map(|p| p.id.clone());
                }
            }
            Edit::ImportLink {
                base_url: raw,
                token,
                display_name,
                protocol,
                delegate,
            } => {
                base_url(&raw, self.settings.port)?;
                if self.holds(&raw, &token, protocol, None) {
                    return Err(AppError::new(code::DUPLICATE, "该供应商已存在"));
                }
                let selected = self.selected.clone();
                let id = self.save_provider(Form {
                    base_url: raw.clone(),
                    token,
                    name: Some(display_name),
                    delegate,
                    ..Default::default()
                })?;
                self.provider_mut(&id)?.base_url = raw;
                let connection = Connection {
                    protocol,
                    ..Default::default()
                };
                self.grok_connections.insert(id, connection);
                self.selected = selected;
            }
            Edit::RenameProvider { id, name: value } => {
                self.provider_mut(&id)?.name = name(&value)?
            }
            Edit::DeleteProvider { id } => {
                self.quota_access_tokens.remove(&id);
                self.grok_connections.remove(&id);
                self.providers.retain(|p| p.id != id);
                self.dsh_models.remove(&id);
                self.model_maps.remove(&id);
                self.delegates.remove(&id);
                self.provider_endpoints.remove(&id);
                if self.selected.as_deref() == Some(&id) {
                    self.selected = self.choice();
                }
            }
            Edit::EndpointsProvider { id, base_urls } => {
                let port = self.settings.port;
                let provider = self.addressed(&id)?;
                let values = endpoint_urls(&provider.base_url, &base_urls, port)?;
                held_to_deepseek(provider, values.iter().map(String::as_str))?;
                if values.is_empty() {
                    self.provider_endpoints.remove(&id);
                } else {
                    self.provider_endpoints.insert(id, values);
                }
            }
            Edit::SwapEndpoint { id, base_url } => self.swap_endpoint(id, base_url)?,
            Edit::QueueProvider { id, queued } => self.provider_mut(&id)?.queued = queued,
            Edit::ConcurrencyProvider {
                id,
                max_concurrency,
            } => {
                if max_concurrency > 100000 {
                    return Err(AppError::new(
                        code::CONCURRENCY,
                        "并发上限应为 0–100000，0 表示不限",
                    ));
                }
                self.provider_mut(&id)?.max_concurrency = max_concurrency;
            }
            Edit::RpmProvider { id, max_rpm } => {
                if max_rpm > 100000 {
                    return Err(AppError::new(
                        code::RPM,
                        "RPM 上限应为 0–100000，0 表示不限",
                    ));
                }
                self.provider_mut(&id)?.max_rpm = max_rpm;
            }
            Edit::ModelsProvider { id, allowed_models } => {
                let allowed = allowed_models.map(whitelist).transpose()?;
                self.provider_mut(&id)?.allowed_models = allowed;
            }
            Edit::DshModelsProvider { id, mut mapping } => {
                mapping.validate()?;
                let provider = self.provider_mut(&id)?;
                provider.allowed_models = Some(mapping.allowed());
                provider.version = fresh();
                self.dsh_models.insert(id, mapping);
            }
            Edit::ModelMapProvider { id, mapping } => {
                self.provider_mut(&id)?;
                let mapping = model_map(mapping)?;
                // Routing still judges the requested model, so the provider's
                // version and its conversations' affinity stay as they are.
                if mapping.is_empty() {
                    self.model_maps.remove(&id);
                } else {
                    self.model_maps.insert(id, mapping);
                }
            }
            Edit::PolicyProvider {
                id,
                allowed_models,
                handoff_after_compaction,
                take_new_threads,
            } => {
                let allowed = allowed_models.map(whitelist).transpose()?;
                let provider = self.provider_mut(&id)?;
                provider.allowed_models = allowed;
                set(
                    &mut provider.handoff_after_compaction,
                    handoff_after_compaction,
                );
                set(&mut provider.take_new_threads, take_new_threads);
            }
            Edit::TakeoverProvider {
                id,
                handoff_after_compaction,
                take_new_threads,
            } => {
                if handoff_after_compaction.is_none() && take_new_threads.is_none() {
                    return Err(AppError::new(code::SETTINGS, "请选择要修改的接管开关"));
                }
                let provider = self.provider_mut(&id)?;
                set(
                    &mut provider.handoff_after_compaction,
                    handoff_after_compaction,
                );
                set(&mut provider.take_new_threads, take_new_threads);
            }
            Edit::Reorder { ids } => self.reorder(&ids)?,
            Edit::Select { id } => {
                if self.provider_mut(&id)?.special_only {
                    return Err(AppError::new(
                        code::PROVIDER,
                        "该供应商仅处理特殊请求，不能选为当前供应商",
                    ));
                }
                self.selected = Some(id);
                self.mode = "manual".into();
            }
            Edit::Mode { mode } => {
                if !["manual", "auto"].contains(&mode.as_str()) {
                    return Err(AppError::new(code::MODE, "模式无效"));
                }
                self.mode = mode;
            }
            Edit::UpsertFailureRule { rule } => {
                let rules = &mut self.settings.custom_failure_rules;
                if let Some(existing) = rules.iter_mut().find(|r| r.id == rule.id) {
                    *existing = rule;
                } else {
                    rules.push(rule);
                }
                crate::gateway::failure_rules::validate(rules)?;
            }
            Edit::DeleteFailureRule { id } => {
                self.settings.custom_failure_rules.retain(|r| r.id != id);
            }
            Edit::SaveEntryKey { id, name } => self.save_entry_key(id, &name)?,
            Edit::DeleteEntryKey { id } => {
                self.entry_key_mut(&id)?;
                self.entry_keys.retain(|key| key.id != id);
            }
            Edit::Settings { settings } => {
                settings.validate()?;
                if running && settings.port != self.settings.port {
                    return Err(AppError::new(code::RUNNING, "修改端口前请先停用网关"));
                }
                for p in self.providers.iter().filter(|p| p.kind.is_none()) {
                    base_url(&p.base_url, settings.port)?;
                }
                self.settings = settings;
            }
            Edit::ModelCatalog { enabled } => self.model_catalog = enabled,
            Edit::ModelCatalogSource { official } => self.model_catalog_official = official,
            Edit::OfficialLogin { enabled } => self.official_login = enabled,
            Edit::Import | Edit::Reset { .. } | Edit::Connection { .. } => {
                unreachable!("handled by gateway")
            }
        }
        for provider in &self.providers {
            if let Some(urls) = self.provider_endpoints.get_mut(&provider.id) {
                *urls = endpoint_urls(&provider.base_url, urls, self.settings.port)?;
            }
        }
        Ok(())
    }
    /// Saves the provider `form` is of, a new one where it names none, and
    /// answers its id.
    fn save_provider(&mut self, form: Form) -> Result<String> {
        let saved = match &form.id {
            Some(id) => Some(self.provider_mut(id)?.clone()),
            None => None,
        };
        // A saved provider stays what it was made, and a form that names no
        // login keeps the one it is bound to.
        let (kind, bound) = match &saved {
            Some(p) if form.kind.is_some_and(|kind| Some(kind) != p.kind) => {
                return Err(AppError::new(code::PROVIDER, "供应商类型创建后不能修改"));
            }
            Some(p) => (p.kind, p.account.clone()),
            None => (form.kind, None),
        };
        let account = bound_account(kind, form.account.or(bound))?;
        // An account provider keeps no address or key of its own.
        let (address, token, access_token) = match kind {
            Some(_) => (None, String::new(), Some(String::new())),
            None => {
                let address = base_url(&form.base_url, self.settings.port)?;
                (Some(address), form.token, form.quota_access_token)
            }
        };
        let endless = form.endless.checked()?;
        let mut delegate = form.delegate;
        let abilities = delegate.abilities.take().map(ability_modes);
        let special_only = delegate.special_only.take();
        let taken = form.id.as_ref().and_then(|id| self.delegates.get(id));
        let delegate = delegate.applied(taken.cloned().unwrap_or_default())?;
        delegate.of_use(
            special_only
                .or(saved.as_ref().map(|p| p.special_only))
                .unwrap_or_default(),
        )?;
        if access_token.as_ref().is_some_and(|value| {
            value.len() > 16384
                || value.chars().any(char::is_control)
                || (!value.is_empty() && value.trim() != value)
        }) {
            return Err(AppError::new(code::TOKEN, "账号访问令牌格式无效"));
        }
        if let (Some(saved), Some(address)) = (&saved, &address) {
            if saved.key_from.is_some() && !token.is_empty() {
                return Err(AppError::new(
                    code::TOKEN,
                    "该供应商使用 DeepSeek Harness 的 Key，不能填写 Token；要用自己的 Key，请另外添加供应商",
                ));
            }
            let moved = Provider {
                base_url: address.as_str().into(),
                ..saved.clone()
            };
            held_to_deepseek(&moved, std::iter::empty())?;
            if quota_site(&saved.base_url) != quota_site(address.as_str()) {
                self.quota_access_tokens.remove(&saved.id);
            }
        }
        if token.contains(['\r', '\n']) {
            return Err(AppError::new(code::TOKEN, "Token 不得包含换行"));
        }
        let given = form.name.as_deref();
        let label = match (given.filter(|value| !value.trim().is_empty()), kind) {
            (Some(value), _) => name(value)?,
            (None, Some(kind)) => kind.label().to_owned(),
            (None, None) => address
                .as_ref()
                .and_then(url::Url::host_str)
                .unwrap_or("Provider")
                .to_owned(),
        };
        let base_url = address
            .map(|address| address.as_str().trim_end_matches('/').to_owned())
            .unwrap_or_default();
        let new = saved.is_none();
        if new && kind.is_none() && token.trim().is_empty() {
            return Err(AppError::new(code::TOKEN, "请输入供应商 Token"));
        }
        let mut p = saved.unwrap_or_else(|| Provider {
            id: fresh(),
            kind,
            ..Provider::new(label.clone(), String::new(), String::new())
        });
        // The login an account provider sends as is its credential.
        if new
            || p.base_url != base_url
            || (!token.is_empty() && p.token != token)
            || p.account != account
        {
            p.version = fresh();
        }
        p.base_url = base_url;
        if !token.is_empty() {
            p.token = token;
        }
        p.account = account;
        if given.is_some() {
            p.name = label;
        }
        set(&mut p.quota_off, form.quota_off);
        set(&mut p.end_on_message_stop, form.end_on_message_stop);
        set(&mut p.filter_count_tokens, form.filter_count_tokens);
        set(
            &mut p.buffer_complete_response,
            form.buffer_complete_response,
        );
        endless.apply(&mut p);
        // What it was learned not to serve is forgotten with the modes it was
        // set to (`ability::Learned`), not with its version: its conversations
        // stay where they are.
        set(&mut p.abilities, abilities);
        set(&mut p.special_only, special_only);
        let (id, special_only) = (p.id.clone(), p.special_only);
        if new {
            self.providers.push(p);
        } else {
            *self.provider_mut(&id)? = p;
        }
        // The chosen provider takes ordinary requests: one that takes them no
        // more leaves the choice to the next.
        if special_only && self.selected.as_deref() == Some(id.as_str()) {
            self.selected = self.choice();
        } else if new && !special_only && self.selected.is_none() {
            self.selected = Some(id.clone());
        }
        match access_token {
            Some(value) if value.is_empty() => {
                self.quota_access_tokens.remove(&id);
            }
            Some(value) => {
                self.quota_access_tokens.insert(id.clone(), value);
            }
            None => {}
        }
        if delegate == Delegate::default() {
            self.delegates.remove(&id);
        } else {
            self.delegates.insert(id.clone(), delegate);
        }
        Ok(id)
    }
    /// `save_provider` for a client whose providers keep a connection of their
    /// own: the protocol this one speaks, and how a Messages one is sent its
    /// key, where `messages_auth` absent keeps that as it is.
    fn save_connected(
        &mut self,
        form: Form,
        protocol: Protocol,
        messages_auth: Option<Option<MessagesAuth>>,
    ) -> Result<String> {
        let replacing_token = !form.token.is_empty();
        let id = self.save_provider(form)?;
        let connection = self.grok_connections.entry(id.clone()).or_default();
        let before = connection.clone();
        if replacing_token {
            // An explicitly edited credential replaces imported auth
            // headers too; otherwise the old secret wins at dispatch.
            connection.headers.remove("authorization");
            connection.headers.remove("x-api-key");
        }
        connection.protocol = protocol;
        // Only a Messages provider has a way of sending its key to keep.
        connection.messages_auth = (protocol == Protocol::Messages)
            .then(|| messages_auth.unwrap_or(connection.messages_auth))
            .flatten();
        if *connection != before {
            self.provider_mut(&id)?.version = fresh();
        }
        Ok(id)
    }
    /// Takes in a copy another instance or an import made, last. It was held
    /// to that instance's own port.
    fn import_copy(&mut self, mut copy: ProviderCopy) -> Result<()> {
        copy.held_to(self.settings.port)?;
        copy.of_use()?;
        self.add_copy(copy, self.providers.len());
        Ok(())
    }
    /// Has `selected`, an extra address of the provider `id`, trade places
    /// with its own.
    fn swap_endpoint(&mut self, id: String, selected: String) -> Result<()> {
        let primary = self.addressed(&id)?.base_url.clone();
        let mut values = self
            .provider_endpoints
            .get(&id)
            .cloned()
            .unwrap_or_default();
        let place = values
            .iter_mut()
            .find(|url| **url == selected)
            .ok_or_else(|| AppError::new(code::ENDPOINT, "辅助端点已变化，请刷新后重试"))?;
        if quota_site(&primary) != quota_site(&selected) {
            self.quota_access_tokens.remove(&id);
        }
        *place = primary;
        // Swapping roles does not change credentials or the endpoint set.
        // Keep the provider version so existing conversations retain affinity.
        self.provider_mut(&id)?.base_url = selected;
        self.provider_endpoints.insert(id, values);
        Ok(())
    }
    fn reorder(&mut self, ids: &[String]) -> Result<()> {
        let mut sorted = ids.to_vec();
        sorted.sort();
        sorted.dedup();
        if sorted.len() != self.providers.len()
            || ids.len() != sorted.len()
            || sorted
                .iter()
                .any(|id| !self.providers.iter().any(|p| &p.id == id))
        {
            return Err(AppError::new(
                code::QUEUE,
                "排序必须包含每个供应商且不能重复",
            ));
        }
        self.providers
            .sort_by_key(|p| ids.iter().position(|id| id == &p.id).unwrap_or(usize::MAX));
        Ok(())
    }
    fn save_entry_key(&mut self, id: Option<String>, given: &str) -> Result<()> {
        let given = name(given)?;
        if given == OWN_KEY_NAME
            || self
                .entry_keys
                .iter()
                .any(|key| key.name == given && Some(&key.id) != id.as_ref())
        {
            return Err(AppError::new(code::NAME, "已有同名的 Key"));
        }
        match id {
            // A rename leaves the key itself and what was counted under it alone.
            Some(id) => self.entry_key_mut(&id)?.name = given,
            None => self.entry_keys.push(EntryKey {
                id: fresh(),
                name: given,
                token: new_local_token(),
                origin: None,
            }),
        }
        Ok(())
    }
}

/// The models a provider is kept to, trimmed and each once.
fn whitelist(models: Vec<String>) -> Result<Vec<String>> {
    let mut result = Vec::new();
    for model in models {
        let model = model.trim();
        if !model_id(model) {
            return Err(AppError::new(
                code::MODELS,
                "模型 ID 应为 1–256 字节，不能包含控制字符或通配符",
            ));
        }
        if !result.iter().any(|m| m == model) {
            result.push(model.to_owned());
        }
    }
    if result.is_empty() || result.len() > 4096 {
        return Err(AppError::new(code::MODELS, "白名单应包含 1–4096 个模型"));
    }
    Ok(result)
}

/// The login a provider of `kind` is bound to, as a form gave it: only a
/// ChatGPT account provider has one, and it must.
fn bound_account(kind: Option<ProviderKind>, account: Option<String>) -> Result<Option<String>> {
    let account = account.filter(|id| !id.is_empty());
    match kind {
        Some(ProviderKind::ChatgptAccount) => account
            .filter(|id| id.len() <= 128 && !id.chars().any(char::is_control))
            .map(Some)
            .ok_or_else(|| AppError::new(code::ACCOUNT, "请选择要绑定的 ChatGPT 账号")),
        _ if account.is_some() => Err(AppError::new(
            code::ACCOUNT,
            "只有 ChatGPT 账号供应商绑定账号",
        )),
        _ => Ok(None),
    }
}
