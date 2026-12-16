//! Sans-I/O Melaffeine domain: durations, IPC protocol, power sessions, and presentation.

#![forbid(unsafe_code)]

/// Duration units, bounded parsing, and compact countdown formatting.
pub mod duration;
/// IPC commands, responses, framing limits, and runtime path layout.
pub mod ipc;
/// Power assertion session ownership, independent of the platform provider.
pub mod power;
/// Popover presentation state derived from the session model.
pub mod presentation;

pub use duration::{
    DurationError, DurationUnit, format_compact_duration, parse_duration, parse_duration_spec,
};
pub use ipc::{IpcCommand, IpcResponse, SessionStatus};
