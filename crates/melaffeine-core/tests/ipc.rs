//! Behavioral coverage for the public ipc contract.

#![cfg(test)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use melaffeine_core::ipc::{
    IpcCommand, IpcResponse, SessionStatus, SocketPathTooLong, socket_path_in,
};

#[test]
fn test_ipc_command_serialize_and_parse() {
    let round_trips = [
        (
            IpcCommand::Start {
                duration: Some(Duration::from_hours(1)),
                keep_display_awake: false,
            },
            "START 3600s\n",
        ),
        (
            IpcCommand::Start {
                duration: Some(Duration::from_hours(2)),
                keep_display_awake: true,
            },
            "START 7200s display\n",
        ),
        (
            IpcCommand::Start {
                duration: None,
                keep_display_awake: false,
            },
            "START indefinite\n",
        ),
        (
            IpcCommand::Start {
                duration: None,
                keep_display_awake: true,
            },
            "START indefinite display\n",
        ),
        (IpcCommand::Stop, "STOP\n"),
        (IpcCommand::Toggle, "TOGGLE\n"),
        (IpcCommand::Status, "STATUS\n"),
        (IpcCommand::Quit, "QUIT\n"),
    ];

    for (command, wire) in round_trips {
        check_command_round_trip(command, wire);
    }

    // Case-insensitive and shorthand parse-only forms
    for (line, expected) in [
        ("stop\n", IpcCommand::Stop),
        ("status\n", IpcCommand::Status),
        (
            "START\n",
            IpcCommand::Start {
                duration: None,
                keep_display_awake: false,
            },
        ),
        (
            "START display\n",
            IpcCommand::Start {
                duration: None,
                keep_display_awake: true,
            },
        ),
    ] {
        assert_eq!(
            IpcCommand::parse(line),
            Some(expected),
            "shorthand or lowercase command {line:?} must parse"
        );
    }

    for line in [
        "",
        "   \n",
        "START invalid\n",
        "STOP 1h\n",
        "TOGGLE typo\n",
        "STATUS typo\n",
        "QUIT typo\n",
        "START 1h indefinite\n",
        "START indefinite 1h\n",
        "START 1h 2h\n",
        "START display display\n",
        "START display 2h\n",
        "START display indefinite\n",
        "START 1h display extra\n",
    ] {
        assert_eq!(IpcCommand::parse(line), None, "expected {line:?} rejected");
    }
}

#[test]
fn test_ipc_response_serialize_parse_display() {
    let cases = [
        (
            IpcResponse::Ok(String::from("Session started")),
            "OK Session started\n",
            "Session started",
        ),
        (
            IpcResponse::Err(String::from("Something broke")),
            "ERR Something broke\n",
            "Error: Something broke",
        ),
        // Empty messages round-trip via bare "OK"/"ERR" tokens
        (IpcResponse::Ok(String::new()), "OK \n", ""),
        (IpcResponse::Err(String::new()), "ERR \n", "Error: "),
        (
            IpcResponse::Status(Some(SessionStatus {
                keep_display_awake: true,
                remaining_compact: Some(String::from("1h 30m")),
            })),
            "STATUS active display 1h 30m\n",
            "Melaffeine: ACTIVE [1h 30m] (display awake)",
        ),
        (
            IpcResponse::Status(Some(SessionStatus {
                keep_display_awake: false,
                remaining_compact: Some(String::from("45m")),
            })),
            "STATUS active nodisplay 45m\n",
            "Melaffeine: ACTIVE [45m]",
        ),
        (
            IpcResponse::Status(Some(SessionStatus {
                keep_display_awake: true,
                remaining_compact: None,
            })),
            "STATUS active display\n",
            "Melaffeine: ACTIVE [active] (display awake)",
        ),
        (
            IpcResponse::Status(Some(SessionStatus {
                keep_display_awake: false,
                remaining_compact: None,
            })),
            "STATUS active nodisplay\n",
            "Melaffeine: ACTIVE [active]",
        ),
        (
            IpcResponse::Status(None),
            "STATUS inactive\n",
            "Melaffeine: INACTIVE",
        ),
    ];

    for (response, wire, display) in cases {
        assert_eq!(
            response.serialize(),
            wire,
            "bad wire format for {response:?}"
        );
        assert_eq!(format!("{response}"), display, "bad display for {wire:?}");
        assert_eq!(
            IpcResponse::parse(wire),
            Some(response),
            "wire line {wire:?} did not round-trip"
        );
    }

    for line in [
        "",
        "UNKNOWN response",
        // Token boundaries: bare prefixes without separator are rejected
        "OKAY",
        "ERROR",
        // Malformed status lines
        "STATUS",
        "STATUS active",
        "STATUS active maybe",
        "STATUS active maybe 1h 30m",
        "STATUS inactive display",
        "STATUS inactive nodisplay",
        "STATUS inactive 1h 30m",
        "STATUS unknown",
    ] {
        assert_eq!(IpcResponse::parse(line), None, "expected {line:?} rejected");
    }
}

#[track_caller]
fn check_command_round_trip(command: IpcCommand, wire: &str) {
    assert_eq!(command.serialize(), wire, "bad wire format for {command:?}");
    assert_eq!(
        IpcCommand::parse(wire),
        Some(command),
        "wire line {wire:?} did not round-trip"
    );
}

static NEXT_DIR_ID: AtomicU64 = AtomicU64::new(0);

struct TestDir(PathBuf);

impl TestDir {
    fn new() -> Self {
        let id = NEXT_DIR_ID.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!("mf-core-{}-{id}", std::process::id()));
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
fn socket_path_rejects_macos_length_limit() {
    let temp = TestDir::new();
    let prefix = temp.0.as_os_str().as_encoded_bytes().len();
    let suffix = Path::new("melaffeine.sock")
        .as_os_str()
        .as_encoded_bytes()
        .len();
    let dir = temp.0.join(
        "x".repeat(
            103_usize
                .saturating_sub(prefix)
                .saturating_sub(suffix)
                .saturating_sub(2),
        ),
    );
    let accepted = socket_path_in(&dir).expect("103-byte path must fit");
    assert_eq!(
        accepted.as_os_str().as_encoded_bytes().len(),
        103,
        "test exercises the exact accepted boundary"
    );
    let too_long = dir.with_file_name(format!(
        "{}x",
        dir.file_name().expect("test component").to_string_lossy()
    ));
    assert!(
        matches!(socket_path_in(&too_long), Err(SocketPathTooLong { path }) if path == too_long.join("melaffeine.sock")),
        "104-byte socket path must be rejected with its path"
    );
}
