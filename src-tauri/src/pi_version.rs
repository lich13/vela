//! The pi installed on this machine: its version, and the `User-Agent` its
//! requests carry, so that a provider of pi's can be tested before pi has
//! sent anything through the gateway.
use std::{
    io::Read,
    path::Path,
    process::{Command, Stdio},
    sync::Mutex,
    time::{Duration, Instant},
};

/// How long `pi --version` and `node --version` each have to answer.
const LIMIT: Duration = Duration::from_secs(5);

#[derive(Clone)]
struct Installed {
    version: String,
    user_agent: String,
}

/// What was found once; nothing is kept of a search that found nothing, so
/// a pi installed later is found then.
static FOUND: Mutex<Option<Installed>> = Mutex::new(None);
/// When a search was last started aside: at most once a minute.
static SEARCHED: Mutex<Option<Instant>> = Mutex::new(None);

/// pi's version, as `pi --version` prints it, for pi's gateway page: what
/// was found, without waiting. With nothing found yet a search is started
/// aside, at most once a minute, and what it finds is shown at a later read.
pub(crate) fn version() -> Option<String> {
    // A search under way holds the lock: the page does not wait for it.
    let found = FOUND.try_lock().ok()?.clone();
    if found.is_some() || cfg!(test) {
        return found.map(|found| found.version);
    }
    {
        let mut searched = SEARCHED
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if searched.is_some_and(|at| at.elapsed() < Duration::from_secs(60)) {
            return None;
        }
        *searched = Some(Instant::now());
    }
    std::thread::spawn(installed);
    None
}

/// The `User-Agent` pi sends: `pi/<version> (<platform>; node/<version>; <arch>)`,
/// in Node's names for the platform and the architecture.
pub(crate) fn user_agent() -> Option<String> {
    installed().map(|found| found.user_agent)
}

fn installed() -> Option<Installed> {
    let mut found = FOUND
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    // Tests never run the machine's own pi: they say what it would print.
    if found.is_none() && !cfg!(test) {
        *found = look();
    }
    found.clone()
}

/// Forgets the pi found, so the next read looks again: it was updated, or
/// `seen`, its version as read since, is not the one found. Without `seen`
/// it is forgotten whatever its version.
pub(crate) fn forget(seen: Option<&str>) {
    let mut found = FOUND
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if outdated(found.as_ref(), seen) {
        *found = None;
        *SEARCHED
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = None;
    }
}

fn outdated(found: Option<&Installed>, seen: Option<&str>) -> bool {
    match (found, seen) {
        (Some(found), Some(seen)) => found.version != seen,
        _ => true,
    }
}

#[cfg(test)]
pub(crate) fn assume(version: &str, user_agent: &str) {
    *FOUND
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(Installed {
        version: version.into(),
        user_agent: user_agent.into(),
    });
}

fn look() -> Option<Installed> {
    let (pi, node) = if cfg!(windows) {
        (&["pi.cmd", "pi.exe"][..], "node.exe")
    } else {
        (&["pi"][..], "node")
    };
    let pi = crate::login::find_cli(pi)?;
    let dir = pi.parent()?;
    let version = printed(&pi, dir)?;
    // The node pi's own launcher would run: the one beside it, else the
    // first on the path.
    let beside = dir.join(node);
    let node = if beside.is_file() {
        beside
    } else {
        crate::login::find_cli(&[node])?
    };
    let node_version = printed(&node, dir)?;
    Some(Installed {
        user_agent: format(&version, &node_version),
        version,
    })
}

fn format(version: &str, node: &str) -> String {
    let platform = match std::env::consts::OS {
        "macos" => "darwin",
        "windows" => "win32",
        other => other,
    };
    let arch = match std::env::consts::ARCH {
        "aarch64" => "arm64",
        "x86_64" => "x64",
        "x86" => "ia32",
        other => other,
    };
    format!("pi/{version} ({platform}; node/{node}; {arch})")
}

/// The version `program --version` prints, run with its own directory first
/// on the path: an app opened from the desktop has not the shell's.
fn printed(program: &Path, dir: &Path) -> Option<String> {
    let mut paths = vec![dir.to_owned()];
    paths.extend(std::env::split_paths(
        &std::env::var_os("PATH").unwrap_or_default(),
    ));
    let mut command = Command::new(program);
    command
        .arg("--version")
        .env("PATH", std::env::join_paths(paths).ok()?)
        .env("PI_OFFLINE", "1")
        .env("PI_SKIP_VERSION_CHECK", "1")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x08000000);
    }
    let mut child = command.spawn().ok()?;
    let deadline = Instant::now() + LIMIT;
    loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => break,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(20)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
    let mut out = String::new();
    child.stdout.take()?.read_to_string(&mut out).ok()?;
    let line = out.lines().next()?.trim();
    (!line.is_empty()
        && line.len() <= 64
        && line
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b".-+_".contains(&c)))
    .then(|| line.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_user_agent_is_pi_s_own_in_node_s_names() {
        let agent = format("1.9.0", "v26.13.1");
        let platform = if cfg!(target_os = "macos") {
            "darwin"
        } else if cfg!(windows) {
            "win32"
        } else {
            std::env::consts::OS
        };
        let arch = if cfg!(target_arch = "aarch64") {
            "arm64"
        } else if cfg!(target_arch = "x86_64") {
            "x64"
        } else {
            std::env::consts::ARCH
        };
        assert_eq!(
            agent,
            format!("pi/1.9.0 ({platform}; node/v26.13.1; {arch})")
        );
    }

    #[test]
    fn a_pi_read_at_another_version_is_looked_for_again() {
        let found = Installed {
            version: "1.9.0".into(),
            user_agent: "pi/1.9.0 (darwin; node/v26.13.1; arm64)".into(),
        };
        // Updated, or read since at another version: found again.
        assert!(outdated(Some(&found), Some("1.10.0")));
        assert!(outdated(Some(&found), None));
        // Read at the same version: kept.
        assert!(!outdated(Some(&found), Some("1.9.0")));
        // Nothing found: the next read looks at once.
        assert!(outdated(None, Some("1.10.0")));
    }

    #[cfg(unix)]
    #[test]
    fn a_version_is_the_first_line_printed_and_nothing_else_is_one() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let program = |name: &str, script: &str| {
            let path = dir.path().join(name);
            std::fs::write(&path, format!("#!/bin/sh\n{script}\n")).unwrap();
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
            path
        };
        let pi = program("pi", "echo 1.9.0; echo fixture-extra");
        assert_eq!(printed(&pi, dir.path()).as_deref(), Some("1.9.0"));
        let node = program("node", "echo v26.13.1");
        assert_eq!(printed(&node, dir.path()).as_deref(), Some("v26.13.1"));
        for (n, script) in ["exit 1", "echo 'not a version'", "echo"]
            .iter()
            .enumerate()
        {
            let other = program(&format!("other-{n}"), script);
            assert_eq!(printed(&other, dir.path()), None, "{script}");
        }
    }
}
