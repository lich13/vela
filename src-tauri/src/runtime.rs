//! The services behind every client, with no window in sight. Whoever hosts
//! them, the desktop shell or a headless server, builds one `Runtime` and hands
//! it a `Sink` for what the services have to say.
use crate::{
    antigravity, auth_cache, claude_auth, cleanup_spool,
    core::{Core, ViewState},
    errors::code,
    events, gateway, migrations, official, provider_testing,
    storage::{self, AppError, Result},
    usage,
};
use parking_lot::Mutex;
use std::{
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
};

/// Something the runtime tells its host. It serializes as the payload that
/// goes out under `name`.
pub(crate) enum Event<'a> {
    State(&'a ViewState),
    /// An error nobody is waiting for.
    Error(&'a AppError),
    /// A startup failure that the main window has yet to collect. A server
    /// has no window, and prints what stops it or one of its clients.
    #[cfg(feature = "desktop")]
    StartupError(&'a AppError),
    Gateway(&'a gateway::View),
    Freeze(&'a gateway::freeze::View),
    Quota {
        client_id: gateway::ClientId,
        quota: &'a gateway::QuotaView,
    },
    /// A client's configuration file changed. Its `clientId` names the
    /// client, so a host that holds events back keeps the latest for each.
    Config(&'a serde_json::Value),
    AntigravityAuth(&'a antigravity::auth::AntigravityAuthState),
    ClaudeAuth(&'a claude_auth::ClaudeAuthState),
    /// A sentence telling the user what a change they just made means.
    Notice(&'a str),
    /// The journal gained a record or failed to keep one.
    Journal(&'a events::Change),
    /// Provider test results, usage or prices changed. Nothing rides along:
    /// whoever shows them reads them again.
    ProviderTests,
    Usage,
    Pricing,
    /// The quota periods saved for an Antigravity account changed (`changed = true`)
    /// or were refreshed with unchanged periods (`changed = false`).
    AntigravityQuota {
        changed: bool,
    },
    /// pi's logins or the accounts saved from them changed.
    PiAuth(&'a crate::pi_auth::PiAuthState),
    /// The quotas read for pi's logins changed (`changed = true`) or were
    /// read again unchanged.
    PiQuota {
        changed: bool,
    },
    /// Something to notify the user of, for the host itself: no window is
    /// told, here or at the far end of a channel.
    Notify(&'a crate::notice::Sent),
}
impl Event<'_> {
    pub(crate) const fn name(&self) -> &'static str {
        match self {
            Self::State(_) => "switch-state",
            Self::Error(_) => "switch-error",
            #[cfg(feature = "desktop")]
            Self::StartupError(_) => "switch-error",
            Self::Gateway(_) => "gateway-state",
            Self::Freeze(_) => "gateway-freeze",
            Self::Quota { .. } => "provider-quota",
            Self::Config(_) => "config-state",
            Self::AntigravityAuth(_) => "antigravity-auth-state",
            Self::ClaudeAuth(_) => "claude-auth-state",
            Self::Notice(_) => "switch-notice",
            Self::Journal(_) => "app-event",
            Self::ProviderTests => "provider-tests",
            Self::Usage => "usage-state",
            Self::Pricing => "pricing-state",
            Self::AntigravityQuota { .. } => "antigravity-quota",
            Self::PiAuth(_) => "pi-auth-state",
            Self::PiQuota { .. } => "pi-quota",
            Self::Notify(_) => crate::wire::NOTICE,
        }
    }
}
impl serde::Serialize for Event<'_> {
    fn serialize<S: serde::Serializer>(
        &self,
        serializer: S,
    ) -> std::result::Result<S::Ok, S::Error> {
        match self {
            Self::State(state) => state.serialize(serializer),
            Self::Error(error) => error.serialize(serializer),
            #[cfg(feature = "desktop")]
            Self::StartupError(error) => error.serialize(serializer),
            Self::Gateway(view) => view.serialize(serializer),
            Self::Freeze(view) => view.serialize(serializer),
            Self::Quota { client_id, quota } => {
                serde_json::json!({"clientId": client_id, "quota": quota}).serialize(serializer)
            }
            Self::Config(state) => state.serialize(serializer),
            Self::AntigravityAuth(state) => state.serialize(serializer),
            Self::PiAuth(state) => state.serialize(serializer),
            Self::ClaudeAuth(state) => state.serialize(serializer),
            Self::Notice(message) => message.serialize(serializer),
            Self::Journal(change) => change.serialize(serializer),
            Self::ProviderTests | Self::Usage | Self::Pricing => serializer.serialize_unit(),
            Self::AntigravityQuota { changed } | Self::PiQuota { changed } => {
                serde_json::json!({"changed": changed}).serialize(serializer)
            }
            Self::Notify(sent) => sent.serialize(serializer),
        }
    }
}

/// Where the runtime's events go, and the little it asks of its host.
pub(crate) trait Sink: Send + Sync + 'static {
    /// Delivers `event` to whoever is watching.
    fn emit(&self, event: Event<'_>);
    /// Whether someone is watching; background polling slows down when nobody is.
    fn attentive(&self) -> bool;
    /// The sign-ins the host is running. A client's configuration files are
    /// polled while there is one, and a change that would cut across one is
    /// refused.
    fn sign_ins(&self) -> SignIns {
        SignIns::default()
    }
    /// Runs once per polling round, for upkeep the host does at that pace.
    fn tick(&self) {}
    /// Whether a user is at the machine, who is told when a request of
    /// `client` has waited for the thaw for long.
    fn reminds(&self) -> bool {
        false
    }
    fn still_frozen(&self, _client: gateway::ClientId) {}
}

/// Tells of the freeze as it changes, ends it where a time was set for that,
/// and has the user reminded of one that holds a request for long.
fn watch_freeze(
    freeze: gateway::freeze::Gate,
    sink: Arc<dyn Sink>,
) -> impl std::future::Future<Output = ()> {
    let mut changes = freeze.subscribe();
    let mut was_frozen = false;
    async move {
        loop {
            let resume = freeze.next_resume();
            let reminder = if sink.reminds() {
                freeze.next_reminder()
            } else {
                None
            };
            tokio::select! {
                changed = changes.changed() => if changed.is_err() { break; },
                _ = async {
                    if let Some(at) = resume {
                        let delay = at.saturating_sub(usage::model::now()).max(0) as u64;
                        tokio::time::sleep(std::time::Duration::from_millis(delay)).await;
                    } else { std::future::pending::<()>().await; }
                } => {},
                _ = async {
                    if let Some(at) = reminder {
                        tokio::time::sleep_until(at).await;
                    } else { std::future::pending::<()>().await; }
                } => {
                    for client in freeze.take_reminders() {
                        sink.still_frozen(client);
                    }
                    continue;
                },
            }
            freeze.resume_due(usage::model::now());
            let has_frozen = freeze.has_frozen();
            if sink.attentive() || has_frozen || was_frozen {
                sink.emit(Event::Freeze(&freeze.view()));
            }
            was_frozen = has_frozen;
        }
    }
}

/// The sink of a run nobody watches.
#[cfg(any(feature = "desktop", test))]
pub(crate) struct Silent;
#[cfg(any(feature = "desktop", test))]
impl Sink for Silent {
    fn emit(&self, _event: Event<'_>) {}
    fn attentive(&self) -> bool {
        false
    }
}

#[derive(Default)]
pub(crate) struct SignIns {
    /// A Codex sign-in is starting, waiting or being cancelled.
    pub(crate) codex: bool,
    /// The saved account that sign-in refreshes.
    pub(crate) codex_account: Option<String>,
}

pub(crate) struct Runtime {
    pub(crate) diagnostics: events::Service,
    pub(crate) usage: usage::Service,
    pub(crate) core: Mutex<Core>,
    pub(crate) data: PathBuf,
    /// The user's own home directory, where the clients keep theirs.
    pub(crate) user_home: PathBuf,
    pub(crate) provider_tests: provider_testing::Service,
    pub(crate) gateway: gateway::Gateway,
    pub(crate) claude: gateway::Gateway,
    pub(crate) agy: gateway::Gateway,
    pub(crate) grok: gateway::Gateway,
    pub(crate) dsh: gateway::Gateway,
    pub(crate) pi: gateway::Gateway,
    /// The gateways are stopped and the host is leaving.
    pub(crate) quitting: AtomicBool,
    /// The host asked to leave and the gateways are being stopped.
    pub(crate) quit_pending: AtomicBool,
    pub(crate) startup_error: Mutex<Option<AppError>>,
    #[cfg(feature = "desktop")]
    pub(crate) startup_error_consumed: AtomicBool,
    pub(crate) official_tx: tokio::sync::Mutex<()>,
    /// Ends the wait between two polling rounds early.
    pub(crate) poll_wake: tokio::sync::Notify,
    sink: Arc<dyn Sink>,
    #[cfg(feature = "desktop")]
    pub(crate) shell: crate::Shell,
}

impl Runtime {
    /// Builds every service over `~/.vela` and the clients' own directories,
    /// settling what an earlier run left unfinished. The host must already be
    /// the only instance. Nothing runs in the background until `start`.
    pub(crate) fn new(sink: Arc<dyn Sink>) -> Result<Arc<Self>> {
        let user_home =
            dirs::home_dir().ok_or_else(|| AppError::new(code::PATH, "无法定位用户主目录"))?;
        let home = std::env::var_os("CODEX_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| user_home.join(".codex"));
        Self::at(sink, user_home, home)
    }

    /// The same over a home directory the caller names, with Codex in `home`
    /// until the preferences say otherwise. Tests keep both in a temporary
    /// directory.
    pub(crate) fn at(sink: Arc<dyn Sink>, user_home: PathBuf, home: PathBuf) -> Result<Arc<Self>> {
        let data = user_home.join(".vela");
        storage::private_dir(&data)?;
        // No other instance is running, so no current spool exists yet.
        cleanup_spool::clean(&data);
        official::recover_interrupted(&data);
        let core = Core::new(data.clone(), home)?;
        let antigravity_paths = antigravity::auth::Paths::from_roots(&user_home, &data);
        let antigravity_migration_error =
            migrations::antigravity_accounts(&antigravity_paths).err();
        // Codex's comes first: the others share the listener and the tokens
        // it opens. Each of what follows reads files of its own.
        let gateway = gateway::Gateway::new(data.clone())?;
        let (claude, agy, grok, dsh, usage, diagnostics) = std::thread::scope(|scope| {
            let claude = scope.spawn(|| gateway.companion(data.join("claude")));
            let agy = scope.spawn(|| gateway.agy_companion(data.join("antigravity")));
            let grok = scope.spawn(|| gateway.grok_companion(data.join("grok")));
            let dsh = scope.spawn(|| gateway.dsh_companion(data.join("dsh")));
            let usage = scope.spawn(|| usage::Service::new(&data));
            let diagnostics = events::Service::new(&data);
            (
                joined(claude),
                joined(agy),
                joined(grok),
                joined(dsh),
                joined(usage),
                diagnostics,
            )
        });
        let (claude, agy, grok, dsh) = (claude?, agy?, grok?, dsh?);
        // pi's settles the keys it holds of the others.
        let pi = gateway.pi_companion(data.join("pi"))?;
        let all = [&gateway, &claude, &agy, &grok, &dsh, &pi].map(Clone::clone);
        for each in &all {
            each.set_usage(usage.clone());
        }
        let codex_import_error = gateway.import_initial(&core.home()).err();
        let claude_import_error = claude
            .import_initial(&PathBuf::from(core.preferences().claude_home))
            .err();
        let grok_import_error = grok
            .import_initial(&PathBuf::from(core.preferences().grok_home))
            .err();
        for each in &all {
            each.set_quota_interval(core.preferences().quota_refresh_seconds);
            each.set_diagnostics(diagnostics.clone());
        }
        let provider_tests = provider_testing::Service::new(&data, all)?;
        let runtime = Arc::new(Self {
            usage,
            diagnostics,
            core: Mutex::new(core),
            data,
            user_home,
            provider_tests,
            gateway,
            claude,
            agy,
            grok,
            dsh,
            pi,
            quitting: AtomicBool::new(false),
            quit_pending: AtomicBool::new(false),
            startup_error: Mutex::new(
                codex_import_error
                    .or(claude_import_error)
                    .or(grok_import_error)
                    .or(antigravity_migration_error),
            ),
            #[cfg(feature = "desktop")]
            startup_error_consumed: AtomicBool::new(false),
            official_tx: tokio::sync::Mutex::new(()),
            poll_wake: tokio::sync::Notify::new(),
            sink,
            #[cfg(feature = "desktop")]
            shell: crate::Shell::new(),
        });
        runtime.gateway.observe_home(&runtime.core.lock().home());
        runtime
            .claude
            .observe_home(&runtime.home(gateway::ClientId::Claude)?);
        Ok(runtime)
    }

    /// Starts the background work: resuming the gateways that were on,
    /// keeping model lists and endpoints fresh, and reporting every change to
    /// the sink. Call once, on a thread that has entered the tokio runtime.
    pub(crate) fn start(self: &Arc<Self>) -> Result<()> {
        let started = storage::now_ms();
        let state = self.state()?;
        self.agy.observe_home(&self.home(gateway::ClientId::Agy)?);
        self.grok.observe_home(&self.home(gateway::ClientId::Grok)?);
        self.dsh.observe_home(&self.home(gateway::ClientId::Dsh)?);
        self.pi.observe_home(&self.home(gateway::ClientId::Pi)?);
        self.report_services()?;
        // Told, round after round of the polling below, that someone is
        // watching: whatever rests for want of a watcher goes on.
        let watched = Arc::new(tokio::sync::Notify::new());
        // Listened to before the gateways come back: what stops one of them
        // is told once.
        self.watch_notices();
        {
            let r = self.clone();
            tokio::spawn(async move { r.resume_clients().await });
        }
        for g in self.gateways() {
            tokio::spawn(async move {
                if let Err(e) = g.backfill_models().await {
                    g.report_model_error(e);
                }
            });
        }
        {
            // An hourly look; the catalog is fetched once a day, and only when chosen.
            let codex = self.gateway.clone();
            tokio::spawn(async move {
                let mut hourly = tokio::time::interval(std::time::Duration::from_secs(3600));
                hourly.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
                loop {
                    hourly.tick().await;
                    let _ = codex.refresh_official_catalog(false).await;
                }
            });
        }
        for gateway in self.gateways() {
            gateway.report_diagnostics();
        }
        tokio::spawn(watch_freeze(self.gateway.freeze_gate(), self.sink.clone()));
        for probe_gateway in self.gateways() {
            let mut probe_freeze = probe_gateway.freeze_gate().subscribe_control();
            tokio::spawn(async move {
                loop {
                    if probe_gateway
                        .next_endpoint_probe_wait()
                        .is_some_and(|w| w.is_zero())
                    {
                        probe_gateway.probe_due_endpoints().await;
                    }
                    let sleep_for = probe_gateway
                        .next_endpoint_probe_wait()
                        .map(|w| w.max(std::time::Duration::from_secs(1)));
                    tokio::select! {
                        _ = probe_gateway.wait_endpoint_probe_wake() => {}
                        res = probe_freeze.changed() => if res.is_err() { break; },
                        _ = async {
                            if let Some(d) = sleep_for {
                                tokio::time::sleep(d).await;
                            } else {
                                std::future::pending::<()>().await;
                            }
                        } => {}
                    }
                }
            });
        }
        for g in self.gateways() {
            let mut quota_events = g.quota_events();
            let sink = self.sink.clone();
            let client_id = g.client_id();
            tokio::spawn(async move {
                loop {
                    match quota_events.recv().await {
                        Ok(view) => sink.emit(Event::Quota {
                            client_id,
                            quota: &view,
                        }),
                        Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                        Err(_) => break,
                    }
                }
            });
            let events = g.subscribe();
            let r = self.clone();
            let watched = watched.clone();
            tokio::spawn(async move {
                // The view moves by the second, with no event to announce
                // it, while a circuit counts down or a request is
                // receiving its response. Only a web panel needs the
                // latter: the native one refreshes itself. Nobody watching
                // needs either: what there is to report was announced.
                // Finding out reads no view: `refresh` reads the one it
                // tells.
                let ticking = |attentive: bool| {
                    attentive
                        && (g.has_health_wait()
                            || (cfg!(not(target_os = "macos")) && g.receiving_response()))
                };
                let refresh = |attentive: bool| {
                    g.report_diagnostics();
                    if attentive {
                        r.tell_gateway(&g);
                    }
                };
                follow_gateway(events, &watched, || r.sink.attentive(), ticking, refresh).await;
            });
        }
        let runtime = self.clone();
        tokio::spawn(async move {
            let mut last = Some(state);
            let mut config_versions = std::collections::HashMap::new();
            let mut config_cache = std::collections::HashMap::new();
            let mut agy_config_version: Option<String> = None;
            let mut agy_config_cache = auth_cache::Cache::default();
            let mut antigravity_watch = AntigravityWatch::default();
            let mut account_failure = PollFailure::default();
            let mut config_failure = PollFailure::default();
            let mut claude_auth_watch = claude_auth::Watch::default();
            let mut pi_auth_watch = crate::pi_auth::Watch::default();
            let mut dsh_watch = gateway::dsh::Watch::default();
            // Antigravity may have been signed in to another account while
            // Vela was not running. What is read of its use goes to the
            // account then known to be in use, and stays with it: so this
            // is looked at first, however it turns out.
            runtime
                .poll_antigravity(&mut antigravity_watch, false, Some(started))
                .await;
            runtime.keep_usage(watched.clone());
            loop {
                let attentive = runtime.sink.attentive();
                wait_next_background_poll(attentive, &runtime.poll_wake).await;
                if runtime.quitting.load(Ordering::Relaxed) {
                    break;
                }
                let attentive = runtime.sink.attentive();
                if attentive {
                    watched.notify_waiters();
                }
                runtime
                    .gateway
                    .freeze_gate()
                    .resume_due(usage::model::now());
                let poll_runtime = Arc::clone(&runtime);
                let prev_last = last.take();
                let polled = tokio::task::spawn_blocking(move || {
                    let mut state = prev_last;
                    let update = poll_account_state_step(
                        &poll_runtime.core,
                        &poll_runtime.gateway,
                        &mut state,
                    );
                    (state, update)
                })
                .await;
                match polled {
                    Ok((next_last, update)) => {
                        account_failure.over();
                        last = next_last;
                        match update {
                            PollStateUpdate::StateChanged(s) => {
                                runtime.publish_gateway(&runtime.gateway);
                                runtime.publish(s);
                            }
                            PollStateUpdate::ErrorChanged(s) => {
                                runtime.publish(s);
                            }
                            PollStateUpdate::Unchanged => {}
                        }
                    }
                    Err(_) => account_failure.tell(
                        &runtime.diagnostics,
                        Some(events::JournalClient::Active(gateway::ClientId::Codex)),
                        events::Reason::AccountSync,
                        AppError::new(code::PROCESS, "读取 Codex 账号任务异常中断"),
                    ),
                }
                let sign_ins = runtime.sink.sign_ins();
                if should_poll_editor_configs(attentive, sign_ins.codex) {
                    let poll_rt = runtime.clone();
                    let mut moved_cache = std::mem::take(&mut config_cache);
                    let mut moved_versions = std::mem::take(&mut config_versions);
                    let mut moved_agy_cache = std::mem::take(&mut agy_config_cache);
                    let mut moved_agy_version = agy_config_version.take();
                    let polled = tokio::task::spawn_blocking(move || {
                        let mut changed_clients = Vec::new();
                        // DSH has no one file to stamp: its profiles are
                        // read where they are shown.
                        for client in [
                            gateway::ClientId::Codex,
                            gateway::ClientId::Claude,
                            gateway::ClientId::Grok,
                            gateway::ClientId::Pi,
                        ] {
                            if !attentive && !(client == gateway::ClientId::Codex && sign_ins.codex)
                            {
                                continue;
                            }
                            if let Ok(stamp) = poll_rt
                                .editor_config_stamp(client, moved_cache.entry(client).or_default())
                            {
                                if moved_versions.get(&client) != Some(&stamp) {
                                    changed_clients.push((client, stamp.1.clone(), stamp.2));
                                    moved_versions.insert(client, stamp);
                                }
                            }
                        }
                        let mut changed_agy = None;
                        if attentive {
                            if let Ok(rev) = antigravity::config_stamp(
                                &poll_rt.antigravity_home(),
                                &mut moved_agy_cache,
                            ) {
                                if moved_agy_version.as_ref() != Some(&rev) {
                                    changed_agy = Some(rev.clone());
                                    moved_agy_version = Some(rev);
                                }
                            }
                        }
                        (
                            moved_cache,
                            moved_versions,
                            moved_agy_cache,
                            moved_agy_version,
                            changed_clients,
                            changed_agy,
                        )
                    })
                    .await;
                    if let Ok((
                        next_cache,
                        next_versions,
                        next_agy_cache,
                        next_agy_version,
                        changed_clients,
                        changed_agy,
                    )) = polled
                    {
                        config_failure.over();
                        config_cache = next_cache;
                        config_versions = next_versions;
                        agy_config_cache = next_agy_cache;
                        agy_config_version = next_agy_version;
                        for (client, revision, guarded) in changed_clients {
                            runtime.publish_config(client, &revision, guarded);
                            if client != gateway::ClientId::Codex {
                                runtime.publish_gateway(runtime.gateway(client));
                            }
                        }
                        if let Some(rev) = changed_agy {
                            runtime.sink.emit(Event::Config(&serde_json::json!({"clientId":"antigravity","revision":rev,"guarded":false})));
                        }
                    } else {
                        config_failure.tell(
                            &runtime.diagnostics,
                            None,
                            events::Reason::ConfigConflict,
                            AppError::new(code::PROCESS, "读取客户端配置任务异常中断"),
                        );
                    }
                }
                // Like the Codex account, a new Antigravity login is picked
                // up whether or not anyone is watching.
                runtime
                    .poll_antigravity(&mut antigravity_watch, attentive, None)
                    .await;
                // So is a new Claude Code login.
                claude_auth::poll(&runtime, &mut claude_auth_watch, attentive).await;
                // And a new pi login.
                crate::pi_auth::poll(&runtime, &mut pi_auth_watch).await;
                // And the default the user gives a profile in DSH itself,
                // which the web tools of an attached one go by.
                runtime.dsh.follow_dsh(&mut dsh_watch);
                // And DeepSeek's own key, which providers of any gateway may
                // send as DSH holds it.
                for gateway in runtime.gateways() {
                    gateway.follow_keys();
                }
                // And what is over by now of what the user was notified of.
                let notices = runtime.diagnostics.notices();
                if notices.any() {
                    for gateway in runtime.gateways() {
                        gateway.report_diagnostics();
                    }
                    notices.settle();
                }
                runtime.sink.tick();
            }
        });
        Ok(())
    }

    /// Passes on what there is to notify of from here on, and looks for what
    /// no request tells of: every minute at the clients' files and logins,
    /// every ten at what is left of the providers' quotas.
    fn watch_notices(self: &Arc<Self>) {
        let notices = self.diagnostics.notices().clone();
        let sink = self.sink.clone();
        let mut told = notices.subscribe();
        tokio::spawn(async move {
            let run = notices.run().to_owned();
            loop {
                match told.recv().await {
                    Ok(notice) => sink.emit(Event::Notify(&crate::notice::Sent {
                        run: run.clone(),
                        notice,
                    })),
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(_) => break,
                }
            }
        });
        let runtime = self.clone();
        tokio::spawn(async move {
            let mut watches = Vec::new();
            while !runtime.quitting.load(Ordering::Relaxed) {
                tokio::time::sleep(CLIENT_LOOKS).await;
                let r = runtime.clone();
                let looked = tokio::task::spawn_blocking(move || {
                    r.look_at_clients(&mut watches);
                    watches
                });
                watches = looked.await.unwrap_or_default();
            }
        });
        let runtime = self.clone();
        tokio::spawn(async move {
            while !runtime.quitting.load(Ordering::Relaxed) {
                tokio::time::sleep(QUOTA_LOOKS).await;
                for gateway in runtime.gateways() {
                    gateway.read_quotas().await;
                }
            }
        });
    }
    fn look_at_clients(&self, watches: &mut Vec<gateway::watched::Taken>) {
        let gateways = self.gateways();
        watches.resize_with(gateways.len(), Default::default);
        for (gateway, before) in gateways.iter().zip(watches) {
            gateway.watch_client(before);
        }
        if let Some(expired) = claude_auth::login_expired(&self.data) {
            self.diagnostics.notices().stand(
                gateway::ClientId::Claude,
                None,
                crate::notice::Reason::LoginExpired,
                expired,
            );
        }
    }
    /// One round of the poll of Antigravity's login. One newly found in use is
    /// taken to have been so since `since`, or since now.
    async fn poll_antigravity(
        &self,
        watch: &mut AntigravityWatch,
        attentive: bool,
        since: Option<i64>,
    ) {
        let paths = self.antigravity_paths();
        let mut stamp = watch.stamp.take();
        let polled = tokio::task::spawn_blocking(move || {
            let result =
                antigravity::auth::poll_state_attentive(&paths, &mut stamp, attentive, since);
            (stamp, result)
        })
        .await;
        let result = match polled {
            Ok((stamp, result)) => {
                watch.stamp = stamp;
                result
            }
            Err(_) => Err(AppError::new(
                code::PROCESS,
                "读取 Antigravity 账号任务异常中断",
            )),
        };
        match result {
            Ok(state) => {
                watch.failure.over();
                if let Some(state) = state {
                    if watch.told.as_ref() != Some(&state.revision) {
                        watch.told = Some(state.revision.clone());
                        self.sink.emit(Event::AntigravityAuth(&state));
                    }
                }
            }
            Err(error) => watch.failure.tell(
                &self.diagnostics,
                Some(events::JournalClient::External(
                    events::ExternalClient::Antigravity,
                )),
                events::Reason::AccountSync,
                error,
            ),
        }
    }

    /// Brings each client's gateway back as it was left when Vela last ran.
    /// What stops one is kept by its gateway as the client's own notice, for
    /// its page and, for a moment, its tab of the quick panel: it is no
    /// failure of the whole app, and is not told as one. The journal is told.
    async fn resume_clients(&self) {
        let _official_guard = self.official_tx.lock().await;
        for client in [
            gateway::ClientId::Codex,
            gateway::ClientId::Claude,
            gateway::ClientId::Agy,
            gateway::ClientId::Grok,
            gateway::ClientId::Dsh,
            gateway::ClientId::Pi,
        ] {
            if self.quit_pending.load(Ordering::Relaxed) || self.quitting.load(Ordering::Relaxed) {
                break;
            }
            // A run for pi alone takes nothing of Codex's over.
            if client == gateway::ClientId::Codex
                && official::blocks_gateway(&self.data)
                && !self.gateway(client).wants_pi_only()
            {
                continue;
            }
            let outcome = match self.home(client) {
                Ok(home) => self.gateway(client).resume(&home).await,
                Err(e) => self.gateway(client).resumed(Err(e)),
            };
            if let Err(e) = outcome {
                let e = AppError::new(&e.code, &format!("{}：{}", client.name(), e.message));
                self.not_started(client, &e, true);
                if let Some(record) = events::Record::configuration_failure(client, &e, true) {
                    self.diagnostics.emit(record);
                }
                // A server has no page open to say it on.
                #[cfg(not(feature = "desktop"))]
                eprintln!("{}：{}", e.code, e.message);
            }
            self.publish_gateway(self.gateway(client));
        }
    }

    /// Notifies of `client`'s gateway not starting, or not coming back with
    /// Vela where `resuming`.
    pub(crate) fn not_started(&self, client: gateway::ClientId, error: &AppError, resuming: bool) {
        let port = self.gateway.listener_view().port;
        let notices = self.diagnostics.notices();
        notices.not_started(client, error, port, resuming);
    }

    /// Passes on what the journal, the provider tests and the usage store
    /// announce, and starts the scheduled provider tests.
    fn report_services(self: &Arc<Self>) -> Result<()> {
        use tokio::sync::broadcast::error::RecvError;
        let mut journal = self.diagnostics.subscribe();
        let sink = self.sink.clone();
        tokio::spawn(async move {
            loop {
                match journal.recv().await {
                    Ok(change) => sink.emit(Event::Journal(&change)),
                    Err(RecvError::Lagged(_)) => continue,
                    Err(RecvError::Closed) => break,
                }
            }
        });
        let mut tests = self.provider_tests.subscribe();
        let sink = self.sink.clone();
        tokio::spawn(async move {
            while let Ok(()) | Err(RecvError::Lagged(_)) = tests.recv().await {
                sink.emit(Event::ProviderTests);
            }
        });
        self.provider_tests.run_scheduler()?;
        let mut usage = self.usage.subscribe();
        let sink = self.sink.clone();
        tokio::spawn(async move {
            while let Ok(()) | Err(RecvError::Lagged(_)) = usage.recv().await {
                coalesce_gateway_events(&mut usage);
                sink.emit(Event::Usage);
            }
        });
        let mut quota = self.usage.subscribe_antigravity_quota();
        let sink = self.sink.clone();
        tokio::spawn(async move {
            loop {
                match quota.recv().await {
                    Ok(changed) => sink.emit(Event::AntigravityQuota { changed }),
                    Err(RecvError::Lagged(_)) => {
                        sink.emit(Event::AntigravityQuota { changed: true })
                    }
                    Err(RecvError::Closed) => break,
                }
            }
        });
        Ok(())
    }

    /// Keeps prices current and, when the user asked for it, reads the
    /// clients' sessions every minute, or as rarely as the host lets them be
    /// read while nobody is watching. `watched` ends that rest.
    fn keep_usage(self: &Arc<Self>, watched: Arc<tokio::sync::Notify>) {
        // Price checks must not wait behind a session scan or historical compaction.
        self.usage.schedule_price_backfill();
        // Where nothing but the prices that came with Vela is known, what the
        // clients' sessions hold is read once newer ones were asked for.
        let awaiting = self
            .usage
            .prices()
            .is_ok_and(|p| p.auto_update_enabled() && p.bundled_only());
        let (asked, mut answered) = tokio::sync::watch::channel(!awaiting);
        let runtime = Arc::downgrade(self);
        tokio::spawn(async move {
            use std::time::Duration;
            // models.dev only fills in what the table leaves out. A server
            // asks it for nothing until a request had no price.
            let mut wanted = cfg!(feature = "desktop");
            let mut hinted = false;
            loop {
                let Some(runtime) = runtime.upgrade() else {
                    break;
                };
                let usage = runtime.usage.clone();
                let wake_pricing = usage
                    .prices()
                    .ok()
                    .map(|p| p.config_wake())
                    .unwrap_or_else(|| Arc::new(tokio::sync::Notify::new()));
                let notified = wake_pricing.notified();
                tokio::pin!(notified);
                // Enable waiter registration before reading `auto_update_enabled` so
                // a concurrent `Pricing::configure -> notify_waiters()` cannot be lost.
                notified.as_mut().enable();
                if let Ok(prices) = usage.prices() {
                    let before = prices.sync_stamp();
                    let max_age = Duration::from_secs(if hinted { 3_600 } else { 21_600 });
                    let changed = usage
                        .refresh_prices_background(wanted.then_some(max_age))
                        .await
                        .unwrap_or(false);
                    if changed || before != prices.sync_stamp() {
                        runtime.emit(Event::Pricing);
                    }
                }
                asked.send_replace(true);
                drop(runtime);
                // Requests without a price come in streams: one look in a
                // minute answers all of them.
                hinted = tokio::select! {
                    _ = &mut notified => false,
                    hinted = async {
                        let next = tokio::time::Instant::now() + Duration::from_secs(600);
                        tokio::time::sleep(Duration::from_secs(60)).await;
                        tokio::time::timeout_at(next, usage.wait_price_hint()).await.is_ok()
                    } => hinted,
                };
                wanted |= hinted;
            }
        });
        let runtime = Arc::downgrade(self);
        let mut announced = self.usage.subscribe();
        tokio::spawn(async move {
            let _ = tokio::time::timeout(
                std::time::Duration::from_secs(30),
                answered.wait_for(|answered| *answered),
            )
            .await;
            let mut maintained: Option<tokio::time::Instant> = None;
            loop {
                let Some(runtime) = runtime.upgrade() else {
                    break;
                };
                // What a gateway recorded since the last round, or the user
                // had done. A failed tidying is announced too, and so tried
                // again.
                let mut written = take_announced(&mut announced);
                let reading = runtime.usage.settings().auto_sync;
                if reading {
                    let roots = runtime.usage_roots();
                    let usage = runtime.usage.clone();
                    if let Err(err) =
                        tokio::task::spawn_blocking(move || usage.sync_roots(roots, None)).await
                    {
                        let mut record = events::Record::new(
                            None,
                            None,
                            None,
                            events::Reason::ConfigConflict,
                            events::Action::Stopped,
                            None,
                            None,
                        );
                        record.details.local_code = Some(code::PROCESS.into());
                        record.details.message = Some(format!(
                            "用量后台同步任务异常中断：{}",
                            if err.is_panic() { "panic" } else { "cancelled" }
                        ));
                        runtime.diagnostics.emit(record);
                    }
                    // A reading announces itself whether or not it found
                    // anything, so its reports are asked instead.
                    take_announced(&mut announced);
                }
                let usage = runtime.usage.state();
                written |= reading && usage.reports.values().any(|report| report.imported > 0);
                let attentive = runtime.sink.attentive();
                if maintenance_due(
                    attentive || written || usage.maintenance.is_some(),
                    maintained.map(|at| at.elapsed()),
                ) {
                    maintained = Some(tokio::time::Instant::now());
                    let maintenance = runtime.usage.clone();
                    let _ = tokio::task::spawn_blocking(move || maintenance.maintain()).await;
                }
                drop(runtime);
                wait_next_usage_scan(attentive, UNWATCHED_USAGE_SCAN_INTERVAL, &watched).await;
            }
        });
    }

    pub(crate) fn gateways(&self) -> Vec<gateway::Gateway> {
        vec![
            self.gateway.clone(),
            self.claude.clone(),
            self.agy.clone(),
            self.grok.clone(),
            self.dsh.clone(),
            self.pi.clone(),
        ]
    }

    pub(crate) fn gateway(&self, client: gateway::ClientId) -> &gateway::Gateway {
        match client {
            gateway::ClientId::Codex => &self.gateway,
            gateway::ClientId::Claude => &self.claude,
            gateway::ClientId::Agy => &self.agy,
            gateway::ClientId::Grok => &self.grok,
            gateway::ClientId::Dsh => &self.dsh,
            gateway::ClientId::Pi => &self.pi,
        }
    }
    /// Where a client keeps what the gateway changes for it. For Antigravity
    /// that is the user's own home: its `agy` function lives in the shell
    /// startup files there.
    pub(crate) fn home(&self, client: gateway::ClientId) -> Result<PathBuf> {
        let core = self.core.lock();
        Ok(match client {
            gateway::ClientId::Codex => core.home(),
            gateway::ClientId::Claude => PathBuf::from(core.preferences().claude_home),
            gateway::ClientId::Agy => self.user_home.clone(),
            gateway::ClientId::Grok => PathBuf::from(core.preferences().grok_home),
            gateway::ClientId::Dsh => PathBuf::from(core.preferences().dsh_home),
            gateway::ClientId::Pi => PathBuf::from(core.preferences().pi_home),
        })
    }
    /// Where Antigravity keeps its settings and, off the system credential
    /// store, its login.
    pub(crate) fn antigravity_home(&self) -> PathBuf {
        self.user_home.join(".gemini")
    }
    pub(crate) fn antigravity_paths(&self) -> antigravity::auth::Paths {
        antigravity::auth::Paths::from_roots(&self.user_home, &self.data)
    }
    /// Where Claude Code keeps its login and Vela the accounts saved from
    /// it.
    pub(crate) fn claude_auth_paths(&self) -> claude_auth::live::Paths {
        let home = PathBuf::from(self.core.lock().preferences().claude_home);
        claude_auth::live::Paths::resolve(&home, &self.user_home, &self.data)
    }
    /// The session directories usage is read from, by source.
    pub(crate) fn usage_roots(&self) -> Vec<(String, Result<PathBuf>)> {
        vec![
            ("codex".into(), self.home(gateway::ClientId::Codex)),
            ("claude".into(), self.home(gateway::ClientId::Claude)),
            ("grok".into(), self.home(gateway::ClientId::Grok)),
            ("antigravity".into(), Ok(self.antigravity_home())),
            ("pi".into(), self.home(gateway::ClientId::Pi)),
        ]
    }
    /// Hands every client back for good, as turning each gateway off does.
    /// Building the runtime has already settled a run that was killed, so
    /// nothing is started: each gateway gives up coming back with the next
    /// run, and the agy function leaves the shell profiles. An error means a
    /// client may still point at the gateway.
    #[cfg(any(feature = "desktop", test))]
    pub(crate) async fn release_clients(&self) -> Result<()> {
        let _official_guard = self.official_tx.lock().await;
        let mut outcome = Ok(());
        for gateway in self.gateways() {
            let released = gateway.stop_checked(None).await.and_then(|view| {
                if view.running || view.recovery_pending {
                    Err(AppError::new(code::RECOVERY, "客户端配置尚未还原"))
                } else {
                    Ok(())
                }
            });
            outcome = outcome.and(released);
        }
        outcome
    }
    pub(crate) fn emit(&self, event: Event<'_>) {
        self.sink.emit(event);
    }
    /// Where a task that outlives a call sends its events.
    pub(crate) fn sink(&self) -> Arc<dyn Sink> {
        self.sink.clone()
    }
    pub(crate) fn notice(&self, message: &str) {
        self.sink.emit(Event::Notice(message));
    }
    pub(crate) fn sign_ins(&self) -> SignIns {
        self.sink.sign_ins()
    }
    /// How a client's configuration stands, for the poll to compare. pi's
    /// three files are told together.
    pub(crate) fn editor_config_stamp(
        &self,
        client: gateway::ClientId,
        cache: &mut auth_cache::Cache<Result<String>>,
    ) -> Result<(String, String, bool)> {
        let home = self.home(client)?;
        if client == gateway::ClientId::Pi {
            return crate::pi_config::config_stamp(&home);
        }
        self.gateway(client).config_stamp(&home, cache)
    }
    /// Announces a client's configuration file as it now stands.
    pub(crate) fn publish_config(&self, client: gateway::ClientId, revision: &str, guarded: bool) {
        self.sink.emit(Event::Config(
            &serde_json::json!({"clientId":client,"revision":revision,"guarded":guarded}),
        ));
    }
    pub(crate) fn set_quota_interval(&self, seconds: u64) {
        for gateway in self.gateways() {
            gateway.set_quota_interval(seconds);
        }
    }
    pub(crate) fn config_failure(&self, client: gateway::ClientId, error: AppError) -> AppError {
        if let Some(record) = events::Record::configuration_failure(client, &error, false) {
            self.diagnostics.emit(record);
        }
        error
    }
    /// Refuses, under `official_tx`, what would take a client over once the
    /// host has begun to leave: the gateways stop for good then, and a
    /// request queued behind that stop must not start one again.
    pub(crate) fn refuse_if_leaving(&self) -> Result<()> {
        if self.quit_pending.load(Ordering::Relaxed) || self.quitting.load(Ordering::Relaxed) {
            return Err(AppError::new(code::BUSY, "Vela 正在退出"));
        }
        Ok(())
    }
    /// Stops every gateway, one that fails keeping none of the others from
    /// it, and answers the first failure.
    pub(crate) async fn stop_gateways(&self) -> Result<()> {
        let _official_guard = self.official_tx.lock().await;
        let mut stopped = Ok(());
        for gateway in self.gateways() {
            stopped = stopped.and(gateway.stop_for_exit().await.map(|_| ()));
        }
        stopped
    }

    pub(crate) fn state(&self) -> Result<ViewState> {
        self.core.lock().state()
    }
    pub(crate) fn publish(&self, state: ViewState) {
        emit_account_sync_diagnostic(&self.diagnostics, &state);
        self.sink.emit(Event::State(&state));
    }
    /// Reads the account state afresh and publishes it.
    pub(crate) fn refresh(&self) -> Result<ViewState> {
        let state = self.state()?;
        let home = self.core.lock().home();
        self.gateway.observe_home(&home);
        self.publish(state.clone());
        Ok(state)
    }
    /// Publishes a gateway's view, which is only read when someone is watching.
    pub(crate) fn publish_gateway(&self, gateway: &gateway::Gateway) {
        if self.sink.attentive() {
            self.tell_gateway(gateway);
        }
    }
    fn tell_gateway(&self, gateway: &gateway::Gateway) {
        gateway.tell_view(|view| match view {
            Ok(view) => self.sink.emit(Event::Gateway(&view)),
            Err(error) => self.sink.emit(Event::Error(&error)),
        });
    }
    /// Keeps a startup failure for the main window to collect, or reports it
    /// at once when the window already collected what there was.
    #[cfg(feature = "desktop")]
    pub(crate) fn record_startup_error(&self, error: AppError, overwrite: bool) {
        let already_consumed = {
            let mut slot = self.startup_error.lock();
            if self.startup_error_consumed.load(Ordering::Acquire) {
                true
            } else {
                if overwrite || slot.is_none() {
                    *slot = Some(error.clone());
                }
                false
            }
        };
        if already_consumed {
            self.sink.emit(Event::Error(&error));
        } else {
            self.sink.emit(Event::StartupError(&error));
        }
    }
}

/// What a thread of the startup answers; one that panicked panics the startup.
fn joined<T>(thread: std::thread::ScopedJoinHandle<'_, T>) -> T {
    thread
        .join()
        .unwrap_or_else(|panic| std::panic::resume_unwind(panic))
}

const VISIBLE_POLL_INTERVAL: std::time::Duration = std::time::Duration::from_secs(2);
const HIDDEN_POLL_INTERVAL: std::time::Duration = std::time::Duration::from_secs(10);

async fn wait_next_background_poll(has_visible_windows: bool, wake: &tokio::sync::Notify) {
    if has_visible_windows {
        tokio::time::sleep(VISIBLE_POLL_INTERVAL).await;
    } else {
        tokio::select! {
            _ = tokio::time::sleep(HIDDEN_POLL_INTERVAL) => {}
            _ = wake.notified() => {}
        }
    }
}

pub(crate) const USAGE_SCAN_INTERVAL: std::time::Duration = std::time::Duration::from_secs(60);
/// How long the clients' sessions go unread while nobody is watching. The
/// desktop does not let them: the Antigravity app answers for a conversation
/// only while it runs, so a session read late may be read without its details.
/// A server has no such app, and what it reads are files that stay.
pub(crate) const UNWATCHED_USAGE_SCAN_INTERVAL: std::time::Duration = if cfg!(feature = "desktop") {
    USAGE_SCAN_INTERVAL
} else {
    std::time::Duration::from_secs(600)
};

/// Waits for the next reading of the clients' sessions. The wait of a run
/// nobody watches is `unwatched` long, and when `wake` says someone has come
/// it ends where it would have, had they been there from its start.
pub(crate) async fn wait_next_usage_scan(
    watched: bool,
    unwatched: std::time::Duration,
    wake: &tokio::sync::Notify,
) {
    let watched_next = tokio::time::Instant::now() + USAGE_SCAN_INTERVAL;
    if !watched {
        tokio::select! {
            _ = tokio::time::sleep(unwatched) => return,
            _ = wake.notified() => {}
        }
    }
    tokio::time::sleep_until(watched_next).await;
}

/// How long after telling of a gateway its next changes are gathered, to be
/// told of together.
const GATHERING: std::time::Duration = std::time::Duration::from_millis(150);

/// Calls `refresh` after the changes `events` announces, at once when the last
/// call is `GATHERING` ago and as soon as it is otherwise, and every second
/// while `ticking` says the view moves with nothing to announce it. Both are
/// told whether anyone is watching, asked once for the two. When `ticking`
/// was last asked on behalf of nobody, `wake` has it asked again: someone has
/// come. Ends when `events` closes.
pub(crate) async fn follow_gateway(
    mut events: tokio::sync::broadcast::Receiver<()>,
    wake: &tokio::sync::Notify,
    attentive: impl Fn() -> bool,
    ticking: impl Fn(bool) -> bool,
    refresh: impl Fn(bool),
) {
    let mut watched = attentive();
    let mut waiting = ticking(watched);
    let mut gathered = tokio::time::Instant::now();
    loop {
        tokio::select! {
            event = events.recv() => {
                if matches!(event, Err(tokio::sync::broadcast::error::RecvError::Closed)) {
                    break;
                }
                // What is announced meanwhile is told of by this refresh, and
                // what comes after it by one more: the last is never missed.
                tokio::time::sleep_until(gathered).await;
                coalesce_gateway_events(&mut events);
                watched = attentive();
                waiting = ticking(watched);
            }
            // The last of these is the final zero, so an idle open circuit
            // becomes visibly ready for a request probe.
            _ = tokio::time::sleep(std::time::Duration::from_secs(1)), if waiting => {
                watched = attentive();
                waiting = ticking(watched);
            }
            _ = wake.notified(), if !watched => {
                watched = attentive();
                waiting = ticking(watched);
                // Whoever has come has read the view for themselves.
                continue;
            }
        }
        refresh(watched);
        gathered = tokio::time::Instant::now() + GATHERING;
    }
}

/// Between two looks at the clients' files and logins, which are read whether
/// or not a window is open.
const CLIENT_LOOKS: std::time::Duration = std::time::Duration::from_secs(60);
/// Between two looks at what is left of the providers' quotas.
const QUOTA_LOOKS: std::time::Duration = std::time::Duration::from_secs(600);

/// How long the usage store goes untidied while nothing calls for it. Records
/// grow old with nothing written: after a week their details are put away,
/// and after a month they join the totals of their day.
pub(crate) const UNCALLED_MAINTENANCE_INTERVAL: std::time::Duration =
    std::time::Duration::from_secs(3600);

/// Whether the usage store is tidied this round. Something calls for it when
/// someone is watching, when records were written, or when the last tidying
/// left work it could not finish; `since_last` is how long ago that was.
pub(crate) fn maintenance_due(called_for: bool, since_last: Option<std::time::Duration>) -> bool {
    called_for || since_last.is_none_or(|rested| rested >= UNCALLED_MAINTENANCE_INTERVAL)
}

/// Forgets what `events` announced so far and tells whether there was any of
/// it.
pub(crate) fn take_announced(events: &mut tokio::sync::broadcast::Receiver<()>) -> bool {
    let any = !events.is_empty();
    coalesce_gateway_events(events);
    any
}

const fn should_poll_editor_configs(has_visible_windows: bool, background_active: bool) -> bool {
    has_visible_windows || background_active
}

fn emit_account_sync_diagnostic(diagnostics: &events::Service, state: &ViewState) -> bool {
    let should_emit = state.error.is_some()
        || state
            .auth_sync
            .as_ref()
            .is_some_and(|s| matches!(s.state.as_str(), "invalid" | "missing" | "error"));
    if should_emit {
        let mut record = events::Record::new(
            Some(gateway::ClientId::Codex),
            None,
            None,
            events::Reason::AccountSync,
            events::Action::Stopped,
            None,
            None,
        );
        record.details.local_code = Some(code::AUTH.into());
        record.details.message = state
            .error
            .clone()
            .or_else(|| state.auth_sync.as_ref().map(|s| s.message.clone()));
        diagnostics.emit(record);
    }
    should_emit
}

/// The failure of a poll the journal was last told of. One that lasts is
/// told once, not with every round, and again after a round that went well.
#[derive(Default)]
pub(crate) struct PollFailure(Option<String>);
impl PollFailure {
    pub(crate) fn over(&mut self) {
        self.0 = None;
    }
    pub(crate) fn tell(
        &mut self,
        diagnostics: &events::Service,
        client: Option<events::JournalClient>,
        reason: events::Reason,
        error: AppError,
    ) {
        let failure = format!("{}:{}", error.code, error.message);
        if self.0.as_ref() == Some(&failure) {
            return;
        }
        self.0 = Some(failure);
        let action = events::Action::Stopped;
        let mut record = events::Record::new(None, None, None, reason, action, None, None);
        record.client_id = client;
        record.details.local_code = Some(error.code);
        record.details.message = Some(error.message);
        diagnostics.emit(record);
    }
}

/// What the poll of Antigravity's login keeps between rounds.
#[derive(Default)]
struct AntigravityWatch {
    stamp: Option<String>,
    /// The revision whoever watches was last told.
    told: Option<String>,
    failure: PollFailure,
}

enum PollStateUpdate {
    Unchanged,
    StateChanged(ViewState),
    ErrorChanged(ViewState),
}

fn poll_account_state_step(
    core: &Mutex<Core>,
    gateway: &gateway::Gateway,
    last: &mut Option<ViewState>,
) -> PollStateUpdate {
    let result = {
        let mut c = core.lock();
        // An import preview holds the logins it read until it is committed;
        // one left past its time is let go here, not at the next export.
        c.exchange_prune();
        c.state().map(|s| (s, c.home()))
    };
    match result {
        Ok((s, home)) => {
            if last.as_ref() != Some(&s) {
                gateway.observe_home(&home);
                *last = Some(s.clone());
                return PollStateUpdate::StateChanged(s);
            }
        }
        Err(e) => {
            if let Some(mut s) = last.clone() {
                if s.error.as_ref() != Some(&e.message) {
                    s.error = Some(e.message);
                    *last = Some(s.clone());
                    return PollStateUpdate::ErrorChanged(s);
                }
            }
        }
    }
    PollStateUpdate::Unchanged
}

pub(crate) fn coalesce_gateway_events(events: &mut tokio::sync::broadcast::Receiver<()>) {
    // Drain only the backlog observed now. A busy producer cannot postpone
    // publishing the latest view or the periodic final zero indefinitely.
    let pending = events.len();
    for _ in 0..pending {
        match events.try_recv() {
            Ok(()) | Err(tokio::sync::broadcast::error::TryRecvError::Lagged(_)) => (),
            Err(_) => break,
        }
    }
}
#[cfg(test)]
mod gateway_broadcast_tests {
    #[tokio::test]
    async fn coalesced_burst_publishes_latest_and_leaves_future_notification_live() {
        let (tx, mut rx) = tokio::sync::broadcast::channel(8);
        for _ in 1..=32 {
            tx.send(()).unwrap();
        }
        let _ = rx.recv().await;
        super::coalesce_gateway_events(&mut rx);
        assert!(matches!(
            rx.try_recv(),
            Err(tokio::sync::broadcast::error::TryRecvError::Empty)
        ));
        tx.send(()).unwrap();
        rx.recv().await.unwrap();
        drop(tx);
        super::coalesce_gateway_events(&mut rx);
        assert!(matches!(
            rx.try_recv(),
            Err(tokio::sync::broadcast::error::TryRecvError::Closed)
        ));
    }
}

#[cfg(test)]
mod idle_tests {
    use super::*;
    use std::time::Duration;

    const REST: Duration = Duration::from_secs(600);
    const MOMENT: Duration = Duration::from_millis(1);

    /// Lets `wait` run as far as it can and tells whether it has ended.
    async fn ended(wait: &tokio::task::JoinHandle<()>) -> bool {
        for _ in 0..8 {
            tokio::task::yield_now().await;
        }
        wait.is_finished()
    }

    /// A wait for the next reading that has begun.
    async fn waiting(
        watched: bool,
        wake: &Arc<tokio::sync::Notify>,
    ) -> tokio::task::JoinHandle<()> {
        let wake = wake.clone();
        let wait = tokio::spawn(async move { wait_next_usage_scan(watched, REST, &wake).await });
        assert!(!ended(&wait).await);
        wait
    }

    #[tokio::test(start_paused = true)]
    async fn sessions_are_read_every_minute_while_someone_watches() {
        let wake = Arc::new(tokio::sync::Notify::new());
        let wait = waiting(true, &wake).await;
        tokio::time::advance(USAGE_SCAN_INTERVAL - MOMENT).await;
        assert!(!ended(&wait).await);
        tokio::time::advance(MOMENT).await;
        assert!(ended(&wait).await);
    }

    #[tokio::test(start_paused = true)]
    async fn unwatched_sessions_rest_until_someone_comes() {
        let wake = Arc::new(tokio::sync::Notify::new());

        // Nobody comes: the whole rest, and no longer.
        let wait = waiting(false, &wake).await;
        tokio::time::advance(REST - MOMENT).await;
        assert!(!ended(&wait).await);
        tokio::time::advance(MOMENT).await;
        assert!(ended(&wait).await);

        // Someone comes early: the minute they would have waited is kept.
        let wait = waiting(false, &wake).await;
        tokio::time::advance(Duration::from_secs(20)).await;
        wake.notify_waiters();
        tokio::time::advance(Duration::from_secs(40) - MOMENT).await;
        assert!(!ended(&wait).await);
        tokio::time::advance(MOMENT).await;
        assert!(ended(&wait).await);

        // Someone comes after that minute: the sessions are read at once.
        let wait = waiting(false, &wake).await;
        tokio::time::advance(Duration::from_secs(200)).await;
        assert!(!ended(&wait).await);
        wake.notify_waiters();
        assert!(ended(&wait).await);

        // Having been told while nothing waited leaves nothing behind.
        wake.notify_waiters();
        let wait = waiting(false, &wake).await;
        tokio::time::advance(REST - MOMENT).await;
        assert!(!ended(&wait).await);
        wait.abort();
    }

    #[tokio::test(start_paused = true)]
    async fn an_unwatched_gateway_is_not_read_until_someone_comes() {
        use std::sync::atomic::{AtomicBool, AtomicUsize};
        let (announce, events) = tokio::sync::broadcast::channel(8);
        let wake = Arc::new(tokio::sync::Notify::new());
        let someone = Arc::new(AtomicBool::new(false));
        // How often the view was read to learn whether it moves, which it
        // does throughout: a request is receiving its response.
        let reads = Arc::new(AtomicUsize::new(0));
        // Who each refresh was for.
        let refreshed = Arc::new(Mutex::new(Vec::new()));
        let following = {
            let (wake, someone) = (wake.clone(), someone.clone());
            let (reads, refreshed) = (reads.clone(), refreshed.clone());
            tokio::spawn(async move {
                let ticking = |attentive: bool| {
                    attentive && {
                        reads.fetch_add(1, Ordering::Relaxed);
                        true
                    }
                };
                follow_gateway(
                    events,
                    &wake,
                    || someone.load(Ordering::Relaxed),
                    ticking,
                    |attentive| refreshed.lock().push(attentive),
                )
                .await;
            })
        };
        let reads = || reads.load(Ordering::Relaxed);
        let refreshed = || refreshed.lock().clone();

        // Nobody watches: nothing is read, and nothing refreshed by the second.
        assert!(!ended(&following).await);
        tokio::time::advance(Duration::from_secs(5)).await;
        assert!(!ended(&following).await);
        assert_eq!((reads(), refreshed()), (0, vec![]));
        // What is announced is still followed, for what it does besides.
        announce.send(()).unwrap();
        assert!(!ended(&following).await);
        assert_eq!((reads(), refreshed()), (0, vec![false]));

        // Someone comes: the view is read, and refreshed from the next second.
        someone.store(true, Ordering::Relaxed);
        wake.notify_waiters();
        assert!(!ended(&following).await);
        assert_eq!((reads(), refreshed()), (1, vec![false]));
        tokio::time::advance(Duration::from_secs(1)).await;
        assert!(!ended(&following).await);
        assert_eq!((reads(), refreshed()), (2, vec![false, true]));
        // Being told again of someone already known changes nothing.
        wake.notify_waiters();
        assert!(!ended(&following).await);
        assert_eq!((reads(), refreshed()), (2, vec![false, true]));

        // They leave: one last refresh, and it rests again.
        someone.store(false, Ordering::Relaxed);
        tokio::time::advance(Duration::from_secs(1)).await;
        assert!(!ended(&following).await);
        tokio::time::advance(Duration::from_secs(5)).await;
        assert!(!ended(&following).await);
        assert_eq!((reads(), refreshed()), (2, vec![false, true, false]));

        drop(announce);
        assert!(ended(&following).await);
    }

    #[tokio::test(start_paused = true)]
    async fn a_gateways_changes_are_told_at_once_then_gathered_and_the_last_always() {
        use std::sync::atomic::AtomicUsize;
        // Two gateways, each followed on its own: how many requests are
        // active, and what was told of that and when.
        type Told = Arc<Mutex<Vec<(u64, usize)>>>;
        let begun = tokio::time::Instant::now();
        let follow = || {
            let (announce, events) = tokio::sync::broadcast::channel::<()>(8);
            let active = Arc::new(AtomicUsize::new(0));
            let told = Told::default();
            let following = tokio::spawn({
                let (active, told) = (active.clone(), told.clone());
                async move {
                    let wake = tokio::sync::Notify::new();
                    let refresh = |_| {
                        let at = begun.elapsed().as_millis() as u64;
                        told.lock().push((at, active.load(Ordering::Relaxed)));
                    };
                    follow_gateway(events, &wake, || true, |_| false, refresh).await;
                }
            });
            (announce, active, told, following)
        };
        let (announce, active, told, following) = follow();
        let (other, other_active, other_told, _other_following) = follow();
        let now = |active: &AtomicUsize, announce: &tokio::sync::broadcast::Sender<()>, n| {
            active.store(n, Ordering::Relaxed);
            announce.send(()).unwrap();
        };
        assert!(!ended(&following).await);

        // The first after a rest is told at once.
        now(&active, &announce, 1);
        assert!(!ended(&following).await);
        assert_eq!(*told.lock(), [(0, 1)]);
        // More than the channel holds, all within the time they are gathered.
        for n in 2..=30 {
            tokio::time::advance(Duration::from_millis(4)).await;
            now(&active, &announce, n);
        }
        // The other gateway has rested, and waits for none of this.
        now(&other_active, &other, 1);
        assert!(!ended(&following).await);
        assert_eq!(*told.lock(), [(0, 1)]);
        assert_eq!(*other_told.lock(), [(116, 1)]);
        // They end one by one, the last of them within the next gathering.
        tokio::time::advance(Duration::from_millis(34)).await;
        assert!(!ended(&following).await);
        assert_eq!(*told.lock(), [(0, 1), (150, 30)]);
        now(&active, &announce, 1);
        tokio::time::advance(Duration::from_millis(1)).await;
        now(&active, &announce, 0);
        tokio::time::advance(Duration::from_secs(1)).await;
        assert!(!ended(&following).await);
        assert_eq!(told.lock().last().map(|(_, active)| *active), Some(0));
        assert_eq!(told.lock().len(), 3);
        // Nothing more is told until something is announced, then at once.
        tokio::time::advance(Duration::from_secs(5)).await;
        assert!(!ended(&following).await);
        now(&active, &announce, 1);
        assert!(!ended(&following).await);
        assert_eq!(told.lock().last(), Some(&(6151, 1)));
        assert_eq!(told.lock().len(), 4);
        // An announcement right before the end is still told of.
        now(&active, &announce, 0);
        drop(announce);
        tokio::time::advance(GATHERING).await;
        assert!(ended(&following).await);
        assert_eq!(told.lock().last(), Some(&(6301, 0)));
    }

    #[test]
    fn the_usage_store_is_tidied_when_called_for_and_otherwise_once_an_hour() {
        let hour = UNCALLED_MAINTENANCE_INTERVAL;
        // A run begins with it.
        assert!(maintenance_due(false, None));
        assert!(!maintenance_due(false, Some(Duration::ZERO)));
        assert!(!maintenance_due(false, Some(hour - MOMENT)));
        assert!(maintenance_due(false, Some(hour)));
        assert!(maintenance_due(true, Some(Duration::ZERO)));
    }

    #[test]
    fn what_was_announced_is_taken_once() {
        let (announce, mut announced) = tokio::sync::broadcast::channel(4);
        assert!(!take_announced(&mut announced));
        announce.send(()).unwrap();
        announce.send(()).unwrap();
        assert!(take_announced(&mut announced));
        assert!(!take_announced(&mut announced));

        // More than the channel holds is still something, and is all taken.
        for _ in 0..16 {
            announce.send(()).unwrap();
        }
        assert!(take_announced(&mut announced));
        assert!(!take_announced(&mut announced));
        announce.send(()).unwrap();
        assert!(take_announced(&mut announced));
    }
}

#[cfg(test)]
mod poll_tests {
    use super::*;
    use std::time::Duration;

    #[tokio::test(start_paused = true)]
    async fn background_poll_uses_two_speed_interval_and_wakes_immediately_on_window_show() {
        let wake = Arc::new(tokio::sync::Notify::new());

        // Visible mode polls every 2s.
        let wake_visible = wake.clone();
        let visible_wait =
            tokio::spawn(async move { wait_next_background_poll(true, &wake_visible).await });
        tokio::time::advance(Duration::from_millis(1900)).await;
        tokio::task::yield_now().await;
        assert!(!visible_wait.is_finished());
        tokio::time::advance(Duration::from_millis(150)).await;
        visible_wait.await.unwrap();

        // Hidden tray-resident mode never hangs forever: it completes after 10s even when idle.
        let wake_hidden = wake.clone();
        let hidden_wait =
            tokio::spawn(async move { wait_next_background_poll(false, &wake_hidden).await });
        tokio::time::advance(Duration::from_secs(9)).await;
        tokio::task::yield_now().await;
        assert!(!hidden_wait.is_finished());
        tokio::time::advance(Duration::from_secs(1)).await;
        hidden_wait.await.unwrap();

        // Showing a window notifies wake and interrupts the 10s hidden sleep immediately.
        let wake_early = wake.clone();
        let early_wait =
            tokio::spawn(async move { wait_next_background_poll(false, &wake_early).await });
        tokio::task::yield_now().await;
        wake.notify_one();
        tokio::time::timeout(Duration::from_millis(50), early_wait)
            .await
            .expect("window wake should interrupt hidden sleep immediately")
            .unwrap();

        // UI-only editor config stamps skip only when hidden AND idle.
        assert!(!should_poll_editor_configs(false, false));
        assert!(should_poll_editor_configs(true, false));
        assert!(should_poll_editor_configs(false, true));
    }

    /// Keeps the notices it is handed.
    #[derive(Default)]
    struct Told(parking_lot::Mutex<Vec<crate::notice::Sent>>);
    impl Sink for Told {
        fn emit(&self, event: Event<'_>) {
            if let Event::Notify(sent) = event {
                self.0.lock().push(sent.clone());
            }
        }
        fn attentive(&self) -> bool {
            false
        }
    }

    #[tokio::test]
    async fn notices_are_passed_on_and_looked_for_with_nobody_watching() {
        use crate::{
            gateway::{form, free_port, Edit, Settings},
            notice::Reason,
        };
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().to_path_buf();
        let codex = home.join(".codex");
        let config = codex.join("config.toml");
        std::fs::create_dir_all(&codex).unwrap();
        std::fs::write(&config, "model_provider = 'custom'\n[model_providers.custom]\nbase_url = 'https://one.example.invalid'\nexperimental_bearer_token = 'fixture'\n").unwrap();
        let told = Arc::new(Told::default());
        let runtime = Runtime::at(told.clone(), home, codex.clone()).unwrap();
        let gateway = &runtime.gateway;
        let settings = Settings {
            port: free_port(),
            ..gateway.view().settings
        };
        for edit in [Edit::Settings { settings }, form(serde_json::json!({}))] {
            let revision = gateway.view().revision;
            gateway.edit(edit, &revision, &codex).unwrap();
        }
        gateway
            .start(&gateway.view().revision, &codex)
            .await
            .unwrap();

        tokio::time::pause();
        // What is told right after is passed on, as what stops a gateway
        // that comes back is.
        runtime.watch_notices();
        // The looks are made on threads of their own, which no paused clock
        // waits for.
        let settled = async || {
            for _ in 0..100 {
                std::thread::sleep(Duration::from_millis(1));
                tokio::task::yield_now().await;
            }
            std::mem::take(&mut *told.0.lock())
        };
        let failed = AppError::new(code::PORT, "fixture");
        runtime.not_started(gateway::ClientId::Claude, &failed, true);
        let sent = settled().await;
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0].run, runtime.diagnostics.notices().run());
        assert_eq!(sent[0].notice.reason, Reason::PortInUse);
        assert_eq!(sent[0].notice.port, Some(gateway.listener_view().port));

        let ours = std::fs::read_to_string(&config).unwrap();
        std::fs::write(&config, ours.replace("http://127.0.0.1", "https://taken")).unwrap();
        let mut sent = Vec::new();
        for _ in 0..50 {
            tokio::time::advance(CLIENT_LOOKS).await;
            sent = settled().await;
            if !sent.is_empty() {
                break;
            }
        }
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0].notice.reason, Reason::ConfigTaken);
    }

    use gateway::ClientId;
    /// Keeps whose freeze the user is to be reminded of.
    #[derive(Default)]
    struct Reminded(parking_lot::Mutex<Vec<ClientId>>);
    impl Sink for Reminded {
        fn emit(&self, _event: Event<'_>) {}
        fn attentive(&self) -> bool {
            false
        }
        fn reminds(&self) -> bool {
            true
        }
        fn still_frozen(&self, client: ClientId) {
            self.0.lock().push(client);
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_user_is_reminded_of_a_freeze_that_holds_a_request() {
        let minutes = |n: u64| tokio::time::sleep(Duration::from_secs(n * 60));
        let gate = gateway::freeze::Gate::default();
        let sink = Arc::new(Reminded::default());
        tokio::spawn(watch_freeze(gate.clone(), sink.clone()));
        let hold = |client| {
            let held = gate.request(client);
            held.waiting();
            held
        };
        gate.set(true).unwrap();
        minutes(10).await;
        // The one goes on by itself, the other was given up in time.
        let _scheduled = hold(ClientId::Claude);
        let later = usage::model::now() + 3_600_000;
        gate.schedule(ClientId::Claude, Some(later), 0).unwrap();
        let cancelled = hold(ClientId::Grok);
        let _held = hold(ClientId::Codex);
        minutes(4).await;
        drop(cancelled);
        assert!(sink.0.lock().is_empty());
        minutes(2).await;
        assert_eq!(*sink.0.lock(), [ClientId::Codex]);
        minutes(30).await;
        assert_eq!(*sink.0.lock(), [ClientId::Codex]);
        // Thawed in time.
        gate.set(false).unwrap();
        gate.set(true).unwrap();
        minutes(4).await;
        gate.set(false).unwrap();
        minutes(10).await;
        assert_eq!(*sink.0.lock(), [ClientId::Codex]);
    }

    #[tokio::test(start_paused = true)]
    async fn a_run_nobody_is_at_looks_for_no_reminder() {
        let gate = gateway::freeze::Gate::default();
        tokio::spawn(watch_freeze(gate.clone(), Arc::new(Silent)));
        gate.set(true).unwrap();
        let held = gate.request(ClientId::Codex);
        held.waiting();
        tokio::time::sleep(Duration::from_secs(600)).await;
        // Left for whoever would remind of it.
        assert_eq!(gate.take_reminders(), [ClientId::Codex]);
    }

    /// Has a usage store hold its reading as soon as Antigravity's accounts
    /// are told, and tells whether there was any before and when that was.
    struct FirstLook {
        usage: std::sync::OnceLock<usage::Service>,
        told: tokio::sync::mpsc::UnboundedSender<(bool, tokio::time::Instant)>,
    }
    impl Sink for FirstLook {
        fn emit(&self, event: Event<'_>) {
            if let Event::AntigravityAuth(_) = event {
                let usage = self.usage.get().unwrap();
                let read = !usage.state().reports.is_empty();
                let mut settings = usage.settings();
                settings.auto_sync = false;
                usage.configure(settings).unwrap();
                let _ = self.told.send((read, tokio::time::Instant::now()));
            }
        }
        fn attentive(&self) -> bool {
            false
        }
    }

    #[tokio::test(start_paused = true)]
    async fn another_antigravity_login_is_seen_before_any_use_is_read_and_as_of_the_start() {
        use antigravity::auth;
        let root = tempfile::tempdir().unwrap();
        let data = root.path().join(".vela");
        let paths = auth::Paths::from_roots(root.path(), &data);
        let sign_in = |email: &str| {
            let login = serde_json::json!({"email": email, "access_token": "fixture-token"});
            auth::write_private_file(&paths.oauth_file(), login.to_string().as_bytes()).unwrap();
        };
        let prices = data.join("usage");
        std::fs::create_dir_all(&prices).unwrap();
        // Fresh already, or not to be renewed: nobody is asked for any.
        let index = serde_json::json!({
            "schema": 1,
            "updated_at": storage::now_ms(),
            "providers": {"fixture": {"name": "Fixture", "models": {}}},
        });
        let config = serde_json::json!({"autoUpdate": false});
        std::fs::write(prices.join("models-dev-index.json"), index.to_string()).unwrap();
        std::fs::write(prices.join("pricing.json"), config.to_string()).unwrap();
        sign_in("before@example.invalid");
        auth::state_at(&paths).unwrap();
        // While Vela is not running.
        sign_in("after@example.invalid");

        let (told, mut look) = tokio::sync::mpsc::unbounded_channel();
        let sink = Arc::new(FirstLook {
            usage: Default::default(),
            told,
        });
        let runtime = super::release_tests::telling(root.path(), sink.clone());
        assert!(sink.usage.set(runtime.usage.clone()).is_ok());
        let prices = runtime.usage.prices().unwrap();
        assert!(!prices.auto_update_enabled() && prices.models_dev.view().version.is_some());
        let begun = tokio::time::Instant::now();
        runtime.start().unwrap();
        let started = storage::now_ms();
        std::thread::sleep(Duration::from_millis(2));
        assert_eq!(look.recv().await, Some((false, begun)));
        let now = auth::state_at(&paths).unwrap();
        let after = auth::active_account_id(&now).unwrap();
        assert_eq!(now.accounts.len(), 2);
        let timeline = auth::provider_timeline(&data, Some(&paths.gemini_home));
        assert_eq!(timeline.provider_at(started), Some(after.as_str()));
    }

    #[test]
    fn a_poll_that_keeps_failing_is_told_of_once_and_again_after_it_went_well() {
        let dir = tempfile::tempdir().unwrap();
        let diagnostics = events::Service::new(dir.path());
        let mut changes = diagnostics.subscribe();
        let mut failure = PollFailure::default();
        let mut round = |failed: Option<&str>| {
            match failed {
                Some(message) => failure.tell(
                    &diagnostics,
                    None,
                    events::Reason::ConfigConflict,
                    AppError::new(code::PROCESS, message),
                ),
                None => failure.over(),
            }
            // Whatever the round told is in line before this is.
            let mark = AppError::new(code::PROCESS, "mark");
            PollFailure::default().tell(&diagnostics, None, events::Reason::AccountSync, mark);
            let mut told = Vec::new();
            loop {
                let record = changes.blocking_recv().unwrap().record.unwrap();
                if record.reason == events::Reason::AccountSync {
                    break told;
                }
                told.push(record.details.message.unwrap());
            }
        };
        assert_eq!(round(Some("a")), ["a"]);
        assert!(round(Some("a")).is_empty());
        assert_eq!(round(Some("b")), ["b"]);
        assert!(round(None).is_empty());
        assert_eq!(round(Some("b")), ["b"]);
    }

    #[test]
    fn hidden_poll_step_still_syncs_external_auth_updates_tooltip_and_emits_account_diagnostics() {
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path().join("data");
        let home = dir.path().join("codex-home");
        std::fs::create_dir_all(&home).unwrap();

        let core = Mutex::new(Core::new(data.clone(), home.clone()).unwrap());
        let gateway = gateway::Gateway::new(data.join("gateway")).unwrap();
        let diagnostics = events::Service::new(&data);
        let mut last = None;

        // Initial missing auth.json poll updates state without importing an account.
        match poll_account_state_step(&core, &gateway, &mut last) {
            PollStateUpdate::StateChanged(initial) => {
                assert!(initial.accounts.is_empty());
                // The tray is the desktop's.
                #[cfg(feature = "desktop")]
                assert_eq!(crate::tray_tooltip_text(&initial), "Vela · 未保存账号");
            }
            _ => panic!("expected initial state update"),
        }

        // External terminal login writes a valid API key auth.json while windows remain hidden.
        storage::atomic_write(
            &home.join("auth.json"),
            br#"{"auth_mode":"apikey","OPENAI_API_KEY":"sk-fixture-external-login"}"#,
            None,
        )
        .unwrap();
        let synced = loop {
            match poll_account_state_step(&core, &gateway, &mut last) {
                PollStateUpdate::StateChanged(state) => break state,
                PollStateUpdate::ErrorChanged(_) => continue,
                PollStateUpdate::Unchanged => panic!("expected external auth.json sync"),
            }
        };
        assert_eq!(synced.accounts.len(), 1);
        assert!(synced.accounts[0].current);
        #[cfg(feature = "desktop")]
        assert_eq!(crate::tray_tooltip_text(&synced), "Vela · API Key");
        assert!(!emit_account_sync_diagnostic(&diagnostics, &synced));

        // Corrupting auth.json while hidden triggers AccountSync diagnostic emission.
        storage::atomic_write(&home.join("auth.json"), b"{invalid-json", None).unwrap();
        let broken = loop {
            match poll_account_state_step(&core, &gateway, &mut last) {
                PollStateUpdate::StateChanged(state) => break state,
                PollStateUpdate::ErrorChanged(_) => continue,
                PollStateUpdate::Unchanged => panic!("expected invalid auth.json state update"),
            }
        };
        assert!(emit_account_sync_diagnostic(&diagnostics, &broken));
        let deadline = std::time::Instant::now() + Duration::from_secs(2);
        loop {
            let page = diagnostics.query(events::Filter::default());
            if page
                .items
                .iter()
                .any(|item| item.record.reason == events::Reason::AccountSync)
            {
                let record = &page
                    .items
                    .iter()
                    .find(|item| item.record.reason == events::Reason::AccountSync)
                    .unwrap()
                    .record;
                assert_eq!(record.details.local_code.as_deref(), Some(code::AUTH));
                assert!(record
                    .details
                    .message
                    .as_ref()
                    .is_some_and(|s| !s.is_empty()));
                break;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "AccountSync diagnostic was not persisted"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

// What `start` resumes, in the server's build as in the desktop's.
#[cfg(test)]
#[path = "startup_restore_tests.rs"]
mod startup_restore_tests;

#[cfg(test)]
mod release_tests {
    use super::*;
    use crate::gateway::{form, Edit, Settings};
    use serde_json::json;

    fn runtime(root: &std::path::Path) -> Arc<Runtime> {
        telling(root, Arc::new(Silent))
    }
    /// A runtime whose every directory is under `root`, telling `sink`.
    pub(super) fn telling(root: &std::path::Path, sink: Arc<dyn Sink>) -> Arc<Runtime> {
        let client = |name: &str| root.join(name).to_string_lossy().into_owned();
        std::fs::create_dir_all(root.join(".vela")).unwrap();
        std::fs::write(
            root.join(".vela/accounts.json"),
            json!({
                "schema": 1,
                "profiles": [],
                "preferences": {
                    "codexHome": client(".codex"),
                    "claudeHome": client(".claude"),
                    "grokHome": client(".grok"),
                    "dshHome": client(".dsh"),
                    "piHome": client(".pi"),
                    "cliPath": "",
                    "theme": "system",
                },
            })
            .to_string(),
        )
        .unwrap();
        Runtime::at(sink, root.to_path_buf(), root.join(".codex")).unwrap()
    }

    #[tokio::test]
    async fn a_run_that_was_killed_is_handed_back_and_does_not_come_back() {
        let root = tempfile::tempdir().unwrap();
        let home = root.path().join(".codex");
        std::fs::create_dir_all(&home).unwrap();
        let config = home.join("config.toml");
        std::fs::write(
            &config,
            "model_provider='custom'\n[model_providers.custom]\nbase_url = \"https://a.example.invalid\"\nexperimental_bearer_token = \"upstream-fixture-token\"\nwire_api='responses'\n",
        )
        .unwrap();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        drop(listener);

        let first = runtime(root.path());
        let codex = &first.gateway;
        for edit in [
            Edit::Settings {
                settings: Settings {
                    port,
                    network_probe: false,
                    ..Default::default()
                },
            },
            form(
                json!({"baseUrl": "https://a.example.invalid", "token": "upstream-fixture-token"}),
            ),
        ] {
            codex.edit(edit, &codex.view().revision, &home).unwrap();
        }
        codex.start(&codex.view().revision, &home).await.unwrap();
        let taken = std::fs::read_to_string(&config).unwrap();
        assert!(taken.contains(&format!("127.0.0.1:{port}")), "{taken}");
        // The run ends without its exit handler: `first` is simply forgotten.

        let cleanup = runtime(root.path());
        cleanup.release_clients().await.unwrap();
        let released = std::fs::read_to_string(&config).unwrap();
        assert!(released.contains("https://a.example.invalid"), "{released}");
        assert!(!released.contains("127.0.0.1"), "{released}");

        let next = runtime(root.path());
        next.gateway.resume(&home).await.unwrap();
        assert!(!next.gateway.view().running);
        assert_eq!(std::fs::read_to_string(&config).unwrap(), released);
        drop(first);
    }

    #[tokio::test]
    async fn what_stops_a_client_coming_back_is_its_own_notice_and_no_failure_of_the_app() {
        let root = tempfile::tempdir().unwrap();
        let home = root.path().join(".codex");
        std::fs::create_dir_all(&home).unwrap();
        let config = home.join("config.toml");
        std::fs::write(
            &config,
            "model_provider='custom'\n[model_providers.custom]\nbase_url = \"https://a.example.invalid\"\nexperimental_bearer_token = \"upstream-fixture-token\"\nwire_api='responses'\n",
        )
        .unwrap();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        drop(listener);

        let first = runtime(root.path());
        let codex = &first.gateway;
        for edit in [
            Edit::Settings {
                settings: Settings {
                    port,
                    network_probe: false,
                    ..Default::default()
                },
            },
            form(
                json!({"baseUrl": "https://a.example.invalid", "token": "upstream-fixture-token"}),
            ),
        ] {
            codex.edit(edit, &codex.view().revision, &home).unwrap();
        }
        codex.start(&codex.view().revision, &home).await.unwrap();
        codex.stop_for_exit().await.unwrap();
        drop(first);
        // The token was changed while Vela was not running.
        let left = std::fs::read_to_string(&config).unwrap();
        let external = left.replace("upstream-fixture-token", "external-fixture-token");
        assert_ne!(left, external);
        std::fs::write(&config, &external).unwrap();

        let next = runtime(root.path());
        next.resume_clients().await;
        let view = next.gateway.view();
        assert!(!view.running);
        let notice = view.resume_error.expect("Codex says what stopped it");
        assert!(notice.contains("自动恢复已停止"), "{notice}");
        // Neither an error of Codex's that lasts, nor anything in the slot
        // the main window's toast and the panels' banner are read from.
        assert!(view.error.is_none());
        assert!(next.startup_error.lock().is_none());
        // It is Codex's alone: no other client says anything.
        for client in [
            gateway::ClientId::Claude,
            gateway::ClientId::Agy,
            gateway::ClientId::Grok,
            gateway::ClientId::Dsh,
            gateway::ClientId::Pi,
        ] {
            let view = next.gateway(client).try_view().unwrap();
            assert!(view.resume_error.is_none(), "{}", client.name());
            assert!(!view.running, "{}", client.name());
        }
        assert_eq!(std::fs::read_to_string(&config).unwrap(), external);
    }
}
