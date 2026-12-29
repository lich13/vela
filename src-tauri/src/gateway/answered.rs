//! What an answer leaves behind: the provider that gave it, for stopping to
//! give back, and what the client called itself.
use super::*;

/// How long a recovery checkpoint that could not be written waits before an
/// answer of its provider tries it again, unless something changes first.
const CHECKPOINT_RETRY: Duration = Duration::from_secs(60);
impl Gateway {
    /// The provider that answered as it is saved now, while the gateway runs
    /// and ordinary requests still go to it.
    pub(super) fn answered<'a>(s: &'a Inner, provider: &Provider) -> Option<&'a Provider> {
        s.store
            .providers
            .iter()
            .find(|p| p.id == provider.id && p.version == provider.version)
            .filter(|p| s.running && s.store.routes_to(p))
    }
    /// Whether stopping gives the client back the provider that answered
    /// last. A gateway run for pi alone has no client file to follow the
    /// answer, nor is there an address and key to write there of a provider
    /// that is not `stored`, nor is any written for a Claude Code left signed
    /// in to Anthropic.
    fn checkpoints(&self, s: &Inner, provider: &Provider) -> bool {
        s.store.mode == "auto"
            && !s.store.pi_only
            && !s.store.official_login
            && provider.stored()
            && matches!(self.0.client, ClientId::Codex | ClientId::Claude)
    }
    pub(super) async fn persist_success(&self, provider: &Provider) {
        {
            let mut s = self.request_state();
            let Some(canonical) = Self::answered(&s, provider) else {
                return;
            };
            let needs_disk =
                self.checkpoints(&s, canonical)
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
    pub(super) fn successful_response(&self, provider: &Provider) {
        let mut s = self.request_state();
        let Some(canonical) = Self::answered(&s, provider).cloned() else {
            return;
        };
        let mut changed = false;
        if self.checkpoints(&s, &canonical) {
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
    /// Whether `identity` tells more than is known of the client's last
    /// request, and so is to be saved.
    fn identity_unsaved(s: &mut Inner, identity: &testing::BusinessIdentity) -> bool {
        let raw = identity.user_agent.as_slice();
        if raw.is_empty() || raw.len() > 8192 {
            return false;
        }
        if s.effective_user_agent() != Some(raw) {
            return true;
        }
        let codex = identity
            .codex
            .as_ref()
            .filter(|id| id.matches_home(s.home.as_deref()));
        let known = s.effective_codex_identity();
        if codex.is_none_or(|id| known == Some(id)) {
            return false;
        }
        // The file is written for another program or directory, not for
        // another conversation of the same one. With nothing waiting to be
        // saved, its session and thread are kept beside the saved identity
        // for the tests of this run and reach the file with whatever is saved
        // next: a restart before that tests as the conversation saved last,
        // which is one request's whole identity.
        if s.pending_business_identity.is_none()
            && known.is_some_and(|known| codex.is_some_and(|id| id.same_client(known)))
        {
            *s.business_identity_mut().1 = codex.cloned();
            return false;
        }
        true
    }
    pub(super) fn remember_business_identity(&self, identity: testing::BusinessIdentity) {
        {
            let mut s = self.request_state();
            if !Self::identity_unsaved(&mut s, &identity) {
                return;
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
    pub(super) fn persist_business_identity(&self, identity: testing::BusinessIdentity) {
        let mut s = self.request_state();
        s.pending_business_identity = None;
        self.persist_business_identity_locked(&mut s, identity);
    }
    /// Called with nothing else waiting to be saved.
    fn persist_business_identity_locked(&self, s: &mut Inner, identity: testing::BusinessIdentity) {
        if !Self::identity_unsaved(s, &identity) {
            return;
        }
        let mut next = s.store.clone();
        next.successful_user_agent = Some(identity.user_agent);
        if let Some(codex) = identity
            .codex
            .filter(|identity| identity.matches_home(s.home.as_deref()))
        {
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
}
