//! Shared IPC command protocol, framing, and runtime path layout for Melaffeine.

use std::fmt;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::duration::{DurationError, MAX_FINITE_DURATION_SECONDS, parse_duration_spec};
use crate::power::AssertionKind;

/// Default socket filename prefix.
pub const SOCKET_NAME_PREFIX: &str = "melaffeine";

/// Maximum number of bytes allowed in one newline-terminated IPC frame.
pub const MAX_FRAME_BYTES: usize = 4_096;

/// Runtime directory below a user's home directory holding the socket and instance lock.
#[must_use]
pub fn runtime_dir_in(home: &Path) -> PathBuf {
    home.join("Library/Application Support/Melaffeine")
}

/// Largest encoded socket path macOS accepts: `sockaddr_un.sun_path` holds 104 bytes with NUL.
const MAX_SOCKET_PATH_BYTES: usize = 103;

/// The socket path cannot fit macOS's 104-byte `sockaddr_un` field, including NUL.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("ipc socket path is too long: {path}", path = .path.display())]
pub struct SocketPathTooLong {
    /// Rejected socket path.
    pub path: PathBuf,
}

/// Computes a socket path in the supplied runtime directory without filesystem access.
///
/// # Errors
/// Returns [`SocketPathTooLong`] if the encoded path needs 104 bytes or more.
pub fn socket_path_in(dir: &Path) -> Result<PathBuf, SocketPathTooLong> {
    let path = dir.join(format!("{SOCKET_NAME_PREFIX}.sock"));
    if path.as_os_str().as_encoded_bytes().len() > MAX_SOCKET_PATH_BYTES {
        return Err(SocketPathTooLong { path });
    }
    Ok(path)
}

/// Computes the stable single-instance lock path in the supplied runtime directory.
#[must_use]
pub fn lock_path_in(dir: &Path) -> PathBuf {
    dir.join(format!("{SOCKET_NAME_PREFIX}.lock"))
}

/// Writes one command frame to a connected stream and parses the single-line response.
///
/// The response read is bounded to [`MAX_FRAME_BYTES`] plus one byte, so a peer cannot
/// make the client buffer an unbounded line.
///
/// # Errors
///
/// Returns read and write errors from the stream, including timeouts the caller
/// configured. Returns [`io::ErrorKind::InvalidData`] for oversized, unterminated,
/// non-UTF-8, or unparseable response frames.
pub fn exchange<S: Read + Write>(stream: &mut S, command: &IpcCommand) -> io::Result<IpcResponse> {
    stream.write_all(command.serialize().as_bytes())?;

    let limit = u64::try_from(MAX_FRAME_BYTES.saturating_add(1)).unwrap_or(u64::MAX);
    let mut line = String::new();
    BufReader::new(stream.take(limit)).read_line(&mut line)?;
    if line.len() > MAX_FRAME_BYTES || !line.ends_with('\n') {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "invalid IPC response frame",
        ));
    }

    IpcResponse::parse(&line).map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))
}

/// Commands sent from the CLI client to the running application.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IpcCommand {
    /// Start a sleep prevention session.
    Start {
        /// Optional finite duration. If None, runs indefinitely.
        duration: Option<Duration>,
        /// Assertion to hold: system-only, or display as well.
        kind: AssertionKind,
    },
    /// Stop the active sleep prevention session.
    Stop,
    /// Toggle active sleep prevention state.
    Toggle,
    /// Query status of the running application.
    Status,
    /// Request application termination.
    Quit,
}

impl IpcCommand {
    /// Serializes command into a newline-terminated ASCII protocol string.
    #[must_use]
    pub fn serialize(&self) -> String {
        match self {
            Self::Start { duration, kind } => {
                let mut s = String::from("START");
                if let Some(dur) = duration {
                    let secs = dur.as_secs();
                    debug_assert!(
                        secs <= MAX_FINITE_DURATION_SECONDS,
                        "serialized session duration must not exceed 365 days"
                    );
                    s.push(' ');
                    s.push_str(&secs.to_string());
                    s.push('s');
                } else {
                    s.push_str(" indefinite");
                }
                match kind {
                    AssertionKind::PreventDisplaySleep => s.push_str(" display"),
                    AssertionKind::PreventSystemSleep => {}
                }
                s.push('\n');
                s
            }
            Self::Stop => String::from("STOP\n"),
            Self::Toggle => String::from("TOGGLE\n"),
            Self::Status => String::from("STATUS\n"),
            Self::Quit => String::from("QUIT\n"),
        }
    }

    /// Parses an incoming protocol line into an `IpcCommand`.
    ///
    /// # Errors
    ///
    /// Returns [`CommandParseError::Empty`] for a blank line,
    /// [`CommandParseError::Duration`] for an invalid `START` duration, and
    /// [`CommandParseError::Unrecognized`] for unknown actions or unexpected tokens.
    pub fn parse(line: &str) -> Result<Self, CommandParseError> {
        let mut parts = line.split_whitespace();
        let action = parts.next().ok_or(CommandParseError::Empty)?;

        match action.to_ascii_uppercase().as_str() {
            "STOP" if parts.next().is_none() => Ok(Self::Stop),
            "TOGGLE" if parts.next().is_none() => Ok(Self::Toggle),
            "STATUS" if parts.next().is_none() => Ok(Self::Status),
            "QUIT" if parts.next().is_none() => Ok(Self::Quit),
            "START" => {
                let (duration, next) = match parts.next() {
                    None => (None, None),
                    Some(tok) if tok.eq_ignore_ascii_case("display") => {
                        return parts
                            .next()
                            .is_none()
                            .then_some(Self::Start {
                                duration: None,
                                kind: AssertionKind::PreventDisplaySleep,
                            })
                            .ok_or(CommandParseError::Unrecognized);
                    }
                    Some(tok) if tok.eq_ignore_ascii_case("indefinite") => (None, parts.next()),
                    Some(tok) => (Some(parse_duration_spec(tok)?), parts.next()),
                };
                let kind = match next {
                    None => AssertionKind::PreventSystemSleep,
                    Some(tok) if tok.eq_ignore_ascii_case("display") && parts.next().is_none() => {
                        AssertionKind::PreventDisplaySleep
                    }
                    Some(_) => return Err(CommandParseError::Unrecognized),
                };
                Ok(Self::Start { duration, kind })
            }
            _ => Err(CommandParseError::Unrecognized),
        }
    }
}

/// Reason a protocol line is not a valid [`IpcCommand`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum CommandParseError {
    /// The line holds no tokens.
    #[error("empty command")]
    Empty,
    /// The `START` duration is invalid.
    #[error("invalid start duration")]
    Duration(#[from] DurationError),
    /// The action is unknown or followed by unexpected tokens.
    #[error("unrecognized command")]
    Unrecognized,
}

/// Reason a protocol line is not a valid [`IpcResponse`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum ResponseParseError {
    /// The line holds no tokens.
    #[error("empty response")]
    Empty,
    /// The `STATUS` payload is malformed.
    #[error("invalid status response")]
    InvalidStatus,
    /// The response type is unknown.
    #[error("unrecognized response")]
    Unrecognized,
}

/// Active session status details returned by `STATUS`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionStatus {
    /// Assertion the active session holds.
    pub kind: AssertionKind,
    /// Compact remaining duration text for finite sessions, or `None` for indefinite sessions.
    pub remaining_compact: Option<String>,
}

/// Structured response sent from the application back to the CLI.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IpcResponse {
    /// Generic success message.
    Ok(String),
    /// Detailed status snapshot (`None` when inactive).
    Status(Option<SessionStatus>),
    /// Error message.
    Err(String),
}

impl IpcResponse {
    /// Serializes response to newline-terminated protocol text.
    #[must_use]
    pub fn serialize(&self) -> String {
        match self {
            Self::Ok(msg) => format!("OK {msg}\n"),
            Self::Err(msg) => format!("ERR {msg}\n"),
            Self::Status(None) => String::from("STATUS inactive\n"),
            Self::Status(Some(SessionStatus {
                kind,
                remaining_compact,
            })) => {
                let display = match kind {
                    AssertionKind::PreventDisplaySleep => "display",
                    AssertionKind::PreventSystemSleep => "nodisplay",
                };
                remaining_compact.as_deref().map_or_else(
                    || format!("STATUS active {display}\n"),
                    |remaining| format!("STATUS active {display} {remaining}\n"),
                )
            }
        }
    }

    /// Parses an incoming protocol line into an `IpcResponse`.
    ///
    /// # Errors
    ///
    /// Returns [`ResponseParseError::Empty`] for a blank line,
    /// [`ResponseParseError::InvalidStatus`] for a malformed `STATUS` response, and
    /// [`ResponseParseError::Unrecognized`] for an unknown response type.
    pub fn parse(line: &str) -> Result<Self, ResponseParseError> {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            return Err(ResponseParseError::Empty);
        }
        if let Some(rest) = trimmed.strip_prefix("OK ") {
            return Ok(Self::Ok(rest.to_string()));
        }
        if let Some(rest) = trimmed.strip_prefix("ERR ") {
            return Ok(Self::Err(rest.to_string()));
        }
        match trimmed {
            "OK" => return Ok(Self::Ok(String::new())),
            "ERR" => return Ok(Self::Err(String::new())),
            "STATUS inactive" => return Ok(Self::Status(None)),
            _ => {}
        }

        if trimmed.split_whitespace().next() != Some("STATUS") {
            return Err(ResponseParseError::Unrecognized);
        }
        let active_rest = trimmed
            .strip_prefix("STATUS active ")
            .ok_or(ResponseParseError::InvalidStatus)?;
        let (display_tok, remaining_compact) = match active_rest.split_once(' ') {
            Some((display_tok, rem)) => {
                let rem = rem.trim();
                if rem.is_empty() {
                    return Err(ResponseParseError::InvalidStatus);
                }
                (display_tok, Some(rem.to_string()))
            }
            None => (active_rest, None),
        };
        let kind = match display_tok {
            "display" => AssertionKind::PreventDisplaySleep,
            "nodisplay" => AssertionKind::PreventSystemSleep,
            _ => return Err(ResponseParseError::InvalidStatus),
        };
        Ok(Self::Status(Some(SessionStatus {
            kind,
            remaining_compact,
        })))
    }
}

impl fmt::Display for IpcResponse {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Ok(msg) => write!(f, "{msg}"),
            Self::Err(msg) => write!(f, "Error: {msg}"),
            Self::Status(Some(SessionStatus {
                kind,
                remaining_compact,
            })) => {
                let rem = remaining_compact.as_deref().unwrap_or("active");
                let disp = match kind {
                    AssertionKind::PreventDisplaySleep => " (display awake)",
                    AssertionKind::PreventSystemSleep => "",
                };
                write!(f, "Melaffeine: ACTIVE [{rem}]{disp}")
            }
            Self::Status(None) => write!(f, "Melaffeine: INACTIVE"),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use super::*;

    /// In-memory stream that replays `reply` and records what the client wrote.
    struct FakeStream {
        reply: Cursor<Vec<u8>>,
        written: Vec<u8>,
    }

    impl FakeStream {
        fn new(reply: impl Into<Vec<u8>>) -> Self {
            Self {
                reply: Cursor::new(reply.into()),
                written: Vec::new(),
            }
        }
    }

    impl Read for FakeStream {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            self.reply.read(buf)
        }
    }

    impl Write for FakeStream {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            self.written.write(buf)
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    #[track_caller]
    fn invalid_reply(reply: impl Into<Vec<u8>>) {
        let error = exchange(&mut FakeStream::new(reply), &IpcCommand::Status)
            .expect_err("malformed reply must be rejected");
        assert_eq!(
            error.kind(),
            io::ErrorKind::InvalidData,
            "malformed replies are invalid data: {error}"
        );
    }

    #[test]
    fn runtime_paths_follow_the_home_layout() {
        let dir = runtime_dir_in(Path::new("/Users/test"));
        assert_eq!(
            dir,
            Path::new("/Users/test/Library/Application Support/Melaffeine"),
            "runtime directory lives in the user's Application Support"
        );
        assert_eq!(
            lock_path_in(&dir),
            dir.join("melaffeine.lock"),
            "instance lock shares the runtime directory"
        );
    }

    #[test]
    fn exchange_writes_one_frame_and_parses_the_reply() {
        let mut stream = FakeStream::new("OK done\n");
        assert_eq!(
            exchange(&mut stream, &IpcCommand::Status).expect("valid reply"),
            IpcResponse::Ok(String::from("done")),
            "a terminated reply parses"
        );
        assert_eq!(
            stream.written, b"STATUS\n",
            "the command is written as one newline-terminated frame"
        );
    }

    #[test]
    fn exchange_accepts_a_reply_of_exactly_the_frame_limit() {
        let body = "a".repeat(MAX_FRAME_BYTES.saturating_sub(4));
        let reply = format!("OK {body}\n");
        assert_eq!(reply.len(), MAX_FRAME_BYTES, "fixture sits on the limit");
        assert_eq!(
            exchange(&mut FakeStream::new(reply), &IpcCommand::Status).expect("limit-sized reply"),
            IpcResponse::Ok(body),
            "a reply of exactly MAX_FRAME_BYTES is accepted"
        );
    }

    #[test]
    fn exchange_keeps_the_response_parse_error_as_the_invalid_data_cause() {
        let error = exchange(&mut FakeStream::new("garbage\n"), &IpcCommand::Status)
            .expect_err("unrecognized reply must be rejected");
        assert_eq!(
            error.kind(),
            io::ErrorKind::InvalidData,
            "an unparseable reply remains invalid data"
        );
        let cause = error
            .get_ref()
            .and_then(|source| source.downcast_ref::<ResponseParseError>());
        assert_eq!(
            cause,
            Some(&ResponseParseError::Unrecognized),
            "invalid data must retain the typed response parse error as its cause"
        );
    }

    #[test]
    fn exchange_rejects_oversized_unterminated_and_unparseable_replies() {
        let oversized = format!("OK {}\n", "a".repeat(MAX_FRAME_BYTES.saturating_sub(3)));
        assert_eq!(
            oversized.len(),
            MAX_FRAME_BYTES.saturating_add(1),
            "one byte over"
        );
        invalid_reply(oversized);
        invalid_reply("OK done");
        invalid_reply("");
        invalid_reply("garbage\n");
        invalid_reply(vec![b'O', b'K', b' ', 0xFF, b'\n']);
    }
}
