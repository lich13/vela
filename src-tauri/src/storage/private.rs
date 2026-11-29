use super::{io_error, Result};
use std::{
    fs, io,
    path::{Path, PathBuf},
};

// Set access restrictions in the creation syscall, before a path is visible or
// any secret bytes are written. Existing objects are tightened by `protect`.
#[cfg(unix)]
fn create_directory(path: &Path) -> io::Result<()> {
    use std::os::unix::fs::DirBuilderExt;
    fs::DirBuilder::new().mode(0o700).create(path)?;
    match path.parent().map(heir).transpose()?.flatten() {
        Some((uid, gid)) => std::os::unix::fs::lchown(path, Some(uid), Some(gid)),
        None => Ok(()),
    }
}

/// Who a file root creates in `directory` is handed to: the directory's owner
/// when that is somebody else. A server running as root manages the client
/// settings of the user that runs the client, who must still read what is
/// written there. `None` for everyone but root, and in root's own directories.
#[cfg(unix)]
fn heir(directory: &Path) -> io::Result<Option<(u32, u32)>> {
    use std::os::unix::fs::MetadataExt;
    // SAFETY: geteuid takes no arguments and cannot fail.
    if unsafe { libc::geteuid() } != 0 {
        return Ok(None);
    }
    let owner = fs::symlink_metadata(directory)?;
    if owner.file_type().is_symlink() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "managed user directory is a symlink",
        ));
    }
    Ok((owner.uid() != 0).then(|| (owner.uid(), owner.gid())))
}

#[cfg(windows)]
fn create_directory(path: &Path) -> io::Result<()> {
    windows::create_directory(path)
}

pub(super) fn create_tree(path: &Path) -> io::Result<()> {
    if path.is_dir() {
        return Ok(());
    }
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        create_tree(parent)?;
    }
    match create_directory(path) {
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists && path.is_dir() => Ok(()),
        result => result,
    }
}

pub fn private_tempfile(parent: &Path) -> Result<tempfile::NamedTempFile> {
    private_tempfile_prefix(parent, ".tmp")
}

pub fn private_tempfile_prefix(parent: &Path, prefix: &str) -> Result<tempfile::NamedTempFile> {
    #[cfg(unix)]
    let file = tempfile::Builder::new()
        .prefix(prefix)
        .tempfile_in(parent)
        .and_then(|file| {
            if let Some((uid, gid)) = heir(parent)? {
                std::os::unix::fs::fchown(file.as_file(), Some(uid), Some(gid))?;
            }
            Ok(file)
        });
    #[cfg(windows)]
    let file = tempfile::Builder::new()
        .prefix(prefix)
        .make_in(parent, windows::create_file);
    file.map_err(io_error)
}

// tempfile does not accept SECURITY_ATTRIBUTES for directories on Windows.
// Retain its random-name allocation, but create the directory ourselves and
// give it the same owned cleanup lifetime as TempDir.
pub struct PrivateTempDir {
    path: Option<PathBuf>,
}

#[cfg(unix)]
pub(super) mod unix_user {
    use std::{
        ffi::{CString, OsStr},
        fs, io,
        os::{
            fd::{AsRawFd, FromRawFd, OwnedFd},
            unix::ffi::OsStrExt,
        },
        path::{Component, Path},
    };

    #[cfg(test)]
    #[derive(Default, Clone)]
    struct SimRoot {
        active: bool,
        euid: u32,
        owners: std::collections::HashMap<(libc::dev_t, libc::ino_t), (u32, u32)>,
    }

    #[cfg(test)]
    thread_local! {
        static SIM_ROOT: std::cell::RefCell<SimRoot> = std::cell::RefCell::new(SimRoot::default());
    }

    pub(in crate::storage) fn effective_euid() -> u32 {
        #[cfg(test)]
        if let Some(euid) = SIM_ROOT.with(|sim| {
            let sim = sim.borrow();
            sim.active.then_some(sim.euid)
        }) {
            return euid;
        }
        // SAFETY: geteuid takes no arguments and cannot fail.
        unsafe { libc::geteuid() }
    }

    fn stat_owner(st: &libc::stat) -> (u32, u32) {
        #[cfg(test)]
        if let Some(owner) = SIM_ROOT.with(|sim| {
            let sim = sim.borrow();
            if !sim.active {
                return None;
            }
            Some(
                sim.owners
                    .get(&(st.st_dev, st.st_ino))
                    .copied()
                    .unwrap_or((0, 0)),
            )
        }) {
            return owner;
        }
        (st.st_uid, st.st_gid)
    }

    #[cfg(test)]
    pub(in crate::storage) fn with_simulated_euid<T>(
        euid: u32,
        owners: &[(&Path, u32, u32)],
        f: impl FnOnce() -> T,
    ) -> T {
        let mut map = std::collections::HashMap::new();
        for &(path, uid, gid) in owners {
            // SAFETY: geteuid takes no arguments and cannot fail.
            if unsafe { libc::geteuid() } == 0 && uid != 0 {
                let _ = std::os::unix::fs::lchown(path, Some(uid), Some(gid));
            }
            if let Ok(cpath) = c_name(path.as_os_str()) {
                let mut st = std::mem::MaybeUninit::<libc::stat>::uninit();
                // SAFETY: cpath is NUL-terminated and st points to valid writable storage.
                if unsafe { libc::lstat(cpath.as_ptr(), st.as_mut_ptr()) } == 0 {
                    let st = unsafe { st.assume_init() };
                    map.insert((st.st_dev, st.st_ino), (uid, gid));
                }
            }
        }
        struct Reset(SimRoot);
        impl Drop for Reset {
            fn drop(&mut self) {
                SIM_ROOT.with(|sim| *sim.borrow_mut() = std::mem::take(&mut self.0));
            }
        }
        let prev = SIM_ROOT.with(|sim| {
            std::mem::replace(
                &mut *sim.borrow_mut(),
                SimRoot {
                    active: true,
                    euid,
                    owners: map,
                },
            )
        });
        let _reset = Reset(prev);
        f()
    }

    pub(in crate::storage) fn c_name(os: &OsStr) -> io::Result<CString> {
        CString::new(os.as_bytes())
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "path contains NUL byte"))
    }

    pub(in crate::storage) fn fstat_fd(fd: i32) -> io::Result<libc::stat> {
        let mut st = std::mem::MaybeUninit::<libc::stat>::uninit();
        // SAFETY: fd is a valid open descriptor and st points to writable storage.
        if unsafe { libc::fstat(fd, st.as_mut_ptr()) } != 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(unsafe { st.assume_init() })
    }

    pub(in crate::storage) fn fstatat_nofollow(
        dir_fd: i32,
        name: &CString,
    ) -> io::Result<libc::stat> {
        let mut st = std::mem::MaybeUninit::<libc::stat>::uninit();
        // SAFETY: dir_fd is open, name is NUL-terminated, and st is writable.
        if unsafe {
            libc::fstatat(
                dir_fd,
                name.as_ptr(),
                st.as_mut_ptr(),
                libc::AT_SYMLINK_NOFOLLOW,
            )
        } != 0
        {
            return Err(io::Error::last_os_error());
        }
        Ok(unsafe { st.assume_init() })
    }

    fn fstatat_follow(dir_fd: i32, name: &CString) -> io::Result<libc::stat> {
        let mut st = std::mem::MaybeUninit::<libc::stat>::uninit();
        // SAFETY: dir_fd is open, name is NUL-terminated, and st is writable.
        if unsafe { libc::fstatat(dir_fd, name.as_ptr(), st.as_mut_ptr(), 0) } != 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(unsafe { st.assume_init() })
    }

    fn open_root_dir() -> io::Result<OwnedFd> {
        let root = CString::new("/").unwrap();
        // SAFETY: "/" is valid and O_CLOEXEC prevents descriptor leaks.
        let fd = unsafe {
            libc::open(
                root.as_ptr(),
                libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC,
            )
        };
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(unsafe { OwnedFd::from_raw_fd(fd) })
    }

    fn openat_dir(dir_fd: i32, name: &CString, nofollow: bool) -> io::Result<OwnedFd> {
        let mut flags = libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC;
        if nofollow {
            flags |= libc::O_NOFOLLOW;
        }
        // SAFETY: dir_fd is open and name is NUL-terminated.
        let fd = unsafe { libc::openat(dir_fd, name.as_ptr(), flags) };
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(unsafe { OwnedFd::from_raw_fd(fd) })
    }

    pub(in crate::storage) fn fchown_file(fd: i32, uid: u32, gid: u32) -> io::Result<()> {
        #[cfg(test)]
        if SIM_ROOT.with(|sim| sim.borrow().active) {
            let st = fstat_fd(fd)?;
            SIM_ROOT.with(|sim| {
                sim.borrow_mut()
                    .owners
                    .insert((st.st_dev, st.st_ino), (uid, gid));
            });
            // SAFETY: geteuid cannot fail.
            if unsafe { libc::geteuid() } != 0 {
                return Ok(());
            }
            let rc = unsafe { libc::fchown(fd, uid, gid) };
            if rc == 0 || io::Error::last_os_error().raw_os_error() == Some(libc::EINVAL) {
                return Ok(());
            }
            return Err(io::Error::last_os_error());
        }
        // SAFETY: fd is a valid open file descriptor.
        if unsafe { libc::fchown(fd, uid, gid) } != 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }

    fn symlink_error() -> io::Error {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "managed user path contains symlink",
        )
    }

    fn owner_mismatch_error() -> io::Error {
        io::Error::new(
            io::ErrorKind::PermissionDenied,
            "managed user path owner mismatch",
        )
    }

    fn update_owner(managed: &mut Option<(u32, u32)>, st: &libc::stat) -> io::Result<()> {
        let (uid, gid) = stat_owner(st);
        if let Some((expected_uid, _)) = *managed {
            if uid != expected_uid {
                return Err(owner_mismatch_error());
            }
            *managed = Some((expected_uid, gid));
        } else if uid != 0 {
            *managed = Some((uid, gid));
        }
        Ok(())
    }

    fn split_components(path: &Path) -> io::Result<Vec<CString>> {
        if !path.is_absolute() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "managed user path must be absolute",
            ));
        }
        let mut names = Vec::new();
        for component in path.components() {
            match component {
                Component::RootDir | Component::CurDir => {}
                Component::Normal(os) => names.push(c_name(os)?),
                Component::ParentDir | Component::Prefix(_) => return Err(symlink_error()),
            }
        }
        Ok(names)
    }

    pub(in crate::storage) fn walk_heir_uid(path: &Path, euid: u32) -> io::Result<Option<u32>> {
        if euid != 0 {
            return Ok(None);
        }
        let parts = split_components(path)?;
        if parts.is_empty() {
            return Ok(None);
        }
        let mut dir_fd = open_root_dir()?;
        let mut managed: Option<(u32, u32)> = None;
        for (idx, name) in parts.iter().enumerate() {
            let is_last = idx + 1 == parts.len();
            if is_last {
                match fstatat_nofollow(dir_fd.as_raw_fd(), name) {
                    Ok(lst) => {
                        if (lst.st_mode & libc::S_IFMT) == libc::S_IFLNK {
                            if managed.is_some() || stat_owner(&lst).0 != 0 {
                                return Err(symlink_error());
                            }
                            let target = fstatat_follow(dir_fd.as_raw_fd(), name)?;
                            update_owner(&mut managed, &target)?;
                        } else {
                            update_owner(&mut managed, &lst)?;
                        }
                    }
                    Err(e) if e.kind() == io::ErrorKind::NotFound => break,
                    Err(e) => return Err(e),
                }
                break;
            }
            match openat_dir(dir_fd.as_raw_fd(), name, true) {
                Ok(next_fd) => {
                    let st = fstat_fd(next_fd.as_raw_fd())?;
                    if (st.st_mode & libc::S_IFMT) != libc::S_IFDIR {
                        return Err(io::Error::other("not a directory"));
                    }
                    update_owner(&mut managed, &st)?;
                    dir_fd = next_fd;
                }
                Err(open_err) => match fstatat_nofollow(dir_fd.as_raw_fd(), name) {
                    Ok(lst) if (lst.st_mode & libc::S_IFMT) == libc::S_IFLNK => {
                        if managed.is_some() || stat_owner(&lst).0 != 0 {
                            return Err(symlink_error());
                        }
                        let next_fd = openat_dir(dir_fd.as_raw_fd(), name, false)?;
                        let st = fstat_fd(next_fd.as_raw_fd())?;
                        if (st.st_mode & libc::S_IFMT) != libc::S_IFDIR {
                            return Err(io::Error::other("not a directory"));
                        }
                        update_owner(&mut managed, &st)?;
                        dir_fd = next_fd;
                    }
                    Ok(_) => return Err(open_err),
                    Err(e) if e.kind() == io::ErrorKind::NotFound => break,
                    Err(e) => return Err(e),
                },
            }
        }
        Ok(managed.map(|(uid, _)| uid))
    }

    pub(in crate::storage) struct ParentDir {
        pub(in crate::storage) dir_fd: Option<OwnedFd>,
        pub(in crate::storage) managed: Option<(u32, u32)>,
        pub(in crate::storage) leaf: CString,
    }

    pub(in crate::storage) fn open_parent_dir(
        path: &Path,
        create_missing: bool,
    ) -> io::Result<ParentDir> {
        let mut parts = split_components(path)?;
        let leaf = parts.pop().ok_or_else(|| {
            io::Error::new(io::ErrorKind::InvalidInput, "path has no leaf component")
        })?;
        let mut dir_fd = open_root_dir()?;
        let mut managed: Option<(u32, u32)> = None;
        for name in &parts {
            match openat_dir(dir_fd.as_raw_fd(), name, true) {
                Ok(next_fd) => {
                    let st = fstat_fd(next_fd.as_raw_fd())?;
                    if (st.st_mode & libc::S_IFMT) != libc::S_IFDIR {
                        return Err(io::Error::other("not a directory"));
                    }
                    update_owner(&mut managed, &st)?;
                    dir_fd = next_fd;
                }
                Err(open_err) => match fstatat_nofollow(dir_fd.as_raw_fd(), name) {
                    Ok(lst) if (lst.st_mode & libc::S_IFMT) == libc::S_IFLNK => {
                        if managed.is_some() || stat_owner(&lst).0 != 0 {
                            return Err(symlink_error());
                        }
                        let next_fd = openat_dir(dir_fd.as_raw_fd(), name, false)?;
                        let st = fstat_fd(next_fd.as_raw_fd())?;
                        if (st.st_mode & libc::S_IFMT) != libc::S_IFDIR {
                            return Err(io::Error::other("not a directory"));
                        }
                        update_owner(&mut managed, &st)?;
                        dir_fd = next_fd;
                    }
                    Ok(_) => return Err(open_err),
                    Err(e) if e.kind() == io::ErrorKind::NotFound => {
                        let Some((uid, gid)) = managed.filter(|_| create_missing) else {
                            return Ok(ParentDir {
                                dir_fd: None,
                                managed,
                                leaf,
                            });
                        };
                        // SAFETY: dir_fd is open and name is NUL-terminated.
                        let created =
                            unsafe { libc::mkdirat(dir_fd.as_raw_fd(), name.as_ptr(), 0o700) };
                        if created != 0 {
                            let err = io::Error::last_os_error();
                            if err.kind() != io::ErrorKind::AlreadyExists {
                                return Err(err);
                            }
                        }
                        // Open with O_DIRECTORY | O_NOFOLLOW BEFORE chown so a concurrent
                        // swap to a non-directory hardlink in a user-writable parent can
                        // never be chowned by euid == 0.
                        let next_fd = openat_dir(dir_fd.as_raw_fd(), name, true)?;
                        let mut st = fstat_fd(next_fd.as_raw_fd())?;
                        if (st.st_mode & libc::S_IFMT) != libc::S_IFDIR {
                            return Err(io::Error::other("not a directory"));
                        }
                        if created == 0 && stat_owner(&st).0 == 0 {
                            if let Err(chown_err) = fchown_file(next_fd.as_raw_fd(), uid, gid) {
                                unsafe {
                                    libc::unlinkat(
                                        dir_fd.as_raw_fd(),
                                        name.as_ptr(),
                                        libc::AT_REMOVEDIR,
                                    );
                                }
                                return Err(chown_err);
                            }
                            st = fstat_fd(next_fd.as_raw_fd())?;
                        }
                        update_owner(&mut managed, &st)?;
                        dir_fd = next_fd;
                    }
                    Err(e) => return Err(e),
                },
            }
        }
        Ok(ParentDir {
            dir_fd: Some(dir_fd),
            managed,
            leaf,
        })
    }

    pub(in crate::storage) fn check_leaf_owner(
        st: &libc::stat,
        expected_uid: u32,
    ) -> io::Result<()> {
        if stat_owner(st).0 != expected_uid {
            return Err(owner_mismatch_error());
        }
        Ok(())
    }

    pub(in crate::storage) fn open_existing_dir(path: &Path) -> io::Result<bool> {
        let parts = split_components(path)?;
        let mut dir_fd = open_root_dir()?;
        let mut managed: Option<(u32, u32)> = None;
        for name in &parts {
            match openat_dir(dir_fd.as_raw_fd(), name, true) {
                Ok(next_fd) => {
                    let st = fstat_fd(next_fd.as_raw_fd())?;
                    if (st.st_mode & libc::S_IFMT) != libc::S_IFDIR {
                        return Ok(false);
                    }
                    update_owner(&mut managed, &st)?;
                    dir_fd = next_fd;
                }
                Err(_) => match fstatat_nofollow(dir_fd.as_raw_fd(), name) {
                    Ok(lst) if (lst.st_mode & libc::S_IFMT) == libc::S_IFLNK => {
                        if managed.is_some() || stat_owner(&lst).0 != 0 {
                            return Err(symlink_error());
                        }
                        let next_fd = openat_dir(dir_fd.as_raw_fd(), name, false)?;
                        let st = fstat_fd(next_fd.as_raw_fd())?;
                        if (st.st_mode & libc::S_IFMT) != libc::S_IFDIR {
                            return Ok(false);
                        }
                        update_owner(&mut managed, &st)?;
                        dir_fd = next_fd;
                    }
                    Ok(_) => return Ok(false),
                    Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(false),
                    Err(e) => return Err(e),
                },
            }
        }
        let _ = fs::File::from(dir_fd);
        Ok(true)
    }
}

#[cfg(unix)]
pub(super) fn heir_uid(path: &Path) -> io::Result<Option<u32>> {
    unix_user::walk_heir_uid(path, unix_user::effective_euid())
}

#[cfg(all(unix, test))]
pub(super) fn heir_uid_for_euid(path: &Path, euid: u32) -> io::Result<Option<u32>> {
    unix_user::walk_heir_uid(path, euid)
}

impl PrivateTempDir {
    pub fn path(&self) -> &Path {
        self.path.as_deref().expect("live temporary directory")
    }
    #[cfg(any(feature = "desktop", test))]
    pub fn close(mut self) -> io::Result<()> {
        fs::remove_dir_all(self.path.take().expect("live temporary directory"))
    }
}
impl Drop for PrivateTempDir {
    fn drop(&mut self) {
        if let Some(path) = self.path.take() {
            let _ = fs::remove_dir_all(path);
        }
    }
}
pub fn private_tempdir(parent: &Path, prefix: &str) -> Result<PrivateTempDir> {
    let created = tempfile::Builder::new()
        .prefix(prefix)
        .make_in(parent, |path| {
            create_directory(path)?;
            Ok(path.to_path_buf())
        })
        .map_err(io_error)?;
    let (path, mut cleanup) = created.into_parts();
    cleanup.disable_cleanup(true);
    Ok(PrivateTempDir { path: Some(path) })
}

#[cfg(windows)]
pub(super) mod windows {
    use std::{
        fs::File,
        io,
        os::windows::{ffi::OsStrExt, io::FromRawHandle},
        path::Path,
        ptr,
    };
    use windows_sys::Win32::{
        Foundation::{CloseHandle, LocalFree, INVALID_HANDLE_VALUE},
        Security::{
            Authorization::{
                ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW,
                GetNamedSecurityInfoW, SetNamedSecurityInfoW, SE_FILE_OBJECT,
            },
            EqualSid, GetSecurityDescriptorDacl, GetSecurityDescriptorOwner, GetTokenInformation,
            TokenUser, DACL_SECURITY_INFORMATION, OWNER_SECURITY_INFORMATION,
            PROTECTED_DACL_SECURITY_INFORMATION, SECURITY_ATTRIBUTES, TOKEN_QUERY, TOKEN_USER,
        },
        Storage::FileSystem::{
            CreateDirectoryW, CreateFileW, CREATE_NEW, FILE_ATTRIBUTE_TEMPORARY, FILE_GENERIC_READ,
            FILE_GENERIC_WRITE, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE,
        },
        System::Threading::{GetCurrentProcess, OpenProcessToken},
    };

    pub(crate) fn current_user_token() -> io::Result<Vec<usize>> {
        unsafe {
            let mut token = ptr::null_mut();
            if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
                return Err(io::Error::last_os_error());
            }
            let mut length = 0;
            GetTokenInformation(token, TokenUser, ptr::null_mut(), 0, &mut length);
            if length < std::mem::size_of::<TOKEN_USER>() as u32 || length > 65536 {
                CloseHandle(token);
                return Err(io::Error::other("invalid process user information"));
            }
            // TOKEN_USER and its SID require aligned storage until conversion ends.
            let mut buffer = vec![0usize; (length as usize).div_ceil(std::mem::size_of::<usize>())];
            let read = GetTokenInformation(
                token,
                TokenUser,
                buffer.as_mut_ptr().cast(),
                length,
                &mut length,
            );
            let error = io::Error::last_os_error();
            CloseHandle(token);
            if read == 0 {
                return Err(error);
            }
            Ok(buffer)
        }
    }

    fn creation_sddl() -> io::Result<Vec<u16>> {
        let buffer = current_user_token()?;
        unsafe {
            let user = &*buffer.as_ptr().cast::<TOKEN_USER>();
            let mut sid = ptr::null_mut();
            if ConvertSidToStringSidW(user.User.Sid, &mut sid) == 0 {
                return Err(io::Error::last_os_error());
            }
            let mut sddl: Vec<u16> = "O:".encode_utf16().collect();
            let mut cursor = sid;
            while *cursor != 0 {
                sddl.push(*cursor);
                cursor = cursor.add(1);
            }
            LocalFree(sid.cast());
            // Elevated tokens may default new objects to a group owner. Set the
            // actual user explicitly so OWNER RIGHTS never grants that group access.
            sddl.extend("D:P(A;OICI;FA;;;OW)\0".encode_utf16());
            Ok(sddl)
        }
    }

    pub(super) struct Descriptor(pub *mut std::ffi::c_void);
    impl Descriptor {
        pub(super) fn new() -> io::Result<Self> {
            let sddl = creation_sddl()?;
            let mut descriptor = ptr::null_mut();
            if unsafe {
                ConvertStringSecurityDescriptorToSecurityDescriptorW(
                    sddl.as_ptr(),
                    1,
                    &mut descriptor,
                    ptr::null_mut(),
                )
            } == 0
            {
                return Err(io::Error::last_os_error());
            }
            Ok(Self(descriptor))
        }
        fn attributes(&self) -> SECURITY_ATTRIBUTES {
            SECURITY_ATTRIBUTES {
                nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
                lpSecurityDescriptor: self.0,
                bInheritHandle: 0,
            }
        }
    }
    impl Drop for Descriptor {
        fn drop(&mut self) {
            unsafe {
                LocalFree(self.0);
            }
        }
    }
    fn name(path: &Path) -> Vec<u16> {
        path.as_os_str().encode_wide().chain(Some(0)).collect()
    }
    pub(in crate::storage) fn protect(path: &Path) -> io::Result<()> {
        let desired = Descriptor::new()?;
        let name = name(path);
        unsafe {
            let mut owner = ptr::null_mut();
            let mut acl = ptr::null_mut();
            let mut present = 0;
            let mut defaulted = 0;
            if GetSecurityDescriptorOwner(desired.0, &mut owner, &mut defaulted) == 0
                || owner.is_null()
                || GetSecurityDescriptorDacl(desired.0, &mut present, &mut acl, &mut defaulted) == 0
                || present == 0
                || acl.is_null()
            {
                return Err(io::Error::last_os_error());
            }
            let mut previous_owner = ptr::null_mut();
            let mut previous_descriptor = ptr::null_mut();
            let result = GetNamedSecurityInfoW(
                name.as_ptr(),
                SE_FILE_OBJECT,
                OWNER_SECURITY_INFORMATION,
                &mut previous_owner,
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null_mut(),
                &mut previous_descriptor,
            );
            let _previous = Descriptor(previous_descriptor);
            if result != 0 {
                return Err(io::Error::from_raw_os_error(result as i32));
            }
            // Old objects may be owned by an elevated token's default group.
            // OWNER RIGHTS alone would then grant that entire group access.
            // Existing user-owned objects need only WRITE_DAC, as before.
            let change_owner = previous_owner.is_null() || EqualSid(previous_owner, owner) == 0;
            let information = DACL_SECURITY_INFORMATION
                | PROTECTED_DACL_SECURITY_INFORMATION
                | if change_owner {
                    OWNER_SECURITY_INFORMATION
                } else {
                    0
                };
            let result = SetNamedSecurityInfoW(
                name.as_ptr(),
                SE_FILE_OBJECT,
                information,
                if change_owner { owner } else { ptr::null_mut() },
                ptr::null_mut(),
                acl,
                ptr::null_mut(),
            );
            if result != 0 {
                return Err(io::Error::from_raw_os_error(result as i32));
            }
        }
        Ok(())
    }
    pub(super) fn create_directory(path: &Path) -> io::Result<()> {
        let descriptor = Descriptor::new()?;
        if unsafe { CreateDirectoryW(name(path).as_ptr(), &descriptor.attributes()) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }
    pub(super) fn create_file(path: &Path) -> io::Result<File> {
        let descriptor = Descriptor::new()?;
        let handle = unsafe {
            CreateFileW(
                name(path).as_ptr(),
                FILE_GENERIC_READ | FILE_GENERIC_WRITE,
                FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                &descriptor.attributes(),
                CREATE_NEW,
                FILE_ATTRIBUTE_TEMPORARY,
                ptr::null_mut(),
            )
        };
        if handle == INVALID_HANDLE_VALUE {
            return Err(io::Error::last_os_error());
        }
        Ok(unsafe { File::from_raw_handle(handle) })
    }
}

#[cfg(test)]
#[path = "private_tests.rs"]
mod tests;
