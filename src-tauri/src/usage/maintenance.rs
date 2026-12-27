//! SQLite housekeeping changes storage only, never usage records or price snapshots.
//! Incremental vacuum follows CC Switch's approach: drain every pragma result row.
use crate::storage::Result;
use rusqlite::{Connection, Error, ErrorCode};
use std::time::{Duration, Instant};

pub(super) fn has_room(connection: &Connection, copies: u64) -> Result<bool> {
    vacuum_has_room(connection, copies).map_err(|_| super::model::failure("用量存储空间检查失败"))
}
fn vacuum_has_room(connection: &Connection, copies: u64) -> rusqlite::Result<bool> {
    let Some(path) = connection.path().filter(|path| !path.is_empty()) else {
        return Ok(true);
    };
    let path = std::path::Path::new(path);
    let pages: u64 = connection.query_row("PRAGMA page_count", [], |row| row.get(0))?;
    let page_size: u64 = connection.query_row("PRAGMA page_size", [], |row| row.get(0))?;
    // SQLite may need a temporary copy plus WAL pages while committing VACUUM.
    let required = pages
        .saturating_mul(page_size)
        .saturating_mul(copies)
        .saturating_add(WAL_LIMIT);
    #[cfg(target_os = "macos")]
    let available = {
        use std::os::unix::ffi::OsStrExt;
        let path = std::ffi::CString::new(path.as_os_str().as_bytes())
            .map_err(|_| Error::InvalidPath(path.to_owned()))?;
        let mut stats = std::mem::MaybeUninit::<libc::statfs>::uninit();
        // Query this filesystem directly; enumerating every disk also probes
        // unrelated IOKit devices and can fail before reaching the database.
        if unsafe { libc::statfs(path.as_ptr(), stats.as_mut_ptr()) } != 0 {
            return Err(Error::InvalidQuery);
        }
        // statfs initialized the complete output on success.
        let stats = unsafe { stats.assume_init() };
        stats.f_bavail.saturating_mul(u64::from(stats.f_bsize))
    };
    #[cfg(all(unix, not(target_os = "macos")))]
    let available = {
        use std::os::unix::ffi::OsStrExt;
        // The widths of the counts differ between targets.
        fn wide(count: impl Into<u64>) -> u64 {
            count.into()
        }
        let path = std::ffi::CString::new(path.as_os_str().as_bytes())
            .map_err(|_| Error::InvalidPath(path.to_owned()))?;
        let mut stats = std::mem::MaybeUninit::<libc::statvfs>::uninit();
        if unsafe { libc::statvfs(path.as_ptr(), stats.as_mut_ptr()) } != 0 {
            return Err(Error::InvalidQuery);
        }
        // statvfs initialized the complete output on success.
        let stats = unsafe { stats.assume_init() };
        wide(stats.f_bavail).saturating_mul(wide(stats.f_frsize))
    };
    #[cfg(windows)]
    let available = {
        use std::os::windows::ffi::OsStrExt;
        let directory = path
            .parent()
            .ok_or_else(|| Error::InvalidPath(path.to_owned()))?;
        let directory: Vec<u16> = directory.as_os_str().encode_wide().chain(Some(0)).collect();
        let mut available = 0;
        // Query the database volume directly, including space available to this user.
        if unsafe {
            windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW(
                directory.as_ptr(),
                &mut available,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            )
        } == 0
        {
            return Err(Error::InvalidQuery);
        }
        available
    };
    Ok(available >= required)
}

#[cfg(all(test, unix))]
#[test]
fn filesystem_probe_handles_database_paths_and_reports_missing_files() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("fixture 数据.sqlite");
    let connection = Connection::open(&path).unwrap();
    connection
        .execute_batch("CREATE TABLE fixture(value TEXT)")
        .unwrap();
    assert!(has_room(&connection, 2).is_ok());
    std::fs::remove_file(&path).unwrap();
    assert!(has_room(&connection, 2).is_err());
    assert!(has_room(&Connection::open_in_memory().unwrap(), 2).unwrap());
}

#[cfg(all(test, windows))]
#[test]
fn filesystem_probe_queries_database_directory_with_unicode_name() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("fixture 数据.sqlite");
    let connection = Connection::open(&path).unwrap();
    connection
        .execute_batch("CREATE TABLE fixture(value TEXT)")
        .unwrap();
    assert!(has_room(&connection, 2).is_ok());
    assert!(has_room(&Connection::open_in_memory().unwrap(), 2).unwrap());
}

/// How long the log beside the database may stay once it has been copied
/// over. The disk of a server is the smaller one.
const WAL_LIMIT: u64 = if cfg!(feature = "desktop") { 8 } else { 2 } * 1024 * 1024;

pub(super) fn configure(connection: &Connection) -> Result<()> {
    // Effective immediately for a new database. An existing database needs the
    // one-time transactional VACUUM in the background maintenance task.
    // The server keeps half the desktop's pages in memory.
    let cache_kib = if cfg!(feature = "desktop") {
        4000
    } else {
        2000
    };
    connection
        .execute_batch(&format!(
            "PRAGMA synchronous=NORMAL;
             PRAGMA temp_store=MEMORY;
             PRAGMA cache_size=-{cache_kib};
             PRAGMA auto_vacuum=INCREMENTAL;
             PRAGMA journal_size_limit={WAL_LIMIT};
             PRAGMA wal_autocheckpoint=1000;"
        ))
        .map_err(|_| super::model::failure("用量存储维护设置失败"))
}

fn busy(error: &Error) -> bool {
    matches!(error, Error::SqliteFailure(code, _) if matches!(code.code, ErrorCode::DatabaseBusy | ErrorCode::DatabaseLocked))
}

pub(super) enum Reclaim {
    Ready,
    CheckpointPending,
    Pending,
    Deferred(&'static str),
}

pub(super) fn needs_checkpoint_or_vacuum(connection: &Connection) -> bool {
    let mode: i64 = connection
        .query_row("PRAGMA auto_vacuum", [], |r| r.get(0))
        .unwrap_or(0);
    if mode == 0 {
        return true;
    }
    let free: i64 = connection
        .query_row("PRAGMA freelist_count", [], |r| r.get(0))
        .unwrap_or(0);
    free > 0 || wal_over(connection)
}
/// Whether the log is longer than SQLite leaves it when it starts over.
fn wal_over(connection: &Connection) -> bool {
    connection
        .path()
        .filter(|path| !path.is_empty())
        .and_then(|path| {
            std::fs::metadata(std::path::Path::new(path).with_extension("sqlite-wal")).ok()
        })
        .is_some_and(|wal| wal.len() > WAL_LIMIT)
}

pub(super) fn reclaim(
    connection: &Connection,
    migration_ready: bool,
    repack: bool,
    prune: bool,
    dead_diag: bool,
) -> Result<Reclaim> {
    // A live read snapshot may pin WAL pages. Never wait for it or delete WAL;
    // leave SQLite in charge and retry during the next maintenance cycle.
    connection
        .busy_timeout(Duration::ZERO)
        .map_err(|_| super::model::failure("用量存储维护设置失败"))?;
    let result = (|| -> rusqlite::Result<Reclaim> {
        let mode: i64 = connection.query_row("PRAGMA auto_vacuum", [], |row| row.get(0))?;
        let mut ready = if migration_ready {
            Reclaim::Ready
        } else {
            Reclaim::Pending
        };
        if migration_ready {
            if mode == 0 || repack {
                if vacuum_has_room(connection, 2)? {
                    if prune {
                        super::storage_v12::prune(connection).map_err(|_| Error::InvalidQuery)?;
                    } else if dead_diag {
                        super::storage_v12::prune_dead_diagnostics(connection)
                            .map_err(|_| Error::InvalidQuery)?;
                    }
                    // VACUUM is atomic, including disk-full or interruption. It runs
                    // off the forwarding path and never replaces a live database file.
                    connection.execute_batch("PRAGMA auto_vacuum=INCREMENTAL; VACUUM;")?;
                } else {
                    // Preserve the repack marker so a later maintenance cycle retries.
                    ready = Reclaim::Deferred("用量空间回收等待可用磁盘空间，记录已保留");
                }
            } else if prune {
                super::storage_v12::prune(connection).map_err(|_| Error::InvalidQuery)?;
            } else if dead_diag {
                super::storage_v12::prune_dead_diagnostics(connection)
                    .map_err(|_| Error::InvalidQuery)?;
            }
        }
        let started = Instant::now();
        let mut statement = connection.prepare("PRAGMA incremental_vacuum(16384)")?;
        let mut rows = statement.query([])?;
        while rows.next()?.is_some() {
            if started.elapsed() >= Duration::from_millis(250) {
                break;
            }
        }
        drop(rows);
        drop(statement);
        // SQLite copies a log this short over in its own time.
        if !wal_over(connection) {
            return Ok(ready);
        }
        let (_, frames, copied): (i64, i64, i64) =
            connection.query_row("PRAGMA wal_checkpoint(PASSIVE)", [], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?))
            })?;
        if frames > 0 && frames == copied && wal_over(connection) {
            // A new reader may start after PASSIVE. Zero busy timeout makes that
            // race harmless: SQLite leaves its live WAL intact instead of waiting.
            let (blocked, _, _): (i64, i64, i64) =
                connection.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |row| {
                    Ok((row.get(0)?, row.get(1)?, row.get(2)?))
                })?;
            if blocked != 0 && matches!(ready, Reclaim::Ready) {
                ready = Reclaim::CheckpointPending;
            }
        } else if frames > copied && matches!(ready, Reclaim::Ready) {
            ready = Reclaim::CheckpointPending;
        }
        Ok(ready)
    })();
    let restored = connection.busy_timeout(Duration::from_secs(3));
    if restored.is_err() {
        return Err(super::model::failure("用量存储维护设置失败"));
    }
    match result {
        Ok(ready) => Ok(ready),
        Err(error) if busy(&error) => {
            Ok(Reclaim::Deferred("用量空间回收等待数据库空闲，记录已保留"))
        }
        Err(_) => Err(super::model::failure(
            "用量存储空间整理失败，记录已保留；请检查可用磁盘空间",
        )),
    }
}
