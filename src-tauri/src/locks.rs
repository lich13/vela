//! The locks Claude Code takes around its login and its global file, taken
//! the way it takes them. Each is a directory: whoever makes it holds the
//! lock, and removing it lets go. A holder marks the directory as modified
//! every so often while it works, and a directory nobody has marked for
//! longer than the lock allows is taken for a holder that is gone: it is
//! removed and made again. Nothing is written into the directory.
//!
//! Only the names of the locks, at the end, are Claude Code's own: `DirLock`
//! and `beside` serve whatever else is locked the same way.
use crate::storage::{self, Result};
use std::{
    fs,
    path::{Path, PathBuf},
    time::{Duration, Instant, SystemTime},
};

/// How long is left between two looks at a lock someone else holds.
const RETRY: Duration = Duration::from_millis(50);
/// How often in one taking a lock that looks abandoned is removed. A lock
/// that looks so again and again is not one to take.
const TAKEOVERS: usize = 3;

/// How one lock is taken.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Terms {
    /// How long a holder may leave the lock unmarked before it is taken for
    /// gone. Claude Code decides it, lock by lock.
    pub stale: Duration,
    /// How long a lock someone else holds is waited for.
    pub wait: Duration,
}

/// A held lock, let go when it is dropped.
#[derive(Debug)]
pub(crate) struct DirLock {
    path: PathBuf,
    /// When this holder last marked the directory. Any other time on it means
    /// someone took the lock over, and it is theirs to remove.
    marked: SystemTime,
}
impl DirLock {
    /// Takes the lock at `path`, or answers `None` where someone else still
    /// holds it once the wait is over. The directory it is made in has to be
    /// there.
    pub fn acquire(path: &Path, terms: Terms) -> Result<Option<Self>> {
        let started = Instant::now();
        let mut takeovers = 0;
        loop {
            if storage::create_user_lock_dir(path)? {
                if let Some(marked) = modified(path) {
                    return Ok(Some(Self {
                        path: path.to_path_buf(),
                        marked,
                    }));
                }
            } else if takeovers < TAKEOVERS && abandoned(path, terms.stale) {
                takeovers += 1;
                continue;
            }
            let waited = started.elapsed();
            if waited >= terms.wait {
                return Ok(None);
            }
            std::thread::sleep(RETRY.min(terms.wait - waited));
        }
    }
    /// Marks the lock as still held, as a holder does while it works.
    /// `false` once the lock is no longer this holder's.
    pub fn renew(&mut self) -> bool {
        if modified(&self.path) != Some(self.marked) {
            return false;
        }
        // A directory that will not be marked is held all the same.
        if touch(&self.path, SystemTime::now()).is_ok() {
            match modified(&self.path) {
                Some(marked) => self.marked = marked,
                None => return false,
            }
        }
        true
    }
}
impl Drop for DirLock {
    fn drop(&mut self) {
        if modified(&self.path) == Some(self.marked) {
            let _ = storage::remove_user_lock_dir(&self.path);
        }
    }
}

/// When the lock directory `path` was last marked; `None` where there is no
/// directory under that name.
fn modified(path: &Path) -> Option<SystemTime> {
    let meta = fs::symlink_metadata(path).ok()?;
    meta.is_dir().then(|| meta.modified().ok()).flatten()
}
/// Removes the lock at `path` if nobody has marked it for longer than
/// `stale`, and answers whether it did. The mark is looked at again right
/// before: another taker may have removed the lock and made its own since.
/// What cannot be removed, a directory with something in it among them, is
/// left to be waited for.
fn abandoned(path: &Path, stale: Duration) -> bool {
    let Some(seen) = modified(path) else {
        return false;
    };
    SystemTime::now()
        .duration_since(seen)
        .is_ok_and(|age| age > stale)
        && modified(path) == Some(seen)
        && storage::remove_user_lock_dir(path).is_ok()
}
/// Sets when the directory `path` was last modified.
pub(crate) fn touch(path: &Path, time: SystemTime) -> std::io::Result<()> {
    let mut options = fs::OpenOptions::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options
            .read(true)
            .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        // A directory is opened only with FILE_FLAG_BACKUP_SEMANTICS, and its
        // times are set with no more than FILE_WRITE_ATTRIBUTES.
        options.access_mode(0x0100).custom_flags(0x0200_0000);
    }
    options.open(path)?.set_modified(time)
}

/// The locks Claude Code holds while it renews the login of the settings
/// directory `home`: one inside the directory and the one earlier versions
/// took beside it, in the order they are taken.
pub(crate) fn refresh_locks(home: &Path) -> Result<Vec<PathBuf>> {
    let mut locks = vec![home.join(".oauth_refresh.lock")];
    locks.extend(beside(home)?);
    Ok(locks)
}
/// The lock Claude Code holds while it writes the login of `home`.
pub(crate) fn storage_lock(home: &Path) -> PathBuf {
    home.join(".storage-write.lock")
}
/// The lock Claude Code holds while it writes its global file `global`.
pub(crate) fn config_lock(global: &Path) -> Result<Option<PathBuf>> {
    beside(global)
}
/// The lock beside `path`: its name as Claude Code resolves it, every link
/// followed, with `.lock` after it. `None` where following the links would
/// lead a server that manages `path` for its user out of what is that
/// user's.
pub(crate) fn beside(path: &Path) -> Result<Option<PathBuf>> {
    let mut name = real(path).into_os_string();
    name.push(".lock");
    let lock = PathBuf::from(name);
    let owner = storage::managed_user_uid(path)?;
    let theirs = owner.is_none() || storage::managed_user_uid(&lock).ok().flatten() == owner;
    Ok(theirs.then_some(lock))
}
/// `path` with every link in it followed, as it is where that cannot be
/// done.
fn real(path: &Path) -> PathBuf {
    let real = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    #[cfg(windows)]
    {
        let named = real.to_str().map(without_verbatim);
        named.map_or(real, PathBuf::from)
    }
    #[cfg(not(windows))]
    {
        real
    }
}
/// A Windows path without the prefix that has the system take it literally.
/// Resolving a path there puts the prefix on, and Claude Code names its
/// locks without it.
#[cfg(any(windows, test))]
fn without_verbatim(path: &str) -> String {
    match path.strip_prefix(r"\\?\UNC\") {
        Some(share) => format!(r"\\{share}"),
        None => path.strip_prefix(r"\\?\").unwrap_or(path).to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MINUTE: Duration = Duration::from_secs(60);
    fn terms(wait_ms: u64) -> Terms {
        Terms {
            stale: MINUTE,
            wait: Duration::from_millis(wait_ms),
        }
    }
    /// Marks the lock as it would be had nobody touched it for `age`.
    fn age(path: &Path, age: Duration) {
        touch(path, SystemTime::now() - age).unwrap();
    }

    #[test]
    fn a_second_taker_waits_and_gives_up_and_takes_the_lock_once_it_is_let_go() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join(".storage-write.lock");
        let first = DirLock::acquire(&path, terms(0)).unwrap().unwrap();
        assert!(path.is_dir());
        let asked = Instant::now();
        assert!(DirLock::acquire(&path, terms(120)).unwrap().is_none());
        assert!(asked.elapsed() >= Duration::from_millis(120));
        // Not waited for at all where no wait is allowed.
        assert!(DirLock::acquire(&path, terms(0)).unwrap().is_none());
        assert!(path.is_dir());
        drop(first);
        assert!(!path.exists());
        let again = DirLock::acquire(&path, terms(0)).unwrap();
        assert!(again.is_some() && path.is_dir());
    }
    #[test]
    fn a_lock_nobody_marked_for_too_long_is_taken_over() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join(".oauth_refresh.lock");
        fs::create_dir(&path).unwrap();
        // Still within what its holder is allowed.
        age(&path, MINUTE - Duration::from_secs(5));
        assert!(DirLock::acquire(&path, terms(0)).unwrap().is_none());
        age(&path, MINUTE + Duration::from_secs(5));
        let taken = DirLock::acquire(&path, terms(0)).unwrap().unwrap();
        assert!(path.is_dir());
        // The lock is this taker's now, marked when it was made.
        assert!(SystemTime::now().duration_since(taken.marked).unwrap() < MINUTE);
        drop(taken);
        assert!(!path.exists());
    }
    #[test]
    fn a_lock_its_holder_keeps_marking_is_not_taken() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("fixture.lock");
        let mut held = DirLock::acquire(&path, terms(0)).unwrap().unwrap();
        let made = held.marked;
        std::thread::sleep(Duration::from_millis(20));
        assert!(held.renew());
        assert!(held.marked > made);
        assert_eq!(modified(&path), Some(held.marked));
        assert!(DirLock::acquire(&path, terms(0)).unwrap().is_none());
        // An old lock marked again since it was seen is as good as new.
        drop(held);
        fs::create_dir(&path).unwrap();
        age(&path, MINUTE * 2);
        touch(&path, SystemTime::now()).unwrap();
        assert!(!abandoned(&path, MINUTE));
        assert!(DirLock::acquire(&path, terms(0)).unwrap().is_none());
        assert!(path.is_dir());
    }
    #[test]
    fn a_lock_someone_took_over_is_neither_renewed_nor_removed_by_who_lost_it() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("fixture.lock");
        let mut lost = DirLock::acquire(&path, terms(0)).unwrap().unwrap();
        // Someone found it abandoned, removed it and made their own.
        fs::remove_dir(&path).unwrap();
        fs::create_dir(&path).unwrap();
        touch(&path, lost.marked + Duration::from_secs(3)).unwrap();
        let theirs = modified(&path);
        assert!(!lost.renew());
        assert_eq!(modified(&path), theirs);
        drop(lost);
        assert!(path.is_dir());
        assert_eq!(modified(&path), theirs);
        // And one that is gone altogether is not missed.
        let mut gone = DirLock::acquire(&root.path().join("gone.lock"), terms(0))
            .unwrap()
            .unwrap();
        fs::remove_dir(root.path().join("gone.lock")).unwrap();
        assert!(!gone.renew());
    }
    #[test]
    fn an_old_lock_that_cannot_be_removed_is_waited_for_and_left() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("fixture.lock");
        fs::create_dir(&path).unwrap();
        fs::write(path.join("owner"), "fixture").unwrap();
        age(&path, MINUTE * 2);
        assert!(DirLock::acquire(&path, terms(60)).unwrap().is_none());
        assert!(path.join("owner").is_file());
        // Neither is a file under the name of a lock.
        let file = root.path().join("file.lock");
        fs::write(&file, "fixture").unwrap();
        assert!(DirLock::acquire(&file, terms(0)).unwrap().is_none());
        assert!(file.is_file());
    }
    #[test]
    fn a_lock_is_not_made_where_its_directory_is_missing() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("missing/.oauth_refresh.lock");
        assert!(DirLock::acquire(&path, terms(0)).is_err());
        assert!(!root.path().join("missing").exists());
    }
    #[test]
    fn the_locks_are_named_as_claude_code_names_them() {
        let root = tempfile::tempdir().unwrap();
        // Resolved as the locks are: without the prefix Windows puts on.
        let resolved = real(root.path());
        let home = root.path().join(".claude");
        fs::create_dir(&home).unwrap();
        assert_eq!(
            refresh_locks(&home).unwrap(),
            [
                home.join(".oauth_refresh.lock"),
                resolved.join(".claude.lock")
            ]
        );
        assert_eq!(storage_lock(&home), home.join(".storage-write.lock"));
        let global = root.path().join(".claude.json");
        fs::write(&global, "{}").unwrap();
        assert_eq!(
            config_lock(&global).unwrap(),
            Some(resolved.join(".claude.json.lock"))
        );
        // A link is followed, as Claude Code follows it.
        #[cfg(unix)]
        {
            let link = root.path().join("linked");
            std::os::unix::fs::symlink(&home, &link).unwrap();
            assert_eq!(
                refresh_locks(&link).unwrap(),
                [
                    link.join(".oauth_refresh.lock"),
                    resolved.join(".claude.lock")
                ]
            );
        }
        // What is not there yet is named as it was given.
        let absent = root.path().join("absent");
        assert_eq!(
            refresh_locks(&absent).unwrap()[1],
            root.path().join("absent.lock")
        );
    }
    #[cfg(unix)]
    #[test]
    fn a_lock_in_a_directory_managed_for_its_user_is_that_users_and_goes_through_no_link() {
        use crate::errors::code;
        let root = tempfile::tempdir().unwrap();
        let user = root.path().join("alice");
        let home = user.join(".claude");
        fs::create_dir_all(&home).unwrap();
        let elsewhere = root.path().join("elsewhere");
        fs::create_dir(&elsewhere).unwrap();
        std::os::unix::fs::symlink(&elsewhere, user.join("linked")).unwrap();
        storage::with_simulated_euid(0, &[(&user, 1000, 1000), (&home, 1000, 1000)], || {
            // An old lock that is not the user's. It is made before any of
            // theirs is made and removed: the fixture tells whose a
            // directory is by its inode, and some systems give a freed one
            // out again at once.
            let foreign = home.join(".foreign.lock");
            fs::create_dir(&foreign).unwrap();
            age(&foreign, MINUTE * 2);
            // Each lock is handed to the user: a directory of root's there
            // would be refused as not theirs.
            let mut paths = refresh_locks(&home).unwrap();
            assert_eq!(paths.len(), 2);
            paths.push(storage_lock(&home));
            for path in &paths {
                let lock = DirLock::acquire(path, terms(0)).unwrap().unwrap();
                assert_eq!(storage::managed_user_uid(path).unwrap(), Some(1000));
                drop(lock);
                assert!(!path.exists(), "{}", path.display());
            }
            // The one that is not the user's is nobody's to remove.
            assert!(DirLock::acquire(&foreign, terms(0)).unwrap().is_none());
            assert!(foreign.is_dir());
            // Nothing is made through a link the user put there.
            let through = user.join("linked/.storage-write.lock");
            let refused = DirLock::acquire(&through, terms(0)).unwrap_err();
            assert_eq!(refused.code, code::SYMLINK);
            assert!(!elsewhere.join(".storage-write.lock").exists());
            let refused = refresh_locks(&user.join("linked")).unwrap_err();
            assert_eq!(refused.code, code::SYMLINK);
        });
    }
    #[test]
    fn a_resolved_windows_path_loses_its_literal_prefix() {
        for (resolved, named) in [
            (r"\\?\C:\Users\fixture\.claude", r"C:\Users\fixture\.claude"),
            (r"\\?\UNC\server\share\.claude", r"\\server\share\.claude"),
            (r"C:\Users\fixture\.claude", r"C:\Users\fixture\.claude"),
            (r"\\server\share\.claude", r"\\server\share\.claude"),
            ("/home/fixture/.claude", "/home/fixture/.claude"),
        ] {
            assert_eq!(without_verbatim(resolved), named);
        }
    }
}
