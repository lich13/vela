use crate::errors::code;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
};
mod private;
pub use private::{private_tempdir, private_tempfile, private_tempfile_prefix, PrivateTempDir};

pub type Result<T> = std::result::Result<T, AppError>;
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppError {
    pub code: String,
    pub message: String,
    pub line: Option<usize>,
    pub column: Option<usize>,
}
impl AppError {
    pub fn new(code: &str, message: &str) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
            line: None,
            column: None,
        }
    }
}
impl std::fmt::Display for AppError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.message)
    }
}
impl std::error::Error for AppError {}
pub fn io_error(_: std::io::Error) -> AppError {
    AppError::new(code::IO, "文件操作失败，请检查路径、权限和磁盘空间")
}
pub fn digest_bytes(bytes: &[u8]) -> [u8; 32] {
    Sha256::digest(bytes).into()
}
pub fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct DigestBytes(pub [u8; 32]);

impl DigestBytes {
    pub fn from_bytes(bytes: &[u8]) -> Self {
        Self(digest_bytes(bytes))
    }
    pub fn parse_hex(text: &str) -> Option<Self> {
        if text.len() != 64 {
            return None;
        }
        let raw = text.as_bytes();
        let mut out = [0u8; 32];
        for (i, slot) in out.iter_mut().enumerate() {
            let hi = match raw[i * 2] {
                b @ b'0'..=b'9' => b - b'0',
                b @ b'a'..=b'f' => b - b'a' + 10,
                b @ b'A'..=b'F' => b - b'A' + 10,
                _ => return None,
            };
            let lo = match raw[i * 2 + 1] {
                b @ b'0'..=b'9' => b - b'0',
                b @ b'a'..=b'f' => b - b'a' + 10,
                b @ b'A'..=b'F' => b - b'A' + 10,
                _ => return None,
            };
            *slot = (hi << 4) | lo;
        }
        Some(Self(out))
    }
}

impl Serialize for DigestBytes {
    fn serialize<S: serde::Serializer>(
        &self,
        serializer: S,
    ) -> std::result::Result<S::Ok, S::Error> {
        const HEX: &[u8; 16] = b"0123456789abcdef";
        let mut buf = [0u8; 64];
        for (i, &byte) in self.0.iter().enumerate() {
            buf[i * 2] = HEX[(byte >> 4) as usize];
            buf[i * 2 + 1] = HEX[(byte & 0x0f) as usize];
        }
        let s = std::str::from_utf8(&buf).expect("ascii hex");
        serializer.serialize_str(s)
    }
}

impl<'de> Deserialize<'de> for DigestBytes {
    fn deserialize<D: serde::Deserializer<'de>>(
        deserializer: D,
    ) -> std::result::Result<Self, D::Error> {
        struct Visitor;
        impl serde::de::Visitor<'_> for Visitor {
            type Value = DigestBytes;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("64-character hex digest")
            }
            fn visit_str<E: serde::de::Error>(
                self,
                v: &str,
            ) -> std::result::Result<Self::Value, E> {
                DigestBytes::parse_hex(v).ok_or_else(|| E::custom("invalid hex digest"))
            }
        }
        deserializer.deserialize_str(Visitor)
    }
}
pub fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64
}
pub fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}
pub fn managed_user_uid(path: &Path) -> Result<Option<u32>> {
    #[cfg(unix)]
    {
        map_managed_uid(private::heir_uid(path))
    }
    #[cfg(not(unix))]
    {
        let _ = path;
        Ok(None)
    }
}
#[cfg(unix)]
fn map_managed_io(e: std::io::Error) -> AppError {
    match e.kind() {
        // `private` words its refusals. A path it cannot walk at all, one
        // that is not absolute or holds a NUL, is not a symlink.
        std::io::ErrorKind::InvalidInput if e.to_string().contains("symlink") => {
            AppError::new(code::SYMLINK, "受管用户路径包含符号链接，已拒绝访问")
        }
        std::io::ErrorKind::PermissionDenied if e.to_string().contains("owner mismatch") => {
            AppError::new(
                code::PERMISSIONS,
                "受管用户目录下的文件属主异常，已拒绝操作",
            )
        }
        _ => io_error(e),
    }
}
#[cfg(unix)]
fn map_managed_uid(result: std::io::Result<Option<u32>>) -> Result<Option<u32>> {
    result.map_err(map_managed_io)
}
#[cfg(all(unix, test))]
pub(crate) fn with_simulated_euid<T>(
    euid: u32,
    owners: &[(&Path, u32, u32)],
    f: impl FnOnce() -> T,
) -> T {
    private::unix_user::with_simulated_euid(euid, owners, f)
}
#[cfg(all(unix, test))]
fn resolve_user_path_for_euid(path: &Path, euid: u32) -> Result<PathBuf> {
    if map_managed_uid(private::heir_uid_for_euid(path, euid))?.is_some() {
        return Ok(path.to_path_buf());
    }
    resolve_desktop_user_path(path)
}
pub fn is_existing_user_dir(path: &Path) -> Result<bool> {
    #[cfg(unix)]
    if managed_user_uid(path)?.is_some() {
        return private::unix_user::open_existing_dir(path).map_err(map_managed_io);
    }
    Ok(resolve_desktop_user_path(path)?.is_dir())
}
pub fn resolve_user_path(path: &Path) -> Result<PathBuf> {
    #[cfg(unix)]
    if managed_user_uid(path)?.is_some() {
        return Ok(path.to_path_buf());
    }
    resolve_desktop_user_path(path)
}
fn resolve_desktop_user_path(path: &Path) -> Result<PathBuf> {
    match fs::symlink_metadata(path) {
        Ok(m) if m.file_type().is_symlink() => fs::canonicalize(path).map_err(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                AppError::new(
                    code::SYMLINK,
                    "目标文件是无效符号链接，请检查链接目标是否存在",
                )
            } else {
                io_error(e)
            }
        }),
        _ => Ok(path.to_path_buf()),
    }
}
#[cfg(unix)]
fn read_managed_leaf_at(
    dir_fd: i32,
    leaf: &std::ffi::CString,
    expected_uid: u32,
    limit: u64,
) -> Result<Option<Vec<u8>>> {
    use std::os::fd::FromRawFd;
    let flags = libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_CLOEXEC | libc::O_NONBLOCK;
    // SAFETY: dir_fd is a verified open directory descriptor and leaf is NUL-terminated.
    let fd = unsafe { libc::openat(dir_fd, leaf.as_ptr(), flags) };
    if fd < 0 {
        let open_err = std::io::Error::last_os_error();
        if let Ok(lst) = private::unix_user::fstatat_nofollow(dir_fd, leaf) {
            if (lst.st_mode & libc::S_IFMT) == libc::S_IFLNK {
                return Err(AppError::new(
                    code::SYMLINK,
                    "受管用户路径包含符号链接，已拒绝访问",
                ));
            }
        }
        if open_err.kind() == std::io::ErrorKind::NotFound {
            return Ok(None);
        }
        if matches!(
            open_err.raw_os_error(),
            Some(libc::ELOOP) | Some(libc::EMLINK)
        ) {
            return Err(AppError::new(
                code::SYMLINK,
                "受管用户路径包含符号链接，已拒绝访问",
            ));
        }
        return Err(io_error(open_err));
    }
    // SAFETY: fd is freshly opened above and owned exclusively here.
    let file = unsafe { fs::File::from_raw_fd(fd) };
    use std::os::fd::AsRawFd;
    let st = private::unix_user::fstat_fd(file.as_raw_fd()).map_err(io_error)?;
    if (st.st_mode & libc::S_IFMT) != libc::S_IFREG {
        return Err(AppError::new(
            code::FILE_TYPE,
            "文件不是普通文件或超过允许大小",
        ));
    }
    private::unix_user::check_leaf_owner(&st, expected_uid).map_err(map_managed_io)?;
    if (st.st_size as u64) > limit {
        return Err(AppError::new(
            code::FILE_TYPE,
            "文件不是普通文件或超过允许大小",
        ));
    }
    // SAFETY: clear O_NONBLOCK on regular file descriptor before reading.
    unsafe {
        let cur = libc::fcntl(file.as_raw_fd(), libc::F_GETFL);
        if cur >= 0 {
            libc::fcntl(file.as_raw_fd(), libc::F_SETFL, cur & !libc::O_NONBLOCK);
        }
    }
    read_file_bounded(file, limit).map(Some)
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UserStamp {
    pub len: u64,
    pub modified_sec: i64,
    pub modified_nsec: u32,
    pub file: Option<(u64, u64)>,
    pub owner_uid: Option<u32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UserPathStamp {
    Missing,
    File(UserStamp),
}

fn system_time_stamp(time: Option<std::time::SystemTime>) -> (i64, u32) {
    let Some(t) = time else {
        return (0, 0);
    };
    match t.duration_since(std::time::UNIX_EPOCH) {
        Ok(d) => (d.as_secs() as i64, d.subsec_nanos()),
        Err(e) => {
            let d = e.duration();
            (-(d.as_secs() as i64), d.subsec_nanos())
        }
    }
}

/// Returns a permission- and owner-verified metadata stamp for a user file
/// (using the same `open_parent_dir` / `O_NOFOLLOW` / `check_leaf_owner` checks
/// as `read_user_bounded` when running as root). Distinguishes trusted absence
/// (`Ok(UserPathStamp::Missing)`) from symlink, owner, or permission errors.
pub fn user_file_stamp(path: &Path, limit: u64) -> Result<UserPathStamp> {
    #[cfg(unix)]
    if private::unix_user::effective_euid() == 0 {
        use std::os::fd::AsRawFd;
        let parent = private::unix_user::open_parent_dir(path, false).map_err(map_managed_io)?;
        if let Some((expected_uid, _)) = parent.managed {
            let Some(dir_fd) = parent.dir_fd else {
                return Ok(UserPathStamp::Missing);
            };
            let raw_dir = dir_fd.as_raw_fd();
            let st = match private::unix_user::fstatat_nofollow(raw_dir, &parent.leaf) {
                Ok(st) => st,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                    return Ok(UserPathStamp::Missing);
                }
                Err(e) => return Err(io_error(e)),
            };
            if (st.st_mode & libc::S_IFMT) == libc::S_IFLNK {
                return Err(AppError::new(
                    code::SYMLINK,
                    "受管用户路径包含符号链接，已拒绝访问",
                ));
            }
            if (st.st_mode & libc::S_IFMT) != libc::S_IFREG {
                return Err(AppError::new(
                    code::FILE_TYPE,
                    "文件不是普通文件或超过允许大小",
                ));
            }
            private::unix_user::check_leaf_owner(&st, expected_uid).map_err(map_managed_io)?;
            if (st.st_size as u64) > limit {
                return Err(AppError::new(
                    code::FILE_TYPE,
                    "文件不是普通文件或超过允许大小",
                ));
            }
            return Ok(UserPathStamp::File(UserStamp {
                len: st.st_size as u64,
                modified_sec: st.st_mtime as i64,
                modified_nsec: st.st_mtime_nsec as u32,
                file: Some((st.st_dev as u64, st.st_ino as u64)),
                owner_uid: Some(expected_uid),
            }));
        }
    }
    let resolved = resolve_desktop_user_path(path)?;
    let meta = match fs::symlink_metadata(&resolved) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(UserPathStamp::Missing),
        Err(e) => return Err(io_error(e)),
    };
    if meta.file_type().is_symlink() {
        return Err(AppError::new(
            code::SYMLINK,
            "目标文件是符号链接，请选择实际文件所在目录",
        ));
    }
    if !meta.is_file() || meta.len() > limit {
        return Err(AppError::new(
            code::FILE_TYPE,
            "文件不是普通文件或超过允许大小",
        ));
    }
    let (modified_sec, modified_nsec) = system_time_stamp(meta.modified().ok());
    #[cfg(unix)]
    let file = {
        use std::os::unix::fs::MetadataExt;
        Some((meta.dev(), meta.ino()))
    };
    #[cfg(windows)]
    let file = fs::File::open(&resolved)
        .ok()
        .and_then(|file| file_id(&file));
    Ok(UserPathStamp::File(UserStamp {
        len: meta.len(),
        modified_sec,
        modified_nsec,
        file,
        owner_uid: None,
    }))
}

pub fn read_user_optional(path: &Path) -> Result<Option<Vec<u8>>> {
    read_user_bounded(path, 2 * 1024 * 1024)
}
pub fn read_user_bounded(path: &Path, limit: u64) -> Result<Option<Vec<u8>>> {
    #[cfg(unix)]
    if private::unix_user::effective_euid() == 0 {
        use std::os::fd::AsRawFd;
        let parent = private::unix_user::open_parent_dir(path, false).map_err(map_managed_io)?;
        if let Some((expected_uid, _)) = parent.managed {
            let Some(dir_fd) = parent.dir_fd else {
                return Ok(None);
            };
            return read_managed_leaf_at(dir_fd.as_raw_fd(), &parent.leaf, expected_uid, limit);
        }
    }
    let target = resolve_user_path(path)?;
    read_bounded(&target, limit)
}
pub fn read_optional(path: &Path) -> Result<Option<Vec<u8>>> {
    read_bounded(path, 16 * 1024 * 1024)
}
pub fn read_bounded(path: &Path, limit: u64) -> Result<Option<Vec<u8>>> {
    match fs::symlink_metadata(path) {
        Ok(m) if m.file_type().is_symlink() => {
            return Err(AppError::new(
                code::SYMLINK,
                "目标文件是符号链接，请选择实际文件所在目录",
            ))
        }
        Ok(m) if !m.is_file() || m.len() > limit => {
            return Err(AppError::new(
                code::FILE_TYPE,
                "文件不是普通文件或超过允许大小",
            ))
        }
        Ok(_) => (),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(io_error(e)),
    }
    read_file_bounded(fs::File::open(path).map_err(io_error)?, limit).map(Some)
}
fn read_file_bounded(file: fs::File, limit: u64) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    file.take(limit.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(io_error)?;
    if bytes.len() as u64 > limit {
        return Err(AppError::new(
            code::FILE_TYPE,
            "文件不是普通文件或超过允许大小",
        ));
    }
    Ok(bytes)
}
/// Which file an open handle is, apart from its name. Windows tells it of an
/// open file only; the time a file was created does not, as it passes to
/// whatever replaces the file under the same name.
#[cfg(windows)]
pub(crate) fn file_id(file: &std::fs::File) -> Option<(u64, u64)> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION,
    };
    // SAFETY: the struct is plain integers, the handle is open for as long as
    // `file` is borrowed, and the call writes only into `information`.
    let information = unsafe {
        let mut information: BY_HANDLE_FILE_INFORMATION = std::mem::zeroed();
        if GetFileInformationByHandle(file.as_raw_handle(), &mut information) == 0 {
            return None;
        }
        information
    };
    let index =
        (u64::from(information.nFileIndexHigh) << 32) | u64::from(information.nFileIndexLow);
    Some((u64::from(information.dwVolumeSerialNumber), index))
}
pub fn revision(bytes: Option<&[u8]>) -> String {
    bytes.map(digest).unwrap_or_else(|| "missing".into())
}
pub fn private_dir(path: &Path) -> Result<()> {
    private::create_tree(path).map_err(io_error)?;
    protect(path, true)
}
#[cfg(unix)]
pub fn protect(path: &Path, directory: bool) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(
        path,
        fs::Permissions::from_mode(if directory { 0o700 } else { 0o600 }),
    )
    .map_err(io_error)
}
#[cfg(windows)]
pub fn protect(path: &Path, _directory: bool) -> Result<()> {
    private::windows::protect(path)
        .map_err(|_| AppError::new(code::PERMISSIONS, "无法限制文件访问权限"))
}

#[cfg(unix)]
fn atomic_write_managed_parent(
    parent: private::unix_user::ParentDir,
    bytes: &[u8],
    expected: Option<&str>,
    limit: u64,
) -> Result<()> {
    use std::os::fd::{AsRawFd, FromRawFd};
    if bytes.len() as u64 > limit {
        return Err(AppError::new(code::FILE_SIZE, "文件内容超过允许大小"));
    }
    let dir_fd = parent
        .dir_fd
        .ok_or_else(|| AppError::new(code::PATH, "目标路径无效"))?;
    let (uid, gid) = parent
        .managed
        .ok_or_else(|| AppError::new(code::PATH, "目标路径无效"))?;
    let leaf = parent.leaf;
    let raw_dir = dir_fd.as_raw_fd();

    if let Some(expected) = expected {
        let current = read_managed_leaf_at(raw_dir, &leaf, uid, limit)?;
        if expected != revision(current.as_deref()) {
            return Err(AppError::new(
                code::CONFLICT,
                "文件已被其他程序修改，请重新读取后再操作",
            ));
        }
    } else {
        match private::unix_user::fstatat_nofollow(raw_dir, &leaf) {
            Ok(lst) => {
                if (lst.st_mode & libc::S_IFMT) == libc::S_IFLNK {
                    return Err(AppError::new(
                        code::SYMLINK,
                        "受管用户路径包含符号链接，已拒绝访问",
                    ));
                }
                if (lst.st_mode & libc::S_IFMT) != libc::S_IFREG {
                    return Err(AppError::new(
                        code::FILE_TYPE,
                        "文件不是普通文件或超过允许大小",
                    ));
                }
                private::unix_user::check_leaf_owner(&lst, uid).map_err(map_managed_io)?;
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(io_error(e)),
        }
    }

    struct TempUnlink {
        dir_fd: i32,
        name: Option<std::ffi::CString>,
    }
    impl Drop for TempUnlink {
        fn drop(&mut self) {
            if let Some(name) = self.name.take() {
                // SAFETY: dir_fd outlives TempUnlink inside this stack frame, name is NUL-terminated.
                unsafe {
                    libc::unlinkat(self.dir_fd, name.as_ptr(), 0);
                }
            }
        }
    }

    let (mut temp_file, mut guard) = {
        let mut opened = None;
        let flags =
            libc::O_RDWR | libc::O_CREAT | libc::O_EXCL | libc::O_NOFOLLOW | libc::O_CLOEXEC;
        for _ in 0..16 {
            let candidate =
                std::ffi::CString::new(format!(".vela-tmp.{}", uuid::Uuid::new_v4().simple()))
                    .unwrap();
            // SAFETY: raw_dir is open, candidate is NUL-terminated, mode is c_uint for C varargs.
            let fd =
                unsafe { libc::openat(raw_dir, candidate.as_ptr(), flags, 0o600 as libc::c_uint) };
            if fd >= 0 {
                // SAFETY: fd is newly opened and exclusively owned here.
                let file = unsafe { fs::File::from_raw_fd(fd) };
                opened = Some((
                    file,
                    TempUnlink {
                        dir_fd: raw_dir,
                        name: Some(candidate),
                    },
                ));
                break;
            }
            let err = std::io::Error::last_os_error();
            if err.kind() != std::io::ErrorKind::AlreadyExists {
                return Err(io_error(err));
            }
        }
        opened.ok_or_else(|| AppError::new(code::IO, "无法创建受管临时文件"))?
    };

    private::unix_user::fchown_file(temp_file.as_raw_fd(), uid, gid).map_err(io_error)?;
    temp_file.write_all(bytes).map_err(io_error)?;
    temp_file.sync_all().map_err(io_error)?;
    drop(temp_file);

    let temp_name = guard.name.as_ref().expect("active temp name");
    // SAFETY: raw_dir is open and both names are NUL-terminated relative leaf names.
    if unsafe { libc::renameat(raw_dir, temp_name.as_ptr(), raw_dir, leaf.as_ptr()) } != 0 {
        return Err(io_error(std::io::Error::last_os_error()));
    }
    guard.name = None;

    // SAFETY: raw_dir is a valid open directory descriptor.
    if unsafe { libc::fsync(raw_dir) } != 0 {
        return Err(io_error(std::io::Error::last_os_error()));
    }
    Ok(())
}

pub fn atomic_write_user(path: &Path, bytes: &[u8], expected: Option<&str>) -> Result<()> {
    #[cfg(unix)]
    if private::unix_user::effective_euid() == 0 {
        let parent = private::unix_user::open_parent_dir(path, true).map_err(map_managed_io)?;
        if parent.managed.is_some() {
            return atomic_write_managed_parent(parent, bytes, expected, 16 * 1024 * 1024);
        }
        let target = resolve_desktop_user_path(path)?;
        return atomic_write(&target, bytes, expected);
    }
    let target = resolve_user_path(path)?;
    atomic_write(&target, bytes, expected)
}
pub fn remove_user_file(path: &Path) -> Result<()> {
    #[cfg(unix)]
    if private::unix_user::effective_euid() == 0 {
        use std::os::fd::AsRawFd;
        let parent = private::unix_user::open_parent_dir(path, false).map_err(map_managed_io)?;
        if let Some((expected_uid, _)) = parent.managed {
            let Some(dir_fd) = parent.dir_fd else {
                return Ok(());
            };
            let raw_dir = dir_fd.as_raw_fd();
            match private::unix_user::fstatat_nofollow(raw_dir, &parent.leaf) {
                Ok(lst) => {
                    if (lst.st_mode & libc::S_IFMT) == libc::S_IFLNK {
                        return Err(AppError::new(
                            code::SYMLINK,
                            "受管用户路径包含符号链接，已拒绝访问",
                        ));
                    }
                    if (lst.st_mode & libc::S_IFMT) != libc::S_IFREG {
                        return Err(AppError::new(
                            code::FILE_TYPE,
                            "文件不是普通文件或超过允许大小",
                        ));
                    }
                    private::unix_user::check_leaf_owner(&lst, expected_uid)
                        .map_err(map_managed_io)?;
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
                Err(e) => return Err(io_error(e)),
            }
            // SAFETY: raw_dir is open and leaf is a NUL-terminated relative file name.
            if unsafe { libc::unlinkat(raw_dir, parent.leaf.as_ptr(), 0) } != 0 {
                let err = std::io::Error::last_os_error();
                if err.kind() != std::io::ErrorKind::NotFound {
                    return Err(io_error(err));
                }
            }
            // SAFETY: raw_dir is a valid open directory descriptor.
            if unsafe { libc::fsync(raw_dir) } != 0 {
                return Err(io_error(std::io::Error::last_os_error()));
            }
            return Ok(());
        }
    }
    let target = resolve_user_path(path)?;
    if ensure_existing_regular_file(&target)? {
        fs::remove_file(&target).map_err(io_error)?;
        sync_parent(&target)?;
    }
    Ok(())
}

/// Removes a user credential/config file without ever following symlinks on
/// either desktop or root-managed server paths.
pub fn remove_user_file_nofollow(path: &Path) -> Result<()> {
    #[cfg(unix)]
    if private::unix_user::effective_euid() == 0 {
        use std::os::fd::AsRawFd;
        let parent = private::unix_user::open_parent_dir(path, false).map_err(map_managed_io)?;
        if let Some((expected_uid, _)) = parent.managed {
            let Some(dir_fd) = parent.dir_fd else {
                return Ok(());
            };
            let raw_dir = dir_fd.as_raw_fd();
            match private::unix_user::fstatat_nofollow(raw_dir, &parent.leaf) {
                Ok(lst) => {
                    if (lst.st_mode & libc::S_IFMT) == libc::S_IFLNK {
                        return Err(AppError::new(
                            code::SYMLINK,
                            "拒绝删除非普通文件或符号链接的凭据文件",
                        ));
                    }
                    if (lst.st_mode & libc::S_IFMT) != libc::S_IFREG {
                        return Err(AppError::new(
                            code::SYMLINK,
                            "拒绝删除非普通文件或符号链接的凭据文件",
                        ));
                    }
                    private::unix_user::check_leaf_owner(&lst, expected_uid)
                        .map_err(map_managed_io)?;
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
                Err(e) => return Err(io_error(e)),
            }
            // SAFETY: raw_dir is open and leaf is a NUL-terminated relative file name.
            if unsafe { libc::unlinkat(raw_dir, parent.leaf.as_ptr(), 0) } != 0 {
                let err = std::io::Error::last_os_error();
                if err.kind() != std::io::ErrorKind::NotFound {
                    return Err(io_error(err));
                }
            }
            // SAFETY: raw_dir is a valid open directory descriptor.
            if unsafe { libc::fsync(raw_dir) } != 0 {
                return Err(io_error(std::io::Error::last_os_error()));
            }
            return Ok(());
        }
    }
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_symlink() || !meta.is_file() => Err(AppError::new(
            code::SYMLINK,
            "拒绝删除非普通文件或符号链接的凭据文件",
        )),
        Ok(_) => {
            fs::remove_file(path).map_err(io_error)?;
            sync_parent(path)
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(io_error(e)),
    }
}
/// Makes the directory `path`, which another program takes for a lock while
/// it is there, and answers whether it was made: `false` where it is there
/// already. Its parent is not made. Under a directory a server manages for
/// its user it is made beside the opened parent and handed to that user, like
/// every file written there.
pub fn create_user_lock_dir(path: &Path) -> Result<bool> {
    #[cfg(unix)]
    if private::unix_user::effective_euid() == 0 {
        use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
        let parent = private::unix_user::open_parent_dir(path, false).map_err(map_managed_io)?;
        if let Some((uid, gid)) = parent.managed {
            let dir_fd = parent
                .dir_fd
                .ok_or_else(|| AppError::new(code::PATH, "目标路径无效"))?;
            let (raw_dir, leaf) = (dir_fd.as_raw_fd(), parent.leaf);
            // SAFETY: raw_dir is open and leaf is NUL-terminated.
            if unsafe { libc::mkdirat(raw_dir, leaf.as_ptr(), 0o700) } != 0 {
                let error = std::io::Error::last_os_error();
                return if error.kind() == std::io::ErrorKind::AlreadyExists {
                    Ok(false)
                } else {
                    Err(io_error(error))
                };
            }
            // Opened as a directory that is no link before it is handed
            // over, so that nothing else under this name is given away.
            let flags = libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC;
            // SAFETY: raw_dir is open and leaf is NUL-terminated.
            let fd = unsafe { libc::openat(raw_dir, leaf.as_ptr(), flags) };
            let handed = if fd < 0 {
                Err(std::io::Error::last_os_error())
            } else {
                // SAFETY: fd is freshly opened above and owned exclusively here.
                let made = unsafe { OwnedFd::from_raw_fd(fd) };
                private::unix_user::fchown_file(made.as_raw_fd(), uid, gid)
            };
            if let Err(error) = handed {
                // SAFETY: raw_dir is open and leaf is NUL-terminated.
                unsafe { libc::unlinkat(raw_dir, leaf.as_ptr(), libc::AT_REMOVEDIR) };
                return Err(io_error(error));
            }
            return Ok(true);
        }
    }
    match fs::create_dir(path) {
        Ok(()) => Ok(true),
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => Ok(false),
        Err(error) => Err(io_error(error)),
    }
}
/// Removes the lock directory `path`, which has to be empty; one that is not
/// there is no error. Under a directory a server manages for its user only a
/// directory of that user's is removed, and never through a link.
pub fn remove_user_lock_dir(path: &Path) -> Result<()> {
    #[cfg(unix)]
    if private::unix_user::effective_euid() == 0 {
        use std::os::fd::AsRawFd;
        let parent = private::unix_user::open_parent_dir(path, false).map_err(map_managed_io)?;
        if let Some((expected_uid, _)) = parent.managed {
            let Some(dir_fd) = parent.dir_fd else {
                return Ok(());
            };
            let raw_dir = dir_fd.as_raw_fd();
            match private::unix_user::fstatat_nofollow(raw_dir, &parent.leaf) {
                Ok(lst) => {
                    if (lst.st_mode & libc::S_IFMT) == libc::S_IFLNK {
                        return Err(AppError::new(
                            code::SYMLINK,
                            "受管用户路径包含符号链接，已拒绝访问",
                        ));
                    }
                    if (lst.st_mode & libc::S_IFMT) != libc::S_IFDIR {
                        return Err(AppError::new(code::FILE_TYPE, "锁路径不是目录，已拒绝删除"));
                    }
                    private::unix_user::check_leaf_owner(&lst, expected_uid)
                        .map_err(map_managed_io)?;
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
                Err(e) => return Err(io_error(e)),
            }
            // SAFETY: raw_dir is open and leaf is a NUL-terminated relative name.
            if unsafe { libc::unlinkat(raw_dir, parent.leaf.as_ptr(), libc::AT_REMOVEDIR) } != 0 {
                let error = std::io::Error::last_os_error();
                if error.kind() != std::io::ErrorKind::NotFound {
                    return Err(io_error(error));
                }
            }
            return Ok(());
        }
    }
    match fs::remove_dir(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(io_error(error)),
    }
}
pub fn atomic_write(path: &Path, bytes: &[u8], expected: Option<&str>) -> Result<()> {
    atomic_write_bounded(path, bytes, expected, 16 * 1024 * 1024)
}
/// Fully write and sync private bytes before either replacement or batch publish.
pub fn stage_write(parent: &Path, bytes: &[u8]) -> Result<tempfile::NamedTempFile> {
    let mut temp = private_tempfile(parent)?;
    temp.write_all(bytes).map_err(io_error)?;
    temp.as_file().sync_all().map_err(io_error)?;
    Ok(temp)
}
pub fn sync_parent(path: &Path) -> Result<()> {
    #[cfg(unix)]
    {
        let parent = path
            .parent()
            .ok_or_else(|| AppError::new(code::PATH, "目标路径无效"))?;
        fs::File::open(parent)
            .and_then(|f| f.sync_all())
            .map_err(io_error)?;
    }
    #[cfg(windows)]
    let _ = path;
    Ok(())
}

/// Publish an already staged batch without replacing any destination. Keep track
/// of the current destination before directory sync, which can fail after publish.
#[cfg(any(feature = "desktop", test))]
pub fn publish_batch(staged: Vec<(tempfile::NamedTempFile, PathBuf)>) -> Result<()> {
    let mut published = Vec::new();
    for (file, destination) in staged {
        let result = file
            .persist_noclobber(&destination)
            .map_err(|e| io_error(e.error))
            .and_then(|_| {
                published.push(destination.clone());
                sync_parent(&destination)
            });
        if result.is_err() {
            let mut rolled_back = true;
            for owned in published {
                // All names were created by this batch; existing exports are never removed.
                rolled_back &= fs::remove_file(&owned).is_ok();
                rolled_back &= sync_parent(&owned).is_ok();
            }
            return Err(AppError::new(
                code::ACCOUNT_EXCHANGE,
                if rolled_back {
                    "导出保存失败，已撤回本次写入"
                } else {
                    "导出保存失败，部分文件无法撤回，请保留现场"
                },
            ));
        }
    }
    Ok(())
}

fn ensure_existing_regular_file(path: &Path) -> Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(m) if m.file_type().is_symlink() => Err(AppError::new(
            code::SYMLINK,
            "目标文件是符号链接，请选择实际文件所在目录",
        )),
        Ok(m) if !m.is_file() => Err(AppError::new(
            code::FILE_TYPE,
            "文件不是普通文件或超过允许大小",
        )),
        Ok(_) => Ok(true),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(io_error(e)),
    }
}

/// Keep corrupt source bytes unchanged. The digest name makes retries idempotent
/// and no-clobber publication protects an existing diagnostic copy.
pub fn preserve_corrupt(path: &Path, bytes: &[u8]) -> Result<()> {
    let parent = path
        .parent()
        .ok_or_else(|| AppError::new(code::PATH, "目标路径无效"))?;
    let name = path
        .file_name()
        .and_then(|v| v.to_str())
        .ok_or_else(|| AppError::new(code::PATH, "目标路径无效"))?;
    let backup = parent.join(format!("{name}.corrupt-{}", digest(bytes)));
    let existing = || {
        if ensure_existing_regular_file(&backup)? {
            protect(&backup, false).map(|_| true)
        } else {
            Ok(false)
        }
    };
    if existing()? {
        return Ok(());
    }
    let temp = stage_write(parent, bytes)?;
    match temp.persist_noclobber(&backup) {
        Ok(_) => sync_parent(&backup),
        Err(e) if e.error.kind() == std::io::ErrorKind::AlreadyExists => existing().map(|_| ()),
        Err(e) => Err(io_error(e.error)),
    }
}
pub fn atomic_write_bounded(
    path: &Path,
    bytes: &[u8],
    expected: Option<&str>,
    limit: u64,
) -> Result<()> {
    if bytes.len() as u64 > limit {
        return Err(AppError::new(code::FILE_SIZE, "文件内容超过允许大小"));
    }
    let parent = path
        .parent()
        .ok_or_else(|| AppError::new(code::PATH, "目标路径无效"))?;
    if !parent.exists() {
        private_dir(parent)?;
    }
    if let Some(expected) = expected {
        let current = read_bounded(path, limit)?;
        if expected != revision(current.as_deref()) {
            return Err(AppError::new(
                code::CONFLICT,
                "文件已被其他程序修改，请重新读取后再操作",
            ));
        }
    } else {
        ensure_existing_regular_file(path)?;
    }
    let temp = stage_write(parent, bytes)?;
    temp.persist(path).map_err(|e| io_error(e.error))?;
    sync_parent(path)
}

/// Replace an unbounded journal without holding its serialized contents in RAM.
/// Configuration transactions continue to use the bounded CAS writer above.
pub fn atomic_write_stream(
    path: &Path,
    write: impl FnOnce(&mut dyn Write) -> std::io::Result<()>,
) -> Result<()> {
    use std::io::BufWriter;
    let parent = path
        .parent()
        .ok_or_else(|| AppError::new(code::PATH, "目标路径无效"))?;
    if !parent.exists() {
        private_dir(parent)?;
    }
    ensure_existing_regular_file(path)?;
    let mut temp = private_tempfile(parent)?;
    {
        let mut writer = BufWriter::new(temp.as_file_mut());
        write(&mut writer).map_err(io_error)?;
        writer.flush().map_err(io_error)?;
    }
    temp.as_file().sync_all().map_err(io_error)?;
    temp.persist(path).map_err(|e| io_error(e.error))?;
    sync_parent(path)
}

#[cfg(test)]
#[path = "storage_tests.rs"]
mod tests;
