//! What the panel's controls do, on this machine and on a server alike: who an
//! action is for is settled as it is used, asked by the command every window
//! uses, and what came of it is told while the panel still shows that place.

use super::*;

#[derive(Deserialize)]
struct Press {
    #[serde(flatten)]
    action: Action,
    #[serde(flatten)]
    at: At,
}

/// What the panel showed as a control was used. An action that comes late is
/// not to change the instance or the client chosen since.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct At {
    instance_id: Option<String>,
    client_id: Option<ClientId>,
}

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "camelCase", rename_all_fields = "camelCase")]
enum Action {
    PanelVisibility {
        visible: bool,
    },
    ToggleFreeze,
    SelectClient {
        client_id: ClientId,
    },
    TogglePinned,
    ClosePanel,
    OpenMain {
        page: Option<String>,
        provider_id: Option<String>,
        client_id: Option<ClientId>,
        event_id: Option<String>,
        provider_action: Option<crate::main_window::ProviderAction>,
    },
    ClearLimitError,
    DismissError,
    DismissNotice,
    DismissPowerError,
    ToggleClamshell,
    ForceQuit {
        target: process_control::Target,
    },
    SelectInstance {
        id: String,
    },
    /// What could not be shown is to be asked for again.
    Retry,
    #[serde(untagged)]
    Gateway(GatewayAction),
}

impl Action {
    /// What is done to the instance shown or on this machine. While another
    /// instance is being reached the one shown is about to be left, and what
    /// is meant for the next would reach it.
    fn operates(&self) -> bool {
        matches!(
            self,
            Self::ToggleFreeze
                | Self::ToggleClamshell
                | Self::ForceQuit { .. }
                | Self::Retry
                | Self::Gateway(_)
        )
    }
}

/// What is done to the gateway shown.
#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "camelCase", rename_all_fields = "camelCase")]
enum GatewayAction {
    ToggleGatewayMode,
    ToggleGatewayPower,
    CancelWait {
        request_id: String,
    },
    ReorderProviders {
        ids: Vec<String>,
        expected_revision: Option<String>,
    },
    RefreshQuota {
        id: String,
    },
    SelectProvider {
        id: String,
    },
    ResetProvider {
        id: String,
    },
    ToggleProviderPolicy {
        id: String,
        field: Policy,
    },
    SaveProviderLimit {
        id: String,
        kind: LimitKind,
        value: String,
        expected_revision: Option<String>,
    },
    ToggleProviderQueue {
        id: String,
    },
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "camelCase")]
enum Policy {
    HandoffAfterCompaction,
    TakeNewThreads,
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "camelCase")]
enum LimitKind {
    Concurrency,
    Rpm,
}

/// Who runs the gateways shown: this machine, or a server by the channel its
/// cards came by.
#[derive(Clone, PartialEq)]
pub(super) enum Place {
    Here,
    Server { id: String, channel: u64 },
}

/// The gateway an action is for, and what was last known of it there.
struct Spot {
    place: Place,
    client: ClientId,
    seen: Snapshot,
}

impl At {
    fn instance(&self, shown: &str) -> bool {
        self.instance_id.as_deref().is_none_or(|id| id == shown)
    }
    fn client(&self, shown: ClientId) -> bool {
        self.client_id.is_none_or(|id| id == shown)
    }
}

pub(super) extern "C" fn on_swift_action(raw: *const c_char) {
    let _ = std::panic::catch_unwind(|| {
        if raw.is_null() {
            return;
        }
        let Ok(json) = unsafe { CStr::from_ptr(raw) }.to_str() else {
            return;
        };
        let Ok(press) = serde_json::from_str::<Press>(json) else {
            return;
        };
        if let Some(host) = PANEL_HOST.get() {
            host.act(press);
        }
    });
}

impl Host {
    fn act(&'static self, Press { action, at }: Press) {
        if action.operates() && self.state.lock().instance_busy {
            return;
        }
        match action {
            Action::PanelVisibility { visible } => {
                VISIBLE.store(visible, Ordering::Release);
                if let Some(r) = self.app.try_state::<Arc<Runtime>>() {
                    r.mark_window_visible("quick", visible);
                }
                self.bump_wake();
            }
            Action::ClosePanel => hide(&self.app),
            Action::TogglePinned => {
                let panel = self.app.state::<quick::Panel>();
                let pinned = panel.snapshot().pinned;
                if let Err(e) = panel.update(&self.app, Some(!pinned), None, None) {
                    self.set_error(e.message);
                }
            }
            Action::SelectClient { client_id } => {
                self.state.lock().messages.hush(&Speaker::Limit);
                let panel = self.app.state::<quick::Panel>();
                if let Err(e) = panel.update(&self.app, None, None, Some(client_id)) {
                    self.set_error(e.message);
                }
                self.prepare();
            }
            Action::OpenMain {
                page,
                provider_id,
                client_id,
                event_id,
                provider_action,
            } => {
                tauri::async_runtime::spawn(async move {
                    let app = self.app.clone();
                    let opened = crate::open_main(
                        app,
                        page,
                        provider_id,
                        client_id,
                        event_id,
                        provider_action,
                    );
                    if let Err(e) = opened.await {
                        self.set_error(e.message);
                    }
                });
            }
            Action::ClearLimitError => {
                self.state.lock().messages.hush(&Speaker::Limit);
                self.render_if_visible();
            }
            Action::DismissError => {
                self.state.lock().messages.dismiss_banner(Instant::now());
                self.render_if_visible();
            }
            Action::DismissNotice => {
                self.state.lock().messages.hush(&Speaker::Notice);
                self.render_if_visible();
            }
            Action::DismissPowerError => {
                self.state.lock().power_error = None;
                self.render_if_visible();
            }
            Action::ToggleClamshell => self.toggle_clamshell(),
            Action::ForceQuit { target } => self.force_quit(target),
            Action::SelectInstance { id } => self.select_instance(id),
            Action::Retry => self.retry(&at),
            Action::ToggleFreeze => self.toggle_freeze(&at),
            Action::Gateway(action) => {
                tauri::async_runtime::spawn(async move {
                    if let Some(spot) = self.spot(&at) {
                        self.act_on(spot, action).await;
                    }
                });
            }
        }
    }

    /// Where the action used at `at` goes. None once the panel shows
    /// something else, or while it has nothing of the server shown.
    fn place(&self, at: &At) -> Option<Place> {
        let Some(id) = self.server() else {
            return at.instance(instances::LOCAL).then_some(Place::Here);
        };
        let channel = self.active_server_channel(&id)?;
        at.instance(&id).then_some(Place::Server { id, channel })
    }

    fn spot(&self, at: &At) -> Option<Spot> {
        let place = self.place(at)?;
        let client = self.current_selected_client().filter(|id| at.client(*id))?;
        let seen = match &place {
            Place::Here => {
                let r = self.app.try_state::<Arc<Runtime>>()?;
                snapshot(&r, client, &HashSet::new())
            }
            Place::Server { .. } => {
                let st = self.state.lock();
                st.server
                    .as_ref()
                    .filter(|answer| answer.place == place && answer.client == client)?
                    .snapshot
                    .clone()
            }
        };
        Some(Spot {
            place,
            client,
            seen,
        })
    }

    /// Whether the panel still shows `place`: a server reached anew is
    /// another, and what came of an action on the old one is not told of it.
    pub(super) fn shows(&self, place: &Place) -> bool {
        match (place, self.server()) {
            (Place::Here, None) => true,
            (Place::Server { id, channel }, Some(shown)) => {
                *id == shown && self.active_server_channel(id) == Some(*channel)
            }
            _ => false,
        }
    }

    async fn ask(&self, place: &Place, name: &str, args: Value) -> crate::storage::Result<Value> {
        match place {
            Place::Here => {
                let r = self.app.state::<Arc<Runtime>>().inner().clone();
                crate::rpc::call(&r, name, args).await
            }
            Place::Server { id, channel } => self
                .ask_channel(id, Some(*channel), name, args)
                .await
                .map(|(_, answer)| answer),
        }
    }

    /// Shows what became of `place`.
    fn follow(&'static self, place: &Place) {
        if *place != Place::Here && self.shows(place) {
            self.read_server();
        }
        self.render_if_visible();
    }

    /// Changes one thing of `spot`'s gateway, and nothing else of any until
    /// that is done. `speaker` says what went wrong. False where the change
    /// was not made, or is no longer the panel's to tell of.
    async fn change(&'static self, spot: &Spot, name: &str, args: Value, speaker: Speaker) -> bool {
        {
            let mut st = self.state.lock();
            if st.busy {
                return false;
            }
            st.busy = true;
            if speaker == Speaker::Action {
                st.messages.clear_banner(Instant::now());
            }
        }
        self.render_if_visible();
        let outcome = self.ask(&spot.place, name, args).await;
        self.state.lock().busy = false;
        let told = self.shows(&spot.place)
            && (speaker != Speaker::Limit || self.current_selected_client() == Some(spot.client));
        let done = outcome.is_ok();
        if let Err(e) = outcome {
            if told {
                self.say(speaker, e.message, ERROR_TTL);
            }
        }
        self.follow(&spot.place);
        told && done
    }

    /// Edits the gateway as `expected` has it, or as it was last seen.
    async fn edit(
        &'static self,
        spot: &Spot,
        edit: gateway::Edit,
        expected: Option<String>,
        speaker: Speaker,
    ) -> bool {
        let Some(seen) = &spot.seen.gateway else {
            return false;
        };
        // Choosing a provider writes the client's own files while nothing
        // else does.
        let writes = matches!(&edit, gateway::Edit::Select { .. }) && !seen.running;
        let args = json!({
            "clientId": spot.client,
            "edit": edit,
            "expectedRevision": expected.as_ref().unwrap_or(&seen.revision),
            "expectedConfigRevision": spot.seen.config_revision.as_ref().filter(|_| writes),
        });
        self.change(spot, "update_gateway", args, speaker).await
    }

    async fn act_on(&'static self, spot: Spot, action: GatewayAction) {
        let edit = match action {
            GatewayAction::ToggleGatewayPower => return self.toggle_power(&spot).await,
            GatewayAction::CancelWait { request_id } => {
                return self.cancel_wait(&spot, request_id).await;
            }
            GatewayAction::RefreshQuota { id } => return self.refresh_quota(&spot, &id).await,
            GatewayAction::SelectProvider { id } => return self.select_provider(&spot, id).await,
            GatewayAction::ResetProvider { id } => {
                let edit = gateway::Edit::Reset { id };
                if self.edit(&spot, edit, None, Speaker::Action).await {
                    self.set_notice("已重置熔断".into());
                }
                return;
            }
            GatewayAction::SaveProviderLimit {
                id,
                kind,
                value,
                expected_revision,
            } => {
                return self
                    .save_limit(&spot, id, kind, &value, expected_revision)
                    .await;
            }
            GatewayAction::ReorderProviders {
                ids,
                expected_revision,
            } => {
                let edit = gateway::Edit::Reorder { ids };
                let taken = self.edit(&spot, edit, expected_revision, Speaker::Action);
                if !taken.await {
                    self.state.lock().order_back_seq += 1;
                    self.render_if_visible();
                }
                return;
            }
            GatewayAction::ToggleGatewayMode => {
                let Some(gateway) = &spot.seen.gateway else {
                    return;
                };
                let mode = if gateway.mode == "auto" {
                    "manual"
                } else {
                    "auto"
                };
                gateway::Edit::Mode { mode: mode.into() }
            }
            GatewayAction::ToggleProviderPolicy { id, field } => {
                let Some(p) = spot.provider(&id) else {
                    return;
                };
                let (handoff_after_compaction, take_new_threads) = match field {
                    Policy::HandoffAfterCompaction => (Some(!p.handoff_after_compaction), None),
                    Policy::TakeNewThreads => (None, Some(!p.take_new_threads)),
                };
                gateway::Edit::TakeoverProvider {
                    id,
                    handoff_after_compaction,
                    take_new_threads,
                }
            }
            GatewayAction::ToggleProviderQueue { id } => {
                let Some(p) = spot.provider(&id) else {
                    return;
                };
                gateway::Edit::QueueProvider {
                    id,
                    queued: !p.queued,
                }
            }
        };
        self.edit(&spot, edit, None, Speaker::Action).await;
    }

    async fn toggle_power(&'static self, spot: &Spot) {
        let Some(seen) = &spot.seen.gateway else {
            return;
        };
        let first = spot.seen.attach_first.as_ref();
        if let Some(name) = first.or(seen.unattached.as_ref()) {
            return self.ask_to_attach(spot.client, name).await;
        }
        let on = !seen.running && !spot.seen.recovery_pending;
        let mut args = json!({
            "clientId": spot.client,
            "expectedConfigRevision": spot.seen.config_revision,
        });
        if on {
            args["expectedRevision"] = seen.revision.as_str().into();
        }
        let name = if on { "start_gateway" } else { "stop_gateway" };
        if self.change(spot, name, args, Speaker::Action).await && spot.place == Place::Here {
            self.set_notice(power_notice(spot.client, on));
        }
    }

    /// Taking in a client's configuration has a page of its own.
    async fn ask_to_attach(&'static self, client: ClientId, name: &str) {
        let page = Some("gateway".into());
        let app = self.app.clone();
        match crate::open_main(app, page, None, Some(client), None, None).await {
            Ok(()) => self.set_notice(format!("请先在主窗口导入并接入 {name}")),
            Err(e) => self.set_error(e.message),
        }
    }

    async fn select_provider(&'static self, spot: &Spot, id: String) {
        // How the choice takes effect is told by what the gateway was doing.
        // A server words that itself.
        let before = match spot.place {
            Place::Here => {
                let r = self.app.state::<Arc<Runtime>>();
                r.gateway(spot.client).try_view().ok()
            }
            Place::Server { .. } => None,
        };
        let edit = gateway::Edit::Select { id };
        if self.edit(spot, edit, None, Speaker::Action).await {
            if let Some(view) = before {
                self.set_notice(select_notice(
                    spot.client,
                    view.running || view.pi_only,
                    view.official_login == Some(true),
                ));
            }
        }
    }

    async fn save_limit(
        &'static self,
        spot: &Spot,
        id: String,
        kind: LimitKind,
        value: &str,
        expected: Option<String>,
    ) {
        let max = match validate_limit_input(value) {
            Ok(max) => max,
            Err(message) => return self.say(Speaker::Limit, message.into(), ERROR_TTL),
        };
        let edit = match kind {
            LimitKind::Rpm => gateway::Edit::RpmProvider { id, max_rpm: max },
            LimitKind::Concurrency => gateway::Edit::ConcurrencyProvider {
                id,
                max_concurrency: max,
            },
        };
        self.state.lock().messages.hush(&Speaker::Limit);
        if self.edit(spot, edit, expected, Speaker::Limit).await {
            self.state.lock().limit_close_seq += 1;
            self.render_if_visible();
        }
    }

    async fn cancel_wait(&'static self, spot: &Spot, request_id: String) {
        let waiting = request_id.clone();
        self.state.lock().cancelling_waits.insert(waiting);
        self.render_if_visible();
        let args = json!({ "clientId": spot.client, "requestId": request_id });
        let outcome = self.ask(&spot.place, "cancel_gateway_wait", args).await;
        self.state.lock().cancelling_waits.remove(&request_id);
        if self.shows(&spot.place) {
            match outcome {
                Ok(how) => {
                    self.set_notice(interrupted_notice(how.as_str().unwrap_or_default()).into());
                }
                Err(e) => self.set_error(e.message),
            }
        }
        self.follow(&spot.place);
    }

    async fn refresh_quota(&'static self, spot: &Spot, id: &str) {
        if spot.place == Place::Here {
            if let Some(key) = self.quota_key(spot.client, id) {
                self.query_quota(key, true);
            }
            return;
        }
        let args = json!({ "clientId": spot.client, "providerId": id, "force": true });
        let outcome = self.ask(&spot.place, "query_provider_quota", args).await;
        if let Err(e) = outcome {
            if self.shows(&spot.place) {
                self.set_error(e.message);
            }
        }
        self.follow(&spot.place);
    }

    fn toggle_freeze(&'static self, at: &At) {
        let Some(place) = self.place(at) else {
            return;
        };
        let frozen = {
            let mut st = self.state.lock();
            let card = match &place {
                Place::Here => {
                    let r = self.app.state::<Arc<Runtime>>();
                    derive_freeze_card(Some(&r.gateway.freeze_gate().view()))
                }
                Place::Server { .. } => {
                    match st.server.as_ref().filter(|answer| answer.place == place) {
                        Some(answer) => answer.snapshot.freeze.clone(),
                        None => return,
                    }
                }
            };
            if card.disabled || st.freeze_busy {
                return;
            }
            st.freeze_busy = true;
            card.frozen
        };
        self.render_if_visible();
        tauri::async_runtime::spawn(async move {
            let args = json!({ "frozen": !frozen });
            let outcome = self.ask(&place, "set_gateway_frozen", args).await;
            self.state.lock().freeze_busy = false;
            if let Err(e) = outcome {
                if self.shows(&place) {
                    self.set_error(e.message);
                }
            }
            self.follow(&place);
        });
    }

    fn toggle_clamshell(&'static self) {
        let (enabled, revision) = {
            let mut st = self.state.lock();
            if st.power_busy {
                return;
            }
            let Some(state) = st.power_state.clone() else {
                return;
            };
            st.power_busy = true;
            st.power_error = None;
            (!state.enabled, state.revision)
        };
        self.render_if_visible();
        tauri::async_runtime::spawn(async move {
            let r = self.app.state::<Arc<Runtime>>().inner().clone();
            // The shared path publishes the new state or the error to this
            // panel and the main window alike.
            let set = crate::commands::set_clamshell(&self.app, &r, enabled, revision).await;
            self.state.lock().power_busy = false;
            match set {
                Ok(next) if next.enabled => self.set_notice("已开启合盖不休眠".into()),
                Ok(_) => self.set_notice("已恢复电池休眠设置".into()),
                Err(_) => self.render_if_visible(),
            }
            self.bump_power_wake();
        });
    }

    /// Dials the server shown again where it is away; what is there but could
    /// not be read is read again.
    fn retry(&'static self, at: &At) {
        match self.place(at) {
            Some(Place::Server { id, .. }) if !self.server_reachable() => {
                self.select_instance(id);
            }
            Some(_) => {
                self.state.lock().server_error = None;
                self.prepare();
                self.render_if_visible();
            }
            None => {}
        }
    }

    fn select_instance(&'static self, id: String) {
        let Some(service) = self
            .app
            .try_state::<Arc<instances::Service>>()
            .map(|service| service.inner().clone())
        else {
            return;
        };
        let revision = {
            let mut st = self.state.lock();
            let Some(revision) = st.instances.as_ref().map(|s| s.revision.clone()) else {
                return;
            };
            if st.instance_busy {
                return;
            }
            st.instance_busy = true;
            st.messages.clear_banner(Instant::now());
            revision
        };
        self.render_if_visible();
        tauri::async_runtime::spawn(async move {
            // The same instance again is how an offline one is retried.
            let selected = service.select(&revision, &id).await;
            self.state.lock().instance_busy = false;
            // On a failure too: the list may be what was stale.
            if let Ok(state) = service.state() {
                self.keep_instances(&state);
            }
            if let Err(e) = selected {
                self.set_error(e.message);
            }
            self.show_instances();
        });
    }

    fn force_quit(&'static self, target: process_control::Target) {
        let label = match target {
            process_control::Target::Codex => "codex",
            process_control::Target::Claude => "claude",
            // The panel has no control for it.
            process_control::Target::Agy => return,
        };
        {
            let mut st = self.state.lock();
            if st.quit_busy.is_some() {
                return;
            }
            st.quit_busy = Some(label.into());
        }
        self.render_if_visible();
        tauri::async_runtime::spawn(async move {
            let r = self.app.state::<Arc<Runtime>>().inner().clone();
            let quit = crate::commands::force_quit(&r, target).await;
            self.state.lock().quit_busy = None;
            match quit {
                Ok(out) => {
                    let count = out.terminated;
                    let mut told = match out.failed {
                        0 => format!("已退出 {count} 个进程"),
                        failed => format!("已退出 {count} 个进程，{failed} 个未能退出"),
                    };
                    if out.terminal_cleanup_failed > 0 {
                        let terminals = "部分终端未能安全恢复，请重新打开对应终端";
                        told = format!("{told}；{terminals}");
                    }
                    self.set_notice(told);
                }
                Err(e) => self.set_error(e.message),
            }
        });
    }
}

impl Spot {
    fn provider(&self, id: &str) -> Option<&ProviderCardModel> {
        let gateway = self.seen.gateway.as_ref()?;
        gateway.providers.iter().find(|p| p.id == id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn press(json: &str) -> Press {
        serde_json::from_str(json).unwrap()
    }

    #[test]
    fn a_control_names_the_instance_and_the_client_it_was_used_on() {
        let Press { action, at } =
            press(r#"{"op":"selectProvider","id":"p1","instanceId":"srv-a","clientId":"claude"}"#);
        assert!(matches!(
            action,
            Action::Gateway(GatewayAction::SelectProvider { id }) if id == "p1"
        ));
        assert!(at.instance("srv-a") && at.client(ClientId::Claude));
        // Another was chosen since.
        assert!(!at.instance("srv-b") && !at.instance(instances::LOCAL));
        assert!(!at.client(ClientId::Codex));

        let Press { action, at } = press(r#"{"op":"toggleFreeze","instanceId":"srv-a"}"#);
        assert!(matches!(action, Action::ToggleFreeze));
        assert!(at.instance("srv-a") && at.client(ClientId::Codex));
        assert!(!at.instance("srv-b"));
    }

    #[test]
    fn nothing_is_done_to_an_instance_while_another_is_being_reached() {
        for held in [
            r#"{"op":"toggleFreeze"}"#,
            r#"{"op":"toggleClamshell"}"#,
            r#"{"op":"forceQuit","target":"codex"}"#,
            r#"{"op":"retry"}"#,
            r#"{"op":"toggleGatewayPower"}"#,
            r#"{"op":"cancelWait","requestId":"w1"}"#,
            r#"{"op":"reorderProviders","ids":["p1"]}"#,
        ] {
            assert!(press(held).action.operates(), "{held}");
        }
        // The panel itself is there to be left, and to be told of the switch.
        for free in [
            r#"{"op":"closePanel"}"#,
            r#"{"op":"panelVisibility","visible":false}"#,
            r#"{"op":"togglePinned"}"#,
            r#"{"op":"openMain"}"#,
            r#"{"op":"dismissError"}"#,
            r#"{"op":"selectInstance","id":"local"}"#,
        ] {
            assert!(!press(free).action.operates(), "{free}");
        }
    }

    #[test]
    fn the_client_a_control_is_about_is_its_own_to_name() {
        let Press { action, .. } = press(r#"{"op":"selectClient","clientId":"pi"}"#);
        assert!(matches!(
            action,
            Action::SelectClient {
                client_id: ClientId::Pi
            }
        ));
        let Press { action, .. } =
            press(r#"{"op":"openMain","page":"logs","providerId":"p1","clientId":"grok"}"#);
        assert!(matches!(
            action,
            Action::OpenMain {
                page: Some(page),
                provider_id: Some(provider),
                client_id: Some(ClientId::Grok),
                event_id: None,
                provider_action: None,
            } if page == "logs" && provider == "p1"
        ));
        assert!(matches!(
            press(r#"{"op":"openMain"}"#).action,
            Action::OpenMain { page: None, .. }
        ));
    }

    #[test]
    fn what_a_providers_menu_sends_is_known_for_what_it_is() {
        let Press { action, at } = press(
            r#"{"op":"toggleProviderQueue","id":"p1","instanceId":"local","clientId":"codex"}"#,
        );
        assert!(at.instance(instances::LOCAL) && at.client(ClientId::Codex));
        assert!(matches!(
            action,
            Action::Gateway(GatewayAction::ToggleProviderQueue { id }) if id == "p1"
        ));
        assert!(matches!(
            press(r#"{"op":"resetProvider","id":"p1"}"#).action,
            Action::Gateway(GatewayAction::ResetProvider { id }) if id == "p1"
        ));
        // To the front, up and down are one order each, of all the providers.
        let order = r#"{"op":"reorderProviders","ids":["p3","p1","p2"],"expectedRevision":"r1"}"#;
        assert!(matches!(
            press(order).action,
            Action::Gateway(GatewayAction::ReorderProviders {
                ids,
                expected_revision: Some(revision),
            }) if ids == ["p3", "p1", "p2"] && revision == "r1"
        ));
        let opens = |action: &str| {
            press(&format!(
                r#"{{"op":"openMain","page":"gateway","clientId":"codex",
                "providerId":"p1","providerAction":"{action}"}}"#
            ))
            .action
        };
        use crate::main_window::ProviderAction;
        assert!(matches!(
            opens("edit"),
            Action::OpenMain {
                provider_id: Some(id),
                provider_action: Some(ProviderAction::Edit),
                ..
            } if id == "p1"
        ));
        assert!(matches!(
            opens("testing"),
            Action::OpenMain {
                provider_action: Some(ProviderAction::Testing),
                ..
            }
        ));
    }

    #[test]
    fn a_limit_and_a_policy_name_what_they_change() {
        let limit = r#"{"op":"saveProviderLimit","id":"p1","kind":"rpm","value":"30",
            "expectedRevision":"r1","instanceId":"local","clientId":"codex"}"#;
        assert!(matches!(
            press(limit).action,
            Action::Gateway(GatewayAction::SaveProviderLimit {
                kind: LimitKind::Rpm,
                expected_revision: Some(revision),
                ..
            }) if revision == "r1"
        ));
        let policy = r#"{"op":"toggleProviderPolicy","id":"p1","field":"takeNewThreads"}"#;
        assert!(matches!(
            press(policy).action,
            Action::Gateway(GatewayAction::ToggleProviderPolicy {
                field: Policy::TakeNewThreads,
                ..
            })
        ));
        assert!(serde_json::from_str::<Press>(r#"{"op":"unknown"}"#).is_err());
    }
}
