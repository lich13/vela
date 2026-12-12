//! A platform's gateway run for pi alone. It binds the shared listener and
//! routes, queues and counts as it does when it runs as the client's own, but
//! takes nothing of the client over: no file of the client's is written, and
//! no request is served but those that come in with the key of a link of
//! pi's. Turning it on links pi to the gateway, as pi's page does.
use super::*;

/// What a request with any other credential is told while the gateway runs
/// for pi alone.
pub(super) fn refused(client: ClientId) -> String {
    format!("{} 网关仅为 pi 开启", client.name())
}

impl Gateway {
    /// Whether the gateway is to run for pi alone: as it runs now, or as it
    /// comes back with the next start.
    pub(crate) fn wants_pi_only(&self) -> bool {
        self.0.inner.lock().store.pi_only
    }

    /// Runs this platform's gateway for pi alone, or stops it running so.
    /// Turned on, a gateway that is off starts without taking the client
    /// over, and one that runs as the client's own gives the client back what
    /// it took over and runs on; either way pi is linked to it. Turned off,
    /// it stops, and pi's link stays.
    pub async fn set_pi_only(&self, enabled: bool, expected: &str, home: &Path) -> Result<View> {
        let client = self.0.client;
        // A server has no Antigravity gateway to link pi to.
        if !PI_LINKABLE.contains(&client) || (!cfg!(feature = "desktop") && client == ClientId::Agy)
        {
            return Err(AppError::new(code::CLIENT, "该平台不能仅为 pi 开启"));
        }
        let (running, pi_only) = {
            let s = self.0.inner.lock();
            if self.view_revision(&s)? != expected {
                return Err(AppError::new(code::CONFLICT, "网关设置已变化，请重试"));
            }
            (s.running, s.pi_only())
        };
        if !enabled {
            if pi_only {
                return self.stop_checked(None).await;
            }
            return self.try_view();
        }
        if !running {
            self.start_pi_only(expected, home).await?;
        } else if !pi_only {
            self.release_for_pi(expected).await?;
        }
        self.link_pi().await;
        self.try_view()
    }

    /// Starts the gateway for pi alone: the listener is bound and the
    /// requests of pi's links are served, and nothing of the client's is
    /// written. The wish to run so is kept, for the next start.
    pub(super) async fn start_pi_only(&self, expected: &str, home: &Path) -> Result<View> {
        let _listener = self.0.registry.lifecycle.lock().await;
        let _lifecycle = self.0.lifecycle.lock().await;
        let token = {
            let s = self.0.inner.lock();
            if self.view_revision(&s)? != expected {
                return Err(AppError::new(code::CONFLICT, "网关设置已变化，请重试"));
            }
            if s.running {
                return Err(AppError::new(code::CONFLICT, "网关状态已变化，请重试"));
            }
            if let Some(error) = &s.recovery_error {
                return Err(error.clone());
            }
            if self.0.data.join("gateway-recovery.json").exists() {
                return Err(AppError::new(code::RECOVERY, "请先处理未完成的配置事务"));
            }
            s.store.local_token.clone()
        };
        let listener = self.0.registry.listener.prepare().await?;
        self.0.registry.update_ports()?;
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
            let mut next = s.store.clone();
            next.local_token = token;
            next.pi_only = true;
            // Coming back is coming back for pi alone.
            if let Some(resume) = next.resume.as_mut() {
                resume.desired = false;
            }
            self.0.registry.listener.activate_with(
                self.0.client,
                listener.socket,
                self.0.registry.clone(),
                || {
                    s.revision = next.persist(&self.0.data.join("gateway.json"), &s.revision)?;
                    self.replace_store(&mut s, next);
                    {
                        let editable = s.editable_mut();
                        editable.home = Some(home.to_owned());
                        editable.running = true;
                    }
                    s.last_successful = None;
                    s.shutdown = Some(watch::channel(false).0);
                    s.error = None;
                    self.0.admission.configure_store(&s.store, true);
                    self.0.compaction.provider_names(&s.store.providers);
                    self.wake_endpoint_prober();
                    Ok(())
                },
            )?;
        }
        self.0.registry.changed();
        self.pi_link_models_changed();
        self.try_view()
    }

    /// Gives the client back what the gateway took over, as stopping does,
    /// and keeps the gateway running for pi alone: pi's requests in flight
    /// go on, and the client's own are refused from then on.
    async fn release_for_pi(&self, expected: &str) -> Result<()> {
        let _listener = self.0.registry.lifecycle.lock().await;
        let _lifecycle = self.0.lifecycle.lock().await;
        {
            let s = self.0.inner.lock();
            if self.view_revision(&s)? != expected || !s.taken_over() {
                return Err(AppError::new(code::CONFLICT, "网关设置已变化，请重试"));
            }
        }
        let released = match self.0.client {
            ClientId::Agy => self.hand_back_agy(Some(true), false),
            ClientId::Dsh => {
                let mut s = self.0.inner.lock();
                let released = self.hand_back_dsh(&mut s, Some(true));
                if released.is_ok() {
                    s.error = None;
                }
                released
            }
            _ => {
                let mut s = self.0.inner.lock();
                let released = self.hand_back(&mut s, None, Some(true));
                if released.is_ok() {
                    s.error = None;
                }
                released
            }
        };
        if released.is_ok() {
            let s = self.0.inner.lock();
            self.0.admission.configure_store(&s.store, true);
            self.0.compaction.provider_names(&s.store.providers);
        }
        self.0.registry.changed();
        self.schedule_catalog_sync_if_enabled();
        self.pi_link_models_changed();
        released
    }

    /// Links pi to this gateway where it is not yet, or where the key of its
    /// link is gone. What keeps the link off is told on this gateway, which
    /// runs all the same. Called with no lock held.
    async fn link_pi(&self) {
        let Some(pi) = self.0.registry.gateway(ClientId::Pi) else {
            return;
        };
        let link = pi.0.inner.lock().store.pi_links.get(self.0.client).cloned();
        let held = link.is_some_and(|link| {
            let s = self.0.inner.lock();
            s.store.entry_keys.iter().any(|key| key.id == link.key_id)
        });
        if held {
            return;
        }
        let revision = {
            let s = pi.0.inner.lock();
            pi.view_revision(&s)
        };
        let linked = match revision {
            Ok(revision) => pi.set_pi_link(self.0.client, true, &revision).await,
            Err(error) => Err(error),
        };
        if let Err(error) = linked {
            self.0.inner.lock().error = Some(format!("未能打开 pi 接入：{}", error.message));
            self.changed();
        }
    }
}

#[cfg(test)]
#[path = "pi_only_tests.rs"]
mod tests;
