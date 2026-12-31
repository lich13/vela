//! The client's own configuration file, as the gateway page opens and saves
//! it.
use super::*;

impl Gateway {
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
                    "请先停用网关或点“恢复配置”，再修改连接地址或 Token",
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
    pub fn guarded_home(&self) -> bool {
        self.request_state().running || self.0.data.join("gateway-recovery.json").exists()
    }
}
