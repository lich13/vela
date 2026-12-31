//! The main window: when it is made, shown and taken down, how large it is and
//! where it stands, what it is asked to show, and what happened while it was
//! not there to be told.
use crate::errors::code;
#[cfg(target_os = "macos")]
use crate::quick_macos;
use crate::storage::{AppError, Result};
use crate::{
    antigravity, claude_auth, emit_switch_error, events, gateway, notifications, pi_auth, quick,
    Runtime,
};
use parking_lot::Mutex;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};
use tauri::{Emitter, Manager};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub(crate) enum MainWindowPhase {
    #[default]
    Absent,
    Creating,
    Ready,
    Destroying,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum MainTarget {
    Page(String),
    ProviderSettings {
        id: String,
        client_id: gateway::ClientId,
        action: ProviderAction,
    },
    /// The log, at one event or, without one, at what it holds of a platform
    /// or a provider.
    EventLog {
        id: Option<String>,
        client_id: gateway::ClientId,
        provider_id: Option<String>,
    },
    /// What a notification was about, on whichever instance it is.
    Notice(notifications::Target),
}

#[derive(Default)]
pub(crate) struct MainWindowState {
    pub(crate) phase: MainWindowPhase,
    pub(crate) generation: u64,
    pub(crate) want_show: bool,
    pub(crate) pending_target: Option<MainTarget>,
    /// The window was shown before its frontend reported ready.
    pub(crate) shown_early: bool,
}

impl MainWindowState {
    pub(crate) fn request_open(&mut self, target: Option<MainTarget>) -> MainWindowPhase {
        self.want_show = true;
        if let Some(t) = target {
            self.pending_target = Some(t);
        }
        self.phase
    }

    pub(crate) fn begin_creating(&mut self) -> Option<u64> {
        if !self.want_show || self.phase != MainWindowPhase::Absent {
            return None;
        }
        self.phase = MainWindowPhase::Creating;
        self.shown_early = false;
        self.generation += 1;
        Some(self.generation)
    }

    /// What to do with the window its frontend first reports ready. The pages
    /// report again each time they are rebuilt, as on a change of instance,
    /// which must not bring the window forward.
    pub(crate) fn finish_ready(&mut self) -> Option<(bool, Option<MainTarget>)> {
        if self.phase != MainWindowPhase::Creating {
            return None;
        }
        self.phase = MainWindowPhase::Ready;
        Some((self.want_show, self.pending_target.take()))
    }

    pub(crate) fn begin_destroying(&mut self) -> bool {
        self.want_show = false;
        self.pending_target = None;
        if matches!(
            self.phase,
            MainWindowPhase::Absent | MainWindowPhase::Destroying
        ) {
            return false;
        }
        self.phase = MainWindowPhase::Destroying;
        true
    }

    /// Settles a destroy. A `Destroyed` event that arrives after the state
    /// already moved on belongs to the previous window and changes nothing.
    pub(crate) fn on_destroyed(&mut self) -> Option<bool> {
        if self.phase != MainWindowPhase::Destroying {
            return None;
        }
        self.phase = MainWindowPhase::Absent;
        Some(self.want_show)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MainSignal {
    ProviderTests,
    PricingState,
    UsageState,
}

impl MainSignal {
    pub(crate) const fn event_name(self) -> &'static str {
        match self {
            Self::ProviderTests => "provider-tests",
            Self::PricingState => "pricing-state",
            Self::UsageState => "usage-state",
        }
    }
}

pub(crate) struct DrainedMainEvents {
    app_event: Option<events::Change>,
    notification_state: Option<notifications::State>,
    provider_tests: bool,
    pricing_state: bool,
    usage_state: bool,
    config_states: Vec<serde_json::Value>,
    pub(crate) antigravity_auth: Option<antigravity::auth::AntigravityAuthState>,
    pub(crate) claude_auth: Option<claude_auth::ClaudeAuthState>,
    pi_auth: Option<pi_auth::PiAuthState>,
    switch_error: Option<AppError>,
}

#[derive(Default)]
pub(crate) struct PendingMainEvents {
    app_event: Mutex<Option<events::Change>>,
    notification_state: Mutex<Option<notifications::State>>,
    config_states: Mutex<std::collections::BTreeMap<String, serde_json::Value>>,
    antigravity_auth: Mutex<Option<antigravity::auth::AntigravityAuthState>>,
    claude_auth: Mutex<Option<claude_auth::ClaudeAuthState>>,
    pi_auth: Mutex<Option<pi_auth::PiAuthState>>,
    switch_error: Mutex<Option<AppError>>,
    provider_tests: AtomicBool,
    pricing_state: AtomicBool,
    usage_state: AtomicBool,
}

impl PendingMainEvents {
    pub(crate) fn record_switch_error(&self, error: AppError) {
        *self.switch_error.lock() = Some(error);
    }
    pub(crate) fn record_antigravity_auth(&self, state: &antigravity::auth::AntigravityAuthState) {
        let mut slot = self.antigravity_auth.lock();
        let mut next = state.clone();
        next.oauth_added |= slot.as_ref().is_some_and(|s| s.oauth_added);
        *slot = Some(next);
    }
    pub(crate) fn record_claude_auth(&self, state: &claude_auth::ClaudeAuthState) {
        let mut slot = self.claude_auth.lock();
        let mut next = state.clone();
        next.added |= slot.as_ref().is_some_and(|s| s.added);
        *slot = Some(next);
    }
    fn record_pi_auth(&self, state: &pi_auth::PiAuthState) {
        let mut slot = self.pi_auth.lock();
        let mut next = state.clone();
        next.added |= slot.as_ref().is_some_and(|s| s.added);
        *slot = Some(next);
    }
    fn record_signal(&self, signal: MainSignal) {
        match signal {
            MainSignal::ProviderTests => self.provider_tests.store(true, Ordering::Relaxed),
            MainSignal::PricingState => self.pricing_state.store(true, Ordering::Relaxed),
            MainSignal::UsageState => self.usage_state.store(true, Ordering::Relaxed),
        }
    }
    fn record_app_event(&self, change: &events::Change) {
        {
            let mut slot = self.app_event.lock();
            let previous_record = slot.as_ref().and_then(|old| old.record.clone());
            *slot = Some(events::Change {
                record: change.record.clone().or(previous_record),
                error: change.error.clone(),
            });
        }
    }
    fn record_notification_state(&self, state: notifications::State) {
        {
            let mut slot = self.notification_state.lock();
            *slot = Some(state);
        }
    }
    fn record_config_state(&self, key: &str, payload: serde_json::Value) {
        {
            let mut map = self.config_states.lock();
            map.insert(key.to_owned(), payload);
        }
    }
    pub(crate) fn drain(&self) -> DrainedMainEvents {
        let app_event = self.app_event.lock().take();
        let notification_state = self.notification_state.lock().take();
        let switch_error = self.switch_error.lock().take();
        let provider_tests = self.provider_tests.swap(false, Ordering::Relaxed);
        let pricing_state = self.pricing_state.swap(false, Ordering::Relaxed);
        let usage_state = self.usage_state.swap(false, Ordering::Relaxed);
        let config_states = std::mem::take(&mut *self.config_states.lock())
            .into_values()
            .collect();
        DrainedMainEvents {
            antigravity_auth: self.antigravity_auth.lock().take(),
            claude_auth: self.claude_auth.lock().take(),
            pi_auth: self.pi_auth.lock().take(),
            app_event,
            notification_state,
            provider_tests,
            pricing_state,
            usage_state,
            config_states,
            switch_error,
        }
    }
    pub(crate) fn drain_for_window(&self, label: &str) -> Option<DrainedMainEvents> {
        (label == "main").then(|| self.drain())
    }
}

impl Runtime {
    pub(crate) fn mark_window_visible(&self, label: &str, visible: bool) -> bool {
        let slot = match label {
            "main" => &self.shell.window_visible[0],
            "quick" => &self.shell.window_visible[1],
            _ => return visible,
        };
        let was_visible = slot.swap(visible, Ordering::Relaxed);
        if visible && !was_visible {
            self.poll_wake.notify_one();
        }
        was_visible
    }
}

pub(crate) fn main_visible_window(app: &tauri::AppHandle) -> Option<tauri::WebviewWindow> {
    if app
        .try_state::<Arc<Runtime>>()
        .is_some_and(|r| r.shell.main_window.lock().phase != MainWindowPhase::Ready)
    {
        return None;
    }
    app.get_webview_window("main")
        .filter(|w| w.is_visible().unwrap_or(false) && !w.is_minimized().unwrap_or(false))
}

pub(crate) fn emit_if_main_visible<S: serde::Serialize + Clone>(
    app: &tauri::AppHandle,
    signal: MainSignal,
    payload: S,
) {
    if let Some(window) = main_visible_window(app) {
        let _ = window.emit(signal.event_name(), payload);
    } else if let Some(r) = app.try_state::<Arc<Runtime>>() {
        r.shell.pending_main.record_signal(signal);
    }
}

pub(crate) fn emit_main_app_event(app: &tauri::AppHandle, change: &events::Change) {
    if let Some(window) = main_visible_window(app) {
        let _ = window.emit("app-event", change);
    } else if let Some(r) = app.try_state::<Arc<Runtime>>() {
        r.shell.pending_main.record_app_event(change);
    }
}

pub(crate) fn emit_main_notification_state(app: &tauri::AppHandle, state: notifications::State) {
    if let Some(window) = main_visible_window(app) {
        let _ = window.emit("notification-state", state);
    } else if let Some(r) = app.try_state::<Arc<Runtime>>() {
        r.shell.pending_main.record_notification_state(state);
    }
}

pub(crate) fn emit_main_config_state(
    app: &tauri::AppHandle,
    client_key: &str,
    payload: serde_json::Value,
) {
    if let Some(window) = main_visible_window(app) {
        let _ = window.emit("config-state", payload);
    } else if let Some(r) = app.try_state::<Arc<Runtime>>() {
        r.shell
            .pending_main
            .record_config_state(client_key, payload);
    }
}

pub(crate) fn emit_antigravity_auth_state(
    app: &tauri::AppHandle,
    state: &antigravity::auth::AntigravityAuthState,
) {
    if let Some(window) = main_visible_window(app) {
        let _ = window.emit("antigravity-auth-state", state);
        if state.oauth_added {
            let _ = window.emit("switch-notice", "新账号已自动加入切换列表");
        }
    } else if let Some(r) = app.try_state::<Arc<Runtime>>() {
        r.shell.pending_main.record_antigravity_auth(state);
    }
}

/// Tells the main window the Claude accounts, or keeps the latest for when
/// it is shown. The runtime announces a login that newly joined them in a
/// notice of its own, which a hidden window misses: the mark on the state is
/// kept with it, and the notice is said again when the window is shown.
pub(crate) fn emit_claude_auth_state(app: &tauri::AppHandle, state: &claude_auth::ClaudeAuthState) {
    if let Some(window) = main_visible_window(app) {
        let _ = window.emit("claude-auth-state", state);
    } else if let Some(r) = app.try_state::<Arc<Runtime>>() {
        r.shell.pending_main.record_claude_auth(state);
    }
}

/// Tells the main window pi's accounts, or keeps the latest for when it is
/// shown, with the mark of a login that newly joined them, as for Claude's.
pub(crate) fn emit_pi_auth_state(app: &tauri::AppHandle, state: &pi_auth::PiAuthState) {
    if let Some(window) = main_visible_window(app) {
        let _ = window.emit("pi-auth-state", state);
    } else if let Some(r) = app.try_state::<Arc<Runtime>>() {
        r.shell.pending_main.record_pi_auth(state);
    }
}

pub(crate) fn sync_window_on_show(app: &tauri::AppHandle, label: &str) {
    let Some(window) = app.get_webview_window(label) else {
        return;
    };
    let Some(r) = app.try_state::<Arc<Runtime>>() else {
        return;
    };
    if label == "main" && r.shell.main_window.lock().phase != MainWindowPhase::Ready {
        return;
    }
    if label == "quick"
        && app
            .try_state::<quick::Panel>()
            .is_some_and(|p| !p.is_ready())
    {
        return;
    }
    let was_visible = r.mark_window_visible(label, true);
    if let Some(drained) = r.shell.pending_main.drain_for_window(label) {
        if let Some(err) = drained.switch_error {
            let _ = window.emit("switch-error", err);
        }
        if let Some(state) = drained.antigravity_auth {
            let _ = window.emit("antigravity-auth-state", &state);
            if state.oauth_added {
                let _ = window.emit("switch-notice", "新账号已自动加入切换列表");
            }
        }
        if let Some(state) = drained.claude_auth {
            let _ = window.emit("claude-auth-state", &state);
            if state.added {
                let _ = window.emit("switch-notice", claude_auth::ADDED_NOTICE);
            }
        }
        if let Some(state) = drained.pi_auth {
            let _ = window.emit("pi-auth-state", &state);
            if state.added {
                let _ = window.emit("switch-notice", pi_auth::ADDED_NOTICE);
            }
        }
        if let Some(change) = drained.app_event {
            let _ = window.emit("app-event", &change);
        }
        if let Some(state) = drained.notification_state {
            let _ = window.emit("notification-state", state);
        }
        if drained.provider_tests {
            let _ = window.emit(MainSignal::ProviderTests.event_name(), ());
        }
        if drained.pricing_state && was_visible {
            let _ = window.emit(MainSignal::PricingState.event_name(), ());
        }
        if drained.usage_state && was_visible {
            let _ = window.emit(MainSignal::UsageState.event_name(), ());
        }
        for payload in drained.config_states {
            let _ = window.emit("config-state", payload);
        }
    }
    if was_visible {
        return;
    }
    if let Ok(state) = r.state() {
        let _ = window.emit("switch-state", &state);
    }
    if label == "main" {
        let _ = window.emit("usage-state", ());
        let _ = window.emit("pricing-state", ());
    }
    tell_shown(r.gateways(), move |client_id, view| {
        let _ = window.emit("gateway-state", view);
        for quota in view.providers.iter().filter_map(|p| p.quota.as_ref()) {
            let _ = window.emit(
                "provider-quota",
                serde_json::json!({"clientId": client_id, "quota": quota}),
            );
        }
    });
}

/// Has `tell` tell a window just shown of each of `gateways`, in its turn
/// among whoever tells of it. On a thread apart: who has the turn may be
/// waiting for the windows' own, which this is called on.
fn tell_shown(
    gateways: Vec<gateway::Gateway>,
    tell: impl Fn(gateway::ClientId, &gateway::View) + Send + 'static,
) {
    tauri::async_runtime::spawn_blocking(move || {
        for gateway in gateways {
            gateway.tell_view(|view| {
                if let Ok(view) = view {
                    tell(gateway.client_id(), &view);
                }
            });
        }
    });
}

pub(crate) const fn resolve_window_background_color(
    pref_theme: &str,
    system_dark: bool,
) -> tauri::window::Color {
    let is_dark = match pref_theme.as_bytes() {
        b"dark" => true,
        b"light" => false,
        _ => system_dark,
    };
    if is_dark {
        tauri::window::Color(0x1E, 0x1E, 0x1E, 0xFF)
    } else {
        tauri::window::Color(0xF6, 0xF6, 0xF7, 0xFF)
    }
}

#[cfg(windows)]
fn apps_use_dark_theme() -> bool {
    use winreg::{enums::HKEY_CURRENT_USER, RegKey};
    RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize")
        .and_then(|key| key.get_value::<u32, _>("AppsUseLightTheme"))
        .unwrap_or(1)
        == 0
}

fn system_apps_dark() -> bool {
    #[cfg(target_os = "macos")]
    {
        quick_macos::effective_dark()
    }
    #[cfg(windows)]
    {
        apps_use_dark_theme()
    }
}

pub(crate) fn window_background_color_for_theme(pref_theme: &str) -> tauri::window::Color {
    resolve_window_background_color(pref_theme, system_apps_dark())
}

pub(crate) fn window_background_color(app: &tauri::AppHandle) -> tauri::window::Color {
    window_background_color_for_theme(&saved_theme(app))
}

fn saved_theme(app: &tauri::AppHandle) -> String {
    app.try_state::<Arc<Runtime>>()
        .map(|r| r.core.lock().preferences().theme)
        .unwrap_or_else(|| "system".into())
}

/// Has what the system draws of the window follow the theme the pages wear:
/// the sidebar's material and the title bar.
fn wear(window: &tauri::WebviewWindow, theme: &str) {
    #[cfg(target_os = "macos")]
    appearance::wear(window, theme);
    #[cfg(not(target_os = "macos"))]
    let _ = window.set_theme(match theme {
        "dark" => Some(tauri::Theme::Dark),
        "light" => Some(tauri::Theme::Light),
        _ => None,
    });
}

/// The pages tell the theme they wear, a preview in the settings included.
#[tauri::command]
pub(crate) fn set_window_theme(window: tauri::WebviewWindow, theme: String) {
    if window.label() == "main" {
        wear(&window, &theme);
    }
}

/// The accent chosen in the system's settings as `#rrggbb`; none where the
/// system has no such colour for apps, and the pages keep their own.
#[tauri::command]
pub(crate) async fn get_accent_color(app: tauri::AppHandle) -> Option<String> {
    #[cfg(target_os = "macos")]
    {
        let (tell, told) = tokio::sync::oneshot::channel();
        app.run_on_main_thread(move || {
            let _ = tell.send(appearance::accent());
        })
        .ok()?;
        told.await.ok().flatten()
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = app;
        None
    }
}

/// Tells the pages of a change of the system's accent. Runs once, on the main
/// thread; the observer stays for as long as the app does.
#[cfg(target_os = "macos")]
pub(crate) fn watch_accent(app: &tauri::AppHandle) {
    let app = app.clone();
    appearance::watch(move || {
        if let Some(window) = app.get_webview_window("main") {
            let _ = window.emit("accent-color", appearance::accent());
        }
    });
}

#[cfg(target_os = "macos")]
mod appearance {
    use block2::RcBlock;
    use objc2::{class, msg_send, rc::Retained, runtime::AnyObject};
    use objc2_foundation::NSString;

    pub(super) fn wear(window: &tauri::WebviewWindow, theme: &str) {
        let name = match theme {
            "dark" => Some("NSAppearanceNameDarkAqua"),
            "light" => Some("NSAppearanceNameAqua"),
            _ => None,
        };
        let shown = window.clone();
        let _ = window.run_on_main_thread(move || {
            let Ok(window) = shown.ns_window() else {
                return;
            };
            // SAFETY: the window lives while `shown` does, and this is the
            // main thread, where AppKit is to be called. No appearance of its
            // own (nil) has a window follow the system.
            unsafe {
                let appearance: Option<Retained<AnyObject>> = name.and_then(|name| {
                    msg_send![class!(NSAppearance), appearanceNamed: &*NSString::from_str(name)]
                });
                let window = window.cast::<AnyObject>();
                let () = msg_send![window, setAppearance: appearance.as_deref()];
            }
        });
    }

    pub(super) fn accent() -> Option<String> {
        // SAFETY: class methods and getters of NSColor, on the main thread;
        // the components are read of a colour that is in an RGB space.
        let rgb: [f64; 3] = unsafe {
            let accent: Retained<AnyObject> = msg_send![class!(NSColor), controlAccentColor];
            let space: Retained<AnyObject> = msg_send![class!(NSColorSpace), sRGBColorSpace];
            let color: Option<Retained<AnyObject>> =
                msg_send![&*accent, colorUsingColorSpace: &*space];
            let color = color?;
            [
                msg_send![&*color, redComponent],
                msg_send![&*color, greenComponent],
                msg_send![&*color, blueComponent],
            ]
        };
        let [r, g, b] = rgb.map(|v| (v.clamp(0., 1.) * 255.).round() as u8);
        Some(format!("#{r:02x}{g:02x}{b:02x}"))
    }

    pub(super) fn watch(changed: impl Fn() + 'static) {
        let block = RcBlock::new(move |_: *mut AnyObject| changed());
        // SAFETY: the centre copies the block and holds the observer, which is
        // never removed; the main queue runs it on the main thread.
        unsafe {
            let centre: Retained<AnyObject> =
                msg_send![class!(NSNotificationCenter), defaultCenter];
            let queue: Retained<AnyObject> = msg_send![class!(NSOperationQueue), mainQueue];
            let _: Retained<AnyObject> = msg_send![
                &*centre,
                addObserverForName: &*NSString::from_str("NSSystemColorsDidChangeNotification"),
                object: None::<&AnyObject>,
                queue: &*queue,
                usingBlock: &*block
            ];
        }
    }
}

fn emit_main_target(window: &tauri::WebviewWindow, target: MainTarget) {
    match target {
        MainTarget::Page(page) => {
            let _ = window.emit("navigate", page);
        }
        MainTarget::ProviderSettings {
            id,
            client_id,
            action,
        } => {
            let _ = window.emit(
                "provider-settings",
                serde_json::json!({"id": id, "clientId": client_id, "action": action}),
            );
        }
        MainTarget::EventLog {
            id,
            client_id,
            provider_id,
        } => {
            let _ = window.emit(
                "event-log",
                serde_json::json!({"id": id, "clientId": client_id, "providerId": provider_id}),
            );
        }
        MainTarget::Notice(target) => {
            let _ = window.emit("notice-target", target);
        }
    }
}

fn present_main_window(
    app: &tauri::AppHandle,
    window: &tauri::WebviewWindow,
    target: Option<MainTarget>,
) -> Result<()> {
    #[cfg(target_os = "macos")]
    app.set_activation_policy(tauri::ActivationPolicy::Regular)
        .map_err(|_| AppError::new(code::WINDOW, "无法显示主窗口"))?;
    let _ = window.unminimize();
    window
        .show()
        .map_err(|_| AppError::new(code::WINDOW, "无法显示主窗口"))?;
    let _ = window.set_focus();
    let _ = window.emit("app-visibility", true);
    sync_window_on_show(app, "main");
    if let Some(target) = target {
        emit_main_target(window, target);
    }
    Ok(())
}

async fn ensure_main_window(app: &tauri::AppHandle, r: &Arc<Runtime>) -> Result<()> {
    let _guard = r.shell.main_create_lock.lock().await;
    let mut absent_polls = 0u32;
    let gen = loop {
        let notified = r.shell.main_destroyed.notified();
        tokio::pin!(notified);
        notified.as_mut().enable();
        {
            let mut st = r.shell.main_window.lock();
            if !st.want_show || r.quitting.load(Ordering::Relaxed) {
                return Ok(());
            }
            match st.phase {
                MainWindowPhase::Destroying => {
                    // The Destroyed event normally settles this; only a window
                    // that stays gone for a second without one is settled here.
                    if app.get_webview_window("main").is_none() {
                        absent_polls += 1;
                        if absent_polls >= 20 {
                            st.on_destroyed();
                            continue;
                        }
                    } else {
                        absent_polls = 0;
                    }
                }
                MainWindowPhase::Creating => {
                    let shown_early = st.shown_early;
                    drop(st);
                    if shown_early {
                        if let Some(w) = app.get_webview_window("main") {
                            let _ = w.unminimize();
                            let _ = w.show();
                            let _ = w.set_focus();
                        }
                    }
                    return Ok(());
                }
                MainWindowPhase::Ready => {
                    if let Some(w) = app.get_webview_window("main") {
                        let target = st.pending_target.take();
                        drop(st);
                        return present_main_window(app, &w, target);
                    }
                    st.phase = MainWindowPhase::Absent;
                    continue;
                }
                MainWindowPhase::Absent => {
                    let Some(gen) = st.begin_creating() else {
                        return Ok(());
                    };
                    break gen;
                }
            }
        }
        let _ = tokio::time::timeout(std::time::Duration::from_millis(50), notified).await;
    };

    let bg = window_background_color(app);
    let build_app = app.clone();
    let built = tauri::async_runtime::spawn_blocking(move || build(&build_app, bg)).await;

    match built {
        Ok(Ok(_)) => {
            let fallback_app = app.clone();
            let fallback_r = r.clone();
            tauri::async_runtime::spawn(async move {
                tokio::time::sleep(std::time::Duration::from_secs(3)).await;
                let still_creating = {
                    let mut st = fallback_r.shell.main_window.lock();
                    let creating = st.phase == MainWindowPhase::Creating
                        && st.generation == gen
                        && st.want_show;
                    st.shown_early |= creating;
                    creating
                };
                if still_creating {
                    if let Some(w) = fallback_app.get_webview_window("main") {
                        #[cfg(target_os = "macos")]
                        let _ =
                            fallback_app.set_activation_policy(tauri::ActivationPolicy::Regular);
                        let _ = w.show();
                        let _ = w.set_focus();
                    }
                }
            });
            Ok(())
        }
        _ => {
            r.shell.main_window.lock().phase = MainWindowPhase::Absent;
            Err(AppError::new(code::WINDOW, "无法创建主窗口"))
        }
    }
}

/// Makes the window, out of sight until its pages are ready: where it last
/// stood while a display still shows that place, in the middle otherwise.
fn build(
    app: &tauri::AppHandle,
    background: tauri::window::Color,
) -> tauri::Result<tauri::WebviewWindow> {
    let areas: Vec<Area> = app
        .available_monitors()?
        .iter()
        .map(Area::of_monitor)
        .collect();
    let bounds = app
        .try_state::<quick::Panel>()
        .and_then(|panel| panel.snapshot().main_window);
    let (width, height, at) = place(bounds, &areas, unit::TITLE_BAR);
    let builder =
        tauri::WebviewWindowBuilder::new(app, "main", tauri::WebviewUrl::App("index.html".into()))
            .title("Vela")
            .inner_size(width, height)
            .min_inner_size(MIN_SIZE.0, MIN_SIZE.1)
            .center()
            .visible(false);
    // The sidebar is the system's own material, drawn under a page that
    // leaves it bare; elsewhere the page paints all of the window.
    #[cfg(target_os = "macos")]
    let builder = {
        let _ = background;
        builder
            .transparent(true)
            .title_bar_style(tauri::TitleBarStyle::Overlay)
            .hidden_title(true)
            .effects(
                tauri::window::EffectsBuilder::new()
                    .effect(tauri::window::Effect::Sidebar)
                    .build(),
            )
    };
    #[cfg(not(target_os = "macos"))]
    let builder = builder.background_color(background);
    let window = builder.build()?;
    wear(&window, &saved_theme(app));
    if let Some((x, y)) = at {
        let _ = window.set_position(unit::position(x, y));
    }
    Ok(window)
}

const DEFAULT_SIZE: (f64, f64) = (1160., 780.);
const MIN_SIZE: (f64, f64) = (880., 600.);

/// Where the window stands and how large it is. The size is in points; the
/// place is in what the system lays its displays out in: points on macOS,
/// pixels on Windows, where displays differ in scale.
#[derive(Clone, Copy, Debug, PartialEq, serde::Deserialize, serde::Serialize)]
pub(crate) struct Bounds {
    x: f64,
    y: f64,
    width: f64,
    height: f64,
}

/// The part of a display windows may use, in the units of `Bounds`' place,
/// and how many of these a point is.
#[derive(Clone, Copy)]
struct Area {
    x: f64,
    y: f64,
    width: f64,
    height: f64,
    per_point: f64,
}

#[cfg(target_os = "macos")]
mod unit {
    /// The pages reach under it.
    pub(super) const TITLE_BAR: f64 = 0.;
    pub(super) const fn per_point(_scale: f64) -> f64 {
        1.
    }
    pub(super) fn position(x: f64, y: f64) -> tauri::Position {
        tauri::LogicalPosition::new(x, y).into()
    }
}
#[cfg(not(target_os = "macos"))]
mod unit {
    /// What Windows draws above the pages, 31 points, and what the scales in
    /// between round it up by.
    pub(super) const TITLE_BAR: f64 = 32.;
    pub(super) const fn per_point(scale: f64) -> f64 {
        scale
    }
    pub(super) fn position(x: f64, y: f64) -> tauri::Position {
        tauri::PhysicalPosition::new(x, y).into()
    }
}

impl Area {
    fn of_monitor(monitor: &tauri::Monitor) -> Self {
        let scale = monitor.scale_factor();
        let per_point = unit::per_point(scale);
        // What the system reports is in pixels; a place is kept in units.
        let units = per_point / scale;
        let area = monitor.work_area();
        Self {
            x: f64::from(area.position.x) * units,
            y: f64::from(area.position.y) * units,
            width: f64::from(area.size.width) * units,
            height: f64::from(area.size.height) * units,
            per_point,
        }
    }

    /// Whether enough of the window's top would be here to take hold of it.
    fn holds(&self, b: &Bounds) -> bool {
        const GRIP: f64 = 80.;
        let width = b.width * self.per_point;
        let across = (b.x + width).min(self.x + self.width) - b.x.max(self.x);
        across >= GRIP * self.per_point && b.y >= self.y && b.y < self.y + self.height - GRIP
    }
}

/// The size to make the window's pages, under a title bar of `title_bar`
/// points, and the window's place unless it goes to the middle.
fn place(last: Option<Bounds>, areas: &[Area], title_bar: f64) -> (f64, f64, Option<(f64, f64)>) {
    let room = |a: &Area| (a.width / a.per_point, a.height / a.per_point - title_bar);
    let fit = |width: f64, height: f64, room: (f64, f64)| {
        (
            width.min(room.0).max(MIN_SIZE.0),
            height.min(room.1).max(MIN_SIZE.1),
        )
    };
    let sane = last.filter(|b| [b.x, b.y, b.width, b.height].iter().all(|v| v.is_finite()));
    // Whether a display still shows the place is asked of the window as it
    // would be made there.
    let back = sane.and_then(|b| {
        areas.iter().find_map(|a| {
            let (width, height) = fit(b.width, b.height, room(a));
            let there = a.holds(&Bounds { width, height, ..b });
            there.then_some((width, height, Some((b.x, b.y))))
        })
    });
    back.unwrap_or_else(|| {
        // Which display the middle is of is not known: it is to fit any.
        let any = areas
            .iter()
            .map(room)
            .fold((f64::INFINITY, f64::INFINITY), |a, b| {
                (a.0.min(b.0), a.1.min(b.1))
            });
        let size = sane.map_or(DEFAULT_SIZE, |b| (b.width, b.height));
        let (width, height) = fit(size.0, size.1, any);
        (width, height, None)
    })
}

/// Keeps where the window stands for the next time it is made. One that fills
/// a display or is out of sight says nothing of where it is wanted.
pub(crate) fn remember_bounds(app: &tauri::AppHandle) {
    let Some(w) = app.get_webview_window("main") else {
        return;
    };
    if w.is_minimized().unwrap_or(true)
        || w.is_fullscreen().unwrap_or(true)
        || w.is_maximized().unwrap_or(true)
    {
        return;
    }
    let (Ok(at), Ok(size), Ok(scale)) = (w.outer_position(), w.inner_size(), w.scale_factor())
    else {
        return;
    };
    let units = unit::per_point(scale) / scale;
    let size = size.to_logical::<f64>(scale);
    if let Some(panel) = app.try_state::<quick::Panel>() {
        panel.remember_main_window(Bounds {
            x: f64::from(at.x) * units,
            y: f64::from(at.y) * units,
            width: size.width,
            height: size.height,
        });
    }
}

/// Repaints what shows before a page does, as the theme changes. On macOS the
/// main window has the sidebar's material there, which follows the system.
pub(crate) fn repaint_windows(app: &tauri::AppHandle, theme: &str) {
    let background = window_background_color_for_theme(theme);
    for label in ["main", "quick"] {
        if cfg!(target_os = "macos") && label == "main" {
            continue;
        }
        if let Some(w) = app.get_webview_window(label) {
            let _ = w.set_background_color(Some(background));
        }
    }
}

pub(crate) fn destroy_main_window(app: &tauri::AppHandle) -> Result<()> {
    let Some(r) = app.try_state::<Arc<Runtime>>() else {
        return Ok(());
    };
    let previous = {
        let mut st = r.shell.main_window.lock();
        let previous = st.phase;
        if !st.begin_destroying() {
            return Ok(());
        }
        previous
    };
    if let Some(w) = app.get_webview_window("main") {
        remember_bounds(app);
        if w.destroy().is_err() {
            r.shell.main_window.lock().phase = previous;
            return Err(AppError::new(code::WINDOW, "无法关闭主窗口"));
        }
        r.mark_window_visible("main", false);
        r.grok.cancel_grok_import(None);
        r.core.lock().exchange_clear();
    } else {
        on_main_window_destroyed(app);
    }
    #[cfg(target_os = "macos")]
    let _ = app.set_activation_policy(tauri::ActivationPolicy::Accessory);
    Ok(())
}

pub(crate) fn on_main_window_destroyed(app: &tauri::AppHandle) {
    let Some(r) = app.try_state::<Arc<Runtime>>().map(|s| s.inner().clone()) else {
        return;
    };
    let Some(want_show) = r.shell.main_window.lock().on_destroyed() else {
        return;
    };
    r.mark_window_visible("main", false);
    r.grok.cancel_grok_import(None);
    r.core.lock().exchange_clear();
    let reopen = want_show && !r.quitting.load(Ordering::Relaxed);
    r.shell.main_destroyed.notify_waiters();
    if reopen {
        let handle = app.clone();
        tauri::async_runtime::spawn(async move {
            if let Err(e) = ensure_main_window(&handle, &r).await {
                emit_switch_error(&handle, e);
            }
        });
    } else {
        #[cfg(target_os = "macos")]
        let _ = app.set_activation_policy(tauri::ActivationPolicy::Accessory);
    }
}

pub(crate) fn show(app: &tauri::AppHandle, page: Option<&str>) -> Result<()> {
    open(app, page.map(|p| MainTarget::Page(p.to_owned())))
}
/// Opens the window for the notification the user clicked.
pub(crate) fn open_target(app: &tauri::AppHandle, target: Option<notifications::Target>) {
    if let Err(e) = open(app, target.map(MainTarget::Notice)) {
        emit_switch_error(app, e);
    }
}
fn open(app: &tauri::AppHandle, target: Option<MainTarget>) -> Result<()> {
    notifications::on_manual_open(app);
    let Some(r) = app.try_state::<Arc<Runtime>>().map(|s| s.inner().clone()) else {
        return Ok(());
    };
    let phase = r.shell.main_window.lock().request_open(target);
    if phase == MainWindowPhase::Ready {
        if let Some(w) = app.get_webview_window("main") {
            let target = r.shell.main_window.lock().pending_target.take();
            return present_main_window(app, &w, target);
        }
        r.shell.main_window.lock().phase = MainWindowPhase::Absent;
    }
    let handle = app.clone();
    tauri::async_runtime::spawn(async move {
        if let Err(e) = ensure_main_window(&handle, &r).await {
            emit_switch_error(&handle, e);
        }
    });
    Ok(())
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum ProviderAction {
    #[default]
    Settings,
    Testing,
    Edit,
}

pub(crate) fn valid_main_page(page: &str) -> bool {
    [
        "overview", "gateway", "usage", "logs", "accounts", "config", "settings",
    ]
    .contains(&page)
}

/// What the window is asked for. The log comes first: a provider named with it
/// is what the log is looked at for, not one to edit.
fn target(
    page: Option<String>,
    provider_id: Option<String>,
    client_id: Option<gateway::ClientId>,
    event_id: Option<String>,
    provider_action: Option<ProviderAction>,
) -> Result<Option<MainTarget>> {
    if let Some(id) = &event_id {
        uuid::Uuid::parse_str(id).map_err(|_| AppError::new(code::EVENT, "日志标识无效"))?;
    }
    let logs = page.as_deref() == Some("logs");
    if event_id.is_some() || (logs && (provider_id.is_some() || client_id.is_some())) {
        return Ok(Some(MainTarget::EventLog {
            id: event_id,
            client_id: client_id.unwrap_or_default(),
            provider_id,
        }));
    }
    if let Some(id) = provider_id {
        return Ok(Some(MainTarget::ProviderSettings {
            id,
            client_id: client_id.unwrap_or_default(),
            action: provider_action.unwrap_or_default(),
        }));
    }
    Ok(page.map(MainTarget::Page))
}

#[tauri::command]
pub(crate) async fn open_main(
    app: tauri::AppHandle,
    page: Option<String>,
    provider_id: Option<String>,
    client_id: Option<gateway::ClientId>,
    event_id: Option<String>,
    provider_action: Option<ProviderAction>,
) -> Result<()> {
    if page.as_deref().is_some_and(|p| !valid_main_page(p)) {
        return Err(AppError::new(code::WINDOW, "无效页面"));
    }
    let target = target(page, provider_id, client_id, event_id, provider_action)?;
    quick::hide_quick(app.clone())?;
    notifications::on_manual_open(&app);
    let Some(r) = app.try_state::<Arc<Runtime>>().map(|s| s.inner().clone()) else {
        return Ok(());
    };
    let phase = r.shell.main_window.lock().request_open(target);
    if phase == MainWindowPhase::Ready {
        if let Some(w) = app.get_webview_window("main") {
            let pending = r.shell.main_window.lock().pending_target.take();
            return present_main_window(&app, &w, pending);
        }
        r.shell.main_window.lock().phase = MainWindowPhase::Absent;
    }
    ensure_main_window(&app, &r).await
}

#[tauri::command]
pub(crate) fn close_main(app: tauri::AppHandle, window: tauri::WebviewWindow) -> Result<()> {
    if window.label() != "main" {
        return Ok(());
    }
    destroy_main_window(&app)
}

#[tauri::command]
pub(crate) async fn frontend_ready(
    app: tauri::AppHandle,
    window: tauri::WebviewWindow,
    r: tauri::State<'_, Arc<Runtime>>,
) -> Result<()> {
    if window.label() != "main" {
        return Ok(());
    }
    let Some((want_show, target)) = r.shell.main_window.lock().finish_ready() else {
        return Ok(());
    };
    if !want_show {
        destroy_main_window(&app)?;
        return Ok(());
    }
    present_main_window(&app, &window, target)
}

/// The frontend received a close request and now owns the decision.
#[tauri::command]
pub(crate) fn ack_main_close(window: tauri::WebviewWindow, r: tauri::State<'_, Arc<Runtime>>) {
    if window.label() == "main" {
        r.shell.main_close_ack.store(
            r.shell.main_close_seq.load(Ordering::Relaxed),
            Ordering::Relaxed,
        );
    }
}

const MAIN_CLOSE_ACK_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(2);

/// Asks the pages of the window whether it may go: they take it from there. A
/// crashed or hung page cannot answer; `unanswered` is then what happens.
fn ask_to_leave(
    app: &tauri::AppHandle,
    r: &Arc<Runtime>,
    question: serde_json::Value,
    unanswered: impl FnOnce(&tauri::AppHandle) + Send + 'static,
) {
    let seq = r.shell.main_close_seq.fetch_add(1, Ordering::Relaxed) + 1;
    let _ = app.emit("main-close-requested", question);
    let app = app.clone();
    let r = r.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(MAIN_CLOSE_ACK_TIMEOUT).await;
        if r.shell.main_close_seq.load(Ordering::Relaxed) == seq
            && r.shell.main_close_ack.load(Ordering::Relaxed) < seq
        {
            unanswered(&app);
        }
    });
}

/// Quits from the menu bar. The window may hold an edit, and requests may be
/// under way: its pages ask, where they are there to be seen, and answer with
/// `quit_app` or keep the app.
pub(crate) fn ask_to_quit(app: &tauri::AppHandle) {
    let quit = |app: &tauri::AppHandle| crate::quit(app, &app.state::<Arc<Runtime>>());
    let Some(window) = main_visible_window(app) else {
        return quit(app);
    };
    let _ = window.set_focus();
    ask_to_leave(
        app,
        &app.state::<Arc<Runtime>>(),
        serde_json::json!({ "quit": true }),
        quit,
    );
}

/// The window was asked to close: its pages answer, as they may hold an edit.
pub(crate) fn close_requested(w: &tauri::Window, api: &tauri::CloseRequestApi, visible: bool) {
    let r = w.state::<Arc<Runtime>>();
    if w.label() != "main" || r.quitting.load(Ordering::Relaxed) {
        return;
    }
    api.prevent_close();
    let phase = r.shell.main_window.lock().phase;
    match phase {
        MainWindowPhase::Ready => ask_to_leave(
            w.app_handle(),
            r.inner(),
            serde_json::json!({ "hidden": !visible }),
            |app| {
                let _ = destroy_main_window(app);
            },
        ),
        MainWindowPhase::Creating => {
            let _ = destroy_main_window(w.app_handle());
        }
        MainWindowPhase::Absent | MainWindowPhase::Destroying => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{exit_request, ExitRequest};

    #[test]
    fn allows_usage_and_all_primary_pages_while_rejecting_unknown_pages() {
        for page in [
            "overview", "gateway", "usage", "logs", "accounts", "config", "settings",
        ] {
            assert!(valid_main_page(page), "{page} should be allowed");
        }
        assert!(!valid_main_page("invalid"));
    }

    #[test]
    fn pending_main_events_coalesce_while_hidden_and_drain_once_on_show() {
        let pending = PendingMainEvents::default();
        pending.record_signal(MainSignal::ProviderTests);
        pending.record_signal(MainSignal::ProviderTests);
        pending.record_signal(MainSignal::PricingState);
        pending.record_signal(MainSignal::UsageState);
        pending.record_signal(MainSignal::UsageState);
        pending.record_config_state(
            "claude",
            serde_json::json!({"clientId":"claude","revision":"r1","guarded":false}),
        );
        pending.record_config_state(
            "claude",
            serde_json::json!({"clientId":"claude","revision":"r2","guarded":true}),
        );
        pending.record_config_state(
            "antigravity",
            serde_json::json!({"clientId":"antigravity","revision":"a1","guarded":false}),
        );
        pending.record_app_event(&events::Change {
            record: None,
            error: Some("first".into()),
        });
        pending.record_app_event(&events::Change {
            record: None,
            error: Some("second".into()),
        });
        pending.record_notification_state(crate::notifications::State {
            permission: "granted".into(),
            error: None,
            delivery: crate::notifications::Delivery::Pending,
        });
        pending.record_notification_state(crate::notifications::State {
            permission: "granted".into(),
            error: None,
            delivery: crate::notifications::Delivery::Accepted,
        });

        let drained = pending.drain();
        assert!(drained.provider_tests);
        assert!(drained.pricing_state);
        assert!(drained.usage_state);
        assert_eq!(drained.app_event.unwrap().error.as_deref(), Some("second"));
        assert_eq!(
            drained.notification_state,
            Some(crate::notifications::State {
                permission: "granted".into(),
                error: None,
                delivery: crate::notifications::Delivery::Accepted,
            })
        );
        assert_eq!(drained.config_states.len(), 2);
        assert!(drained
            .config_states
            .iter()
            .any(|v| v["clientId"] == "claude" && v["revision"] == "r2" && v["guarded"] == true));
        assert!(drained
            .config_states
            .iter()
            .any(|v| v["clientId"] == "antigravity" && v["revision"] == "a1"));

        let drained_again = pending.drain();
        assert!(drained_again.app_event.is_none());
        assert!(drained_again.notification_state.is_none());
        assert!(!drained_again.provider_tests);
        assert!(!drained_again.pricing_state);
        assert!(!drained_again.usage_state);
        assert!(drained_again.config_states.is_empty());
    }

    #[test]
    fn hidden_main_window_buffers_notification_state_without_leaking_to_quick_window() {
        let pending = PendingMainEvents::default();
        pending.record_notification_state(crate::notifications::State {
            permission: "granted".into(),
            error: None,
            delivery: crate::notifications::Delivery::Pending,
        });
        pending.record_notification_state(crate::notifications::State {
            permission: "denied".into(),
            error: Some("请在系统设置开启通知".into()),
            delivery: crate::notifications::Delivery::Failed,
        });
        pending.record_app_event(&events::Change {
            record: None,
            error: Some("background-notice".into()),
        });

        // Showing the quick window must not consume notification_state or app_event buffered for main.
        assert!(pending.drain_for_window("quick").is_none());

        // Showing the main window replays the latest notification_state and app_event.
        let main_drained = pending
            .drain_for_window("main")
            .expect("main window should drain pending notifications");
        assert_eq!(
            main_drained.notification_state,
            Some(crate::notifications::State {
                permission: "denied".into(),
                error: Some("请在系统设置开启通知".into()),
                delivery: crate::notifications::Delivery::Failed,
            })
        );
        let replayed_event = main_drained
            .app_event
            .expect("app_event should be replayed");
        assert_eq!(replayed_event.error.as_deref(), Some("background-notice"));
        assert!(pending
            .drain_for_window("main")
            .unwrap()
            .notification_state
            .is_none());
    }

    #[test]
    fn an_exit_request_goes_through_quit_only_before_the_app_leaves() {
        let restart = Some(tauri::RESTART_EXIT_CODE);
        // An update stops the gateways, marks the app as leaving and then
        // restarts it: that must not turn into a second quit.
        assert_eq!(exit_request(true, false, restart), ExitRequest::Allow);
        assert_eq!(exit_request(true, false, Some(0)), ExitRequest::Allow);
        assert_eq!(exit_request(true, false, None), ExitRequest::Allow);
        assert_eq!(exit_request(false, false, restart), ExitRequest::Allow);
        assert_eq!(exit_request(false, false, Some(0)), ExitRequest::Quit);
        assert_eq!(exit_request(false, false, None), ExitRequest::Stay);
        // While it installs, only its restart ends the app.
        assert_eq!(exit_request(true, true, None), ExitRequest::Stay);
        assert_eq!(exit_request(true, true, Some(0)), ExitRequest::Stay);
        assert_eq!(exit_request(true, true, restart), ExitRequest::Allow);
    }

    #[test]
    fn a_log_asked_for_by_provider_or_platform_opens_the_log_and_not_an_editor() {
        let id = "00000000-0000-4000-8000-000000000099";
        let ask = |page: Option<&str>, provider: Option<&str>, client, event: Option<&str>| {
            target(
                page.map(Into::into),
                provider.map(Into::into),
                client,
                event.map(Into::into),
                None,
            )
        };
        let log = |id: Option<&str>, provider: Option<&str>, client_id| {
            Some(MainTarget::EventLog {
                id: id.map(Into::into),
                client_id,
                provider_id: provider.map(Into::into),
            })
        };
        let claude = gateway::ClientId::Claude;
        assert_eq!(
            ask(Some("logs"), Some("p1"), Some(claude), Some(id)).unwrap(),
            log(Some(id), Some("p1"), claude)
        );
        assert_eq!(
            ask(Some("logs"), Some("p1"), Some(claude), None).unwrap(),
            log(None, Some("p1"), claude)
        );
        assert_eq!(
            ask(Some("logs"), None, Some(claude), None).unwrap(),
            log(None, None, claude)
        );
        assert_eq!(
            ask(Some("logs"), None, None, None).unwrap(),
            Some(MainTarget::Page("logs".into()))
        );
        // Named with any other page, or with none, a provider is one to edit.
        assert!(matches!(
            ask(Some("gateway"), Some("p1"), Some(claude), None).unwrap(),
            Some(MainTarget::ProviderSettings { .. })
        ));
        assert!(ask(Some("logs"), None, None, Some("not an id")).is_err());
    }

    #[test]
    fn the_window_returns_to_where_it_stood_only_while_a_display_shows_it() {
        let main = Area {
            x: 0.,
            y: 25.,
            width: 1512.,
            height: 920.,
            per_point: 1.,
        };
        let side = Area { x: 1512., ..main };
        assert_eq!(place(None, &[main], 0.), (1160., 780., None));
        let last = Bounds {
            x: 1700.,
            y: 60.,
            width: 1200.,
            height: 800.,
        };
        assert_eq!(
            place(Some(last), &[main, side], 0.),
            (1200., 800., Some((1700., 60.)))
        );
        // The display it was on is gone: the size stays, in the middle.
        assert_eq!(place(Some(last), &[main], 0.), (1200., 800., None));
        // No larger than the display, and no smaller than it can be used at.
        let small = Area {
            width: 1024.,
            height: 640.,
            ..main
        };
        assert_eq!(place(None, &[small], 0.), (1024., 640., None));
        let tiny = Bounds {
            x: 10.,
            y: 40.,
            width: 10.,
            height: 10.,
        };
        assert_eq!(
            place(Some(tiny), &[main], 0.),
            (880., 600., Some((10., 40.)))
        );
        assert_eq!(
            place(
                Some(Bounds {
                    x: f64::NAN,
                    ..last
                }),
                &[main],
                0.
            ),
            (1160., 780., None)
        );
        // A display at twice the scale, laid out in pixels.
        let dense = Area {
            x: 0.,
            y: 0.,
            width: 2560.,
            height: 1600.,
            per_point: 2.,
        };
        assert_eq!(place(None, &[dense], 0.), (1160., 780., None));
    }

    #[test]
    fn a_window_shown_is_told_of_a_gateway_after_what_is_being_told_of_it() {
        let dir = tempfile::tempdir().unwrap();
        let gateway = gateway::Gateway::new(dir.path().join("data")).unwrap();
        let told = Arc::new(Mutex::new(Vec::new()));
        let (done, was_told) = std::sync::mpsc::channel();
        let older = gateway.revision();
        gateway.tell_view(|view| {
            let told_shown = told.clone();
            tell_shown(vec![gateway.clone()], move |_, view| {
                told_shown.lock().push(view.revision.clone());
                done.send(()).unwrap();
            });
            // As long as the window could be told ahead of this.
            let _ = was_told.recv_timeout(std::time::Duration::from_millis(100));
            let added = gateway::form(serde_json::json!({
                "baseUrl": "https://a.example.invalid", "token": "fixture-token",
            }));
            gateway.edit(added, &older, dir.path()).unwrap();
            told.lock().push(view.unwrap().revision);
        });
        let _ = was_told.recv_timeout(std::time::Duration::from_secs(10));
        assert_ne!(gateway.revision(), older);
        assert_eq!(*told.lock(), [older, gateway.revision()]);
    }

    #[test]
    fn a_window_made_smaller_for_its_display_is_still_shown_by_it() {
        let left = Area {
            x: -1920.,
            y: 0.,
            width: 1920.,
            height: 1040.,
            per_point: 1.,
        };
        let main = Area {
            x: 0.,
            width: 1280.,
            ..left
        };
        let last = Bounds {
            x: -1800.,
            y: 60.,
            width: 2200.,
            height: 800.,
        };
        assert_eq!(
            place(Some(last), &[main, left], 0.),
            (1920., 800., Some((-1800., 60.)))
        );
        // Only as wide as it was would it have reached the display left.
        assert_eq!(place(Some(last), &[main], 0.), (1280., 800., None));
    }

    #[test]
    fn the_title_bar_has_its_part_of_the_display() {
        let area = Area {
            x: 0.,
            y: 0.,
            width: 1366.,
            height: 728.,
            per_point: 1.,
        };
        assert_eq!(place(None, &[area], 32.), (1160., 696., None));
        // Beside a display that stands on end, it is still this one's middle.
        let upright = Area {
            x: 1366.,
            width: 1080.,
            height: 1880.,
            ..area
        };
        assert_eq!(place(None, &[area, upright], 32.), (1080., 696., None));
        let last = Bounds {
            x: 40.,
            y: 0.,
            width: 1200.,
            height: 728.,
        };
        assert_eq!(
            place(Some(last), &[area], 32.),
            (1200., 696., Some((40., 0.)))
        );
        // It is of points, as the window is, where the display is in pixels.
        let dense = Area {
            width: 2732.,
            height: 1456.,
            per_point: 2.,
            ..area
        };
        assert_eq!(place(None, &[dense], 32.), (1160., 696., None));
    }

    #[test]
    fn window_background_color_prioritizes_saved_theme_over_system() {
        let dark = tauri::window::Color(0x1E, 0x1E, 0x1E, 0xFF);
        let light = tauri::window::Color(0xF6, 0xF6, 0xF7, 0xFF);
        assert_eq!(resolve_window_background_color("dark", false), dark);
        assert_eq!(resolve_window_background_color("light", true), light);
        assert_eq!(resolve_window_background_color("system", true), dark);
        assert_eq!(resolve_window_background_color("system", false), light);
    }

    #[test]
    fn main_window_state_machine_preserves_target_and_blocks_recreate_until_destroyed() {
        let mut st = MainWindowState::default();
        let target = MainTarget::ProviderSettings {
            id: "p1".into(),
            client_id: gateway::ClientId::Claude,
            action: ProviderAction::Testing,
        };
        assert_eq!(
            st.request_open(Some(target.clone())),
            MainWindowPhase::Absent
        );
        let gen1 = st.begin_creating().expect("should enter Creating");
        assert_eq!(gen1, 1);
        assert_eq!(st.phase, MainWindowPhase::Creating);

        // A bare show(app, None) (e.g. Dock Reopen) while Creating must NOT overwrite target!
        assert_eq!(st.request_open(None), MainWindowPhase::Creating);
        assert_eq!(
            st.finish_ready(),
            Some((true, Some(target))),
            "frontend_ready must receive preserved ProviderSettings target"
        );
        assert_eq!(st.phase, MainWindowPhase::Ready);
        // The pages rebuilt in a window already shown do not present it again.
        assert_eq!(st.finish_ready(), None);
        assert_eq!(st.phase, MainWindowPhase::Ready);

        // Destroy and request reopen before WindowEvent::Destroyed completes.
        assert!(st.begin_destroying());
        assert_eq!(st.phase, MainWindowPhase::Destroying);
        let log_target = MainTarget::EventLog {
            id: Some("00000000-0000-4000-8000-000000000099".into()),
            client_id: gateway::ClientId::Codex,
            provider_id: Some("p1".into()),
        };
        assert_eq!(
            st.request_open(Some(log_target.clone())),
            MainWindowPhase::Destroying
        );
        assert!(
            st.begin_creating().is_none(),
            "must not build second main WebView before Destroyed"
        );
        assert_eq!(
            st.on_destroyed(),
            Some(true),
            "Destroyed must report queued reopen request"
        );
        assert_eq!(st.phase, MainWindowPhase::Absent);
        let gen2 = st
            .begin_creating()
            .expect("should recreate after Destroyed");
        assert_eq!(gen2, 2);
        // A late Destroyed event from the previous window must not reset the new one.
        assert_eq!(st.on_destroyed(), None);
        assert_eq!(st.phase, MainWindowPhase::Creating);
        assert_eq!(st.finish_ready(), Some((true, Some(log_target))));

        // Buffered switch_error drains once for main and never leaks to quick.
        let pending = PendingMainEvents::default();
        pending.record_switch_error(AppError::new("CONFLICT", "恢复冲突"));
        assert!(pending.drain_for_window("quick").is_none());
        let drained = pending.drain_for_window("main").unwrap();
        assert_eq!(
            drained.switch_error.as_ref().map(|e| e.message.as_str()),
            Some("恢复冲突")
        );
        assert!(pending
            .drain_for_window("main")
            .unwrap()
            .switch_error
            .is_none());
    }
}
