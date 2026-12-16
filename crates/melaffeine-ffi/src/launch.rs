//! Single-instance bootstrap and `AppKit` run loop entry for the menu-bar app.

use std::fs::TryLockError;
use std::process::ExitCode;

use crate::app_delegate::AppDelegate;
use crate::runtime_dir::{ensure_private_dir, lock_path, open_instance_lock, runtime_dir};
use objc2::MainThreadMarker;
use objc2::runtime::ProtocolObject;
use objc2_app_kit::{NSApplication, NSApplicationActivationPolicy};

/// Acquires the single-instance lock, then runs the menu-bar application until it terminates.
///
/// Returns success when the app ran to completion or another instance already owns the
/// lock, and failure when it must refuse to start.
pub fn run() -> ExitCode {
    let Some(mtm) = MainThreadMarker::new() else {
        tracing::error!("must run on main thread");
        return ExitCode::FAILURE;
    };

    // Single instance: acquire an exclusive advisory file lock. An IPC ping
    // can false-negative if the existing instance is busy (e.g. main thread
    // blocked on an administrator password dialog), spawning duplicate instances.
    // The kernel releases the lock automatically on process exit or crash.
    let runtime_dir = match runtime_dir() {
        Ok(path) => path,
        Err(error) => {
            tracing::error!(%error, "failed to locate runtime directory");
            return ExitCode::FAILURE;
        }
    };
    if let Err(error) = ensure_private_dir(&runtime_dir) {
        tracing::error!(%error, path = %runtime_dir.display(), "failed to secure runtime directory");
        return ExitCode::FAILURE;
    }
    let lock_path = match lock_path() {
        Ok(path) => path,
        Err(error) => {
            tracing::error!(%error, path = %runtime_dir.display(), "failed to locate lock file");
            return ExitCode::FAILURE;
        }
    };
    let _lock_file = match open_instance_lock(&lock_path) {
        Ok(file) => match file.try_lock() {
            Ok(()) => file,
            Err(TryLockError::WouldBlock) => {
                tracing::info!("Melaffeine is already running.");
                return ExitCode::SUCCESS;
            }
            Err(err) => {
                // Refuse to create UI or change system state without instance ownership.
                tracing::error!(error = %err, path = %lock_path.display(), "failed to acquire lock");
                return ExitCode::FAILURE;
            }
        },
        Err(err) => {
            // Refuse to create UI or change system state without instance ownership.
            tracing::error!(error = %err, path = %lock_path.display(), "failed to open lock file");
            return ExitCode::FAILURE;
        }
    };

    let app = NSApplication::sharedApplication(mtm);
    if !app.setActivationPolicy(NSApplicationActivationPolicy::Accessory) {
        tracing::warn!("failed to set accessory activation policy");
    }
    let delegate = AppDelegate::new(mtm);
    app.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
    app.run();
    ExitCode::SUCCESS
}
