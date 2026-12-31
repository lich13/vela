#[cfg(all(feature = "desktop", not(any(target_os = "macos", windows))))]
compile_error!("The Vela desktop app supports only macOS and Windows");

mod account_store;
mod agent_update;
mod antigravity;
#[cfg(feature = "desktop")]
use crate::errors::code;
mod auth_cache;
mod claude_auth;
mod cleanup_spool;
#[cfg(feature = "desktop")]
mod commands;
mod configuration;
mod core;
mod download;
mod errors;
mod event_raw;
mod events;
mod exchange_template;
#[cfg(test)]
mod exchange_template_tests;
mod gateway;
#[cfg(feature = "desktop")]
mod i18n;
#[cfg(feature = "desktop")]
mod instances;
// macOS keeps logins in its keychain; the cached read is tested everywhere.
#[cfg(any(target_os = "macos", test))]
mod keychain;
#[cfg(feature = "desktop")]
mod links;
mod locks;
mod login;
#[cfg(feature = "desktop")]
mod main_window;
mod migrations;
mod models_dev;
mod notice;
#[cfg(feature = "desktop")]
mod notice_links;
#[cfg(feature = "desktop")]
mod notifications;
mod official;
mod pi_auth;
mod pi_config;
mod pi_version;
#[cfg(feature = "desktop")]
mod power;
#[cfg(feature = "desktop")]
#[cfg(target_os = "macos")]
mod power_macos;
// Ending a client's processes is written for macOS and Windows only.
#[cfg(any(target_os = "macos", windows))]
mod process_control;
mod provider_testing;
#[cfg(feature = "desktop")]
mod quick;
#[cfg(feature = "desktop")]
#[cfg(target_os = "macos")]
mod quick_macos;
mod quick_model;
#[cfg(feature = "desktop")]
mod remote;
mod rpc;
mod runtime;
#[cfg(unix)]
pub mod server;
#[cfg(feature = "desktop")]
mod ssh_hosts;
#[cfg(feature = "desktop")]
mod startup;
#[cfg(feature = "desktop")]
#[cfg(target_os = "macos")]
mod startup_macos;
mod storage;
#[cfg(feature = "desktop")]
#[cfg(target_os = "macos")]
mod tray_macos;
#[cfg(feature = "desktop")]
mod tray_quota;
mod tray_quota_rpc;
#[cfg(feature = "desktop")]
mod update;
mod usage;
// Only the server speaks it so far, and Windows has none.
#[cfg_attr(not(unix), allow(dead_code))]
mod wire;
#[cfg(feature = "desktop")]
use core::ViewState;
#[cfg(feature = "desktop")]
pub(crate) use main_window::{
    emit_antigravity_auth_state, emit_if_main_visible, emit_main_app_event, emit_main_config_state,
    emit_main_notification_state, main_visible_window, open_main, show, sync_window_on_show,
    MainSignal,
};
#[cfg(feature = "desktop")]
use main_window::{
    emit_claude_auth_state, emit_pi_auth_state, MainWindowPhase, MainWindowState, PendingMainEvents,
};
#[cfg(feature = "desktop")]
use parking_lot::Mutex;
pub(crate) use runtime::Runtime;
#[cfg(feature = "desktop")]
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};
use storage::{AppError, Result};
// Only macOS has an application menu; the tray's is built in `tray_quota`.
#[cfg(all(feature = "desktop", target_os = "macos"))]
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
#[cfg(feature = "desktop")]
use tauri::{
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
    Emitter, Manager,
};

/// What only the desktop app keeps beside the services: its windows, the
/// sign-ins it hosts and the system features it drives.
#[cfg(feature = "desktop")]
pub(crate) struct Shell {
    imports: Mutex<links::Imports>,
    login: Mutex<login::Session>,
    startup: startup::Service,
    force_quitting: AtomicBool,
    power: power::Service,
    window_visible: [AtomicBool; 2],
    pending_main: PendingMainEvents,
    main_window: Mutex<MainWindowState>,
    main_create_lock: tokio::sync::Mutex<()>,
    main_destroyed: tokio::sync::Notify,
    /// Close requests sent to the frontend and the latest one it acknowledged.
    main_close_seq: std::sync::atomic::AtomicU64,
    main_close_ack: std::sync::atomic::AtomicU64,
}
#[cfg(feature = "desktop")]
impl Shell {
    pub(crate) fn new() -> Self {
        Self {
            imports: Mutex::new(links::Imports::default()),
            login: Mutex::new(Default::default()),
            startup: startup::Service::new(),
            force_quitting: AtomicBool::new(false),
            power: power::Service::new(),
            window_visible: [AtomicBool::new(false), AtomicBool::new(false)],
            pending_main: PendingMainEvents::default(),
            main_window: Mutex::new(MainWindowState::default()),
            main_create_lock: tokio::sync::Mutex::new(()),
            main_destroyed: tokio::sync::Notify::new(),
            main_close_seq: Default::default(),
            main_close_ack: Default::default(),
        }
    }
}

/// A freeze that was done in less was seen to end by whoever asked for it.
#[cfg(feature = "desktop")]
const SEEN_TO_END: std::time::Duration = std::time::Duration::from_secs(5);
/// Has the lid setting do what the freeze of every client asks of it, and says
/// when the machine may sleep. The helper may ask for an authorization
/// meanwhile, which is asked for once a freeze. Tells whether it is settled.
#[cfg(feature = "desktop")]
fn follow_freeze(app: &tauri::AppHandle, step: power::Step) -> bool {
    let r = app.state::<Arc<Runtime>>();
    let gate = r.gateway.freeze_gate();
    let asked = std::cell::Cell::new(true);
    let holds = || {
        asked.set(step.holds(&gate));
        asked.get()
    };
    let result = match step {
        power::Step::Close { .. } => r.shell.power.disable_if_enabled(holds),
        power::Step::Restore => r.shell.power.restore(holds),
    };
    let failed = result.is_err();
    match result {
        Ok(Some(state)) => {
            #[cfg(target_os = "macos")]
            {
                quick_macos::push_power_state(app, state.clone());
                quick_macos::push_power_error(app, None);
            }
            let _ = app.emit("clamshell-state", state);
            let _ = app.emit("clamshell-error", Option::<AppError>::None);
        }
        Ok(None) => {}
        Err(err) => {
            #[cfg(target_os = "macos")]
            quick_macos::push_power_error(app, Some(err.message.clone()));
            let _ = app.emit("clamshell-error", Some(err));
        }
    }
    let held = asked.get() && step.holds(&gate);
    if let power::Step::Close { waited, .. } = step {
        if !failed && held && waited > SEEN_TO_END {
            notifications::of_freeze(app, notice::Reason::FreezeDone, None);
        }
    }
    failed || held
}

/// The desktop end of the runtime's sink: visible windows, the tray and the
/// native panel.
#[cfg(feature = "desktop")]
struct Host {
    app: tauri::AppHandle,
    #[cfg(windows)]
    tray_dark: Mutex<Option<bool>>,
    /// The machines this app lets control it are told every event too.
    #[cfg(target_os = "macos")]
    control: Arc<server::Control>,
}
#[cfg(feature = "desktop")]
impl runtime::Sink for Host {
    fn emit(&self, event: runtime::Event<'_>) {
        use runtime::Event;
        #[cfg(target_os = "macos")]
        self.control.tell(&event);
        let app = &self.app;
        let name = event.name();
        match &event {
            Event::State(state) => {
                notifications::preferences_changed(app, &state.preferences);
                if let Some(tray) = app.tray_by_id("switch") {
                    let _ = tray.set_tooltip(Some(tray_tooltip_text(state)));
                }
                for window in visible_windows(app) {
                    let _ = window.emit(name, state);
                }
                #[cfg(target_os = "macos")]
                quick_macos::accounts_changed(app, state.error.clone());
            }
            Event::Error(error) => emit_switch_error(app, (*error).clone()),
            Event::StartupError(error) => {
                #[cfg(target_os = "macos")]
                quick_macos::notify_state_changed(app);
                let _ = app.emit(name, error);
            }
            Event::Gateway(view) => {
                for window in visible_windows(app) {
                    let _ = window.emit(name, view);
                }
                #[cfg(target_os = "macos")]
                quick_macos::gateway_changed(app, view);
            }
            Event::Freeze(view) => {
                notifications::freeze_changed(app, view);
                for window in visible_windows(app) {
                    let _ = window.emit(name, view);
                }
                #[cfg(target_os = "macos")]
                quick_macos::on_freeze_changed(app);
            }
            #[cfg_attr(not(target_os = "macos"), allow(unused_variables))]
            Event::Quota { client_id, .. } => {
                for window in visible_windows(app) {
                    let _ = window.emit(name, &event);
                }
                #[cfg(target_os = "macos")]
                quick_macos::quota_changed(*client_id);
            }
            Event::Config(state) => {
                emit_main_config_state(app, &state["clientId"].to_string(), (*state).clone())
            }
            Event::AntigravityAuth(state) => emit_antigravity_auth_state(app, state),
            Event::ClaudeAuth(state) => emit_claude_auth_state(app, state),
            Event::PiAuth(state) => emit_pi_auth_state(app, state),
            Event::Notice(message) => emit_switch_notice(app, *message),
            Event::Notify(sent) => notifications::hear(app, instances::LOCAL, (*sent).clone()),
            Event::Journal(change) => emit_main_app_event(app, change),
            Event::ProviderTests => emit_if_main_visible(app, MainSignal::ProviderTests, ()),
            Event::Usage => emit_if_main_visible(app, MainSignal::UsageState, ()),
            Event::Pricing => emit_if_main_visible(app, MainSignal::PricingState, ()),
            // A page that was hidden reads the periods again when it is shown.
            Event::AntigravityQuota { changed } | Event::PiQuota { changed } => {
                if *changed {
                    if let Some(window) = main_visible_window(app) {
                        let _ = window.emit(name, serde_json::json!({ "changed": true }));
                    }
                }
            }
        }
    }
    fn attentive(&self) -> bool {
        #[cfg(target_os = "macos")]
        if self.control.listened_to() {
            return true;
        }
        has_visible_ui(&self.app)
    }
    fn sign_ins(&self) -> runtime::SignIns {
        let Some(r) = self.app.try_state::<Arc<Runtime>>() else {
            return Default::default();
        };
        let codex = r.shell.login.lock().state.clone();
        let active = login_active(&codex);
        runtime::SignIns {
            codex: active,
            codex_account: codex.target_account_id.filter(|_| active),
        }
    }
    fn reminds(&self) -> bool {
        true
    }
    fn still_frozen(&self, client: gateway::ClientId) {
        notifications::of_freeze(&self.app, notice::Reason::StillFrozen, Some(client));
    }
    fn tick(&self) {
        #[cfg(windows)]
        {
            let dark = tray_is_dark();
            let mut last = self.tray_dark.lock();
            if *last != Some(dark) {
                if let Some(tray) = self.app.tray_by_id("switch") {
                    let bytes = if dark {
                        include_bytes!("../icons/tray-white.png").as_slice()
                    } else {
                        include_bytes!("../icons/tray-black.png").as_slice()
                    };
                    if let Ok(image) = tauri::image::Image::from_bytes(bytes) {
                        if tray.set_icon(Some(image)).is_ok() {
                            *last = Some(dark);
                        }
                    }
                }
            }
        }
    }
}

/// The items of the menu bar that this app answers itself. The tray's menu has
/// a quit of its own, which asks nothing.
#[cfg(feature = "desktop")]
const MENU_SETTINGS: &str = "app-settings";
#[cfg(feature = "desktop")]
const MENU_QUIT: &str = "app-quit";
/// The menu bar, in the language shown: what Tauri would put there by itself
/// is in English.
#[cfg(feature = "desktop")]
#[cfg(target_os = "macos")]
fn application_menu(app: &tauri::AppHandle) -> tauri::Result<Menu<tauri::Wry>> {
    use i18n::tr;
    use tauri::menu::{Submenu, HELP_SUBMENU_ID, WINDOW_SUBMENU_ID};
    type Item = PredefinedMenuItem<tauri::Wry>;
    let line = || Item::separator(app);
    let close = || Item::close_window(app, Some(&tr!("关闭窗口")));
    Menu::with_items(
        app,
        &[
            &Submenu::with_items(
                app,
                "Vela",
                true,
                &[
                    &Item::about(app, Some(&tr!("关于 Vela")), None)?,
                    &line()?,
                    // The page takes the shortcut first; see `useShortcuts`.
                    &MenuItem::with_id(
                        app,
                        MENU_SETTINGS,
                        tr!("设置…"),
                        true,
                        Some("CmdOrCtrl+,"),
                    )?,
                    &line()?,
                    &Item::services(app, Some(&tr!("服务")))?,
                    &line()?,
                    &Item::hide(app, Some(&tr!("隐藏 Vela")))?,
                    &Item::hide_others(app, Some(&tr!("隐藏其他")))?,
                    &line()?,
                    // The native predefined Quit calls NSApplication.terminate
                    // directly. Use our command so configuration restoration
                    // can finish (or report a conflict).
                    &MenuItem::with_id(
                        app,
                        MENU_QUIT,
                        tr!("退出 Vela"),
                        true,
                        Some("CmdOrCtrl+Q"),
                    )?,
                ],
            )?,
            &Submenu::with_items(app, tr!("文件"), true, &[&close()?])?,
            &Submenu::with_items(
                app,
                tr!("编辑"),
                true,
                &[
                    &Item::undo(app, Some(&tr!("撤销")))?,
                    &Item::redo(app, Some(&tr!("重做")))?,
                    &line()?,
                    &Item::cut(app, Some(&tr!("剪切")))?,
                    &Item::copy(app, Some(&tr!("拷贝")))?,
                    &Item::paste(app, Some(&tr!("粘贴")))?,
                    &Item::select_all(app, Some(&tr!("全选")))?,
                ],
            )?,
            &Submenu::with_items(
                app,
                tr!("显示"),
                true,
                &[&Item::fullscreen(app, Some(&tr!("进入全屏幕")))?],
            )?,
            // AppKit knows these two by what Tauri calls them.
            &Submenu::with_id_and_items(
                app,
                WINDOW_SUBMENU_ID,
                tr!("窗口"),
                true,
                &[
                    &Item::minimize(app, Some(&tr!("最小化")))?,
                    &Item::maximize(app, Some(&tr!("缩放")))?,
                    &line()?,
                    &close()?,
                ],
            )?,
            &Submenu::with_id_and_items(app, HELP_SUBMENU_ID, tr!("帮助"), true, &[])?,
        ],
    )
}
/// Makes again, in the language just chosen, what was made with its text in
/// it. The main window's page loads itself again.
#[cfg(feature = "desktop")]
fn show_language(app: &tauri::AppHandle, r: &Runtime) {
    // The tray's tooltip comes with the account state.
    let _ = r.refresh();
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || {
        let app = &handle;
        let _ = app.state::<Arc<tray_quota::Tray>>().speak();
        #[cfg(target_os = "macos")]
        {
            if let Ok(menu) = application_menu(app) {
                let _ = app.set_menu(menu);
            }
            quick_macos::notify_state_changed(app);
        }
        #[cfg(not(target_os = "macos"))]
        quick::Panel::speak(app);
    });
}
#[cfg(feature = "desktop")]
fn login_active(s: &login::LoginState) -> bool {
    ["starting", "waiting", "cancelling"].contains(&s.phase.as_str())
}
#[cfg(feature = "desktop")]
pub(crate) fn visible_windows(app: &tauri::AppHandle) -> Vec<tauri::WebviewWindow> {
    let main_ready = app
        .try_state::<Arc<Runtime>>()
        .is_none_or(|r| r.shell.main_window.lock().phase == MainWindowPhase::Ready);
    let quick_ready = app.try_state::<quick::Panel>().is_none_or(|p| p.is_ready());
    ["main", "quick"]
        .into_iter()
        .filter(|&name| (name == "main" && main_ready) || (name == "quick" && quick_ready))
        .filter_map(|name| app.get_webview_window(name))
        .filter(|w| w.is_visible().unwrap_or(false) && !w.is_minimized().unwrap_or(false))
        .collect()
}
#[cfg(feature = "desktop")]
pub(crate) fn has_visible_ui(app: &tauri::AppHandle) -> bool {
    #[cfg(target_os = "macos")]
    if quick_macos::is_visible() {
        return true;
    }
    !visible_windows(app).is_empty()
}
#[cfg(feature = "desktop")]
pub(crate) fn emit_switch_notice(app: &tauri::AppHandle, message: impl Into<String>) {
    let message = message.into();
    #[cfg(target_os = "macos")]
    quick_macos::push_notice(app, message.clone());
    let _ = app.emit("switch-notice", message);
}
#[cfg(feature = "desktop")]
pub(crate) fn emit_switch_error(app: &tauri::AppHandle, error: AppError) {
    #[cfg(target_os = "macos")]
    quick_macos::push_error(app, error.message.clone());
    if let Some(r) = app.try_state::<Arc<Runtime>>() {
        if r.shell.main_window.lock().phase != MainWindowPhase::Ready {
            r.shell.pending_main.record_switch_error(error.clone());
        }
    }
    let _ = app.emit("switch-error", error);
}
#[cfg(feature = "desktop")]
#[tauri::command]
async fn check_for_updates(
    app: tauri::AppHandle,
    updates: tauri::State<'_, Arc<update::Service>>,
) -> Result<update::Info> {
    updates.check(&app).await
}
#[cfg(feature = "desktop")]
#[tauri::command]
fn open_update_release() -> Result<()> {
    update::open_releases()
}

#[cfg(feature = "desktop")]
fn tray_tooltip_text(state: &ViewState) -> String {
    let current = state.accounts.iter().find(|a| a.current).map_or_else(
        || i18n::tr!("未保存账号"),
        |a| tray_quota::shown_name(&a.name),
    );
    format!("Vela · {current}")
}

/// Runs a shared command on this machine. What the command changes reaches
/// the windows through the runtime's sink; only what belongs to the windows
/// themselves is done here.
#[cfg(feature = "desktop")]
#[tauri::command]
async fn call(
    app: tauri::AppHandle,
    r: tauri::State<'_, Arc<Runtime>>,
    name: String,
    args: serde_json::Value,
) -> Result<serde_json::Value> {
    if rpc::internal(&name) {
        return Err(rpc::unsupported());
    }
    let result = rpc::call(r.inner(), &name, args).await?;
    if name == "set_preferences" {
        let preferences = r.core.lock().preferences();
        if preferences.system_notifications {
            notifications::on_manual_open(&app);
        }
        main_window::repaint_windows(&app, &preferences.theme);
        #[cfg(target_os = "macos")]
        app.state::<Arc<server::Control>>()
            .set(r.inner(), preferences.remote_control)?;
        // Last: the window that asked goes over to the language only where
        // nothing failed, and the menus go with it.
        if i18n::choose(&preferences.language) {
            show_language(&app, r.inner());
        }
    }
    Ok(result)
}

#[cfg(feature = "desktop")]
#[tauri::command]
async fn get_startup(r: tauri::State<'_, Arc<Runtime>>) -> Result<startup::View> {
    let r = r.inner().clone();
    tauri::async_runtime::spawn_blocking(move || r.shell.startup.view())
        .await
        .map_err(|_| AppError::new(code::STARTUP, "读取启动设置失败"))?
}
#[cfg(feature = "desktop")]
#[tauri::command]
async fn set_startup(r: tauri::State<'_, Arc<Runtime>>, enabled: bool) -> Result<startup::View> {
    let r = r.inner().clone();
    tauri::async_runtime::spawn_blocking(move || r.shell.startup.update(enabled))
        .await
        .map_err(|_| AppError::new(code::STARTUP, "更新启动设置失败"))?
}
#[cfg(feature = "desktop")]
#[tauri::command]
fn get_login(r: tauri::State<'_, Arc<Runtime>>) -> Result<login::LoginState> {
    Ok(r.shell.login.lock().state.clone())
}
#[cfg(feature = "desktop")]
#[tauri::command]
fn start_login(
    app: tauri::AppHandle,
    r: tauri::State<'_, Arc<Runtime>>,
    mode: String,
    target_account_id: Option<String>,
    expected_credential_revision: Option<String>,
) -> Result<login::LoginState> {
    if !["browser", "device"].contains(&mode.as_str()) {
        return Err(AppError::new(code::LOGIN_MODE, "登录方式无效"));
    }
    let prefs = r.core.lock().preferences();
    let cli = login::resolve_cli(&prefs.cli_path)?;
    let target = match target_account_id.as_deref() {
        Some(id) if mode == "device" => Some(r.core.lock().login_target(
            id,
            expected_credential_revision.as_deref().unwrap_or_default(),
        )?),
        Some(_) => {
            return Err(AppError::new(
                code::LOGIN_MODE,
                "指定账号刷新请使用设备码登录",
            ))
        }
        None => None,
    };
    let mut session = r.shell.login.lock();
    // Read under the session's lock, which an update takes to see that no
    // sign-in runs once it has marked the app as leaving.
    if r.quit_pending.load(Ordering::Relaxed) || r.quitting.load(Ordering::Relaxed) {
        return Err(AppError::new(code::LOGIN_BUSY, "Vela 正在退出"));
    }
    if login_active(&session.state) {
        return Err(AppError::new(code::LOGIN_BUSY, "已有登录正在进行"));
    }
    let (tx, rx) = tokio::sync::oneshot::channel();
    session.cancel = Some(tx);
    session.state = login::LoginState {
        phase: "starting".into(),
        mode: mode.clone(),
        message: "正在启动官方登录…".into(),
        target_account_id: target_account_id.clone(),
        ..Default::default()
    };
    let initial = session.state.clone();
    drop(session);
    r.poll_wake.notify_one();
    let runtime = r.inner().clone();
    tauri::async_runtime::spawn(async move {
        let (sender, mut events) = tokio::sync::mpsc::channel(8);
        let task = login::run(&cli, &mode, rx, sender);
        tokio::pin!(task);
        let result = loop {
            tokio::select! {
                           Some(mut state) = events.recv() => {
                               {
            let mut s = runtime.shell.login.lock();
                                   // Buffered CLI prompts must not revive a cancelled session.
                                   if s.cancel.is_some() {
                                       state.target_account_id = target_account_id.clone();
                                       s.state = state.clone();
                                       let _ = app.emit("login-state", state);
                                   }
                               }
                           },
                           result = &mut task => break result,
                       }
        };
        let _connection_guard = runtime.official_tx.lock().await;
        let mut final_state = match result {
            Ok(Some(raw)) => match (|| -> Result<bool> {
                let s = runtime.shell.login.lock();
                if s.cancel.is_none() {
                    return Err(AppError::new(code::LOGIN_CANCELLED, "登录已取消"));
                }
                let mut c = runtime.core.lock();
                match target.as_ref() {
                    Some(target) => c.complete_target_login(&raw, target),
                    None => c.complete_login(&raw),
                }
            })() {
                Ok(updated) => login::LoginState {
                    phase: "success".into(),
                    mode: mode.clone(),
                    message: if target.is_some() {
                        "指定账号凭据已更新"
                    } else if updated {
                        "当前账号凭据已更新"
                    } else {
                        "账号已添加，选择后即可切换"
                    }
                    .into(),
                    ..Default::default()
                },
                Err(e) => login::LoginState {
                    phase: "error".into(),
                    mode: mode.clone(),
                    message: e.message,
                    ..Default::default()
                },
            },
            Ok(None) => login::LoginState {
                phase: "cancelled".into(),
                mode: mode.clone(),
                message: "登录已取消".into(),
                ..Default::default()
            },
            Err(e) => login::LoginState {
                phase: "error".into(),
                mode: mode.clone(),
                message: e.message,
                ..Default::default()
            },
        };
        final_state.target_account_id = target_account_id;
        {
            let mut s = runtime.shell.login.lock();
            s.state = final_state.clone();
            s.cancel = None;
        }
        let _ = app.emit("login-state", final_state);
        let _ = runtime.refresh();
        if runtime.quitting.load(Ordering::Relaxed) {
            app.exit(0);
        }
    });
    Ok(initial)
}
#[cfg(feature = "desktop")]
#[tauri::command]
fn cancel_login(r: tauri::State<'_, Arc<Runtime>>) -> Result<()> {
    let mut s = r.shell.login.lock();
    if let Some(tx) = s.cancel.take() {
        let _ = tx.send(());
        s.state.phase = "cancelling".into();
    }
    Ok(())
}
#[cfg(feature = "desktop")]
#[tauri::command]
fn open_login_url(r: tauri::State<'_, Arc<Runtime>>) -> Result<()> {
    let s = r.shell.login.lock();
    let url = s
        .state
        .auth_url
        .as_ref()
        .or(s.state.url.as_ref())
        .ok_or_else(|| AppError::new(code::LOGIN_URL, "登录链接尚未生成"))?;
    open::that(url).map_err(|_| AppError::new(code::OPEN, "无法打开浏览器"))
}
#[cfg(feature = "desktop")]
#[tauri::command]
fn copy_login_value(
    app: tauri::AppHandle,
    r: tauri::State<'_, Arc<Runtime>>,
    kind: login::CopyKind,
) -> Result<()> {
    use tauri_plugin_clipboard_manager::ClipboardExt;
    r.shell
        .login
        .lock()
        .copy_value(kind, |value| app.clipboard().write_text(value))
}
/// Stops the gateways for leaving, once `quit_pending` is set. When that
/// fails the app runs on as it was.
#[cfg(feature = "desktop")]
async fn prepare_exit(r: &Runtime) -> Result<()> {
    if let Err(e) = r.stop_gateways().await {
        r.quit_pending.store(false, Ordering::Relaxed);
        return Err(e);
    }
    r.quitting.store(true, Ordering::Relaxed);
    r.poll_wake.notify_one();
    Ok(())
}
/// Marks the app as leaving for an update, as `quit` does before it stops the
/// gateways. It is refused, with nothing changed, while the app already
/// leaves or a sign-in runs: a sign-in that ends while the app leaves exits
/// it, which would cut the update short.
#[cfg(feature = "desktop")]
pub(crate) fn claim_exit_for_update(r: &Runtime) -> Result<()> {
    if r.quit_pending.swap(true, Ordering::Relaxed) {
        return Err(AppError::new(code::UPDATE, "Vela 正在退出"));
    }
    if login_active(&r.shell.login.lock().state) {
        r.quit_pending.store(false, Ordering::Relaxed);
        return Err(AppError::new(
            code::UPDATE,
            "请先完成或取消正在进行的登录，再更新",
        ));
    }
    Ok(())
}
#[cfg(feature = "desktop")]
fn quit(app: &tauri::AppHandle, r: &Arc<Runtime>) {
    if r.quit_pending.swap(true, Ordering::Relaxed) {
        return;
    }
    let runtime = r.clone();
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        if let Err(e) = prepare_exit(&runtime).await {
            emit_switch_error(&app, e);
            let _ = show(&app, Some("gateway"));
            return;
        }
        {
            let mut s = runtime.shell.login.lock();
            if let Some(tx) = s.cancel.take() {
                let _ = tx.send(());
                return;
            }
            if login_active(&s.state) {
                return;
            }
        }
        app.exit(0);
    });
}
/// The main window lets the app go, asked before a quit from the menu bar.
#[cfg(feature = "desktop")]
#[tauri::command]
fn quit_app(window: tauri::WebviewWindow, r: tauri::State<'_, Arc<Runtime>>) {
    if window.label() == "main" {
        quit(window.app_handle(), r.inner());
    }
}
#[cfg(feature = "desktop")]
#[tauri::command]
fn reveal_provider_token(
    window: tauri::WebviewWindow,
    client_id: gateway::ClientId,
    provider_id: String,
    expected_revision: String,
    quota_access: Option<bool>,
    r: tauri::State<'_, Arc<Runtime>>,
) -> Result<String> {
    let gateway = r.gateway(client_id);
    if quota_access == Some(true) {
        gateway.reveal_quota_access_token(window.label(), &provider_id, &expected_revision)
    } else {
        gateway.reveal_provider_token(window.label(), &provider_id, &expected_revision)
    }
}
/// The `Host` aliases of this user's SSH configuration, for the manage
/// dialog to choose from. Names only, and none when there is no home.
#[cfg(feature = "desktop")]
#[tauri::command]
fn list_ssh_hosts() -> Vec<String> {
    dirs::home_dir()
        .map(|home| ssh_hosts::list(&home))
        .unwrap_or_default()
}
#[cfg(feature = "desktop")]
#[cfg(windows)]
fn tray_is_dark() -> bool {
    use winreg::{enums::HKEY_CURRENT_USER, RegKey};
    RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize")
        .and_then(|key| key.get_value::<u32, _>("SystemUsesLightTheme"))
        .unwrap_or(0)
        == 0
}
/// The argument of the Windows uninstaller's run before it deletes `~/.vela`.
#[cfg(feature = "desktop")]
pub const UNINSTALL_CLEANUP_ARG: &str = "--vela-uninstall-cleanup";
/// Hands every client's settings back without opening the app, and answers
/// with the exit code: 0 only when no client is left pointing at the gateway.
/// `~/.vela` holds what the clients are restored from, so the uninstaller
/// keeps it on anything else.
#[cfg(feature = "desktop")]
pub fn uninstall_cleanup() -> i32 {
    let Ok(tokio) = tokio::runtime::Runtime::new() else {
        return 1;
    };
    let released = tokio.block_on(async {
        Runtime::new(Arc::new(runtime::Silent))?
            .release_clients()
            .await
    });
    i32::from(released.is_err())
}
#[cfg(feature = "desktop")]
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum ExitRequest {
    Allow,
    /// The last window closed: the app stays in the tray.
    Stay,
    /// Asked for in code: `quit` restores the clients first.
    Quit,
}
/// What an exit request comes to. A restart goes ahead, which Tauri lets no
/// one prevent. While an update installs nothing else ends the app, not even
/// the last window closing: the app must live to restart. Once the app is
/// leaving otherwise it goes ahead, and the `Exit` event then stops whatever
/// gateway still runs.
#[cfg(feature = "desktop")]
pub(crate) fn exit_request(quitting: bool, updating: bool, code: Option<i32>) -> ExitRequest {
    if code == Some(tauri::RESTART_EXIT_CODE) {
        ExitRequest::Allow
    } else if updating {
        ExitRequest::Stay
    } else if quitting {
        ExitRequest::Allow
    } else if code.is_some() {
        ExitRequest::Quit
    } else {
        ExitRequest::Stay
    }
}
#[cfg(feature = "desktop")]
pub fn run() {
    // Setup, sync commands and window callbacks all run on this thread, and
    // the services they call spawn onto whichever tokio runtime is current.
    let tokio = tauri::async_runtime::handle();
    let _tokio = tokio.inner().enter();
    let args: Vec<_> = std::env::args().collect();
    let context = tauri::generate_context!();
    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, args, _| {
            let has_link = args.iter().any(|arg| arg.starts_with("ccswitch:"));
            links::receive(app, args.iter().cloned());
            if !has_link && !args.iter().any(|a| startup::is_login_argument(a)) {
                let _ = show(app, None);
            }
        }))
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_clipboard_manager::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .setup(move |app| {
            let start_silently = startup::login_source(&args);
            #[cfg(target_os = "macos")]
            let control = Arc::new(server::Control::default());
            let runtime = Runtime::new(Arc::new(Host {
                app: app.handle().clone(),
                #[cfg(windows)]
                tray_dark: Mutex::new(None),
                #[cfg(target_os = "macos")]
                control: control.clone(),
            }))?;
            let relaunch = update::take_relaunch(
                &runtime.data,
                env!("CARGO_PKG_VERSION"),
                storage::now_secs(),
            );
            // An update starts the app again with the arguments it had, those
            // of a login start included; what came of it is shown either way.
            let start_silently = start_silently && relaunch.is_none();
            let updates = Arc::new(update::Service::new(relaunch));
            app.manage(updates.clone());
            i18n::choose(&runtime.core.lock().preferences().language);
            app.manage(quick::Panel::new(&runtime.data)?);
            app.manage(runtime.clone());
            let instances = instances::Service::new(
                runtime.data.clone(),
                rpc::names(),
                remote::system(),
                Arc::new(app.handle().clone()),
            );
            app.manage(instances.clone());
            let quota = tray_quota::Tray::new(app.handle(), runtime.clone(), instances.clone())?;
            app.manage(quota.clone());
            notifications::connect(app.handle(), &runtime.core.lock().preferences());
            instances.start();
            quota.sync_instances();
            #[cfg(target_os = "macos")]
            quick_macos::connect(app.handle());
            runtime.start()?;
            let handle = app.handle().clone();
            tauri::async_runtime::spawn(power::follow(
                runtime.gateway.freeze_gate(),
                move |step| {
                    let app = handle.clone();
                    let taken =
                        tauri::async_runtime::spawn_blocking(move || follow_freeze(&app, step));
                    async { taken.await.unwrap_or(true) }
                },
            ));
            update::watch(app.handle().clone(), runtime.clone(), updates);
            #[cfg(target_os = "macos")]
            {
                if runtime.core.lock().preferences().remote_control {
                    if let Err(error) = control.set(&runtime, true) {
                        runtime.record_startup_error(error, false);
                    }
                }
                app.manage(control);
            }
            {
                let handle = app.handle().clone();
                let r = runtime.clone();
                tauri::async_runtime::spawn(async move {
                    if let Err(error) = links::ensure_association(&handle).await {
                        r.record_startup_error(error, false);
                    }
                });
            }
            links::receive(app.handle(), args.iter().cloned());
            #[cfg(target_os = "macos")]
            if start_silently {
                app.set_activation_policy(tauri::ActivationPolicy::Accessory);
            }
            #[cfg(target_os = "macos")]
            {
                app.set_menu(application_menu(app.handle())?)?;
                main_window::watch_accent(app.handle());
            }
            if !start_silently {
                let _ = show(app.handle(), None);
            }
            let mut tray = TrayIconBuilder::with_id("switch")
                .menu(quota.menu())
                .show_menu_on_left_click(false)
                .tooltip("Vela");
            #[cfg(target_os = "macos")]
            {
                tray = tray.icon_templated(tauri::image::Image::from_bytes(include_bytes!(
                    "../icons/tray.png"
                ))?);
            }
            #[cfg(windows)]
            {
                let bytes = if tray_is_dark() {
                    include_bytes!("../icons/tray-white.png").as_slice()
                } else {
                    include_bytes!("../icons/tray-black.png").as_slice()
                };
                tray = tray.icon(tauri::image::Image::from_bytes(bytes)?);
            }
            let tray = tray
                .on_tray_icon_event(|tray, event| {
                    if let TrayIconEvent::Click {
                        button,
                        button_state,
                        rect,
                        ..
                    } = event
                    {
                        if button == MouseButton::Left && button_state == MouseButtonState::Up {
                            let app = tray.app_handle().clone();
                            let handle = app.clone();
                            let _ = app.run_on_main_thread(move || {
                                if let Err(e) = quick::Panel::show(&handle, Some(rect)) {
                                    emit_switch_error(&handle, e);
                                }
                            });
                        }
                        // The menu opens with this press on macOS and with
                        // its release on Windows.
                        if button == MouseButton::Right && button_state == MouseButtonState::Down {
                            tray.app_handle().state::<Arc<tray_quota::Tray>>().opened();
                            #[cfg(target_os = "macos")]
                            tray_macos::context_menu(tray);
                        }
                    }
                })
                .on_menu_event(|app, e| match e.id().as_ref() {
                    tray_quota::QUIT => quit(app, &app.state::<Arc<Runtime>>()),
                    id if id.starts_with(tray_quota::ROW) => {
                        let handle = app.clone();
                        tauri::async_runtime::spawn(async move {
                            if let Err(err) = open_main(
                                handle.clone(),
                                Some("usage".into()),
                                None,
                                None,
                                None,
                                None,
                            )
                            .await
                            {
                                emit_switch_error(&handle, err);
                            }
                        });
                    }
                    _ => (),
                })
                .build(app)?;
            #[cfg(target_os = "macos")]
            tray_macos::install(&tray, quota.menu())?;
            // The first rows were made before there was a menu to draw them
            // in the way they are styled: see `tray_macos::style`.
            #[cfg(target_os = "macos")]
            quota.draw()?;
            #[cfg(not(target_os = "macos"))]
            let _ = tray;
            Ok(())
        })
        .on_menu_event(|app, event| match event.id().as_ref() {
            MENU_SETTINGS => {
                let _ = show(app, Some("settings"));
            }
            MENU_QUIT => main_window::ask_to_quit(app),
            _ => (),
        })
        .on_window_event(|w, event| {
            if matches!(event, tauri::WindowEvent::Destroyed) {
                if w.label() == "quick" {
                    quick::Panel::on_destroyed(w.app_handle());
                } else if w.label() == "main" {
                    main_window::on_main_window_destroyed(w.app_handle());
                }
                return;
            }
            let visible = w.is_visible().unwrap_or(false) && !w.is_minimized().unwrap_or(false);
            if matches!(event, tauri::WindowEvent::Focused(true))
                || (matches!(event, tauri::WindowEvent::Focused(false)) && !visible)
                || (matches!(event, tauri::WindowEvent::Resized(_))
                    && w.is_minimized().unwrap_or(false))
            {
                let _ = w.emit(
                    if w.label() == "quick" {
                        "panel-visibility"
                    } else {
                        "app-visibility"
                    },
                    visible,
                );
                if visible {
                    sync_window_on_show(w.app_handle(), w.label());
                } else if let Some(r) = w.app_handle().try_state::<Arc<Runtime>>() {
                    r.mark_window_visible(w.label(), false);
                }
            }
            if w.label() == "quick" {
                match event {
                    tauri::WindowEvent::Focused(focused) => {
                        quick::Panel::focus(w.app_handle(), *focused)
                    }
                    tauri::WindowEvent::CloseRequested { api, .. } => {
                        api.prevent_close();
                        let _ = quick::hide_quick(w.app_handle().clone());
                    }
                    _ => (),
                }
                return;
            }
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                main_window::close_requested(w, api, visible);
            }
        })
        .invoke_handler(tauri::generate_handler![
            call,
            instances::get_instances,
            instances::save_instance,
            instances::delete_instance,
            instances::select_instance,
            instances::test_instance,
            instances::remote_call,
            instances::copy_provider,
            instances::copy_account,
            instances::copy_gateway_key,
            list_ssh_hosts,
            antigravity::auth::export_antigravity_accounts,
            antigravity::auth::import_antigravity_accounts,
            claude_auth::export_claude_accounts,
            claude_auth::import_claude_accounts,
            pi_auth::export_pi_accounts,
            pi_auth::import_pi_accounts,
            usage::commands::export_usage_bill,
            usage::commands::open_pricing_directory,
            links::get_provider_imports,
            links::confirm_provider_import,
            links::cancel_provider_import,
            commands::get_clamshell_state,
            commands::set_clamshell_awake,
            commands::install_power_helper,
            commands::remove_power_helper,
            commands::force_quit_agent_clients,
            commands::get_startup_error,
            i18n::get_language,
            notifications::notification_permission,
            notifications::test_notification,
            notifications::open_notification_settings,
            main_window::open_main,
            main_window::close_main,
            main_window::ack_main_close,
            quit_app,
            main_window::set_window_theme,
            main_window::get_accent_color,
            tray_quota::get_official_quota,
            tray_quota::refresh_official_quota,
            quick::get_quick,
            quick::set_quick,
            quick::quick_ready,
            quick::resize_quick,
            quick::hide_quick,
            reveal_provider_token,
            commands::preview_account_import,
            commands::prepare_account_template,
            commands::export_accounts,
            get_startup,
            set_startup,
            get_login,
            start_login,
            cancel_login,
            open_login_url,
            copy_login_value,
            check_for_updates,
            update::get_app_update,
            update::download_update,
            update::install_update,
            open_update_release,
            main_window::frontend_ready
        ])
        .build(context)
        .expect("Vela initialization failed")
        .run(|app, event| {
            #[cfg(target_os = "macos")]
            if let tauri::RunEvent::Opened { urls } = &event {
                links::receive(app, urls.iter().map(|url| url.as_str().to_owned()));
            }
            #[cfg(target_os = "macos")]
            if let tauri::RunEvent::Reopen { .. } = &event {
                if !startup::macos_login_event() {
                    let _ = show(app, None);
                }
            }
            if let tauri::RunEvent::ExitRequested { api, code, .. } = &event {
                let r = app.state::<Arc<Runtime>>();
                let updating = app.state::<Arc<update::Service>>().leaving();
                match exit_request(r.quitting.load(Ordering::Relaxed), updating, *code) {
                    ExitRequest::Allow => main_window::remember_bounds(app),
                    ExitRequest::Stay => api.prevent_exit(),
                    ExitRequest::Quit => {
                        api.prevent_exit();
                        quit(app, &r);
                    }
                }
            }
            if let tauri::RunEvent::Exit = event {
                let r = app.state::<Arc<Runtime>>();
                // macOS Dock/system termination can bypass ExitRequested.
                // Serialize restoration with any in-flight takeover before returning to the OS.
                let _ = tauri::async_runtime::block_on(r.stop_gateways());
                #[cfg(target_os = "macos")]
                let _ = app.state::<Arc<server::Control>>().set(r.inner(), false);
            }
        });
}
