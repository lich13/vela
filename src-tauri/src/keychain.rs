//! Reading the macOS login keychain through `/usr/bin/security`, whoever's
//! login is asked for: the item names, the encodings and the messages belong
//! to the callers.
use crate::storage::Result;
use parking_lot::Mutex;
use std::time::{Duration, Instant};

/// The login keychain file as it was last seen: its inode, its length and
/// when it was modified, in nanoseconds. Any write to the keychain moves it.
pub(crate) type KeychainFingerprint = (u64, u64, u128);
/// One value read from the keychain, under the fingerprint and at the moment
/// it was read.
pub(crate) type KeychainCache = Mutex<Option<(KeychainFingerprint, Instant, Option<String>)>>;
/// The longest line `security -i` takes as one command. A secret is written
/// through such a line so that it never shows among the arguments of a
/// process; one that would make the line longer is refused, not passed some
/// other way.
pub(crate) const KEYCHAIN_COMMAND_LIMIT: usize = 4096;

/// The cached value while the keychain file is the one it was read under, or
/// while it was read less than `min_interval` ago; `fetch` otherwise. An
/// error is never kept, and neither is a value read under no fingerprint.
pub(crate) fn cached_keychain_read_with_ttl<F>(
    fp: Option<KeychainFingerprint>,
    min_interval: Option<Duration>,
    cache: &KeychainCache,
    fetch: F,
) -> Result<Option<String>>
where
    F: FnOnce() -> Result<Option<String>>,
{
    let now_inst = Instant::now();
    {
        let guard = cache.lock();
        if let Some((cached_fp, read_at, value)) = guard.as_ref() {
            if fp == Some(*cached_fp)
                || min_interval.is_some_and(|ttl| now_inst.duration_since(*read_at) < ttl)
            {
                return Ok(value.clone());
            }
        }
    }
    let value = fetch()?;
    if let Some(fp) = fp {
        *cache.lock() = Some((fp, now_inst, value.clone()));
    }
    Ok(value)
}
#[cfg(target_os = "macos")]
pub(crate) fn keychain_fingerprint() -> Option<KeychainFingerprint> {
    use std::os::unix::fs::MetadataExt;
    let file = dirs::home_dir()?.join("Library/Keychains/login.keychain-db");
    let meta = std::fs::metadata(file).ok()?;
    let modified = meta.modified().ok()?;
    let ns = modified
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    Some((meta.ino(), meta.len(), ns))
}
/// Why `security` gave no answer. The caller says it in its own words.
#[cfg(target_os = "macos")]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SecurityFailure {
    /// It could not be started, written to or waited for.
    Unavailable,
    /// It was still running when the time was up.
    TimedOut,
}
/// Runs `/usr/bin/security`. A locked keychain asks for its password in a
/// dialog, so the wait is bounded and cannot hold the caller's lock forever.
/// An answer is handed over whatever its exit status says.
#[cfg(target_os = "macos")]
pub(crate) fn security(
    args: &[&str],
    input: Option<&str>,
    timeout: Duration,
) -> std::result::Result<std::process::Output, SecurityFailure> {
    run("/usr/bin/security", args, input, timeout)
}
/// Runs `program` the way `security` is run. What it prints is read while it
/// runs: more than a pipe holds would otherwise keep it waiting for its
/// reader until the time is up.
#[cfg(target_os = "macos")]
fn run(
    program: &str,
    args: &[&str],
    input: Option<&str>,
    timeout: Duration,
) -> std::result::Result<std::process::Output, SecurityFailure> {
    use std::{
        io::{Read, Write},
        process::Stdio,
    };
    let fail = |_| SecurityFailure::Unavailable;
    let mut child = std::process::Command::new(program)
        .args(args)
        .stdin(if input.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(fail)?;
    let mut stdout = child.stdout.take().ok_or(SecurityFailure::Unavailable)?;
    // Ends once the program does, or once it is killed.
    let printed = std::thread::spawn(move || {
        let mut bytes = Vec::new();
        stdout.read_to_end(&mut bytes).map(|_| bytes)
    });
    if let Some(input) = input {
        let mut stdin = child.stdin.take().ok_or(SecurityFailure::Unavailable)?;
        if stdin.write_all(input.as_bytes()).is_err() {
            let _ = child.kill();
            let _ = child.wait();
            return Err(SecurityFailure::Unavailable);
        }
    }
    let deadline = Instant::now() + timeout;
    let mut wait_ms = 1u64;
    while child.try_wait().map_err(fail)?.is_none() {
        let now_inst = Instant::now();
        if now_inst >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            return Err(SecurityFailure::TimedOut);
        }
        std::thread::sleep(Duration::from_millis(wait_ms).min(deadline - now_inst));
        wait_ms = (wait_ms * 2).min(10);
    }
    let status = child.wait().map_err(fail)?;
    let stdout = printed
        .join()
        .map_err(|_| SecurityFailure::Unavailable)?
        .map_err(fail)?;
    Ok(std::process::Output {
        status,
        stdout,
        stderr: Vec::new(),
    })
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;

    #[test]
    fn what_is_printed_is_read_however_much_there_is() {
        // Many times what a pipe holds.
        let script = ["-c", "head -c 1000000 /dev/zero"];
        let printed = run("/bin/sh", &script, None, Duration::from_secs(10)).unwrap();
        assert!(printed.status.success());
        assert_eq!(printed.stdout.len(), 1_000_000);
        // Input is given as before.
        let echoed = run("/bin/cat", &[], Some("fixture"), Duration::from_secs(10)).unwrap();
        assert_eq!(echoed.stdout, b"fixture");
    }
    #[test]
    fn a_program_that_will_not_be_told_is_ended() {
        let dir = tempfile::tempdir().unwrap();
        let told = dir.path().join("pid");
        let script = format!("echo $$ > '{}'; exec 0<&-; exec sleep 30", told.display());
        // More than a pipe holds: what is left cannot be written once the
        // reader has closed its end.
        let input = "x".repeat(1_000_000);
        let failed = run(
            "/bin/sh",
            &["-c", &script],
            Some(&input),
            Duration::from_secs(10),
        );
        assert_eq!(failed.unwrap_err(), SecurityFailure::Unavailable);
        let pid: libc::pid_t = std::fs::read_to_string(&told)
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        // Neither running nor left behind for its parent to collect.
        assert_eq!(unsafe { libc::kill(pid, 0) }, -1);
    }
}
