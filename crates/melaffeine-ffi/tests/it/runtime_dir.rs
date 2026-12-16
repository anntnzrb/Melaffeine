//! Behavioral coverage for the on-disk runtime directory, instance lock, and socket path.

use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use melaffeine_core::ipc::{lock_path_in, socket_path_in};
use melaffeine_ffi::runtime_dir::{RuntimeDirError, ensure_private_dir, socket_path};

static NEXT_DIR_ID: AtomicU64 = AtomicU64::new(0);

struct TestDir(PathBuf);

impl TestDir {
    fn new() -> Self {
        let id = NEXT_DIR_ID.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!("mf-ffi-{}-{id}", std::process::id()));
        fs::create_dir(&path).expect("create unique IPC test directory");
        Self(path)
    }
}

impl Drop for TestDir {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).expect("clean unique IPC test directory");
    }
}

#[test]
fn socket_path_uses_os_identity() {
    let dir = Path::new("/Users/test/Library/Application Support/Melaffeine");
    assert_eq!(
        socket_path_in(dir).expect("valid test socket path"),
        dir.join("melaffeine.sock"),
        "socket path must live in the supplied private runtime directory"
    );
    assert_eq!(
        lock_path_in(dir),
        dir.join("melaffeine.lock"),
        "lock shares the runtime directory"
    );
    if let Some(home) = std::env::home_dir() {
        let expected = home.join("Library/Application Support/Melaffeine/melaffeine.sock");
        if expected.as_os_str().len() >= 104 {
            assert!(
                matches!(socket_path(), Err(RuntimeDirError::PathTooLong(_))),
                "overlong home socket path must report the macOS length limit"
            );
        } else {
            assert_eq!(
                socket_path().expect("home socket path fits macOS limit"),
                expected,
                "real socket path must use exactly the OS identity's home"
            );
        }
    } else {
        assert!(
            matches!(socket_path(), Err(RuntimeDirError::NoHome)),
            "missing OS home must report NoHome"
        );
    }
}

#[test]
fn private_runtime_directory_is_created_with_mode_0700() {
    let temp = TestDir::new();
    let dir = temp.0.join("parents/runtime");
    ensure_private_dir(&dir).expect("create private runtime directory");
    assert_eq!(
        fs::symlink_metadata(&dir)
            .expect("inspect private directory")
            .permissions()
            .mode()
            & 0o777,
        0o700,
        "new directory must be private"
    );
}

#[test]
fn private_runtime_directory_tightens_owned_mode_0755() {
    let temp = TestDir::new();
    let dir = temp.0.join("runtime");
    fs::create_dir(&dir).expect("create permissive test directory");
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o755))
        .expect("set permissive directory mode");
    ensure_private_dir(&dir).expect("tighten owned runtime directory");
    assert_eq!(
        fs::metadata(&dir)
            .expect("inspect tightened directory")
            .permissions()
            .mode()
            & 0o777,
        0o700,
        "owned directory permissions must be tightened"
    );
}

#[test]
fn private_runtime_directory_rejects_symlink() {
    let temp = TestDir::new();
    let target = temp.0.join("target");
    fs::create_dir(&target).expect("create symlink target");
    fs::set_permissions(&target, fs::Permissions::from_mode(0o755))
        .expect("set target permissions");
    let dir = temp.0.join("runtime");
    symlink(&target, &dir).expect("create runtime symlink");
    assert!(
        matches!(ensure_private_dir(&dir), Err(RuntimeDirError::NotPrivate { path }) if path == dir),
        "symlink runtime directory must be rejected"
    );
    assert_eq!(
        fs::metadata(target)
            .expect("inspect unchanged target")
            .permissions()
            .mode()
            & 0o777,
        0o755,
        "rejection must not chmod the symlink target"
    );
}

#[test]
fn private_runtime_directory_rejects_regular_file() {
    let temp = TestDir::new();
    let dir = temp.0.join("runtime");
    fs::write(&dir, b"keep").expect("create non-directory runtime object");
    assert!(
        matches!(ensure_private_dir(&dir), Err(RuntimeDirError::NotPrivate { path }) if path == dir),
        "regular runtime file must be rejected"
    );
    assert_eq!(
        fs::read(dir).expect("read unchanged file"),
        b"keep",
        "rejection must preserve existing file contents"
    );
}

#[test]
fn instance_lock_is_private_regular_file() {
    let temp = TestDir::new();
    let path = lock_path_in(&temp.0);
    let lock =
        melaffeine_ffi::runtime_dir::open_instance_lock(&path).expect("open new instance lock");
    let metadata = lock.metadata().expect("inspect opened lock");
    assert!(metadata.is_file(), "lock must be a regular file");
    assert_eq!(
        metadata.permissions().mode() & 0o777,
        0o600,
        "new lock must be private"
    );
    lock.try_lock().expect("fresh lock must be lockable");
}

#[test]
fn instance_lock_rejects_symlink_without_touching_target() {
    let temp = TestDir::new();
    let target = temp.0.join("target");
    fs::write(&target, b"keep").expect("create target");
    fs::set_permissions(&target, fs::Permissions::from_mode(0o640))
        .expect("set target permissions");
    let path = lock_path_in(&temp.0);
    symlink(&target, &path).expect("plant lock symlink");
    let error =
        melaffeine_ffi::runtime_dir::open_instance_lock(&path).expect_err("symlink lock must fail");
    assert!(
        error.to_string().contains(&path.display().to_string()),
        "error must name rejected lock"
    );
    assert_eq!(
        fs::read(&target).expect("read preserved target"),
        b"keep",
        "target contents must be preserved"
    );
    assert_eq!(
        fs::metadata(&target)
            .expect("inspect target")
            .permissions()
            .mode()
            & 0o777,
        0o640,
        "target permissions must be preserved"
    );
    assert!(
        fs::symlink_metadata(&path)
            .expect("inspect preserved link")
            .file_type()
            .is_symlink(),
        "lock link must remain"
    );
}

#[test]
fn instance_lock_rejects_directory() {
    let temp = TestDir::new();
    let path = lock_path_in(&temp.0);
    fs::create_dir(&path).expect("plant directory at lock path");
    let error = melaffeine_ffi::runtime_dir::open_instance_lock(&path)
        .expect_err("directory lock must fail");
    assert!(
        error.to_string().contains(&path.display().to_string()),
        "error must name rejected directory"
    );
    assert!(path.is_dir(), "directory must remain untouched");
}

#[test]
fn instance_lock_rejects_owned_fifo() {
    let temp = TestDir::new();
    let path = lock_path_in(&temp.0);
    let status = std::process::Command::new("/usr/bin/mkfifo")
        .arg(&path)
        .status()
        .expect("create owned FIFO at lock path");
    assert!(status.success(), "FIFO fixture creation must succeed");
    assert!(
        matches!(melaffeine_ffi::runtime_dir::open_instance_lock(&path), Err(melaffeine_ffi::runtime_dir::LockError::Invalid { path: rejected }) if rejected == path),
        "an owned non-regular descriptor must fail validation"
    );
}

#[test]
fn private_runtime_directory_rejects_parent_that_is_a_file() {
    let temp = TestDir::new();
    let parent = temp.0.join("file");
    fs::write(&parent, b"preserve me").expect("create non-directory parent");
    let dir = parent.join("runtime");
    assert!(
        matches!(
            ensure_private_dir(&dir),
            Err(RuntimeDirError::Filesystem { .. })
        ),
        "a non-directory parent must propagate a filesystem failure"
    );
    assert_eq!(
        fs::read(parent).expect("inspect preserved parent"),
        b"preserve me",
        "failed runtime preparation must not change the parent file"
    );
}
