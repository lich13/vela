use super::{catalog, fail};
use crate::storage::Result;
#[cfg(feature = "desktop")]
use serde::Serialize;
use std::{
    path::{Path, PathBuf},
    process::Stdio,
};
use tokio::process::Command;
#[cfg(feature = "desktop")]
use tokio::sync::oneshot;
#[cfg(feature = "desktop")]
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct State {
    pub phase: String,
    pub authenticated: bool,
    pub error: Option<String>,
}
#[cfg(feature = "desktop")]
impl Default for State {
    fn default() -> Self {
        Self {
            phase: "idle".into(),
            authenticated: false,
            error: None,
        }
    }
}
#[cfg(feature = "desktop")]
#[derive(Default)]
pub struct Session {
    pub state: State,
    pub cancel: Option<oneshot::Sender<()>>,
}
fn executable() -> Result<PathBuf> {
    let names: &[&str] = if cfg!(windows) {
        &["claude.exe", "claude.cmd"]
    } else {
        &["claude"]
    };
    crate::login::find_cli(names).ok_or_else(|| fail("未找到 Claude Code CLI"))
}
#[cfg(any(windows, test))]
fn windows_command(path: &Path) -> Result<Command> {
    if path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("cmd"))
    {
        let package = path
            .parent()
            .ok_or_else(|| fail("CLI 路径无效"))?
            .join("node_modules/@anthropic-ai/claude-code");
        // Current npm releases launch a native binary; older packages use Node.
        let native = package.join("bin/claude.exe");
        if native.is_file() {
            return Ok(Command::new(native));
        }
        let script = package.join("cli.js");
        if !script.is_file() {
            return Err(fail("不支持的 Claude 启动脚本"));
        }
        let mut c = Command::new("node.exe");
        c.arg(script);
        Ok(c)
    } else {
        Ok(Command::new(path))
    }
}
fn command(home: &Path) -> Result<Command> {
    let path = executable()?;
    #[cfg(windows)]
    let mut cmd = windows_command(&path)?;
    #[cfg(not(windows))]
    let mut cmd = Command::new(path);
    if dirs::home_dir().is_some_and(|user| home == user.join(".claude")) {
        cmd.env_remove("CLAUDE_CONFIG_DIR");
    } else {
        cmd.env("CLAUDE_CONFIG_DIR", home);
    }
    cmd.current_dir(home)
        .stdin(Stdio::null())
        .kill_on_drop(true);
    // No console window for the CLI or the Node.js that runs it.
    #[cfg(windows)]
    cmd.creation_flags(0x08000000);
    // Only this explicitly launched login process gets a clean connection env.
    // The caller's shell/system environment is never changed.
    for key in catalog::ENV {
        cmd.env_remove(key);
    }
    Ok(cmd)
}
pub async fn status(home: &Path) -> Result<bool> {
    if crate::storage::managed_user_uid(home)?.is_some() {
        return Err(fail("服务器不以 root 运行其他用户的 Claude CLI"));
    }
    // The official CLI emits JSON by default, including versions without an
    // explicit output-format flag in their documented command contract.
    let mut cmd = command(home)?;
    cmd.args(["auth", "status"])
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    use tokio::io::AsyncReadExt;
    let mut child = cmd.spawn().map_err(|_| fail("Claude 登录状态读取失败"))?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| fail("Claude 登录状态读取失败"))?;
    let mut limited = stdout.take(64 * 1024 + 1);
    let mut bytes = Vec::new();
    let exit = tokio::time::timeout(std::time::Duration::from_secs(10), async {
        limited
            .read_to_end(&mut bytes)
            .await
            .map_err(|_| fail("Claude 登录状态读取失败"))?;
        if bytes.len() > 64 * 1024 {
            return Err(fail("Claude 登录状态响应过大"));
        }
        child
            .wait()
            .await
            .map_err(|_| fail("Claude 登录状态读取失败"))
    })
    .await
    .map_err(|_| fail("Claude 登录状态读取超时"))??;
    let authenticated = parse_status(&bytes)?;
    if authenticated && !exit.success() {
        return Err(fail("CLI 尚未确认官方账号登录"));
    }
    Ok(authenticated)
}
fn parse_status(bytes: &[u8]) -> Result<bool> {
    let value: serde_json::Value =
        serde_json::from_slice(bytes).map_err(|_| fail("Claude 登录状态无效"))?;
    let logged_in = value
        .as_object()
        .and_then(|v| v.get("loggedIn"))
        .and_then(|v| v.as_bool())
        .ok_or_else(|| fail("Claude 登录状态无效"))?;
    if !logged_in {
        return Ok(false);
    }
    let method = value
        .get("authMethod")
        .and_then(|v| v.as_str())
        .ok_or_else(|| fail("Claude 登录状态无效"))?;
    Ok(matches!(method, "claude.ai" | "oauth_token"))
}
#[cfg(feature = "desktop")]
pub async fn run(home: &Path, mut cancel: oneshot::Receiver<()>) -> Result<bool> {
    let mut cmd = command(home)?;
    cmd.args(["auth", "login", "--claudeai"])
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let mut child = cmd.spawn().map_err(|_| fail("Claude 官方登录无法启动"))?;
    tokio::select! {
        _ = &mut cancel => {
            let _ = child.kill().await;
            Ok(false)
        },
        _ = tokio::time::sleep(std::time::Duration::from_secs(600)) => {
            let _ = child.kill().await;
            Err(fail("Claude 官方登录超时"))
        },
        exit = child.wait() => {
            if !exit.map_err(|_| fail("Claude 登录进程中断"))?.success() {
                return Err(fail("Claude 官方登录未完成"));
            }
            if !status(home).await? {
                return Err(fail("CLI 尚未确认官方账号登录"));
            }
            Ok(true)
        },
    }
}
fn matches_session_owner(
    proc_uid: Option<u32>,
    own_uid: Option<u32>,
    managed_uid: Option<u32>,
) -> bool {
    match managed_uid {
        Some(target) => proc_uid == Some(target),
        None => proc_uid.is_some() && proc_uid == own_uid,
    }
}

#[cfg(any(target_os = "linux", test))]
fn parse_proc_uid(status: &str) -> Option<u32> {
    status
        .lines()
        .find_map(|line| line.strip_prefix("Uid:"))?
        .split_whitespace()
        .next()?
        .parse::<u32>()
        .ok()
}

#[cfg(any(target_os = "linux", test))]
fn matches_claude_proc(exe_name: &str, cmdline: &[u8]) -> bool {
    let name = exe_name.strip_suffix(" (deleted)").unwrap_or(exe_name);
    if matches!(name, "claude" | "claude.exe") {
        return true;
    }
    matches!(name, "node" | "node.exe" | "bun" | "bun.exe")
        && cmdline.split(|&b| b == 0).any(|arg| {
            let text = String::from_utf8_lossy(arg).replace('\\', "/");
            text.ends_with("/@anthropic-ai/claude-code/cli.js")
        })
}

#[cfg(target_os = "linux")]
pub fn running_sessions(home: &Path) -> Result<bool> {
    let managed_uid = crate::storage::managed_user_uid(home)?;
    let own_uid = if managed_uid.is_none() {
        Some(unsafe { libc::geteuid() })
    } else {
        None
    };
    let entries =
        std::fs::read_dir("/proc").map_err(|_| fail("无法检查运行中的 Claude Code 会话"))?;
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(pid_str) = name.to_str() else {
            continue;
        };
        if pid_str.is_empty() || !pid_str.bytes().all(|b| b.is_ascii_digit()) {
            continue;
        }
        let dir = entry.path();
        let Ok(status) = std::fs::read_to_string(dir.join("status")) else {
            continue;
        };
        if !matches_session_owner(parse_proc_uid(&status), own_uid, managed_uid) {
            continue;
        }
        let Ok(exe) = std::fs::read_link(dir.join("exe")) else {
            continue;
        };
        let Some(exe_name) = exe.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if matches_claude_proc(exe_name, &[]) {
            return Ok(true);
        }
        if matches!(
            exe_name.strip_suffix(" (deleted)").unwrap_or(exe_name),
            "node" | "bun"
        ) {
            if let Ok(cmdline) = std::fs::read(dir.join("cmdline")) {
                if matches_claude_proc(exe_name, &cmdline) {
                    return Ok(true);
                }
            }
        }
    }
    Ok(false)
}

#[cfg(not(target_os = "linux"))]
pub fn running_sessions(home: &Path) -> Result<bool> {
    use sysinfo::{ProcessesToUpdate, System};
    let managed_uid = crate::storage::managed_user_uid(home)?;
    let mut system = System::new();
    system.refresh_processes(ProcessesToUpdate::All, true);
    let own = if managed_uid.is_none() {
        Some(
            system
                .process(sysinfo::Pid::from_u32(std::process::id()))
                .and_then(|p| p.user_id())
                .ok_or_else(|| fail("无法确认当前用户进程"))?,
        )
    } else {
        None
    };
    let own_u32 = own.and_then(|u| u.to_string().parse::<u32>().ok());
    Ok(system.processes().values().any(|p| {
        let same_user = if managed_uid.is_some() || own_u32.is_some() {
            let proc_u32 = p.user_id().and_then(|u| u.to_string().parse::<u32>().ok());
            matches_session_owner(proc_u32, own_u32, managed_uid)
        } else {
            p.user_id().is_some_and(|uid| Some(uid) == own)
        };
        if !same_user {
            return false;
        }
        let name = p
            .exe()
            .and_then(|p| p.file_name())
            .and_then(|n| n.to_str())
            .unwrap_or("");
        if matches!(name, "claude" | "claude.exe") {
            return true;
        }
        matches!(name, "node" | "node.exe" | "bun" | "bun.exe")
            && p.cmd().iter().any(|a| {
                let text = a.to_string_lossy().replace('\\', "/");
                text.ends_with("/@anthropic-ai/claude-code/cli.js")
            })
    }))
}

#[cfg(test)]
#[path = "login_tests.rs"]
mod tests;
