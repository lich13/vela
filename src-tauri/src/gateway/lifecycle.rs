//! What starting and stopping come to for every client's gateway, once the
//! client's own files are dealt with.
use super::*;
use tokio::sync::watch;

impl Gateway {
    /// The gateway serves from here on, over the listener just bound. One
    /// that ran for pi alone keeps its stop signal: pi's requests in flight
    /// go on.
    pub(super) fn began(&self, s: &mut Inner, home: &Path) {
        if !s.running {
            s.shutdown = Some(watch::channel(false).0);
        }
        let editable = s.editable_mut();
        editable.home = Some(home.to_owned());
        editable.running = true;
        s.last_successful = None;
        s.error = None;
        self.0.admission.configure_store(&s.store, true);
        self.0.compaction.provider_names(&s.store.providers);
        self.wake_endpoint_prober();
    }
    /// The gateway serves no more: what it still serves is told to end.
    pub(super) fn ended(&self, s: &mut Inner) {
        if let Some(shutdown) = s.shutdown.take() {
            let _ = shutdown.send(true);
        }
        s.editable_mut().running = false;
        s.error = None;
        self.0.admission.configure_store(&s.store, false);
        self.wake_endpoint_prober();
    }
    /// The provider stopping writes back to the client: the selected one, or
    /// in auto mode the last to answer and otherwise the head of the queue.
    /// There may be none; stopping then puts back what the takeover replaced.
    /// One Vela keeps no address and key of is never it (`Provider::stored`):
    /// there is nothing the client could be pointed at.
    pub(super) fn exit_provider<'a>(store: &'a Store, last: Option<&str>) -> Option<&'a Provider> {
        let direct = |p: &&Provider| p.stored();
        if store.mode == "manual" {
            store
                .providers
                .iter()
                .find(|p| Some(&p.id) == store.selected.as_ref())
                .filter(direct)
        } else {
            last.and_then(|id| {
                store
                    .providers
                    .iter()
                    .find(|p| p.id == id && p.ordinary())
                    .filter(direct)
            })
            .or_else(|| store.providers.iter().filter(direct).find(|p| p.ordinary()))
        }
    }
    pub async fn start(&self, expected: &str, home: &Path) -> Result<View> {
        self.start_checked(expected, home, None).await
    }
    pub async fn start_checked(
        &self,
        expected: &str,
        home: &Path,
        config_revision: Option<&str>,
    ) -> Result<View> {
        if self.0.client == ClientId::Agy {
            return self.start_agy(home, expected).await;
        }
        if self.0.client == ClientId::Pi {
            return self.start_pi(home, expected).await;
        }
        if self.0.client == ClientId::Dsh {
            return self.restart_dsh(home, expected).await;
        }
        if self.0.client == ClientId::Codex && crate::official::blocks_gateway(&self.0.data) {
            return Err(AppError::new(
                code::OFFICIAL_MODE,
                "请先关闭官方账号连接，再启动 Codex 网关",
            ));
        }
        let _listener_guard = self.0.registry.lifecycle.lock().await;
        let _guard = self.0.lifecycle.lock().await;
        let token = {
            let s = self.0.inner.lock();
            if expected != self.view_revision(&s) {
                return Err(AppError::new(code::CONFLICT, "网关设置已变化，请重试"));
            }
            // A run for pi alone is taken over where it runs.
            if s.taken_over() {
                drop(s);
                return self.try_view();
            }
            if let Some(error) = &s.recovery_error {
                return Err(error.clone());
            }
            s.store.local_token.clone()
        };
        let listener = self.0.registry.listener.prepare().await?;
        self.0.registry.update_ports();
        self.0.registry.listener.check_revision()?;
        let token = self.0.registry.unique_local_token(self.0.client, &token);
        {
            let mut s = self.0.inner.lock();
            if self.view_revision_with_listener(&s, &listener.revision) != expected {
                return Err(AppError::new(
                    code::CONFLICT,
                    "绑定端口期间设置已变化，请重试",
                ));
            }
            let (current, original_pair) =
                takeover::read_connection(self.0.client, home, &s.store.connection)?;
            let exit = if s.store.official_login {
                takeover::official(&original_pair)
            } else {
                match Self::exit_provider(&s.store, None) {
                    Some(p) => takeover::Pair::direct(self.0.client, p),
                    None => takeover::unprovided(
                        self.0.client,
                        &s.store.connection,
                        &original_pair,
                        &takeover::Pair::new(&self.0.client.address(listener.port), &token),
                    ),
                }
            };
            let grok_text = if self.0.client == ClientId::Grok {
                Some(grok_config::read(home)?.1)
            } else {
                None
            };
            if let Some(text) = &grok_text {
                if original_pair.is_gateway(
                    self.0.client,
                    &s.store.local_token,
                    &[listener.port, s.store.settings.port],
                ) {
                    return Err(grok_config::missing_recovery(text));
                }
            }
            let mut next = s.store.clone();
            next.local_token.clone_from(&token);
            next.pi_only = false;
            if let Some(text) = &grok_text {
                next.grok_resume = Some(grok_config::fingerprint(text)?);
            }
            next.resume = Some(model::Resume {
                home: home.to_owned(),
                desired: true,
                pair_hash: if self.0.client == ClientId::Grok {
                    original_pair.fingerprint()
                } else {
                    exit.fingerprint()
                },
            });
            let before = storage::read_optional(&self.0.data.join("gateway.json"))?;
            if storage::revision(before.as_deref()) != s.revision {
                return Err(AppError::new(code::CONFLICT, "网关存储已被外部修改"));
            }
            let after = serde_json::to_string_pretty(&next)
                .map_err(|_| AppError::new(code::STORE, "无法生成网关启动事务"))?;
            self.0.registry.listener.activate_with(
                self.0.client,
                listener.socket,
                self.0.registry.clone(),
                || {
                    let before_text = before
                        .map(String::from_utf8)
                        .transpose()
                        .map_err(|_| AppError::new(code::UTF8, "网关存储必须使用 UTF-8 编码"))?;
                    takeover::attach_store_for(
                        self.0.client,
                        &self.0.data,
                        home,
                        listener.port,
                        &token,
                        exit,
                        config_revision.unwrap_or(&current),
                        Some((before_text, after.clone())),
                    )?;
                    self.replace_store(&mut s, next);
                    s.revision = storage::digest(after.as_bytes());
                    self.began(&mut s, home);
                    Ok(())
                },
            )?;
        }
        self.0.registry.changed();
        self.schedule_catalog_sync_if_enabled();
        self.pi_link_models_changed();
        self.try_view()
    }
    pub async fn stop_checked(&self, expected_config: Option<&str>) -> Result<View> {
        self.stop_internal(expected_config, false).await
    }
    pub async fn stop_for_exit(&self) -> Result<View> {
        self.stop_internal(None, true).await
    }
    /// Brings the client back as it was left when Vela last ran.
    pub async fn resume(&self, home: &Path) -> Result<()> {
        self.resumed(self.resume_as_left(home).await)
    }
    /// Keeps what stopped the client coming back as its own notice, for its
    /// page and its tab of the quick panel: it is no error of the whole app,
    /// and none of the gateway's that lasts, whose place it neither takes nor
    /// shares. One that came back has none.
    pub fn resumed(&self, result: Result<()>) -> Result<()> {
        let mut s = self.0.inner.lock();
        // A transaction still to be finished is a state that lasts, and is
        // told as one.
        let notice = result
            .as_ref()
            .err()
            .filter(|_| s.recovery_error.is_none())
            .map(|error| error.message.clone());
        let told = notice.is_some();
        s.set_resume_error(notice);
        drop(s);
        if told {
            self.changed();
        }
        result
    }
    async fn resume_as_left(&self, home: &Path) -> Result<()> {
        if self.0.inner.lock().running {
            return Ok(());
        }
        let (revision, intent, connection, pi_only) = {
            let s = self.0.inner.lock();
            if let Some(error) = &s.recovery_error {
                return Err(error.clone());
            }
            (
                self.view_revision(&s),
                s.store.resume.clone(),
                s.store.connection.clone(),
                s.store.pi_only,
            )
        };
        if pi_only {
            // Nothing of the client's was taken over to find as it was left.
            return self.start_pi_only(&revision, home).await.map(|_| ());
        }
        let Some(intent) = intent.filter(|i| i.desired) else {
            return Ok(());
        };
        if intent.home != home {
            return Err(AppError::new(
                code::RESUME_CONFLICT,
                "客户端目录已变化，自动恢复已停止",
            ));
        }
        if matches!(self.0.client, ClientId::Agy | ClientId::Dsh | ClientId::Pi) {
            return self.start(&revision, home).await.map(|_| ());
        }
        let (config_revision, pair) = takeover::read_connection(self.0.client, home, &connection)?;
        if self.0.client == ClientId::Grok {
            let expected = self.0.inner.lock().store.grok_resume.clone();
            if expected.as_deref() != Some(&grok_config::fingerprint(&grok_config::read(home)?.1)?)
            {
                return Err(AppError::new(
                    code::RESUME_CONFLICT,
                    "Grok 原生模型或连接已变化，自动恢复已停止",
                ));
            }
        }
        let gateway_after_unclean_exit = {
            let state = self.0.inner.lock();
            self.0.client != ClientId::Grok
                && pair.is_gateway(
                    self.0.client,
                    &state.store.local_token,
                    &[self.listener_view().port, state.store.settings.port],
                )
                // The target may have been recorded by a version that wrote
                // Claude Code the address as it is kept, `/v1` and all.
                && state.store.providers.iter().filter(|p| p.stored()).any(|provider| {
                    takeover::Pair::direct(self.0.client, provider).fingerprint()
                        == intent.pair_hash
                        || takeover::Pair::new(&provider.base_url, &provider.token).fingerprint()
                            == intent.pair_hash
                })
        };
        if pair.fingerprint() != intent.pair_hash && !gateway_after_unclean_exit {
            return Err(AppError::new(
                code::RESUME_CONFLICT,
                "受管地址或 Token 在退出后已被修改，自动恢复已停止",
            ));
        }
        self.start_checked(&revision, home, Some(&config_revision))
            .await
            .map(|_| ())
    }
    async fn stop_internal(
        &self,
        expected_config: Option<&str>,
        preserve_intent: bool,
    ) -> Result<View> {
        let mut view = match self.0.client {
            ClientId::Agy => self.stop_agy(preserve_intent).await,
            ClientId::Pi => self.stop_pi(preserve_intent).await,
            ClientId::Dsh => self.stop_dsh(preserve_intent).await,
            _ => self.stop_taken_over(expected_config, preserve_intent).await,
        }?;
        // Stopped, the gateway is as the user would have it: what stopped it
        // coming back when Vela started is dealt with. A gateway that ran had
        // none left; one that was off and is now told to stay off still had.
        if self.0.inner.lock().set_resume_error(None).is_some() {
            view.resume_error = None;
            self.changed();
        }
        Ok(view)
    }
    /// Stops the gateway of a client whose connection it took over in the
    /// client's own configuration file.
    async fn stop_taken_over(
        &self,
        expected_config: Option<&str>,
        preserve_intent: bool,
    ) -> Result<View> {
        let _listener_guard = self.0.registry.lifecycle.lock().await;
        let _guard = self.0.lifecycle.lock().await;
        {
            let mut s = self.0.inner.lock();
            let intent = (!preserve_intent).then_some(false);
            if let Err(e) = self.hand_back(&mut s, expected_config, intent) {
                drop(s);
                self.changed();
                return Err(e);
            }
            self.ended(&mut s);
            s.editable_mut().recovery_error = None;
            self.0.compaction.provider_names(&s.store.providers);
        };
        let stopped = self.0.registry.listener.deactivate(self.0.client).await;
        self.0.clients.lock().clear();
        if self.0.client == ClientId::Codex {
            catalog::prune_codex_upstream();
        }
        self.0.registry.changed();
        self.schedule_catalog_sync_if_enabled();
        self.pi_link_models_changed();
        stopped?;
        self.try_view()
    }
    /// Gives the client back what the gateway took over of its files, as
    /// stopping does, and finishes a change of them cut off before. With
    /// `pi_only` the wish to come back as the client's own is given up, and
    /// whether the gateway goes on running for pi alone is kept with that;
    /// without it, as Vela quits, the wish stays for the next start. An
    /// error is also left in `s.error` where the files may be half given back.
    pub(super) fn hand_back(
        &self,
        s: &mut Inner,
        expected_config: Option<&str>,
        pi_only: Option<bool>,
    ) -> Result<()> {
        let was_running = s.running;
        if let (Some(expected), Some(home)) = (expected_config, &s.home) {
            if takeover::read_connection(self.0.client, home, &s.store.connection)?.0 != expected {
                return Err(AppError::new(code::CONFLICT, "配置已变化，请刷新后重试"));
            }
        }
        if let Some(pi_only) = pi_only {
            let mut next = s.store.clone();
            next.pi_only = pi_only;
            if let Some(intent) = next.resume.as_mut().filter(|r| r.desired) {
                intent.desired = false;
                if s.running {
                    let home = s
                        .home
                        .as_ref()
                        .ok_or_else(|| AppError::new(code::STATE, "缺少运行目录"))?;
                    let exit = takeover::exit_pair(&self.0.data)?;
                    let target = match exit.as_ref() {
                        Some(pair) => pair.clone(),
                        None => {
                            let (_, pair) = takeover::read_connection(
                                self.0.client,
                                home,
                                &s.store.connection,
                            )?;
                            if pair.fingerprint() != intent.pair_hash {
                                return Err(AppError::new(
                                    code::RECOVERY,
                                    "缺少停止目标且配置未恢复",
                                ));
                            }
                            pair
                        }
                    };
                    intent.pair_hash = target.fingerprint();
                    let before = storage::read_optional(&self.0.data.join("gateway.json"))?;
                    if storage::revision(before.as_deref()) != s.revision {
                        return Err(AppError::new(code::CONFLICT, "网关存储已被外部修改"));
                    }
                    let after = serde_json::to_string_pretty(&next)
                        .map_err(|_| AppError::new(code::STORE, "无法生成停止事务"))?;
                    if exit.is_some() {
                        let before_text =
                            before.map(String::from_utf8).transpose().map_err(|_| {
                                AppError::new(code::UTF8, "网关存储必须使用 UTF-8 编码")
                            })?;
                        takeover::commit_store_for(
                            self.0.client,
                            &self.0.data,
                            home,
                            before_text,
                            after.clone(),
                            target,
                            true,
                            expected_config,
                        )?;
                    } else {
                        storage::atomic_write(
                            &self.0.data.join("gateway.json"),
                            after.as_bytes(),
                            Some(&s.revision),
                        )?;
                    }
                    s.revision = storage::digest(after.as_bytes());
                } else {
                    s.revision = next.persist(&self.0.data.join("gateway.json"), &s.revision)?;
                }
                self.replace_store(s, next);
            } else if next.pi_only != s.store.pi_only {
                s.revision = next.persist(&self.0.data.join("gateway.json"), &s.revision)?;
                self.replace_store(s, next);
            }
        }
        // Recovery can complete a store/config transaction interrupted by I/O.
        if was_running && s.recovery_error.is_none() {
            if let Err(e) = recover_transactions(&self.0.data) {
                s.error = Some(e.message.clone());
                return Err(e);
            }
        } else {
            let (store, revision) = match crate::migrations::gateway(&self.0.data) {
                Ok(loaded) => loaded,
                Err(e) => {
                    s.error = Some(e.message.clone());
                    return Err(e);
                }
            };
            self.replace_store(s, store);
            s.revision = revision;
        }
        Ok(())
    }
}
