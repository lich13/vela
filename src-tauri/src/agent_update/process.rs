//! Running a CLI: with no input, a short list of the environment, a neutral
//! directory, both outputs read all the while, and the whole process tree
//! ended when its time is up.
use std::{
    ffi::OsString,
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};
use tokio::{
    io::{AsyncRead, AsyncReadExt},
    process::Command,
    time::Instant,
};

/// What is kept of the start of an output, where a version is.
const HEAD: usize = 64 * 1024;
/// What is kept of the end of an output, where an error is.
const TAIL: usize = 32 * 1024;
/// How long what a program left behind may hold its output once it exited.
const GRACE: Duration = Duration::from_secs(2);
/// How long ending a process tree may take.
const ENDING: Duration = Duration::from_secs(3);

/// What a probe adds, so that reading a version starts no update.
pub(super) const QUIET: &[(&str, &str)] = &[
    ("DISABLE_AUTOUPDATER", "1"),
    ("AGY_CLI_DISABLE_AUTO_UPDATE", "true"),
    ("GROK_DISABLE_AUTOUPDATER", "1"),
    ("PI_OFFLINE", "1"),
    ("PI_SKIP_VERSION_CHECK", "1"),
];

/// The variables a CLI and its installer get: where the user's files are,
/// the system's own, language, proxies and certificates, and the platforms'
/// homes. Not the keys and tokens Vela or the user's shell may hold.
const KEPT: &[&str] = &[
    "HOME",
    "USER",
    "LOGNAME",
    "SHELL",
    "TMPDIR",
    "TMP",
    "TEMP",
    "LANG",
    "LANGUAGE",
    "TZ",
    "XDG_CONFIG_HOME",
    "XDG_DATA_HOME",
    "XDG_CACHE_HOME",
    "XDG_STATE_HOME",
    "XDG_RUNTIME_DIR",
    "USERPROFILE",
    "HOMEDRIVE",
    "HOMEPATH",
    "APPDATA",
    "LOCALAPPDATA",
    "SYSTEMROOT",
    "WINDIR",
    "COMSPEC",
    "PATHEXT",
    "SYSTEMDRIVE",
    "PROGRAMDATA",
    "PROGRAMFILES",
    "PROGRAMFILES(X86)",
    "PROGRAMW6432",
    "COMMONPROGRAMFILES",
    "ALLUSERSPROFILE",
    "PUBLIC",
    "USERNAME",
    "USERDOMAIN",
    "COMPUTERNAME",
    "PROCESSOR_ARCHITECTURE",
    "NUMBER_OF_PROCESSORS",
    "OS",
    "HTTP_PROXY",
    "HTTPS_PROXY",
    "ALL_PROXY",
    "NO_PROXY",
    "SSL_CERT_FILE",
    "SSL_CERT_DIR",
    "NODE_EXTRA_CA_CERTS",
    "REQUESTS_CA_BUNDLE",
    "CURL_CA_BUNDLE",
    "CODEX_HOME",
    "CLAUDE_CONFIG_DIR",
    "GROK_HOME",
    "DSH_HOME",
    "PI_CODING_AGENT_DIR",
];

/// The variables of `vars` a CLI gets. Names are compared without case, as
/// Windows does and as proxies are spelt on Unix.
pub(super) fn kept(
    vars: impl IntoIterator<Item = (OsString, OsString)>,
) -> Vec<(OsString, OsString)> {
    vars.into_iter()
        .filter(|(name, _)| {
            let name = name.to_string_lossy().to_ascii_uppercase();
            KEPT.contains(&name.as_str()) || name.starts_with("LC_")
        })
        .collect()
}

/// `argv` as a command, with the directories of `first` ahead on the path:
/// an app opened from the desktop has not the shell's, and a CLI's launcher
/// needs the node beside it. `extra` are set besides those kept.
pub(super) fn command(argv: &[OsString], first: &[&Path], extra: &[(&str, OsString)]) -> Command {
    let mut command = Command::new(&argv[0]);
    command
        .args(&argv[1..])
        .env_clear()
        .envs(kept(std::env::vars_os()));
    let mut dirs: Vec<PathBuf> = Vec::new();
    for dir in first.iter().filter_map(|path| path.parent()) {
        if !dir.as_os_str().is_empty() && !dirs.iter().any(|known| known == dir) {
            dirs.push(dir.to_owned());
        }
    }
    dirs.extend(std::env::split_paths(
        &std::env::var_os("PATH").unwrap_or_default(),
    ));
    if let Ok(path) = std::env::join_paths(dirs) {
        command.env("PATH", path);
    }
    command
        .envs(extra.iter().map(|(name, value)| (*name, value)))
        .current_dir(neutral());
    command
}

/// A directory with nothing of a project in it: no `.npmrc`, no hooks, no
/// program of the same name.
fn neutral() -> PathBuf {
    if cfg!(windows) {
        std::env::temp_dir()
    } else {
        PathBuf::from("/")
    }
}

/// One output: its start and its end, all of it read.
#[derive(Debug, Default)]
pub(super) struct Capture {
    pub head: Vec<u8>,
    tail: Vec<u8>,
    dropped: bool,
}

impl Capture {
    pub(super) fn push(&mut self, chunk: &[u8]) {
        let room = HEAD.saturating_sub(self.head.len());
        self.head.extend_from_slice(&chunk[..chunk.len().min(room)]);
        self.tail.extend_from_slice(chunk);
        if self.tail.len() > 2 * TAIL {
            let over = self.tail.len() - TAIL;
            self.tail.drain(..over);
            self.dropped = true;
        }
    }

    /// The end kept, and whether anything before it was let go: its first
    /// line may then be the end of one.
    pub(super) fn last(&self) -> (&[u8], bool) {
        let from = self.tail.len().saturating_sub(TAIL);
        (&self.tail[from..], self.dropped || from > 0)
    }
}

#[derive(Debug)]
pub(super) struct Ran {
    pub code: Option<i32>,
    pub success: bool,
    pub timed_out: bool,
    pub out: Capture,
    pub err: Capture,
}

/// Runs `command` until it exits or `deadline`, then ends its whole tree.
/// Waiting, reading and ending all keep to the deadline, but for a few
/// seconds to end what is left.
pub(super) async fn run(mut command: Command, deadline: Instant) -> std::io::Result<Ran> {
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    #[cfg(unix)]
    command.process_group(0);
    #[cfg(windows)]
    command.creation_flags(0x08000000);
    let mut child = command.spawn()?;
    let pid = child.id();
    let (stdout, stderr) = (child.stdout.take(), child.stderr.take());
    let (mut out, mut err) = (Capture::default(), Capture::default());
    let mut status = None;
    let mut timed_out = false;
    {
        let reading = async {
            tokio::join!(drain(stdout, &mut out), drain(stderr, &mut err));
        };
        tokio::pin!(reading);
        let mut read = false;
        let exited = loop {
            tokio::select! {
                _ = &mut reading, if !read => read = true,
                exit = child.wait() => break Some(exit),
                _ = tokio::time::sleep_until(deadline) => break None,
            }
        };
        match exited {
            Some(exit) => {
                status = exit.ok();
                let grace = deadline.min(Instant::now() + GRACE);
                let left = !read && tokio::time::timeout_at(grace, &mut reading).await.is_err();
                // What it left behind still holds its output: its group goes
                // too. Windows has no group, and the exited child's number
                // may already be another program's.
                #[cfg(unix)]
                if left {
                    end_tree(pid).await;
                }
                #[cfg(not(unix))]
                let _ = left;
            }
            None => {
                timed_out = true;
                end_tree(pid).await;
                let _ = child.start_kill();
                if let Ok(Ok(exit)) = tokio::time::timeout(ENDING, child.wait()).await {
                    status = Some(exit);
                }
                // Both outputs may have closed long before: what is read is
                // never read again.
                if !read {
                    let _ = tokio::time::timeout(Duration::from_millis(500), &mut reading).await;
                }
            }
        }
    }
    Ok(Ran {
        code: status.and_then(|status| status.code()),
        success: !timed_out && status.is_some_and(|status| status.success()),
        timed_out,
        out,
        err,
    })
}

/// Reads all of a pipe, keeping its start and end, so a talkative program
/// is never left blocked on a full one.
async fn drain(pipe: Option<impl AsyncRead + Unpin>, into: &mut Capture) {
    let Some(mut pipe) = pipe else {
        return;
    };
    let mut buffer = vec![0; 8192];
    while let Ok(n) = pipe.read(&mut buffer).await {
        if n == 0 {
            break;
        }
        into.push(&buffer[..n]);
    }
}

/// Ends the process group the child leads, or on Windows its tree.
async fn end_tree(pid: Option<u32>) {
    let Some(pid) = pid else {
        return;
    };
    #[cfg(unix)]
    // SAFETY: killpg only sends a signal, to the group the child leads.
    unsafe {
        libc::killpg(pid as libc::pid_t, libc::SIGKILL);
    }
    #[cfg(windows)]
    {
        let mut kill = Command::new("taskkill.exe");
        kill.args(["/PID", &pid.to_string(), "/T", "/F"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(0x08000000)
            .kill_on_drop(true);
        let _ = tokio::time::timeout(ENDING, kill.status()).await;
    }
}
