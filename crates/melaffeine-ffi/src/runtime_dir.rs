//! Per-user runtime directory, instance lock, and socket path resolution on disk.

use std::fs;
use std::io;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

use melaffeine_core::ipc::{SocketPathTooLong, lock_path_in, runtime_dir_in, socket_path_in};

/// Failure to locate or secure the per-user IPC runtime directory.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum RuntimeDirError {
    /// Neither the environment nor the OS account database supplies a home directory.
    #[error("could not determine home directory")]
    NoHome,
    /// The socket path cannot fit macOS's 104-byte `sockaddr_un` field, including NUL.
    #[error(transparent)]
    PathTooLong(#[from] SocketPathTooLong),
    /// A filesystem operation failed while preparing or inspecting the directory.
    #[error("failed to {operation} {path}: {source}", path = .path.display())]
    Filesystem {
        /// Operation that failed.
        operation: &'static str,
        /// Affected filesystem path.
        path: PathBuf,
        /// Original filesystem failure.
        #[source]
        source: io::Error,
    },
    /// The final component is not a real directory owned exclusively by this user.
    #[error("runtime directory is not a private user-owned directory: {path}", path = .path.display())]
    NotPrivate {
        /// Rejected runtime directory.
        path: PathBuf,
    },
}

/// Returns the OS effective user ID used to validate runtime filesystem ownership.
#[must_use]
pub fn effective_uid() -> u32 {
    rustix::process::geteuid().as_raw()
}

/// Locates the per-user runtime directory without creating or modifying it.
///
/// # Errors
/// Returns [`RuntimeDirError::NoHome`] when no home directory can be determined.
pub fn runtime_dir() -> Result<PathBuf, RuntimeDirError> {
    std::env::home_dir()
        .map(|home| runtime_dir_in(&home))
        .ok_or(RuntimeDirError::NoHome)
}

/// Computes the default Unix socket path without touching the filesystem.
///
/// # Errors
/// Returns an error if home lookup fails or the path exceeds the macOS socket limit.
pub fn socket_path() -> Result<PathBuf, RuntimeDirError> {
    Ok(socket_path_in(&runtime_dir()?)?)
}

/// Computes the default single-instance lock path without filesystem access.
///
/// # Errors
/// Returns [`RuntimeDirError::NoHome`] when home lookup fails.
pub fn lock_path() -> Result<PathBuf, RuntimeDirError> {
    Ok(lock_path_in(&runtime_dir()?))
}

/// Failure to open a safe, user-owned single-instance lock file.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum LockError {
    /// Opening or inspecting the lock failed.
    #[error("couldn't {operation} instance lock {path}: {source}", path = .path.display())]
    Io {
        /// Failed filesystem operation.
        operation: &'static str,
        /// Rejected lock path.
        path: PathBuf,
        /// Underlying filesystem error.
        #[source]
        source: io::Error,
    },
    /// The opened descriptor is not a regular file owned by this user.
    #[error("instance lock is not a user-owned regular file: {path}", path = .path.display())]
    Invalid {
        /// Rejected lock path.
        path: PathBuf,
    },
}

/// Opens a private instance lock without following a planted symlink.
///
/// # Errors
/// Returns a path-bearing error if opening fails or descriptor ownership/type is unsafe.
pub fn open_instance_lock(path: &Path) -> Result<fs::File, LockError> {
    let file = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .custom_flags(rustix::fs::OFlags::NOFOLLOW.bits().cast_signed())
        .open(path)
        .map_err(|source| LockError::Io {
            operation: "open",
            path: path.to_path_buf(),
            source,
        })?;
    let metadata = file.metadata().map_err(|source| LockError::Io {
        operation: "inspect",
        path: path.to_path_buf(),
        source,
    })?;
    let kind = if metadata.is_file() {
        EntryKind::RegularFile
    } else {
        EntryKind::Other
    };
    if !valid_lock(kind, metadata.uid(), effective_uid()) {
        return Err(LockError::Invalid {
            path: path.to_path_buf(),
        });
    }
    Ok(file)
}

/// Filesystem object kind observed on an opened lock descriptor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum EntryKind {
    RegularFile,
    Other,
}

const fn valid_lock(kind: EntryKind, uid: u32, euid: u32) -> bool {
    matches!(kind, EntryKind::RegularFile) && uid == euid
}

const fn needs_tightening(mode: u32) -> bool {
    mode & 0o077 != 0
}

fn directory_creation_result(result: io::Result<()>) -> io::Result<()> {
    match result {
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => Ok(()),
        result => result,
    }
}

fn runtime_fs_error(operation: &'static str, path: &Path, source: io::Error) -> RuntimeDirError {
    RuntimeDirError::Filesystem {
        operation,
        path: path.to_path_buf(),
        source,
    }
}

fn private_dir_metadata(dir: &Path) -> Result<fs::Metadata, RuntimeDirError> {
    let metadata =
        fs::symlink_metadata(dir).map_err(|source| runtime_fs_error("inspect", dir, source))?;
    if !metadata.file_type().is_dir() || metadata.uid() != effective_uid() {
        return Err(RuntimeDirError::NotPrivate {
            path: dir.to_path_buf(),
        });
    }
    Ok(metadata)
}

/// Creates or verifies a real, effective-user-owned directory with private permissions.
///
/// Existing directories owned by this user are tightened to 0700 if needed.
/// Symlinks, other filesystem objects, and foreign owners are rejected.
///
/// # Errors
/// Returns a path-bearing error on filesystem failure or an unsafe final component.
pub fn ensure_private_dir(dir: &Path) -> Result<(), RuntimeDirError> {
    if let Some(parent) = dir.parent() {
        fs::create_dir_all(parent)
            .map_err(|source| runtime_fs_error("create parent directory", parent, source))?;
    }
    directory_creation_result(fs::DirBuilder::new().mode(0o700).create(dir))
        .map_err(|source| runtime_fs_error("create directory", dir, source))?;
    let metadata = private_dir_metadata(dir)?;
    if needs_tightening(metadata.mode()) {
        fs::set_permissions(dir, fs::Permissions::from_mode(0o700))
            .map_err(|source| runtime_fs_error("set private permissions on", dir, source))?;
        if private_dir_metadata(dir)?.mode() & 0o077 != 0 {
            return Err(RuntimeDirError::NotPrivate {
                path: dir.to_path_buf(),
            });
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_lock_path_uses_runtime_directory() {
        assert_eq!(
            lock_path().expect("resolve lock path"),
            runtime_dir()
                .expect("resolve runtime directory")
                .join("melaffeine.lock"),
            "default lock must use the exact per-user runtime path"
        );
    }

    #[test]
    fn lock_validation_requires_both_regular_file_and_current_owner() {
        for (kind, uid, expected) in [
            (EntryKind::RegularFile, 501, true),
            (EntryKind::RegularFile, 502, false),
            (EntryKind::Other, 501, false),
            (EntryKind::Other, 502, false),
        ] {
            assert_eq!(
                valid_lock(kind, uid, 501),
                expected,
                "only a regular file owned by the effective user is a valid lock"
            );
        }
    }

    #[test]
    fn private_directory_permissions_only_need_tightening_when_shared() {
        for mode in [0o700, 0o400, 0o040_700] {
            assert!(
                !needs_tightening(mode),
                "owner-only permissions must not trigger chmod: {mode:o}"
            );
        }
        for mode in [0o701, 0o710, 0o740, 0o770, 0o777] {
            assert!(
                needs_tightening(mode),
                "shared permission bits must trigger chmod: {mode:o}"
            );
        }
    }

    #[test]
    fn directory_creation_only_tolerates_existing_path_errors() {
        directory_creation_result(Ok(())).expect("successful creation is accepted");
        directory_creation_result(Err(io::Error::from(io::ErrorKind::AlreadyExists)))
            .expect("existing path proceeds to ownership and type validation");
        for kind in [
            io::ErrorKind::NotADirectory,
            io::ErrorKind::PermissionDenied,
            io::ErrorKind::NotFound,
        ] {
            assert_eq!(
                directory_creation_result(Err(io::Error::from(kind)))
                    .expect_err("creation failures must propagate")
                    .kind(),
                kind,
                "only AlreadyExists can proceed to validation"
            );
        }
    }
}
