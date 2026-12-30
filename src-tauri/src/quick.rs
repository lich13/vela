//! Tray panel lifecycle: native NSPanel bridge on macOS, lazy WebView2 + 60s idle destroy on Windows.
use crate::errors::code;
use crate::storage::{self, AppError, Result};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;
#[cfg(any(not(target_os = "macos"), test))]
use std::time::Duration;
use tauri::Emitter;
#[cfg(not(target_os = "macos"))]
use tauri::Manager;

#[cfg(any(not(target_os = "macos"), test))]
const WIDTH: f64 = 440.;
/// What the panel's height is kept within, whatever its page asks for. The
/// native panel goes by the same.
#[cfg(any(not(target_os = "macos"), test))]
const HEIGHTS: (f64, f64) = (200., 860.);
#[cfg(any(not(target_os = "macos"), test))]
pub const QUICK_IDLE_DESTROY_DELAY: Duration = Duration::from_secs(60);
#[cfg(not(target_os = "macos"))]
pub const QUICK_READY_FALLBACK: Duration = Duration::from_millis(400);

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", from = "Stored")]
pub struct Preferences {
    pub pinned: bool,
    /// The one list there was before each instance had its own. An instance
    /// that was never given a list goes by it; nothing writes it any more.
    pub hidden_clients: Vec<crate::gateway::ClientId>,
    /// The platforms an instance does not have, by the instance's id.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub hidden_clients_by_instance: BTreeMap<String, Vec<crate::gateway::ClientId>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub selected_client: Option<crate::gateway::ClientId>,
    /// Where the main window was left.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) main_window: Option<crate::main_window::Bounds>,
    /// The version of Vela the user was last notified of.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) notified_version: Option<String>,
}

/// The preferences as they are read. A later version may have named a
/// platform this one does not have; it is passed over.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Stored {
    pinned: bool,
    #[serde(default)]
    hidden_clients: Vec<String>,
    #[serde(default)]
    hidden_clients_by_instance: BTreeMap<String, Vec<String>>,
    #[serde(default)]
    selected_client: Option<String>,
    /// Taken as whatever it is: a place that makes no sense is no reason to
    /// lose the rest.
    #[serde(default)]
    main_window: serde_json::Value,
    #[serde(default)]
    notified_version: Option<String>,
}
impl From<Stored> for Preferences {
    fn from(stored: Stored) -> Self {
        use serde::de::{value::Error, IntoDeserializer};
        let client = |name: String| {
            crate::gateway::ClientId::deserialize(IntoDeserializer::<Error>::into_deserializer(
                name,
            ))
            .ok()
        };
        let clients = |names: Vec<String>| names.into_iter().filter_map(client).collect();
        Self {
            pinned: stored.pinned,
            hidden_clients: clients(stored.hidden_clients),
            hidden_clients_by_instance: stored
                .hidden_clients_by_instance
                .into_iter()
                .map(|(instance, names)| (instance, clients(names)))
                .collect(),
            selected_client: stored.selected_client.and_then(client),
            main_window: serde_json::from_value(stored.main_window).ok(),
            notified_version: stored.notified_version,
        }
    }
}

impl Preferences {
    /// The platforms that are not shown for an instance. A list of its own
    /// stands even when it is empty. Only the native panel asks here: the
    /// panel that is a window works it out from the preferences it is sent.
    #[cfg(any(target_os = "macos", test))]
    pub fn hidden_for(&self, instance: &str) -> &[crate::gateway::ClientId] {
        self.hidden_clients_by_instance
            .get(instance)
            .unwrap_or(&self.hidden_clients)
    }

    fn hide_for(&mut self, instance: String, hidden: Vec<crate::gateway::ClientId>) {
        let hidden = hidden.into_iter().fold(Vec::new(), |mut ids, id| {
            if !ids.contains(&id) {
                ids.push(id);
            }
            ids
        });
        self.hidden_clients_by_instance.insert(instance, hidden);
    }
}

#[cfg(any(not(target_os = "macos"), test))]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum QuickWindowPhase {
    #[default]
    Absent,
    Creating,
    Ready,
    Destroying,
}

#[cfg(any(not(target_os = "macos"), test))]
#[derive(Default)]
struct Lifecycle {
    phase: QuickWindowPhase,
    create_generation: u64,
    generation: u64,
    idle_generation: u64,
    want_show: bool,
    focused: bool,
    showing: bool,
    /// The tray icon the panel was opened from, which it stays beside.
    #[cfg(not(target_os = "macos"))]
    anchor: Option<tauri::Rect>,
    /// What the page last asked for: it opens as high again.
    #[cfg(not(target_os = "macos"))]
    height: f64,
}

#[cfg(any(not(target_os = "macos"), test))]
impl Lifecycle {
    fn request_show(&mut self) -> QuickWindowPhase {
        self.want_show = true;
        self.idle_generation += 1;
        self.generation += 1;
        self.phase
    }

    fn begin_creating(&mut self) -> Option<u64> {
        if !self.want_show || self.phase != QuickWindowPhase::Absent {
            return None;
        }
        self.phase = QuickWindowPhase::Creating;
        self.create_generation += 1;
        self.generation += 1;
        Some(self.create_generation)
    }

    fn finish_ready(&mut self, expected_gen: Option<u64>) -> bool {
        if self.phase != QuickWindowPhase::Creating {
            return false;
        }
        if expected_gen.is_some_and(|g| g != self.create_generation) {
            return false;
        }
        self.phase = QuickWindowPhase::Ready;
        self.want_show
    }

    fn request_hide(&mut self) -> u64 {
        self.want_show = false;
        self.focused = false;
        self.showing = false;
        self.generation += 1;
        self.idle_generation += 1;
        self.idle_generation
    }

    fn begin_idle_destroy(&mut self, idle_gen: u64) -> bool {
        if self.phase != QuickWindowPhase::Ready
            || self.want_show
            || self.idle_generation != idle_gen
        {
            return false;
        }
        self.phase = QuickWindowPhase::Destroying;
        true
    }

    /// A `Destroyed` event that arrives after the state already moved on
    /// belongs to the previous window and changes nothing.
    fn on_destroyed(&mut self) -> Option<bool> {
        if self.phase != QuickWindowPhase::Destroying {
            return None;
        }
        self.phase = QuickWindowPhase::Absent;
        self.focused = false;
        self.showing = false;
        Some(self.want_show)
    }
}

pub struct Panel {
    path: PathBuf,
    preferences: Mutex<Preferences>,
    #[cfg(any(not(target_os = "macos"), test))]
    lifecycle: Mutex<Lifecycle>,
    #[cfg(not(target_os = "macos"))]
    create_lock: tokio::sync::Mutex<()>,
    #[cfg(not(target_os = "macos"))]
    destroyed_notify: tokio::sync::Notify,
}

impl Panel {
    /// Settings that make no sense are moved aside and the defaults taken in
    /// their place. A file that cannot be read may still make sense, and
    /// stays an error rather than being written over.
    pub fn new(data: &std::path::Path) -> Result<Self> {
        let path = data.join("quick.json");
        let preferences = match storage::read_optional(&path)? {
            None => Preferences::default(),
            Some(raw) => match serde_json::from_slice(&raw) {
                Ok(preferences) => preferences,
                Err(_) => {
                    std::fs::rename(&path, data.join("quick.json.corrupt"))
                        .map_err(storage::io_error)?;
                    Preferences::default()
                }
            },
        };
        Ok(Self {
            path,
            preferences: Mutex::new(preferences),
            #[cfg(any(not(target_os = "macos"), test))]
            lifecycle: Mutex::new(Lifecycle::default()),
            #[cfg(not(target_os = "macos"))]
            create_lock: tokio::sync::Mutex::new(()),
            #[cfg(not(target_os = "macos"))]
            destroyed_notify: tokio::sync::Notify::new(),
        })
    }

    pub fn snapshot(&self) -> Preferences {
        self.preferences.lock().clone()
    }

    /// `hidden` is an instance's id and the platforms not shown for it.
    pub fn update(
        &self,
        app: &tauri::AppHandle,
        pinned: Option<bool>,
        hidden: Option<(String, Vec<crate::gateway::ClientId>)>,
        selected_client: Option<crate::gateway::ClientId>,
    ) -> Result<Preferences> {
        let mut prefs = self.preferences.lock();
        let mut next = prefs.clone();
        if let Some(pinned) = pinned {
            next.pinned = pinned;
        }
        if let Some((instance, hidden)) = hidden {
            next.hide_for(instance, hidden);
        }
        if let Some(selected) = selected_client {
            next.selected_client = Some(selected);
        }
        self.write(&next)?;
        *prefs = next.clone();
        drop(prefs);
        let _ = app.emit("quick-state", &next);
        #[cfg(target_os = "macos")]
        crate::quick_macos::notify_state_changed(app);
        Ok(next)
    }

    fn write(&self, preferences: &Preferences) -> Result<()> {
        storage::atomic_write(
            &self.path,
            &serde_json::to_vec(preferences)
                .map_err(|_| AppError::new(code::PANEL, "无法保存快捷设置"))?,
            None,
        )
        .map(drop)
    }

    /// Keeps where the main window was left. It is nothing the panel shows,
    /// and not being able to keep it is nothing to stop a window closing for.
    pub(crate) fn remember_main_window(&self, bounds: crate::main_window::Bounds) {
        let mut prefs = self.preferences.lock();
        if prefs.main_window == Some(bounds) {
            return;
        }
        let next = Preferences {
            main_window: Some(bounds),
            ..prefs.clone()
        };
        if self.write(&next).is_ok() {
            *prefs = next;
        }
    }

    /// Whether the user was notified of `version`.
    pub(crate) fn told_of_version(&self, version: &str) -> bool {
        self.preferences.lock().notified_version.as_deref() == Some(version)
    }

    /// Keeps that the user was notified of `version`.
    pub(crate) fn remember_version(&self, version: &str) {
        let mut prefs = self.preferences.lock();
        prefs.notified_version = Some(version.to_owned());
        // One that is not kept is told of again after a restart, at worst.
        let _ = self.write(&prefs);
    }

    pub fn is_ready(&self) -> bool {
        #[cfg(target_os = "macos")]
        {
            true
        }
        #[cfg(not(target_os = "macos"))]
        {
            self.lifecycle.lock().phase == QuickWindowPhase::Ready
        }
    }

    pub fn show(app: &tauri::AppHandle, anchor: Option<tauri::Rect>) -> Result<()> {
        #[cfg(target_os = "macos")]
        {
            let _ = anchor;
            crate::quick_macos::toggle(app);
            Ok(())
        }
        #[cfg(not(target_os = "macos"))]
        {
            let resolved_anchor = anchor
                .or_else(|| {
                    app.tray_by_id("switch")
                        .and_then(|t| t.rect().ok().flatten())
                })
                .ok_or_else(|| AppError::new(code::PANEL, "无法定位托盘图标"))?;
            let panel = app.state::<Panel>();
            let phase = {
                let mut life = panel.lifecycle.lock();
                life.anchor = Some(resolved_anchor);
                if life.phase == QuickWindowPhase::Ready
                    && app.get_webview_window("quick").is_none()
                {
                    life.phase = QuickWindowPhase::Absent;
                }
                life.request_show()
            };
            match phase {
                QuickWindowPhase::Ready => {
                    if let Some(window) = app.get_webview_window("quick") {
                        return Self::present_ready_window(app, &window, resolved_anchor);
                    }
                    Self::spawn_ensure_window(app.clone());
                    Ok(())
                }
                QuickWindowPhase::Creating => Ok(()),
                QuickWindowPhase::Absent | QuickWindowPhase::Destroying => {
                    Self::spawn_ensure_window(app.clone());
                    Ok(())
                }
            }
        }
    }

    #[cfg(not(target_os = "macos"))]
    fn spawn_ensure_window(app: tauri::AppHandle) {
        tauri::async_runtime::spawn(async move {
            let panel = app.state::<Panel>();
            let _guard = panel.create_lock.lock().await;
            let mut absent_polls = 0u32;
            let gen = loop {
                let notified = panel.destroyed_notify.notified();
                tokio::pin!(notified);
                notified.as_mut().enable();
                {
                    let mut life = panel.lifecycle.lock();
                    if !life.want_show {
                        return;
                    }
                    match life.phase {
                        QuickWindowPhase::Destroying => {
                            if app.get_webview_window("quick").is_none() {
                                absent_polls += 1;
                                if absent_polls >= 20 {
                                    life.on_destroyed();
                                    continue;
                                }
                            } else {
                                absent_polls = 0;
                            }
                        }
                        QuickWindowPhase::Creating | QuickWindowPhase::Ready => return,
                        QuickWindowPhase::Absent => {
                            let Some(gen) = life.begin_creating() else {
                                return;
                            };
                            break gen;
                        }
                    }
                }
                let _ = tokio::time::timeout(Duration::from_millis(50), notified).await;
            };

            let bg = crate::main_window::window_background_color(&app);
            let build_app = app.clone();
            let built = tauri::async_runtime::spawn_blocking(move || {
                tauri::WebviewWindowBuilder::new(
                    &build_app,
                    "quick",
                    tauri::WebviewUrl::App("index.html?panel=quick".into()),
                )
                .title(Self::window_title())
                .inner_size(WIDTH, HEIGHTS.0)
                .decorations(false)
                .resizable(false)
                .always_on_top(true)
                .skip_taskbar(true)
                .visible(false)
                .focused(false)
                .background_color(bg)
                .build()
            })
            .await;

            match built {
                Ok(Ok(_)) => {
                    let fallback_app = app.clone();
                    tauri::async_runtime::spawn(async move {
                        tokio::time::sleep(QUICK_READY_FALLBACK).await;
                        let handle = fallback_app.clone();
                        let _ = fallback_app.run_on_main_thread(move || {
                            Self::finish_ready(&handle, Some(gen));
                        });
                    });
                }
                _ => {
                    app.state::<Panel>().lifecycle.lock().phase = QuickWindowPhase::Absent;
                    crate::emit_switch_error(&app, AppError::new(code::PANEL, "无法创建快捷面板"));
                }
            }
        });
    }

    #[cfg(not(target_os = "macos"))]
    fn window_title() -> String {
        crate::i18n::tr!("Vela 快捷面板")
    }
    /// Puts the panel's window into the language shown now: its page takes
    /// the words of one as it loads.
    #[cfg(not(target_os = "macos"))]
    pub(crate) fn speak(app: &tauri::AppHandle) {
        if let Some(window) = app.get_webview_window("quick") {
            let _ = window.set_title(&Self::window_title());
            let _ = window.reload();
        }
    }

    #[cfg(not(target_os = "macos"))]
    fn finish_ready(app: &tauri::AppHandle, expected_gen: Option<u64>) {
        let panel = app.state::<Panel>();
        let (should_show, anchor) = {
            let mut life = panel.lifecycle.lock();
            let show = life.finish_ready(expected_gen);
            (show, life.anchor)
        };
        if !should_show {
            return;
        }
        let Some(window) = app.get_webview_window("quick") else {
            return;
        };
        let resolved = anchor.or_else(|| {
            app.tray_by_id("switch")
                .and_then(|t| t.rect().ok().flatten())
        });
        let Some(anchor) = resolved else {
            return;
        };
        if let Err(e) = Self::present_ready_window(app, &window, anchor) {
            crate::emit_switch_error(app, e);
        }
    }

    #[cfg(not(target_os = "macos"))]
    fn present_ready_window(
        app: &tauri::AppHandle,
        window: &tauri::WebviewWindow,
        anchor: tauri::Rect,
    ) -> Result<()> {
        let panel = app.state::<Panel>();
        let height = {
            let mut life = panel.lifecycle.lock();
            life.showing = true;
            life.height
        };
        let result = (|| -> Result<()> {
            position(window, anchor, height)?;
            window
                .show()
                .map_err(|_| AppError::new(code::PANEL, "无法显示快捷面板"))?;
            window
                .set_focus()
                .map_err(|_| AppError::new(code::PANEL, "无法聚焦快捷面板"))?;
            let _ = window.emit("panel-visibility", true);
            crate::sync_window_on_show(app, "quick");
            Ok(())
        })();
        let mut life = panel.lifecycle.lock();
        life.showing = false;
        life.focused = window.is_focused().unwrap_or(false);
        result
    }

    pub fn on_destroyed(app: &tauri::AppHandle) {
        #[cfg(target_os = "macos")]
        let _ = app;
        #[cfg(not(target_os = "macos"))]
        {
            let panel = app.state::<Panel>();
            let Some(reopen) = panel.lifecycle.lock().on_destroyed() else {
                return;
            };
            panel.destroyed_notify.notify_waiters();
            if reopen {
                Self::spawn_ensure_window(app.clone());
            }
        }
    }

    pub fn focus(app: &tauri::AppHandle, focused: bool) {
        #[cfg(target_os = "macos")]
        let _ = (app, focused);
        #[cfg(not(target_os = "macos"))]
        {
            let panel = app.state::<Panel>();
            let generation = {
                let mut life = panel.lifecycle.lock();
                if life.phase != QuickWindowPhase::Ready
                    || (!focused && (!life.focused || life.showing))
                {
                    return;
                }
                life.generation += 1;
                life.focused = focused;
                life.generation
            };
            if focused {
                return;
            }
            let app = app.clone();
            tauri::async_runtime::spawn(async move {
                tokio::time::sleep(Duration::from_millis(150)).await;
                let handle = app.clone();
                let _ = app.run_on_main_thread(move || {
                    let panel = handle.state::<Panel>();
                    if panel.preferences.lock().pinned {
                        return;
                    }
                    let life = panel.lifecycle.lock();
                    if life.phase != QuickWindowPhase::Ready
                        || life.generation != generation
                        || life.focused
                        || life.showing
                    {
                        return;
                    }
                    drop(life);
                    if handle
                        .get_webview_window("quick")
                        .is_some_and(|w| !w.is_focused().unwrap_or(true))
                    {
                        let _ = hide_quick(handle);
                    }
                });
            });
        }
    }
}

#[cfg(any(not(target_os = "macos"), test))]
fn bounds(
    anchor: (f64, f64, f64, f64),
    area: (f64, f64, f64, f64),
    scale: f64,
    height: f64,
) -> (f64, f64, f64, f64) {
    let (ax, ay, aw, ah) = anchor;
    let (x, y, w, h) = area;
    let width = (WIDTH * scale).min(w);
    let height = (height.clamp(HEIGHTS.0, HEIGHTS.1) * scale).min(h);
    let left = (ax + aw / 2. - width / 2.).clamp(x, x + w - width);
    let top = if ay >= y + h / 2. {
        ay - height - 4. * scale
    } else {
        ay + ah + 4. * scale
    };
    (left, top.clamp(y, y + h - height), width, height)
}

#[cfg(not(target_os = "macos"))]
fn position(window: &tauri::WebviewWindow, anchor: tauri::Rect, height: f64) -> Result<()> {
    let p = anchor.position.to_physical::<f64>(1.);
    let size = anchor.size.to_physical::<f64>(1.);
    let monitors = window
        .available_monitors()
        .map_err(|_| AppError::new(code::PANEL, "无法读取屏幕区域"))?;
    let monitor = monitors
        .iter()
        .find(|m| {
            let mp = m.position();
            let ms = m.size();
            p.x >= mp.x as f64
                && p.x < mp.x as f64 + ms.width as f64
                && p.y >= mp.y as f64
                && p.y < mp.y as f64 + ms.height as f64
        })
        .or_else(|| monitors.first())
        .ok_or_else(|| AppError::new(code::PANEL, "没有可用屏幕"))?;
    let area = monitor.work_area();
    let (x, y, width, height) = bounds(
        (p.x, p.y, size.width, size.height),
        (
            area.position.x as f64,
            area.position.y as f64,
            area.size.width as f64,
            area.size.height as f64,
        ),
        monitor.scale_factor(),
        height,
    );
    // Moved before it grows: a panel above the taskbar is not to reach below
    // it in between.
    window
        .set_position(tauri::PhysicalPosition::new(x, y))
        .and_then(|_| window.set_size(tauri::PhysicalSize::new(width, height)))
        .map_err(|_| AppError::new(code::PANEL, "无法定位快捷面板"))
}

#[tauri::command]
pub fn get_quick(app: tauri::AppHandle, panel: tauri::State<'_, Panel>) -> serde_json::Value {
    let prefs = panel.snapshot();
    #[cfg(target_os = "macos")]
    let visible = {
        let _ = &app;
        crate::quick_macos::is_visible()
    };
    #[cfg(not(target_os = "macos"))]
    let visible = app
        .get_webview_window("quick")
        .is_some_and(|w| w.is_visible().unwrap_or(false));
    let mut out = serde_json::to_value(&prefs).unwrap_or_else(|_| serde_json::json!({}));
    if let Some(obj) = out.as_object_mut() {
        obj.insert("visible".into(), serde_json::Value::Bool(visible));
    }
    out
}

#[tauri::command]
pub fn set_quick(
    app: tauri::AppHandle,
    panel: tauri::State<'_, Panel>,
    pinned: Option<bool>,
    instance: Option<String>,
    hidden_clients: Option<Vec<crate::gateway::ClientId>>,
    selected_client: Option<crate::gateway::ClientId>,
) -> Result<Preferences> {
    let hidden = hidden_clients.map(|hidden| {
        (
            instance.unwrap_or_else(|| crate::instances::LOCAL.to_owned()),
            hidden,
        )
    });
    panel.update(&app, pinned, hidden, selected_client)
}

#[tauri::command]
pub fn quick_ready(app: tauri::AppHandle) -> Result<()> {
    #[cfg(target_os = "macos")]
    let _ = app;
    #[cfg(not(target_os = "macos"))]
    {
        let handle = app.clone();
        app.run_on_main_thread(move || {
            Panel::finish_ready(&handle, None);
        })
        .map_err(|_| AppError::new(code::PANEL, "无法就绪快捷面板"))?;
    }
    Ok(())
}

/// The panel's page says how high its content is. Shown or not, the panel
/// keeps to the side of the tray icon it was opened from.
#[tauri::command]
pub fn resize_quick(window: tauri::WebviewWindow, height: f64) -> Result<()> {
    if window.label() != "quick" || !height.is_finite() {
        return Err(AppError::new(code::PANEL, "无法调整快捷面板"));
    }
    #[cfg(target_os = "macos")]
    return Ok(());
    #[cfg(not(target_os = "macos"))]
    {
        let anchor = {
            let app = window.app_handle();
            let panel = app.state::<Panel>();
            let mut life = panel.lifecycle.lock();
            life.height = height;
            life.anchor
                .filter(|_| life.phase == QuickWindowPhase::Ready)
        };
        match anchor {
            Some(anchor) if window.is_visible().unwrap_or(false) => {
                position(&window, anchor, height)
            }
            _ => Ok(()),
        }
    }
}

#[tauri::command]
pub fn hide_quick(app: tauri::AppHandle) -> Result<()> {
    #[cfg(target_os = "macos")]
    {
        crate::quick_macos::hide(&app);
        Ok(())
    }
    #[cfg(not(target_os = "macos"))]
    {
        let idle_gen = app.state::<Panel>().lifecycle.lock().request_hide();
        if let Some(w) = app.get_webview_window("quick") {
            w.hide()
                .map_err(|_| AppError::new(code::PANEL, "无法关闭快捷面板"))?;
            let _ = w.emit("panel-visibility", false);
        }
        if let Some(r) = app.try_state::<std::sync::Arc<crate::Runtime>>() {
            r.mark_window_visible("quick", false);
        }
        let idle_app = app.clone();
        tauri::async_runtime::spawn(async move {
            tokio::time::sleep(QUICK_IDLE_DESTROY_DELAY).await;
            let handle = idle_app.clone();
            let _ = idle_app.run_on_main_thread(move || {
                let should_destroy = handle
                    .state::<Panel>()
                    .lifecycle
                    .lock()
                    .begin_idle_destroy(idle_gen);
                if !should_destroy {
                    return;
                }
                if let Some(w) = handle.get_webview_window("quick") {
                    if w.destroy().is_err() {
                        Panel::on_destroyed(&handle);
                    }
                } else {
                    Panel::on_destroyed(&handle);
                }
            });
        });
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_window_place_that_makes_no_sense_loses_nothing_else() {
        let read = |raw: &str| serde_json::from_str::<Preferences>(raw).unwrap();
        let kept = read(
            r#"{"pinned":true,"mainWindow":{"x":12.0,"y":30.0,"width":1160.0,"height":780.0}}"#,
        );
        assert!(kept.pinned && kept.main_window.is_some());
        let written = serde_json::to_string(&kept).unwrap();
        assert_eq!(read(&written), kept);
        for bad in ["7", "null", r#"{"x":"left"}"#] {
            let read = read(&format!(r#"{{"pinned":true,"mainWindow":{bad}}}"#));
            assert!(read.pinned && read.main_window.is_none(), "{bad}");
        }
    }

    #[test]
    fn a_version_is_news_once_whatever_starts_over_meanwhile() {
        let folder = tempfile::tempdir().unwrap();
        let panel = Panel::new(folder.path()).unwrap();
        // Until it was told of, it is news however often it is asked after.
        assert!(!panel.told_of_version("0.69.0"));
        assert!(!Panel::new(folder.path()).unwrap().told_of_version("0.69.0"));
        panel.remember_version("0.69.0");
        assert!(panel.told_of_version("0.69.0"));
        let panel = Panel::new(folder.path()).unwrap();
        assert!(panel.told_of_version("0.69.0"));
        assert!(!panel.told_of_version("0.69.1"));
    }

    #[test]
    fn panel_fits_secondary_and_scaled_taskbars() {
        for anchor in [
            (2500., 0., 22., 22.),
            (3800., 2100., 44., 44.),
            (-1200., 10., 22., 22.),
        ] {
            let area = if anchor.0 < 0. {
                (-1440., 24., 1440., 876.)
            } else {
                (1920., 48., 1920., 2072.)
            };
            let (x, y, w, h) = bounds(anchor, area, 2., 860.);
            assert!(
                x >= area.0 && y >= area.1 && x + w <= area.0 + area.2 && y + h <= area.1 + area.3
            );
        }
    }
    #[test]
    fn the_panel_is_as_high_as_its_content_within_its_limits_and_the_screen() {
        let anchor = (500., 0., 22., 22.);
        let large = (0., 24., 1440., 900.);
        assert_eq!(bounds(anchor, large, 1., 1000.).3, 860.);
        assert_eq!(bounds(anchor, large, 1., 412.).3, 412.);
        assert_eq!(bounds(anchor, large, 1., 0.).3, 200.);
        assert_eq!(bounds(anchor, large, 1.5, 412.).3, 618.);
        let (x, y, w, h) = bounds(anchor, (0., 24., 760., 480.), 1., 720.);
        assert_eq!(h, 480.);
        assert!(x >= 0. && x + w <= 760. && y >= 24. && y + h <= 504.);
    }
    #[test]
    fn the_side_beside_the_tray_icon_stays_where_it_is_as_the_height_changes() {
        // A taskbar below, on a screen at 150%: the lower edge stays.
        let area = (1920., 0., 2560., 1392.);
        let below = (4200., 1400., 36., 36.);
        let edge = |height: f64| {
            let (_, y, _, h) = bounds(below, area, 1.5, height);
            y + h
        };
        assert_eq!(edge(320.), edge(700.));
        // One above: the upper edge does.
        let above = (4200., 0., 36., 36.);
        let top = |height: f64| bounds(above, area, 1.5, height).1;
        assert_eq!(top(320.), top(700.));
    }

    #[tokio::test(start_paused = true)]
    async fn lazy_lifecycle_handles_ready_warm_reopen_pinned_60s_destroy_and_destroying_reopen() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("quick.json"),
            r#"{"pinned":true,"selectedClient":"claude"}"#,
        )
        .unwrap();
        let panel = std::sync::Arc::new(Panel::new(dir.path()).unwrap());
        assert!(panel.snapshot().pinned);

        // 1. Cold tray click: Absent -> Creating -> quick_ready -> Ready (fallback is a no-op).
        assert_eq!(
            panel.lifecycle.lock().request_show(),
            QuickWindowPhase::Absent
        );
        let gen = panel.lifecycle.lock().begin_creating().unwrap();
        assert_eq!(panel.lifecycle.lock().phase, QuickWindowPhase::Creating);
        assert!(panel.lifecycle.lock().finish_ready(None));
        assert_eq!(panel.lifecycle.lock().phase, QuickWindowPhase::Ready);
        assert!(!panel.lifecycle.lock().finish_ready(Some(gen)));

        // 2. Hide starts 60s timer; warm reopen at 15s cancels that idle destroy.
        let idle_gen_1 = panel.lifecycle.lock().request_hide();
        let p_timer1 = panel.clone();
        let timer1 = tokio::spawn(async move {
            tokio::time::sleep(QUICK_IDLE_DESTROY_DELAY).await;
            p_timer1.lifecycle.lock().begin_idle_destroy(idle_gen_1)
        });
        tokio::time::advance(Duration::from_secs(15)).await;
        assert_eq!(
            panel.lifecycle.lock().request_show(),
            QuickWindowPhase::Ready
        );
        tokio::time::advance(Duration::from_secs(45)).await;
        assert!(
            !timer1.await.unwrap(),
            "warm reopen within 60s must cancel idle destroy"
        );
        assert_eq!(panel.lifecycle.lock().phase, QuickWindowPhase::Ready);

        // 3. Explicit hide for full 60s destroys even when pinned == true (Decision 4a),
        //    while keeping quick.json pinned preference intact.
        let idle_gen_2 = panel.lifecycle.lock().request_hide();
        let p_timer2 = panel.clone();
        let timer2 = tokio::spawn(async move {
            tokio::time::sleep(QUICK_IDLE_DESTROY_DELAY).await;
            p_timer2.lifecycle.lock().begin_idle_destroy(idle_gen_2)
        });
        tokio::time::advance(Duration::from_secs(59)).await;
        tokio::task::yield_now().await;
        assert!(!timer2.is_finished());
        tokio::time::advance(Duration::from_secs(1)).await;
        assert!(timer2.await.unwrap());
        assert_eq!(panel.lifecycle.lock().phase, QuickWindowPhase::Destroying);
        assert!(panel.snapshot().pinned);

        // 4. Reopen requested during async Destroying queues want_show until Destroyed arrives.
        assert_eq!(
            panel.lifecycle.lock().request_show(),
            QuickWindowPhase::Destroying
        );
        assert!(
            panel.lifecycle.lock().begin_creating().is_none(),
            "cannot build WebView while previous instance is still Destroying"
        );
        assert_eq!(
            panel.lifecycle.lock().on_destroyed(),
            Some(true),
            "Destroyed must report pending reopen"
        );
        assert_eq!(panel.lifecycle.lock().phase, QuickWindowPhase::Absent);
        let gen2 = panel.lifecycle.lock().begin_creating().unwrap();
        // A late Destroyed event from the previous window must not reset the new one.
        assert_eq!(panel.lifecycle.lock().on_destroyed(), None);
        assert_eq!(panel.lifecycle.lock().phase, QuickWindowPhase::Creating);
        // Hide while Creating suppresses show when ready arrives.
        let _ = panel.lifecycle.lock().request_hide();
        assert!(!panel.lifecycle.lock().finish_ready(Some(gen2)));
        assert_eq!(panel.lifecycle.lock().phase, QuickWindowPhase::Ready);
    }
}

#[cfg(test)]
mod preference_tests {
    use super::*;
    #[test]
    fn antigravity_choices_are_kept_like_any_other_client() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("quick.json"),
            r#"{"pinned":true,"tab":"accounts","hiddenClients":["agy","claude"],"selectedClient":"agy"}"#,
        )
        .unwrap();
        let panel = Panel::new(dir.path()).unwrap();
        let prefs = panel.preferences.lock();
        assert!(prefs.pinned);
        assert_eq!(
            prefs.hidden_clients,
            [
                crate::gateway::ClientId::Agy,
                crate::gateway::ClientId::Claude
            ]
        );
        assert_eq!(prefs.selected_client, Some(crate::gateway::ClientId::Agy));
    }
    #[test]
    fn legacy_preferences_default_visible_and_hidden_platforms_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("quick.json"),
            r#"{"pinned":true,"tab":"providers"}"#,
        )
        .unwrap();
        let panel = Panel::new(dir.path()).unwrap();
        let mut prefs = panel.preferences.lock().clone();
        assert!(prefs.hidden_clients.is_empty());
        assert_eq!(prefs.selected_client, None);
        prefs.hidden_clients = vec![crate::gateway::ClientId::Codex];
        prefs.selected_client = Some(crate::gateway::ClientId::Grok);
        std::fs::write(
            dir.path().join("quick.json"),
            serde_json::to_vec(&prefs).unwrap(),
        )
        .unwrap();
        let reopened = Panel::new(dir.path()).unwrap();
        let loaded = reopened.preferences.lock();
        assert!(loaded.pinned);
        assert_eq!(loaded.hidden_clients, prefs.hidden_clients);
        assert_eq!(loaded.selected_client, Some(crate::gateway::ClientId::Grok));
    }
    #[test]
    fn an_instance_goes_by_its_own_hidden_platforms_and_otherwise_by_the_earlier_list() {
        use crate::gateway::ClientId::{Agy, Codex, Dsh, Grok};
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("quick.json"),
            r#"{"pinned":false,"hiddenClients":["dsh"]}"#,
        )
        .unwrap();
        let mut prefs = Panel::new(dir.path()).unwrap().snapshot();
        assert_eq!(prefs.hidden_for("local"), [Dsh]);
        assert_eq!(prefs.hidden_for("server"), [Dsh]);

        prefs.hide_for("server".into(), vec![Agy, Grok, Agy]);
        assert_eq!(prefs.hidden_for("server"), [Agy, Grok]);
        assert_eq!(prefs.hidden_for("local"), [Dsh]);
        assert_eq!(prefs.hidden_clients, [Dsh]);

        // A list of its own that is empty shows every platform.
        prefs.hide_for("local".into(), Vec::new());
        assert!(prefs.hidden_for("local").is_empty());
        assert_eq!(prefs.hidden_for("another"), [Dsh]);

        std::fs::write(
            dir.path().join("quick.json"),
            serde_json::to_vec(&prefs).unwrap(),
        )
        .unwrap();
        let reopened = Panel::new(dir.path()).unwrap().snapshot();
        assert_eq!(reopened, prefs);
        assert_eq!(
            serde_json::to_value(&reopened).unwrap()["hiddenClientsByInstance"]["server"],
            serde_json::json!(["agy", "grok"])
        );
        prefs.hide_for("server".into(), vec![Codex]);
        assert_eq!(prefs.hidden_for("server"), [Codex]);
    }
    #[test]
    fn a_platform_of_a_later_version_is_passed_over_and_the_rest_is_kept() {
        use crate::gateway::ClientId::{Codex, Dsh};
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("quick.json");
        std::fs::write(
            &path,
            r#"{"pinned":true,"hiddenClients":["later","dsh"],"hiddenClientsByInstance":{"local":["codex","later"]},"selectedClient":"later"}"#,
        )
        .unwrap();
        let prefs = Panel::new(dir.path()).unwrap().snapshot();
        assert!(prefs.pinned);
        assert_eq!(prefs.hidden_clients, [Dsh]);
        assert_eq!(prefs.hidden_for("local"), [Codex]);
        assert_eq!(prefs.selected_client, None);
        assert!(path.exists());
    }
    #[test]
    fn damaged_settings_are_put_aside_and_unreadable_ones_left_alone() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("quick.json");
        let aside = dir.path().join("quick.json.corrupt");
        for damaged in ["{\"pinned\":true", "{\"pinned\":\"yes\"}"] {
            std::fs::write(&path, damaged).unwrap();
            let prefs = Panel::new(dir.path()).unwrap().snapshot();
            assert_eq!(prefs, Preferences::default());
            assert!(!path.exists());
            // Only the last one is kept.
            assert_eq!(std::fs::read_to_string(&aside).unwrap(), damaged);
        }
        std::fs::create_dir(&path).unwrap();
        assert!(Panel::new(dir.path()).is_err());
        assert!(path.is_dir());
    }
}
