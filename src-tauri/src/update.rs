//! Vela's own updates. The updater plugin reads the release feed and checks
//! what it downloads against the key built into the app; this module keeps
//! the release a check found, installs it when asked and leaves a note in
//! `~/.vela` that tells the next launch what came of it.
use crate::errors::code;
use crate::storage::{self, AppError, Result};
use crate::Runtime;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};
use std::time::Duration;
use tauri::Emitter;
use tauri_plugin_updater::{Update, UpdaterExt};

pub const REPOSITORY_URL: &str = "https://github.com/lich13/vela";
pub const RELEASES_URL: &str = "https://github.com/lich13/vela/releases";
/// Told to the windows whenever a check answers.
pub const EVENT: &str = "app-update";

const CHECK_TIMEOUT: Duration = Duration::from_secs(30);
/// The plugin sets no limit on the download, which only a check's does not cover.
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(15 * 60);
const FIRST_CHECK_DELAY: Duration = Duration::from_secs(30);
/// How often the background check wakes to see whether a day has passed.
const CHECK_TICK: Duration = Duration::from_secs(60 * 60);
const CHECK_INTERVAL_SECS: u64 = 24 * 60 * 60;
/// Progress goes out at most once per this many bytes received.
const PROGRESS_STEP: u64 = 256 * 1024;
const RELAUNCH_FILE: &str = "update-relaunch";
/// A note older than this was left by an install that never came back.
const RELAUNCH_FRESH_SECS: u64 = 60 * 60;

/// What the last check found.
#[derive(Debug, Clone, Default, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Info {
    pub has_update: bool,
    pub latest_version: Option<String>,
    /// The release notes as the feed gives them.
    pub notes: Option<String>,
    /// When the release was published, in RFC 3339.
    pub date: Option<String>,
}
impl Info {
    fn of(update: Option<&Update>) -> Self {
        update.map_or_else(Self::default, |update| Self {
            has_update: true,
            latest_version: Some(update.version.clone()),
            notes: update.body.clone().filter(|notes| !notes.trim().is_empty()),
            date: update
                .date
                .and_then(|date| chrono::DateTime::from_timestamp(date.unix_timestamp(), 0))
                .map(|date| date.to_rfc3339_opts(chrono::SecondsFormat::Secs, true)),
        })
    }
}

/// What the install before this launch came to.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Relaunched {
    pub version: String,
    /// Why the app is still the version it was.
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct View {
    /// `None` until a check has answered since the app started.
    pub update: Option<Info>,
    /// Handed to the main window once.
    pub relaunch: Option<Relaunched>,
}

/// How a download goes, for the window that asked for it.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(tag = "phase", rename_all = "camelCase")]
pub enum Progress {
    /// `total` is `None` when the server gives no length.
    Downloading { received: u64, total: Option<u64> },
    /// The download is verified and the app leaves to install it.
    Installing,
}

/// The note an install leaves for the launch after it.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
struct Note {
    version: String,
    created_at: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    error: Option<String>,
}

fn write_note(data: &Path, note: &Note) -> Result<()> {
    let bytes = serde_json::to_vec(note).map_err(|_| refused("无法记录更新状态"))?;
    storage::atomic_write(&data.join(RELAUNCH_FILE), &bytes, None)
}

fn remove_note(data: &Path) {
    let _ = std::fs::remove_file(data.join(RELAUNCH_FILE));
}

/// Reads and removes the note an install left for this launch: what came of
/// it when the note is fresh, nothing otherwise.
pub(crate) fn take_relaunch(data: &Path, current: &str, now: u64) -> Option<Relaunched> {
    let path = data.join(RELAUNCH_FILE);
    let bytes = storage::read_bounded(&path, 64 * 1024);
    if !matches!(bytes, Ok(None)) {
        remove_note(data);
    }
    let note: Note = serde_json::from_slice(&bytes.ok()??).ok()?;
    settle(note, current, now)
}

fn settle(note: Note, current: &str, now: u64) -> Option<Relaunched> {
    // A clock set back since leaves a note from the future; it is as fresh.
    if now.saturating_sub(note.created_at) > RELAUNCH_FRESH_SECS {
        return None;
    }
    let error = note.error.or_else(|| {
        (note.version != current).then(|| format!("未能更新到 v{}，请重新检查更新", note.version))
    });
    Some(Relaunched {
        version: note.version,
        error,
    })
}

fn refused(message: &str) -> AppError {
    AppError::new(code::UPDATE, message)
}

fn check_failed(error: tauri_plugin_updater::Error) -> AppError {
    use tauri_plugin_updater::Error;
    refused(match error {
        Error::Reqwest(_) | Error::Network(_) => "无法连接 GitHub",
        Error::ReleaseNotFound => "GitHub 上暂无更新信息",
        Error::TargetNotFound(_) | Error::TargetsNotFound(_) => "新版本没有适用于本机的更新包",
        _ => "更新检查失败",
    })
}

fn download_failed(error: tauri_plugin_updater::Error) -> AppError {
    use tauri_plugin_updater::Error;
    refused(match error {
        Error::Reqwest(_) | Error::Network(_) => "下载更新失败，请检查网络后重试",
        Error::Minisign(_)
        | Error::Base64(_)
        | Error::SignatureUtf8(_)
        | Error::SignedVersionMismatch { .. }
        | Error::MissingSignedVersion => "更新包签名校验失败，已停止更新",
        _ => "下载更新失败",
    })
}

/// What decides whether an install may start. Reading it changes nothing.
#[derive(Debug, Default)]
struct Readiness<'a> {
    debug_build: bool,
    installing: bool,
    leaving: bool,
    signing_in: bool,
    /// macOS: the bundle runs outside the Applications folders.
    misplaced: bool,
    /// Windows: started with arguments the installer would hand on again.
    launched_with_arguments: bool,
    /// The version the last check found.
    found: Option<&'a str>,
}
impl Readiness<'_> {
    fn refusal(&self, version: &str) -> Option<AppError> {
        let message = if self.debug_build {
            "开发版本不支持应用内更新"
        } else if self.installing {
            "更新正在进行"
        } else if self.leaving {
            "Vela 正在退出"
        } else if self.signing_in {
            "请先完成或取消正在进行的登录，再更新"
        } else if self.misplaced {
            "请先把 Vela 移到“应用程序”文件夹并从那里打开，再更新"
        } else if self.launched_with_arguments {
            "请退出并重新打开 Vela 后再更新"
        } else {
            match self.found {
                None => "请先检查更新",
                Some(found) if found != version => "可更新的版本已变化，请重新确认",
                Some(_) => return None,
            }
        };
        Some(refused(message))
    }
}

/// Whether a Mac bundle sits where an update may replace it: in
/// `/Applications` or the user's `~/Applications`, as the link registration
/// requires too. One run from a disk image or a translocated copy is not.
#[cfg(any(target_os = "macos", test))]
fn in_applications(bundle: &Path, home: Option<&Path>) -> bool {
    bundle.extension().is_some_and(|e| e == "app")
        && (bundle.starts_with("/Applications")
            || home.is_some_and(|home| bundle.starts_with(home.join("Applications"))))
}

#[cfg(target_os = "macos")]
fn misplaced() -> bool {
    std::env::current_exe()
        .ok()
        .and_then(|exe| tauri_plugin_updater::extract_path_from_executable(&exe).ok())
        .is_none_or(|bundle| !in_applications(&bundle, dirs::home_dir().as_deref()))
}
#[cfg(not(target_os = "macos"))]
fn misplaced() -> bool {
    false
}

/// Whether the app was started with nothing but the login-start argument.
/// The Windows installer starts the new version with the arguments of this
/// one, and anything else, such as an import link, would run a second time.
#[cfg(any(windows, test))]
fn only_login_argument<S: AsRef<std::ffi::OsStr>>(args: &[S]) -> bool {
    args.iter()
        .skip(1)
        .all(|arg| arg.as_ref() == crate::startup::LOGIN_ARG)
}

#[cfg(windows)]
fn launched_with_arguments() -> bool {
    !only_login_argument(&std::env::args_os().collect::<Vec<_>>())
}
#[cfg(not(windows))]
fn launched_with_arguments() -> bool {
    false
}

#[derive(Default)]
struct Found {
    checked: bool,
    update: Option<Update>,
}

/// The releases checks found and the install under way, kept for the life
/// of the app.
pub(crate) struct Service {
    found: Mutex<Found>,
    relaunch: Mutex<Option<Relaunched>>,
    installing: AtomicBool,
    /// The Windows installer hook ran: the windows and the tray are gone.
    #[cfg(windows)]
    cleaned_up: Arc<AtomicBool>,
}

/// Holds the one install at a time, and lets go of it unless kept.
struct Installing<'a> {
    flag: &'a AtomicBool,
    kept: bool,
}
impl Installing<'_> {
    /// Past this the app leaves; nothing installs again in this process.
    fn keep(mut self) {
        self.kept = true;
    }
}
impl Drop for Installing<'_> {
    fn drop(&mut self) {
        if !self.kept {
            self.flag.store(false, Ordering::Release);
        }
    }
}

impl Service {
    pub(crate) fn new(relaunch: Option<Relaunched>) -> Self {
        Self {
            found: Mutex::default(),
            relaunch: Mutex::new(relaunch),
            installing: AtomicBool::new(false),
            #[cfg(windows)]
            cleaned_up: Arc::default(),
        }
    }

    pub(crate) fn view(&self, main: bool) -> View {
        let found = self.found.lock();
        View {
            update: found.checked.then(|| Info::of(found.update.as_ref())),
            relaunch: if main {
                self.relaunch.lock().take()
            } else {
                None
            },
        }
    }

    /// Asks the release feed, keeps what it says and tells the windows.
    pub(crate) async fn check(&self, app: &tauri::AppHandle) -> Result<Info> {
        let builder = app.updater_builder().timeout(CHECK_TIMEOUT);
        // The plugin's own hook does the same cleanup; this one also notes
        // that Tauri is past use should the installer then fail to start.
        #[cfg(windows)]
        let builder = {
            let app = app.clone();
            let cleaned_up = self.cleaned_up.clone();
            builder.on_before_exit(move || {
                cleaned_up.store(true, Ordering::Release);
                app.cleanup_before_exit();
            })
        };
        let found = builder
            .build()
            .map_err(check_failed)?
            .check()
            .await
            .map_err(check_failed)?;
        let info = Info::of(found.as_ref());
        *self.found.lock() = Found {
            checked: true,
            update: found,
        };
        let _ = app.emit(EVENT, &info);
        Ok(info)
    }

    /// The release to install, when nothing stands in the way.
    fn ready(&self, r: &Runtime, version: &str) -> Result<Update> {
        let signing_in = crate::login_active(&r.shell.login.lock().state);
        let found = self.found.lock();
        let readiness = Readiness {
            debug_build: cfg!(debug_assertions),
            installing: self.installing.load(Ordering::Acquire),
            leaving: r.quit_pending.load(Ordering::Relaxed) || r.quitting.load(Ordering::Relaxed),
            signing_in,
            misplaced: misplaced(),
            launched_with_arguments: launched_with_arguments(),
            found: found.update.as_ref().map(|update| update.version.as_str()),
        };
        if let Some(error) = readiness.refusal(version) {
            return Err(error);
        }
        found.update.clone().ok_or_else(|| refused("请先检查更新"))
    }

    fn begin(&self) -> Option<Installing<'_>> {
        self.installing
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .ok()
            .map(|_| Installing {
                flag: &self.installing,
                kept: false,
            })
    }
}

/// Checks once some time after the app starts and then daily, while the
/// preference allows. What it finds goes to the windows; a failure is kept
/// quiet.
pub(crate) fn watch(app: tauri::AppHandle, r: Arc<Runtime>, service: Arc<Service>) {
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(FIRST_CHECK_DELAY).await;
        let mut last = None;
        loop {
            if r.quit_pending.load(Ordering::Relaxed) || r.quitting.load(Ordering::Relaxed) {
                return;
            }
            let now = storage::now_secs();
            if r.core.lock().preferences().auto_check_updates
                && due(last, now)
                && !service.installing.load(Ordering::Acquire)
            {
                last = Some(now);
                let _ = service.check(&app).await;
            }
            tokio::time::sleep(CHECK_TICK).await;
        }
    });
}

/// Whether a day has passed since the last background check. The wall clock
/// decides, as a sleeping machine does not count the time its timers miss.
fn due(last: Option<u64>, now: u64) -> bool {
    last.is_none_or(|last| now < last || now - last >= CHECK_INTERVAL_SECS)
}

async fn download(update: &Update, channel: &tauri::ipc::Channel<Progress>) -> Result<Vec<u8>> {
    let mut received = 0u64;
    let mut told = 0u64;
    let downloading = update.download(
        |chunk, total| {
            received += chunk as u64;
            if received - told >= PROGRESS_STEP || total == Some(received) {
                told = received;
                let _ = channel.send(Progress::Downloading { received, total });
            }
        },
        // Called before the download is verified, so it says nothing.
        || {},
    );
    match tokio::time::timeout(DOWNLOAD_TIMEOUT, downloading).await {
        Ok(Ok(bytes)) => Ok(bytes),
        Ok(Err(error)) => Err(download_failed(error)),
        Err(_) => Err(refused("下载更新超时，请稍后重试")),
    }
}

/// Downloads the release the last check found, stops the gateways as quitting
/// does and installs it. The app restarts as the new version, or as this one
/// with the reason when the install fails.
#[tauri::command]
pub(crate) async fn install_update(
    app: tauri::AppHandle,
    r: tauri::State<'_, Arc<Runtime>>,
    service: tauri::State<'_, Arc<Service>>,
    version: String,
    channel: tauri::ipc::Channel<Progress>,
) -> Result<()> {
    let r = r.inner().clone();
    let service = service.inner().clone();
    let update = service.ready(&r, &version)?;
    let installing = service.begin().ok_or_else(|| refused("更新正在进行"))?;
    let bytes = download(&update, &channel).await?;
    let _ = channel.send(Progress::Installing);
    let data = r.data.clone();
    write_note(
        &data,
        &Note {
            version: update.version.clone(),
            created_at: storage::now_secs(),
            error: None,
        },
    )?;
    if let Err(error) = crate::leave_for_update(&r).await {
        remove_note(&data);
        return Err(error);
    }
    // The gateways are stopped and the poll has ended, neither to be started
    // again in this process: from here every way out is a restart.
    installing.keep();
    let package = update.clone();
    let installed = tauri::async_runtime::spawn_blocking(move || package.install(bytes)).await;
    let error = match installed {
        // macOS: the new bundle is in place. Windows never returns here.
        Ok(Ok(())) => {
            app.request_restart();
            return Ok(());
        }
        // The old bundle could not be put back, so there is nothing to restart.
        Ok(Err(tauri_plugin_updater::Error::PreviousAppNotRestored(kept))) => {
            remove_note(&data);
            return Err(refused(&format!(
                "安装更新失败，原来的 Vela 保留在 {}，请把它移回“应用程序”文件夹后重新打开",
                kept.display()
            )));
        }
        Ok(Err(error)) => format!("安装更新失败（{error}），仍在使用当前版本"),
        Err(_) => "安装更新失败，仍在使用当前版本".to_owned(),
    };
    let _ = write_note(
        &data,
        &Note {
            version: update.version.clone(),
            created_at: storage::now_secs(),
            error: Some(error),
        },
    );
    // The installer hook already took the windows and the tray down, after
    // which Tauri is not to be used: only the instance lock is let go.
    #[cfg(windows)]
    if service.cleaned_up.load(Ordering::Acquire) {
        tauri_plugin_single_instance::destroy(&app);
        tauri::process::restart(&tauri::Manager::env(&app));
    }
    app.request_restart();
    Ok(())
}

#[tauri::command]
pub(crate) fn get_app_update(
    window: tauri::WebviewWindow,
    service: tauri::State<'_, Arc<Service>>,
) -> View {
    service.view(window.label() == "main")
}

pub fn open_repository() -> Result<()> {
    open::that(REPOSITORY_URL).map_err(|_| AppError::new(code::OPEN, "无法打开 GitHub"))
}

pub fn open_releases() -> Result<()> {
    open::that(RELEASES_URL).map_err(|_| AppError::new(code::OPEN, "无法打开 GitHub"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn note(version: &str, created_at: u64, error: Option<&str>) -> Note {
        Note {
            version: version.into(),
            created_at,
            error: error.map(Into::into),
        }
    }

    #[test]
    fn a_relaunch_note_tells_the_outcome_once_and_only_while_fresh() {
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path();
        let now = 1_800_000_000;

        write_note(data, &note("0.62.0", now - 60, None)).unwrap();
        assert_eq!(
            take_relaunch(data, "0.62.0", now),
            Some(Relaunched {
                version: "0.62.0".into(),
                error: None
            })
        );
        assert!(!data.join(RELAUNCH_FILE).exists(), "read once, then gone");
        assert_eq!(take_relaunch(data, "0.62.0", now), None);

        write_note(data, &note("0.62.0", now - 30, Some("安装更新失败"))).unwrap();
        assert_eq!(
            take_relaunch(data, "0.61.0", now),
            Some(Relaunched {
                version: "0.62.0".into(),
                error: Some("安装更新失败".into())
            })
        );

        // Neither updated nor failed: the installer never finished.
        write_note(data, &note("0.62.0", now - 30, None)).unwrap();
        let outcome = take_relaunch(data, "0.61.0", now).unwrap();
        assert!(outcome.error.unwrap().contains("v0.62.0"));

        write_note(data, &note("0.62.0", now - RELAUNCH_FRESH_SECS - 1, None)).unwrap();
        assert_eq!(take_relaunch(data, "0.62.0", now), None);
        assert!(
            !data.join(RELAUNCH_FILE).exists(),
            "a stale note is removed too"
        );

        std::fs::write(data.join(RELAUNCH_FILE), b"{not json").unwrap();
        assert_eq!(take_relaunch(data, "0.62.0", now), None);
        assert!(
            !data.join(RELAUNCH_FILE).exists(),
            "an unreadable note is removed"
        );

        // A clock set back since the note was written.
        write_note(data, &note("0.62.0", now + 120, None)).unwrap();
        assert!(take_relaunch(data, "0.62.0", now).is_some());
    }

    #[test]
    fn an_install_is_refused_before_anything_changes() {
        let ready = || Readiness {
            found: Some("0.62.0"),
            ..Default::default()
        };
        assert!(ready().refusal("0.62.0").is_none());
        let refusal = |readiness: Readiness| readiness.refusal("0.62.0").unwrap().message;

        assert_eq!(
            refusal(Readiness {
                found: Some("0.63.0"),
                ..ready()
            }),
            "可更新的版本已变化，请重新确认"
        );
        assert_eq!(
            refusal(Readiness {
                found: None,
                ..ready()
            }),
            "请先检查更新"
        );
        assert_eq!(
            refusal(Readiness {
                signing_in: true,
                ..ready()
            }),
            "请先完成或取消正在进行的登录，再更新"
        );
        assert_eq!(
            refusal(Readiness {
                launched_with_arguments: true,
                ..ready()
            }),
            "请退出并重新打开 Vela 后再更新"
        );
        assert!(refusal(Readiness {
            misplaced: true,
            ..ready()
        })
        .contains("应用程序"));
        assert_eq!(
            refusal(Readiness {
                installing: true,
                ..ready()
            }),
            "更新正在进行"
        );
        assert_eq!(
            refusal(Readiness {
                leaving: true,
                ..ready()
            }),
            "Vela 正在退出"
        );
        assert_eq!(
            refusal(Readiness {
                debug_build: true,
                ..ready()
            }),
            "开发版本不支持应用内更新"
        );
        for refused in [
            Readiness {
                found: None,
                ..ready()
            },
            Readiness {
                signing_in: true,
                ..ready()
            },
        ] {
            assert_eq!(refused.refusal("0.62.0").unwrap().code, code::UPDATE);
        }
    }

    #[test]
    fn only_a_bundle_in_an_applications_folder_is_replaced() {
        let home = PathBuf::from("/Users/fixture");
        for (bundle, allowed) in [
            ("/Applications/Vela.app", true),
            ("/Applications/Tools/Vela.app", true),
            ("/Users/fixture/Applications/Vela.app", true),
            ("/Volumes/Vela/Vela.app", false),
            (
                "/private/var/folders/x/AppTranslocation/0000/d/Vela.app",
                false,
            ),
            ("/Users/fixture/Downloads/Vela.app", false),
            ("/ApplicationsCopy/Vela.app", false),
            ("/Applications/vela", false),
        ] {
            assert_eq!(
                in_applications(Path::new(bundle), Some(&home)),
                allowed,
                "{bundle}"
            );
        }
        assert!(!in_applications(
            Path::new("/Users/fixture/Applications/Vela.app"),
            None
        ));
    }

    #[test]
    fn only_the_login_argument_may_be_handed_to_the_installer() {
        let exe = r"C:\Users\fixture\AppData\Local\Vela\vela.exe";
        assert!(only_login_argument(&[exe]));
        assert!(only_login_argument(&[exe, crate::startup::LOGIN_ARG]));
        assert!(!only_login_argument(&[exe, "ccswitch://v1/import?x=1"]));
        assert!(!only_login_argument(&[
            exe,
            crate::startup::LOGIN_ARG,
            "--other"
        ]));
    }

    #[test]
    fn the_background_check_runs_daily_by_the_wall_clock() {
        let now = 1_800_000_000;
        assert!(due(None, now));
        assert!(!due(Some(now - 60), now));
        assert!(due(Some(now - CHECK_INTERVAL_SECS), now));
        assert!(due(Some(now + 60), now), "a clock set back checks again");
    }

    #[test]
    fn the_install_slot_is_released_unless_kept() {
        let service = Service::new(None);
        let first = service.begin().expect("free");
        assert!(service.begin().is_none(), "one install at a time");
        drop(first);
        let second = service.begin().expect("released on a failure");
        second.keep();
        assert!(service.begin().is_none(), "kept once the app leaves");
    }

    #[test]
    fn the_relaunch_outcome_goes_to_the_main_window_once() {
        let outcome = Relaunched {
            version: "0.62.0".into(),
            error: None,
        };
        let service = Service::new(Some(outcome.clone()));
        assert_eq!(
            service.view(false),
            View {
                update: None,
                relaunch: None
            }
        );
        assert_eq!(service.view(true).relaunch, Some(outcome));
        assert_eq!(service.view(true).relaunch, None);
    }

    #[test]
    fn progress_and_views_serialize_for_the_window() {
        assert_eq!(
            serde_json::to_value(Progress::Downloading {
                received: 10,
                total: None
            })
            .unwrap(),
            serde_json::json!({"phase": "downloading", "received": 10, "total": null})
        );
        assert_eq!(
            serde_json::to_value(Progress::Installing).unwrap(),
            serde_json::json!({"phase": "installing"})
        );
        assert_eq!(
            serde_json::to_value(Info::default()).unwrap(),
            serde_json::json!({"hasUpdate": false, "latestVersion": null, "notes": null, "date": null})
        );
    }

    #[test]
    fn the_shipped_configuration_points_the_updater_at_signed_releases() {
        let conf: serde_json::Value =
            serde_json::from_str(include_str!("../tauri.conf.json")).unwrap();
        assert_eq!(conf["bundle"]["createUpdaterArtifacts"], true);
        let config: tauri_plugin_updater::Config =
            serde_json::from_value(conf["plugins"]["updater"].clone()).unwrap();
        assert!(config.require_signed_version);
        assert!(!config.allow_downgrades);
        assert_eq!(
            config
                .endpoints
                .iter()
                .map(|u| u.as_str())
                .collect::<Vec<_>>(),
            ["https://github.com/lich13/vela/releases/latest/download/latest.json"]
        );
        // Passive: a progress window, then the app is started again.
        assert_eq!(
            config.windows.as_ref().unwrap().install_mode.nsis_args(),
            ["/P"]
        );
        use base64::Engine;
        let key = base64::engine::general_purpose::STANDARD
            .decode(config.pubkey.trim())
            .unwrap();
        assert!(String::from_utf8(key)
            .unwrap()
            .starts_with("untrusted comment: minisign public key"));
        // `updater_builder` reads the plugin's state, so the app registers it.
        let lib = include_str!("lib.rs");
        assert!(lib.contains(".plugin(tauri_plugin_updater::Builder::new().build())"));
    }

    #[test]
    fn automatic_checks_are_on_unless_turned_off() {
        let saved = serde_json::json!({
            "codexHome": "/fixture/.codex",
            "cliPath": "",
            "theme": "system",
        });
        let preferences: crate::core::Preferences = serde_json::from_value(saved).unwrap();
        assert!(preferences.auto_check_updates);
    }
}
