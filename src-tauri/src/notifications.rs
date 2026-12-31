//! Shows the user what the Vela of this machine and of every other on the
//! list has to notify of. `book` says what of it is to be shown and how loud,
//! `words` what it says, and `native` hands it to the system.
use crate::{
    core::{NoticePreferences, Preferences},
    errors::code,
    gateway::{freeze, ClientId},
    instances::{self, LOCAL},
    main_window,
    notice::{self, Notice, Reason, Sent, Since},
    notice_links::{Asked, Host, Links},
    storage::{AppError, Result},
    Runtime,
};
use book::{Book, Loudness, Post};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::{
    future::Future,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::{Duration, Instant},
};
use tauri::Manager;
mod book;
mod native;
mod words;
use native::permission;

/// What happens together is gathered this long, so that it can be shown as
/// one.
const GATHER: Duration = Duration::from_millis(1500);
/// The seconds waited before each try at handing a notification over.
const TRIES: [u64; 3] = [0, 2, 10];

static ASKING: AtomicBool = AtomicBool::new(false);
static DELIVERY: Mutex<Delivery> = Mutex::new(Delivery::Idle);
static LAST_PERMISSION: Mutex<Option<String>> = Mutex::new(None);
static LAST_ERROR: Mutex<Option<String>> = Mutex::new(None);
/// How the last notification went.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Delivery {
    Idle,
    Pending,
    Accepted,
    Failed,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct State {
    pub permission: String,
    pub error: Option<String>,
    pub delivery: Delivery,
}
/// Where the click on a notification goes, but for opening the window: a page
/// of an instance, of one of its platforms or providers where it is of one.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Target {
    pub instance: String,
    pub page: Page,
    pub client_id: Option<ClientId>,
    pub provider_id: Option<String>,
    /// What is to be done there.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub action: Option<Action>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum Action {
    /// The provider is opened to be edited.
    Edit,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum Page {
    Overview,
    Gateway,
    Logs,
    Accounts,
    /// The list of the machines, which lies over the page shown: whichever
    /// instance that is of stays.
    Instances,
}
fn state(app: &tauri::AppHandle, request: bool) -> State {
    match permission(request, &app.config().identifier) {
        Ok(permission) => {
            *LAST_PERMISSION.lock() = Some(permission.clone());
            State {
                permission,
                error: LAST_ERROR.lock().clone(),
                delivery: *DELIVERY.lock(),
            }
        }
        Err(e) => State {
            permission: "unknown".into(),
            error: Some(e.message),
            delivery: *DELIVERY.lock(),
        },
    }
}
#[tauri::command]
pub async fn notification_permission(
    app: tauri::AppHandle,
    request: Option<bool>,
    r: tauri::State<'_, Arc<Runtime>>,
) -> Result<State> {
    let request = request.unwrap_or(false) && r.core.lock().preferences().system_notifications;
    tauri::async_runtime::spawn_blocking(move || state(&app, request))
        .await
        .map_err(|_| AppError::new(code::NOTIFICATION, "通知状态读取失败"))
}
pub fn on_manual_open(app: &tauri::AppHandle) {
    let Some(r) = app.try_state::<Arc<Runtime>>() else {
        return;
    };
    if !r.core.lock().preferences().system_notifications || ASKING.swap(true, Ordering::AcqRel) {
        return;
    }
    let app = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let value = state(&app, true);
        crate::emit_main_notification_state(&app, value);
        ASKING.store(false, Ordering::Release);
    });
}
fn publish_delivery(app: &tauri::AppHandle, delivery: Delivery, error: Option<String>) {
    *DELIVERY.lock() = delivery;
    *LAST_ERROR.lock() = error.clone();
    crate::emit_main_notification_state(
        app,
        State {
            permission: LAST_PERMISSION
                .lock()
                .clone()
                .unwrap_or_else(|| "unknown".into()),
            error,
            delivery,
        },
    );
}
/// Hands a notification to the system. One that only brings another up to
/// date goes nowhere once the user has cleared that one away.
async fn submit(
    app: &tauri::AppHandle,
    id: String,
    words: words::Words,
    loudness: Loudness,
    target: String,
) -> Result<()> {
    let app = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let name = &app.config().identifier;
        let current = permission(false, name)?;
        *LAST_PERMISSION.lock() = Some(current.clone());
        if current != "granted" {
            return Err(AppError::new(code::NOTIFICATION_DENIED, "系统未允许通知"));
        }
        if loudness == Loudness::Quiet && !native::standing(name, &id) {
            return Ok(());
        }
        let shown = native::Shown {
            id: &id,
            words: &words,
            loudness,
            target: &target,
        };
        native::send(name, &shown)
    })
    .await
    .map_err(|_| AppError::new(code::NOTIFICATION, "通知发送任务中断"))?
}
fn delivered(app: &tauri::AppHandle, result: &Result<()>) {
    match result {
        Ok(()) => publish_delivery(app, Delivery::Accepted, None),
        Err(e) => publish_delivery(app, Delivery::Failed, Some(e.message.clone())),
    }
}
#[tauri::command]
pub async fn test_notification(app: tauri::AppHandle) -> Result<State> {
    publish_delivery(&app, Delivery::Pending, None);
    let words = words::Words {
        title: "Vela".into(),
        machine: None,
        body: crate::i18n::tr!("测试通知"),
    };
    let id = "test".to_owned();
    let result = submit(&app, id, words, Loudness::Sound, String::new()).await;
    delivered(&app, &result);
    tauri::async_runtime::spawn_blocking(move || state(&app, false))
        .await
        .map_err(|_| AppError::new(code::NOTIFICATION, "通知状态读取失败"))
}
#[tauri::command]
pub fn open_notification_settings() -> Result<()> {
    #[cfg(target_os = "macos")]
    let target = "x-apple.systempreferences:com.apple.Notifications-Settings.extension";
    #[cfg(windows)]
    let target = "ms-settings:notifications";
    open::that(target).map_err(|_| AppError::new(code::NOTIFICATION, "无法打开系统通知设置"))
}

/// Where the notices of every instance come together.
#[derive(Default)]
struct Desk {
    book: Mutex<Book>,
    /// What the user wants to be told of, or nothing at all.
    rules: Mutex<Option<NoticePreferences>>,
    wake: tokio::sync::Notify,
}
impl Desk {
    fn hear(&self, instance: &str, sent: Sent) {
        let rules = self.rules.lock().clone();
        let Some(rules) = rules else { return };
        let due = self
            .book
            .lock()
            .hear(instance, sent, &rules, Instant::now());
        if due {
            self.wake.notify_one();
        }
    }
    /// Something of the freeze of this machine's own requests begins or ends.
    fn of_freeze(&self, reason: Reason, platform: Option<ClientId>, state: notice::State) {
        let notice = Notice {
            state,
            ..Notice::new(reason, platform)
        };
        let run = String::new();
        self.hear(LOCAL, Sent { run, notice });
    }
    fn freeze_changed(&self, view: &freeze::View) {
        let ended = notice::State::Cleared;
        for client in view.clients.iter().filter(|client| !client.status.frozen) {
            self.of_freeze(Reason::StillFrozen, Some(client.client_id), ended);
        }
        if !view.frozen {
            self.of_freeze(Reason::FreezeDone, None, ended);
        }
    }
}
/// `sent` is of `instance`'s Vela, which may be this one.
pub(crate) fn hear(app: &tauri::AppHandle, instance: &str, sent: Sent) {
    if let Some(desk) = app.try_state::<Arc<Desk>>() {
        desk.hear(instance, sent);
    }
}
/// There is a newer Vela to update this one to. Each version is told of once:
/// until the system took that, it is told of again whenever it is found.
pub(crate) fn update_available(app: &tauri::AppHandle, version: &str) {
    let wanted = app
        .try_state::<Arc<Desk>>()
        .is_some_and(|desk| desk.rules.lock().as_ref().is_some_and(|r| r.updates));
    if !wanted || app.state::<crate::quick::Panel>().told_of_version(version) {
        return;
    }
    let notice = Notice {
        version: Some(version.to_owned()),
        ..Notice::new(Reason::UpdateAvailable, None)
    };
    let run = String::new();
    hear(app, LOCAL, Sent { run, notice });
}
/// Something of the freeze of this machine's own requests.
pub(crate) fn of_freeze(app: &tauri::AppHandle, reason: Reason, platform: Option<ClientId>) {
    if let Some(desk) = app.try_state::<Arc<Desk>>() {
        desk.of_freeze(reason, platform, notice::State::Raised);
    }
}
/// What was to be said of a freeze is taken back once that is over.
pub(crate) fn freeze_changed(app: &tauri::AppHandle, view: &freeze::View) {
    if let Some(desk) = app.try_state::<Arc<Desk>>() {
        desk.freeze_changed(view);
    }
}
/// Goes by what the user wants to be told of from here on.
pub(crate) fn preferences_changed(app: &tauri::AppHandle, preferences: &Preferences) {
    let rules = preferences
        .system_notifications
        .then(|| preferences.notices.clone());
    let servers = rules
        .as_ref()
        .is_some_and(|r| r.faults || r.quota || r.routing || r.instances);
    if let Some(desk) = app.try_state::<Arc<Desk>>() {
        let mut held = desk.rules.lock();
        if *held == rules {
            return;
        }
        if rules.is_none() {
            *desk.book.lock() = Book::default();
        }
        *held = rules;
    }
    if let Some(links) = app.try_state::<Arc<Links>>() {
        links.wanted(servers);
    }
}

/// The rest of the app as the links to the other machines see it.
struct App(tauri::AppHandle);
impl Host for App {
    fn hear(&self, machine: &str, sent: Sent) {
        hear(&self.0, machine, sent);
    }
    fn gone(&self, machine: &str) {
        if let Some(desk) = self.0.try_state::<Arc<Desk>>() {
            desk.book.lock().forget(machine);
        }
    }
    fn ask(&self, machine: String, since: Since) -> Asked {
        let service = self.0.state::<Arc<instances::Service>>().inner().clone();
        Box::pin(async move { service.missed_notices(&machine, &since).await })
    }
    /// Looks for a way out to addresses kept for documentation. Nothing is
    /// sent: connecting a datagram socket only picks the way.
    fn online(&self) -> bool {
        [("0.0.0.0:0", "192.0.2.1:9"), ("[::]:0", "[2001:db8::1]:9")]
            .iter()
            .any(|(from, to)| {
                std::net::UdpSocket::bind(from).is_ok_and(|socket| socket.connect(to).is_ok())
            })
    }
}

/// Takes in what there is to notify of from here on. Comes before the
/// instances and this machine's own Vela start, whose first word it hears.
pub(crate) fn connect(app: &tauri::AppHandle, preferences: &Preferences) {
    // What an earlier start of Vela left there is brought up to date by
    // nobody any more.
    native::clear(&app.config().identifier);
    let desk = Arc::new(Desk::default());
    app.manage(desk.clone());
    let host = Arc::new(App(app.clone()));
    app.manage(Links::new(crate::remote::system(), host));
    let clicked = app.clone();
    native::initialize(move |target| {
        // One left by another version may make no sense: Vela opens then.
        main_window::open_target(&clicked, serde_json::from_str(target).ok());
    });
    preferences_changed(app, preferences);
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        loop {
            desk.wake.notified().await;
            tokio::time::sleep(GATHER).await;
            let rules = desk.rules.lock().clone();
            let Some(rules) = rules else { continue };
            let posts = desk.book.lock().take(&rules, Instant::now());
            for post in posts {
                show(&app, &desk, post).await;
            }
        }
    });
}
async fn show(app: &tauri::AppHandle, desk: &Desk, post: Post) {
    let machines = app
        .state::<Arc<instances::Service>>()
        .state()
        .map(|state| state.machines)
        .unwrap_or_default();
    let name = |id: &str| {
        let known = machines.iter().find(|machine| machine.id == id);
        known.map(|machine| machine.name.clone())
    };
    let quiet = post.loudness == Loudness::Quiet;
    let hand_over = |post: &Post| {
        if !quiet {
            publish_delivery(app, Delivery::Pending, None);
        }
        let words = words::words(post, !machines.is_empty(), name);
        let target = words::target(post).and_then(|target| serde_json::to_string(&target).ok());
        let target = target.unwrap_or_default();
        submit(app, post.id.clone(), words, post.loudness, target)
    };
    let Some((post, result)) = deliver(desk, post, hand_over).await else {
        return;
    };
    if quiet {
        return;
    }
    if result.is_ok() {
        let mut versions = (post.listed().iter())
            .flat_map(|told| &told.parts)
            .filter_map(|part| part.notice.version.as_ref());
        if let Some(version) = versions.next() {
            app.state::<crate::quick::Panel>().remember_version(version);
        }
    }
    delivered(app, &result);
}
/// Hands `post` over until the system takes it, each time without what the
/// user has turned off by then, or what is no longer so. What was handed over
/// last and how that went, or `None` where nothing of it was left to be.
async fn deliver<F: Future<Output = Result<()>>>(
    desk: &Desk,
    mut post: Post,
    hand_over: impl Fn(&Post) -> F,
) -> Option<(Post, Result<()>)> {
    let quiet = post.loudness == Loudness::Quiet;
    let mut last = None;
    for wait in &TRIES[..if quiet { 1 } else { TRIES.len() }] {
        tokio::time::sleep(Duration::from_secs(*wait)).await;
        let rules = desk.rules.lock().clone();
        let Some(left) = rules.and_then(|rules| desk.book.lock().still(&post, &rules)) else {
            break;
        };
        let result = hand_over(&left).await;
        let again = matches!(&result, Err(e) if e.code != code::NOTIFICATION_DENIED);
        last = Some((left, result));
        if !again {
            break;
        }
    }
    if !quiet {
        if let Some((shown, Ok(()))) = &last {
            post.told
                .retain(|told| !shown.told.iter().any(|other| other.key == told.key));
        }
        desk.book.lock().unseen(&post);
    }
    last
}

#[cfg(test)]
mod tests;
