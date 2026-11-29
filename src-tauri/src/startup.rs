//! Native login items for installed bundles and hidden launches.
use crate::errors::code;
use crate::storage::{self, AppError, Result};
use parking_lot::Mutex;
use serde::Serialize;
#[cfg(any(target_os = "macos", test))]
use std::path::{Path, PathBuf};

pub const LOGIN_ARG: &str = "--vela-login-startup";
#[cfg(windows)]
const RUN_KEY: &str = "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Run";
#[cfg(windows)]
const RUN_VALUE: &str = "Vela";

pub fn is_login_argument(arg: &str) -> bool {
    arg == LOGIN_ARG
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct View {
    pub launch_on_boot: bool,
}
pub struct Service {
    lock: Mutex<()>,
}
impl Service {
    pub fn new() -> Self {
        Self {
            lock: Mutex::new(()),
        }
    }
    pub fn view(&self) -> Result<View> {
        let _guard = self.lock.lock();
        Ok(View {
            launch_on_boot: registered()?,
        })
    }
    pub fn update(&self, enabled: bool) -> Result<View> {
        let _guard = self.lock.lock();
        register(enabled)?;
        Ok(View {
            launch_on_boot: enabled,
        })
    }
}
#[cfg(target_os = "macos")]
fn executable() -> Result<PathBuf> {
    std::env::current_exe().map_err(storage::io_error)
}
fn registered() -> Result<bool> {
    #[cfg(target_os = "macos")]
    {
        crate::startup_macos::actual(&executable()?)
    }
    #[cfg(windows)]
    {
        use winreg::{enums::HKEY_CURRENT_USER, RegKey};
        let expected = windows_command()?;
        match RegKey::predef(HKEY_CURRENT_USER)
            .open_subkey(RUN_KEY)
            .and_then(|key| key.get_value::<String, _>(RUN_VALUE))
        {
            // A value another install path left is not this app's login
            // item; enabling it again writes the current path.
            Ok(actual) => Ok(matches_windows_command(&actual, &expected)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
            Err(e) => Err(storage::io_error(e)),
        }
    }
}
fn register(enabled: bool) -> Result<()> {
    #[cfg(target_os = "macos")]
    {
        let exe = executable()?;
        if bundle_path(&exe).extension().is_none_or(|e| e != "app") {
            return Err(AppError::new(
                code::STARTUP,
                "请使用正式安装的应用设置开机启动",
            ));
        }
        crate::startup_macos::set(enabled, &exe)
    }
    #[cfg(windows)]
    {
        use winreg::{
            enums::{HKEY_CURRENT_USER, KEY_QUERY_VALUE, KEY_SET_VALUE},
            RegKey,
        };
        let expected = windows_command()?;
        if enabled {
            let (key, _) = RegKey::predef(HKEY_CURRENT_USER)
                .create_subkey(RUN_KEY)
                .map_err(system_error)?;
            key.set_value(RUN_VALUE, &expected).map_err(system_error)?;
        } else {
            let key = match RegKey::predef(HKEY_CURRENT_USER)
                .open_subkey_with_flags(RUN_KEY, KEY_QUERY_VALUE | KEY_SET_VALUE)
            {
                Ok(key) => Some(key),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
                Err(e) => return Err(system_error(e)),
            };
            if let Some(key) = key {
                let actual = match key.get_value::<String, _>(RUN_VALUE) {
                    Ok(value) => Some(value),
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
                    Err(e) => return Err(system_error(e)),
                };
                if should_delete_windows_command(actual.as_deref(), &expected) {
                    match key.delete_value(RUN_VALUE) {
                        Ok(()) => {}
                        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                        Err(e) => return Err(system_error(e)),
                    }
                }
            }
        }
        if registered()? != enabled {
            return Err(AppError::new(code::STARTUP, "启动注册状态不匹配"));
        }
        Ok(())
    }
}

#[cfg(any(windows, test))]
fn matches_windows_command(actual: &str, expected: &str) -> bool {
    actual.to_lowercase() == expected.to_lowercase()
}

#[cfg(any(windows, test))]
fn should_delete_windows_command(actual: Option<&str>, expected: &str) -> bool {
    actual.is_some_and(|value| matches_windows_command(value, expected))
}

#[cfg(windows)]
fn system_error(_: std::io::Error) -> AppError {
    AppError::new(
        code::STARTUP,
        "系统登录项操作失败，请检查系统的登录项与自动化权限",
    )
}
#[cfg(any(target_os = "macos", test))]
fn bundle_path(executable: &Path) -> PathBuf {
    executable
        .ancestors()
        .find(|p| p.extension().is_some_and(|e| e == "app"))
        .unwrap_or(executable)
        .to_owned()
}
#[cfg(windows)]
fn windows_command() -> Result<String> {
    let executable = std::env::current_exe().map_err(storage::io_error)?;
    let path = executable
        .to_str()
        .ok_or_else(|| AppError::new(code::STARTUP, "安装路径无法读取"))?;
    format_windows_command(path)
}
#[cfg(any(windows, test))]
fn format_windows_command(path: &str) -> Result<String> {
    if path.contains(['"', '\n', '\r']) {
        return Err(AppError::new(
            code::STARTUP,
            "安装路径含不支持的字符，请移动到标准应用目录",
        ));
    }
    Ok(format!("\"{path}\" {LOGIN_ARG}"))
}
pub fn login_source(args: &[String]) -> bool {
    args.iter().any(|a| is_login_argument(a)) || hidden_launch()
}
/// macOS marks a login launch on the launch event or by starting hidden.
#[cfg(target_os = "macos")]
fn hidden_launch() -> bool {
    use objc2::MainThreadMarker;
    use objc2_app_kit::NSApplication;
    macos_login_event()
        || MainThreadMarker::new().is_some_and(|m| NSApplication::sharedApplication(m).isHidden())
}
#[cfg(not(target_os = "macos"))]
fn hidden_launch() -> bool {
    false
}
#[cfg(target_os = "macos")]
pub fn macos_login_event() -> bool {
    use objc2_foundation::NSAppleEventManager;
    // Read during Tauri setup / applicationDidFinishLaunching, while the
    // launch Apple event is still current. macOS 13+ can ignore the legacy
    // login item's `hidden` flag; the official login-origin marker remains.
    // https://developer.apple.com/documentation/coreservices/keyaelaunchedasloginitem
    NSAppleEventManager::sharedAppleEventManager()
        .currentAppleEvent()
        .is_some_and(|event| {
            is_login_event(
                event.eventID(),
                event
                    .paramDescriptorForKeyword(u32::from_be_bytes(*b"prdt"))
                    .map(|value| value.enumCodeValue()),
            )
        })
}
#[cfg(any(target_os = "macos", test))]
fn is_login_event(event: u32, origin: Option<u32>) -> bool {
    [u32::from_be_bytes(*b"oapp"), u32::from_be_bytes(*b"rapp")].contains(&event)
        && origin == Some(u32::from_be_bytes(*b"lgit"))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn installed_path_and_legacy_preferences() {
        assert_eq!(
            bundle_path(Path::new("/Applications/Vela.app/Contents/MacOS/vela")),
            PathBuf::from("/Applications/Vela.app")
        );
        assert!(login_source(&[LOGIN_ARG.into()]));
        assert!(is_login_event(
            u32::from_be_bytes(*b"oapp"),
            Some(u32::from_be_bytes(*b"lgit"))
        ));
        assert!(is_login_event(
            u32::from_be_bytes(*b"rapp"),
            Some(u32::from_be_bytes(*b"lgit"))
        ));
        assert!(!is_login_event(u32::from_be_bytes(*b"oapp"), None));
        assert_eq!(
            format_windows_command(r"C:\Program Files\Vela\vela.exe").unwrap(),
            format!(r#""C:\Program Files\Vela\vela.exe" {LOGIN_ARG}"#)
        );
        assert!(format_windows_command("C:\\bad\"path\\vela.exe").is_err());

        let expected = format_windows_command(r"C:\Program Files\Vela\vela.exe").unwrap();
        assert!(should_delete_windows_command(Some(&expected), &expected));
        assert!(should_delete_windows_command(
            Some(&format!(r#""c:\program files\vela\vela.exe" {LOGIN_ARG}"#)),
            &expected
        ));
        assert!(!should_delete_windows_command(
            Some(&format!(r#""D:\Other\Vela\vela.exe" {LOGIN_ARG}"#)),
            &expected
        ));
        assert!(!should_delete_windows_command(None, &expected));
    }
}

#[cfg(test)]
#[path = "startup_restore_tests.rs"]
mod restore_tests;
