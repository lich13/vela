use super::*;
use std::fs;

#[test]
fn bounded_read_rejects_growth_after_size_check_and_keeps_exact_boundary() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("growing.fixture");
    assert!(read_bounded(&path, 4).unwrap().is_none());
    fs::write(&path, b"data").unwrap();
    assert_eq!(read_bounded(&path, 4).unwrap().unwrap(), b"data");
    let file = fs::File::open(&path).unwrap();
    assert_eq!(file.metadata().unwrap().len(), 4);
    let mut writer = fs::OpenOptions::new().append(true).open(&path).unwrap();
    writer.write_all(b"grew after metadata").unwrap();
    assert_eq!(
        read_file_bounded(file, 4).unwrap_err().code,
        code::FILE_TYPE
    );
    assert_eq!(fs::read(&path).unwrap(), b"datagrew after metadata");
}

#[test]
fn publish_batch_rolls_back_earlier_files_when_a_destination_exists() {
    let temp = tempfile::tempdir().unwrap();
    let first = temp.path().join("first.fixture");
    let occupied = temp.path().join("occupied.fixture");
    fs::write(&occupied, b"existing bytes").unwrap();

    let staged = vec![
        (
            stage_write(temp.path(), b"first bytes").unwrap(),
            first.clone(),
        ),
        (
            stage_write(temp.path(), b"replacement bytes").unwrap(),
            occupied.clone(),
        ),
    ];

    let error = publish_batch(staged).unwrap_err();

    assert_eq!(error.code, code::ACCOUNT_EXCHANGE);
    assert!(
        !first.exists(),
        "the earlier batch write must be rolled back"
    );
    assert_eq!(fs::read(occupied).unwrap(), b"existing bytes");
}

#[test]
fn publish_batch_writes_every_staged_payload() {
    let temp = tempfile::tempdir().unwrap();
    let first = temp.path().join("first.fixture");
    let second = temp.path().join("second.fixture");
    let staged = vec![
        (
            stage_write(temp.path(), b"first payload").unwrap(),
            first.clone(),
        ),
        (
            stage_write(temp.path(), b"second payload").unwrap(),
            second.clone(),
        ),
    ];

    publish_batch(staged).unwrap();

    assert_eq!(fs::read(first).unwrap(), b"first payload");
    assert_eq!(fs::read(second).unwrap(), b"second payload");
}

#[test]
fn revision_conflicts_leave_existing_target_unchanged() {
    let temp = tempfile::tempdir().unwrap();
    let target = temp.path().join("target.fixture");
    fs::write(&target, b"original target").unwrap();

    let conflict = atomic_write(&target, b"new target", Some("stale-version")).unwrap_err();
    assert_eq!(conflict.code, code::CONFLICT);
    assert_eq!(fs::read(&target).unwrap(), b"original target");
    assert_only_fixture_files_remain(temp.path(), &["target.fixture"]);
}

#[test]
fn unconditional_replacement_accepts_oversized_old_cache_but_keeps_limits_and_types() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("cache.fixture");
    fs::write(&path, b"oversized old cache").unwrap();
    assert_eq!(
        atomic_write_bounded(&path, b"new", Some("missing"), 3)
            .unwrap_err()
            .code,
        code::FILE_TYPE
    );
    atomic_write_bounded(&path, b"new", None, 3).unwrap();
    assert_eq!(fs::read(&path).unwrap(), b"new");
    assert_eq!(
        atomic_write_bounded(&path, b"large", None, 3)
            .unwrap_err()
            .code,
        code::FILE_SIZE
    );
    assert_eq!(fs::read(&path).unwrap(), b"new");
    assert_eq!(
        atomic_write_bounded(temp.path(), b"new", None, 3)
            .unwrap_err()
            .code,
        code::FILE_TYPE
    );
    #[cfg(unix)]
    {
        let link = temp.path().join("link.fixture");
        std::os::unix::fs::symlink(&path, &link).unwrap();
        assert_eq!(
            atomic_write_bounded(&link, b"bad", None, 3)
                .unwrap_err()
                .code,
            code::SYMLINK
        );
        assert_eq!(fs::read(&path).unwrap(), b"new");
        assert_eq!(read_user_optional(&link).unwrap().unwrap(), b"new");
        atomic_write_user(&link, b"updated via symlink", Some(&digest(b"new"))).unwrap();
        assert!(fs::symlink_metadata(&link)
            .unwrap()
            .file_type()
            .is_symlink());
        assert_eq!(fs::read(&path).unwrap(), b"updated via symlink");
    }
}

#[test]
fn preserve_corrupt_keeps_original_and_deduplicates_by_digest() {
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("settings.fixture");
    let bytes = b"synthetic invalid settings";
    fs::write(&source, bytes).unwrap();
    let backup = temp
        .path()
        .join(format!("settings.fixture.corrupt-{}", digest(bytes)));

    preserve_corrupt(&source, bytes).unwrap();
    preserve_corrupt(&source, bytes).unwrap();

    assert_eq!(fs::read(&source).unwrap(), bytes);
    assert_eq!(fs::read(&backup).unwrap(), bytes);
    assert_eq!(
        fs::read_dir(temp.path())
            .unwrap()
            .filter_map(|entry| entry.ok())
            .filter(|entry| entry
                .file_name()
                .to_string_lossy()
                .starts_with("settings.fixture.corrupt-"))
            .count(),
        1
    );
}

#[test]
fn preserve_corrupt_keeps_existing_backup_without_replacing_original() {
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("settings.fixture");
    let bytes = b"synthetic invalid settings";
    fs::write(&source, bytes).unwrap();
    let backup = temp
        .path()
        .join(format!("settings.fixture.corrupt-{}", digest(bytes)));
    fs::write(&backup, b"different fixture bytes").unwrap();

    preserve_corrupt(&source, bytes).unwrap();
    assert_eq!(fs::read(&source).unwrap(), bytes);
    assert_eq!(fs::read(backup).unwrap(), b"different fixture bytes");
}

#[cfg(unix)]
#[test]
fn preserve_corrupt_does_not_follow_backup_symlink() {
    use std::os::unix::fs::symlink;

    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("settings.fixture");
    let bytes = b"synthetic invalid settings";
    let target = temp.path().join("symlink-target.fixture");
    let backup = temp
        .path()
        .join(format!("settings.fixture.corrupt-{}", digest(bytes)));
    fs::write(&source, bytes).unwrap();
    fs::write(&target, b"symlink target fixture").unwrap();
    symlink(&target, &backup).unwrap();

    let error = preserve_corrupt(&source, bytes).unwrap_err();

    assert_eq!(error.code, code::SYMLINK);
    assert!(fs::symlink_metadata(&backup)
        .unwrap()
        .file_type()
        .is_symlink());
    assert_eq!(fs::read(&target).unwrap(), b"symlink target fixture");
    assert_eq!(fs::read(&source).unwrap(), bytes);
}

#[test]
fn streamed_atomic_write_keeps_previous_bytes_on_staging_failure_and_private_permissions() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("journal.fixture");
    fs::write(&path, b"previous").unwrap();
    assert!(atomic_write_stream(&path, |writer| {
        writer.write_all(b"partial")?;
        Err(std::io::Error::other("fixture serialization failed"))
    })
    .is_err());
    assert_eq!(fs::read(&path).unwrap(), b"previous");
    assert_only_fixture_files_remain(temp.path(), &["journal.fixture"]);
    atomic_write_stream(&path, |writer| writer.write_all(b"replacement")).unwrap();
    assert_eq!(fs::read(&path).unwrap(), b"replacement");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
        let link = temp.path().join("link.fixture");
        std::os::unix::fs::symlink(&path, &link).unwrap();
        assert_eq!(
            atomic_write_stream(&link, |writer| writer.write_all(b"bad"))
                .unwrap_err()
                .code,
            code::SYMLINK
        );
        assert_eq!(fs::read(&path).unwrap(), b"replacement");
    }
}

fn assert_only_fixture_files_remain(directory: &Path, expected: &[&str]) {
    let mut names: Vec<String> = fs::read_dir(directory)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();

    let mut expected: Vec<String> = expected.iter().map(|name| (*name).to_owned()).collect();
    expected.sort();
    assert_eq!(names, expected, "unexpected temporary files remain");
}

#[cfg(unix)]
#[test]
fn root_managed_user_path_rejects_ancestor_symlinks_to_root_owned_directories() {
    use std::os::unix::fs::{symlink, PermissionsExt};

    let temp = tempfile::tempdir().unwrap();
    let alice = temp.path().join("alice");
    fs::create_dir_all(&alice).unwrap();
    // Point inside a real root-owned directory (`/usr/lib` or `/etc`) so a
    // bottom-up lstat on the existing subdirectory would see uid == 0 and
    // is_symlink() == false if intermediate components were not walked top-down.
    let root_dir = if Path::new("/usr/lib").is_dir() {
        Path::new("/usr")
    } else {
        Path::new("/")
    };
    let sub = if root_dir == Path::new("/usr") {
        "lib"
    } else {
        "tmp"
    };
    let link = alice.join(".codex");
    symlink(root_dir, &link).unwrap();
    let escaped = link.join(sub).join("config.toml");

    // Inject non-root UID 1000 for `alice` (and chown on real euid == 0) so the
    // boundary holds whether `cargo test` runs unprivileged or as root.
    with_simulated_euid(0, &[(&alice, 1000, 1000)], || {
        let err = resolve_user_path_for_euid(&escaped, 0).unwrap_err();
        assert_eq!(err.code, code::SYMLINK);
        assert_eq!(
            read_user_optional(&escaped).unwrap_err().code,
            code::SYMLINK
        );
        assert_eq!(
            atomic_write_user(&escaped, b"blocked", None)
                .unwrap_err()
                .code,
            code::SYMLINK
        );

        // Direct regular directory beneath the user tree resolves cleanly under euid == 0,
        // creates missing subdirectories via mkdirat + fchownat, and writes/reads via parent fd.
        let clean = alice.join(".claude").join("nested").join("settings.json");
        assert_eq!(resolve_user_path_for_euid(&clean, 0).unwrap(), clean);
        assert!(read_user_optional(&clean).unwrap().is_none());

        atomic_write_user(&clean, b"{\"ok\":true}", None).unwrap();
        assert_eq!(
            read_user_optional(&clean).unwrap().as_deref(),
            Some(&b"{\"ok\":true}"[..])
        );
        assert_eq!(
            fs::metadata(&clean).unwrap().permissions().mode() & 0o777,
            0o600
        );
        assert_eq!(
            fs::metadata(alice.join(".claude"))
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o700
        );
        assert_eq!(
            atomic_write_user(&clean, b"stale", Some("wrong-rev"))
                .unwrap_err()
                .code,
            code::CONFLICT
        );
        atomic_write_user(&clean, b"{\"ok\":false}", Some(&digest(b"{\"ok\":true}"))).unwrap();
        assert_eq!(
            read_user_optional(&clean).unwrap().as_deref(),
            Some(&b"{\"ok\":false}"[..])
        );

        // Leaf symlink inside the managed non-root tree is rejected.
        let leaf_link = alice.join(".claude").join("linked.json");
        symlink(&clean, &leaf_link).unwrap();
        assert_eq!(
            read_user_optional(&leaf_link).unwrap_err().code,
            code::SYMLINK
        );
        assert_eq!(
            atomic_write_user(&leaf_link, b"nope", None)
                .unwrap_err()
                .code,
            code::SYMLINK
        );

        // A file inside the managed non-root tree whose owner does not match `alice` (uid 0 vs 1000)
        // is rejected on both read and write.
        let foreign = alice.join("foreign.json");
        fs::write(&foreign, b"foreign").unwrap();
        assert_eq!(
            read_user_optional(&foreign).unwrap_err().code,
            code::PERMISSIONS
        );
        assert_eq!(
            atomic_write_user(&foreign, b"overwrite", None)
                .unwrap_err()
                .code,
            code::PERMISSIONS
        );
        assert_eq!(
            remove_user_file(&foreign).unwrap_err().code,
            code::PERMISSIONS
        );
        assert_eq!(
            remove_user_file(&leaf_link).unwrap_err().code,
            code::SYMLINK
        );
        // A non-directory hardlink placed at an intermediate component in a managed user tree
        // is rejected without chowning the target inode.
        let root_victim = temp.path().join("root-victim.txt");
        fs::write(&root_victim, b"secret").unwrap();
        let hardlinked_dir = alice.join("hardlinked-dir");
        fs::hard_link(&root_victim, &hardlinked_dir).unwrap();
        assert!(
            atomic_write_user(&hardlinked_dir.join("settings.json"), b"nope", None).is_err(),
            "non-directory hardlink at intermediate component must be rejected"
        );
        assert_eq!(
            read_user_optional(&alice.join("still-foreign-check.txt"))
                .unwrap()
                .as_deref(),
            None
        );

        remove_user_file(&leaf_link).unwrap_err();
        std::fs::remove_file(&leaf_link).unwrap();
        remove_user_file(&clean).unwrap();
        assert!(!clean.exists());
    });
}

#[cfg(unix)]
#[test]
fn root_managed_user_path_that_cannot_be_walked_is_not_called_a_symlink() {
    with_simulated_euid(0, &[], || {
        // Not absolute, and one no file name can hold.
        for path in ["relative/config.toml", "/tmp/fixture\0/config.toml"] {
            let path = Path::new(path);
            assert_eq!(read_user_optional(path).unwrap_err().code, code::IO);
            assert_eq!(
                atomic_write_user(path, b"blocked", None).unwrap_err().code,
                code::IO
            );
        }
        // What does step out of the tree is still refused as before.
        assert_eq!(
            read_user_optional(Path::new("/tmp/../etc/fixture"))
                .unwrap_err()
                .code,
            code::SYMLINK
        );
    });
}

#[cfg(unix)]
#[test]
fn remove_user_file_nofollow_rejects_symlinks_on_both_desktop_and_root_managed_paths() {
    use std::os::unix::fs::symlink;

    let temp = tempfile::tempdir().unwrap();
    let real_target = temp.path().join("real-target.json");
    fs::write(&real_target, b"keep-me").unwrap();

    // Desktop (non-root) path: rejects symlink without resolving or deleting target.
    let desktop_link = temp.path().join("desktop-cred-link.json");
    symlink(&real_target, &desktop_link).unwrap();
    let err = remove_user_file_nofollow(&desktop_link).unwrap_err();
    assert_eq!(err.code, code::SYMLINK);
    assert!(real_target.exists());
    assert!(fs::symlink_metadata(&desktop_link).is_ok());

    let desktop_regular = temp.path().join("desktop-cred.json");
    fs::write(&desktop_regular, b"removable").unwrap();
    remove_user_file_nofollow(&desktop_regular).unwrap();
    assert!(!desktop_regular.exists());
    // Missing path is a no-op.
    remove_user_file_nofollow(&desktop_regular).unwrap();

    // Root-managed path: rejects leaf symlink, rejects owner mismatch, removes owned regular file.
    let alice = temp.path().join("alice");
    let cli_dir = alice.join(".gemini").join("antigravity-cli");
    fs::create_dir_all(&cli_dir).unwrap();
    let owned_cred = cli_dir.join("antigravity-oauth-token");
    fs::write(&owned_cred, b"owned").unwrap();
    let foreign_cred = cli_dir.join("foreign-oauth-token");
    fs::write(&foreign_cred, b"foreign").unwrap();
    let root_link = cli_dir.join("link-oauth-token");
    symlink(&real_target, &root_link).unwrap();

    with_simulated_euid(
        0,
        &[
            (&alice, 1000, 1000),
            (&alice.join(".gemini"), 1000, 1000),
            (&cli_dir, 1000, 1000),
            (&owned_cred, 1000, 1000),
            (&foreign_cred, 2000, 2000),
        ],
        || {
            assert_eq!(
                remove_user_file_nofollow(&root_link).unwrap_err().code,
                code::SYMLINK
            );
            assert!(real_target.exists());
            assert_eq!(
                remove_user_file_nofollow(&foreign_cred).unwrap_err().code,
                code::PERMISSIONS
            );
            assert!(foreign_cred.exists());
            remove_user_file_nofollow(&owned_cred).unwrap();
            assert!(!owned_cred.exists());
        },
    );
}

#[cfg(windows)]
#[test]
fn atomic_write_fails_when_target_is_open_without_windows_sharing() {
    use std::os::windows::fs::OpenOptionsExt;

    let temp = tempfile::tempdir().unwrap();
    let target = temp.path().join("target.fixture");
    fs::write(&target, b"locked fixture bytes").unwrap();
    let locked = fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(&target)
        .unwrap();

    let error = atomic_write(&target, b"replacement fixture bytes", None).unwrap_err();
    drop(locked);

    assert_eq!(error.code, code::IO);
    assert_eq!(fs::read(&target).unwrap(), b"locked fixture bytes");
    assert_only_fixture_files_remain(temp.path(), &["target.fixture"]);
}
