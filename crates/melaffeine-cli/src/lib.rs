//! Melaffeine CLI controller for managing sleep prevention sessions over IPC.

use std::io::{self, ErrorKind, Write};
use std::path::Path;
use std::process::ExitCode;
use std::time::Duration;

use clap::{Parser, Subcommand};
use melaffeine_core::duration::{DurationError, parse_duration_spec};
use melaffeine_core::power::AssertionKind;
use std::os::unix::net::UnixStream;
use std::path::PathBuf;

use melaffeine_core::ipc::{
    IpcCommand, IpcResponse, SocketPathTooLong, exchange, runtime_dir_in, socket_path_in,
};

#[derive(Parser, Debug)]
#[command(
    name = "melaffeine",
    author,
    version,
    about = "Control Melaffeine sleep prevention from the command line"
)]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand, Debug)]
enum Commands {
    /// Start sleep prevention
    Start {
        /// Duration (e.g. 2h, 45m, 1d, 3600s). Defaults to indefinite if omitted.
        duration: Option<String>,

        /// Keep display awake too
        #[arg(short, long)]
        display: bool,

        /// Run indefinitely
        #[arg(short, long, conflicts_with = "duration")]
        indefinite: bool,
    },
    /// Stop active sleep prevention session
    Stop,
    /// Toggle active sleep prevention state
    Toggle,
    /// Query status of the running Melaffeine application
    Status,
    /// Request Melaffeine application termination
    Quit,
}

/// Parses process arguments, sends the command to the running app, and reports the result.
///
/// Returns failure when the command cannot be delivered or the app reports an error.
/// A closed standard output pipe is not a failure.
pub fn run() -> ExitCode {
    write_output(
        &run_cli(Cli::parse()),
        &mut io::stdout().lock(),
        &mut io::stderr().lock(),
    )
}

fn write_output(
    result: &Result<String, CliError>,
    stdout: &mut impl Write,
    stderr: &mut impl Write,
) -> ExitCode {
    let (write_result, exit_code) = match result {
        Ok(output) => (writeln!(stdout, "{output}"), ExitCode::SUCCESS),
        Err(error) => (writeln!(stderr, "Error: {error}"), ExitCode::FAILURE),
    };
    if let Err(error) = write_result
        && error.kind() != ErrorKind::BrokenPipe
    {
        return ExitCode::FAILURE;
    }
    exit_code
}

/// Failure to deliver a command or a command rejected by the running application.
///
/// Display text is printed verbatim after `Error: ` on standard error.
#[derive(Debug, thiserror::Error)]
enum CliError {
    /// The duration argument is not a valid finite session length.
    #[error("Invalid duration specification '{spec}'. Use format like 2h, 45m, 1d.")]
    InvalidDuration {
        /// Rejected argument.
        spec: String,
        /// Why the argument was rejected.
        #[source]
        source: DurationError,
    },
    /// The IPC socket path could not be determined.
    #[error("Could not locate Melaffeine IPC socket: {0}")]
    SocketPath(#[from] SocketPathError),
    /// The command could not be exchanged with the application.
    #[error("{}", format_ipc_error(.path, .source))]
    Ipc {
        /// Socket the client tried.
        path: PathBuf,
        /// Connection, timeout, or framing failure.
        #[source]
        source: io::Error,
    },
    /// The application rejected the command with this message.
    #[error("{0}")]
    App(String),
}

fn run_cli(cli: Cli) -> Result<String, CliError> {
    let command = match cli.command {
        Commands::Start {
            duration,
            display,
            indefinite: _,
        } => {
            let parsed_duration = duration
                .as_deref()
                .map(|spec| {
                    parse_duration_spec(spec).map_err(|source| CliError::InvalidDuration {
                        spec: spec.to_owned(),
                        source,
                    })
                })
                .transpose()?;
            IpcCommand::Start {
                duration: parsed_duration,
                kind: if display {
                    AssertionKind::PreventDisplaySleep
                } else {
                    AssertionKind::PreventSystemSleep
                },
            }
        }
        Commands::Stop => IpcCommand::Stop,
        Commands::Toggle => IpcCommand::Toggle,
        Commands::Status => IpcCommand::Status,
        Commands::Quit => IpcCommand::Quit,
    };

    let path = socket_path()?;
    let response = send_command(&path, &command, Duration::from_secs(5))
        .map_err(|source| CliError::Ipc { path, source })?;

    match response {
        IpcResponse::Err(error) => Err(CliError::App(error)),
        other @ (IpcResponse::Ok(_) | IpcResponse::Status(_)) => Ok(other.to_string()),
    }
}

/// Failure to locate the running application's IPC socket.
#[derive(Debug, thiserror::Error)]
enum SocketPathError {
    /// The OS account database supplies no home directory.
    #[error("could not determine home directory")]
    NoHome,
    /// The socket path exceeds the macOS limit.
    #[error(transparent)]
    TooLong(#[from] SocketPathTooLong),
}

fn socket_path() -> Result<PathBuf, SocketPathError> {
    let home = std::env::home_dir().ok_or(SocketPathError::NoHome)?;
    Ok(socket_path_in(&runtime_dir_in(&home))?)
}

/// Connects to `path` with bounded read and write timeouts and exchanges one command.
fn send_command(path: &Path, command: &IpcCommand, timeout: Duration) -> io::Result<IpcResponse> {
    let mut stream = UnixStream::connect(path)?;
    stream.set_read_timeout(Some(timeout))?;
    stream.set_write_timeout(Some(timeout))?;
    exchange(&mut stream, command)
}

fn format_ipc_error(path: &Path, error: &io::Error) -> String {
    // `ErrorKind` is non-exhaustive, so every unlisted kind shares the generic message.
    let kind = error.kind();
    if matches!(kind, ErrorKind::NotFound | ErrorKind::ConnectionRefused) {
        format!(
            "Melaffeine is not running (no listener at {}). Open Melaffeine.app first.",
            path.display()
        )
    } else if matches!(kind, ErrorKind::TimedOut | ErrorKind::WouldBlock) {
        String::from(
            "Melaffeine is running but did not respond in time. Check that its password prompt or popover isn't waiting for you.",
        )
    } else if kind == ErrorKind::InvalidData {
        format!("Unexpected response from Melaffeine: {error}")
    } else {
        format!(
            "Could not talk to Melaffeine at {}: {error}",
            path.display()
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn socket_path_uses_the_home_runtime_directory() {
        let Some(home) = std::env::home_dir() else {
            assert!(
                matches!(socket_path(), Err(SocketPathError::NoHome)),
                "a missing home must be reported"
            );
            return;
        };
        let expected = home.join("Library/Application Support/Melaffeine/melaffeine.sock");
        match socket_path() {
            Ok(path) => assert_eq!(path, expected, "socket lives in the home runtime directory"),
            Err(SocketPathError::TooLong(error)) => {
                assert_eq!(
                    error.path, expected,
                    "an overlong path names the rejected socket"
                );
            }
            Err(SocketPathError::NoHome) => panic!("home exists but was not used"),
        }
    }

    #[test]
    fn test_cli_parsing() {
        let parse = |args: &[&str]| Cli::try_parse_from(args).unwrap().command;
        assert!(
            matches!(parse(&["melaffeine", "status"]), Commands::Status),
            "status must select its command variant"
        );
        assert!(
            matches!(parse(&["melaffeine", "stop"]), Commands::Stop),
            "stop must select its command variant"
        );
        assert!(
            matches!(parse(&["melaffeine", "toggle"]), Commands::Toggle),
            "toggle must select its command variant"
        );
        assert!(
            matches!(parse(&["melaffeine", "quit"]), Commands::Quit),
            "quit must select its command variant"
        );

        for (args, expected) in [
            (
                &["melaffeine", "start", "2h", "--display"][..],
                (Some("2h"), true, false),
            ),
            (
                &["melaffeine", "start", "--indefinite"][..],
                (None, false, true),
            ),
        ] {
            let cli = Cli::try_parse_from(args).unwrap();
            let Commands::Start {
                duration,
                display,
                indefinite,
            } = cli.command
            else {
                panic!("expected Start command")
            };
            assert_eq!(
                duration.as_deref(),
                expected.0,
                "duration must match {args:?}"
            );
            assert_eq!(display, expected.1, "display flag must match {args:?}");
            assert_eq!(
                indefinite, expected.2,
                "indefinite flag must match {args:?}"
            );
        }
        assert_eq!(
            Cli::try_parse_from(["melaffeine", "start", "2h", "--indefinite"])
                .expect_err("duration and indefinite must conflict")
                .kind(),
            clap::error::ErrorKind::ArgumentConflict,
            "a finite duration must conflict with --indefinite"
        );
    }

    #[test]
    fn test_run_cli_invalid_duration() {
        let cli = Cli::try_parse_from(["melaffeine", "start", "invalid_duration"]).unwrap();
        assert_eq!(
            run_cli(cli).map_err(|error| error.to_string()),
            Err(String::from(
                "Invalid duration specification 'invalid_duration'. Use format like 2h, 45m, 1d."
            )),
            "invalid duration must fail before contacting the application"
        );
    }

    #[test]
    fn test_format_ipc_error_categories() {
        let path = Path::new("/test/runtime/melaffeine.sock");
        for (kind, expected_substring) in [
            (ErrorKind::NotFound, "not running"),
            (ErrorKind::ConnectionRefused, "not running"),
            (ErrorKind::TimedOut, "did not respond in time"),
            (ErrorKind::WouldBlock, "did not respond in time"),
            (ErrorKind::InvalidData, "Unexpected response"),
            (ErrorKind::PermissionDenied, "Could not talk to Melaffeine"),
        ] {
            let error = io::Error::new(kind, "synthetic detail");
            let message = format_ipc_error(path, &error);
            assert!(
                message.contains(expected_substring),
                "kind {kind:?} produced {message:?}, expected substring {expected_substring:?}"
            );
        }
    }

    struct FailingWriter(ErrorKind);

    impl Write for FailingWriter {
        fn write(&mut self, _buffer: &[u8]) -> io::Result<usize> {
            Err(io::Error::from(self.0))
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn output_success_writes_trailing_newline() {
        let mut stdout = Vec::new();
        let mut stderr = Vec::new();
        assert_eq!(
            write_output(
                &Ok(String::from("Session started")),
                &mut stdout,
                &mut stderr
            ),
            ExitCode::SUCCESS,
            "writing successful command output must succeed"
        );
        assert_eq!(
            stdout, b"Session started\n",
            "stdout must preserve text and append a newline"
        );
        assert!(
            stderr.is_empty(),
            "successful output must leave stderr empty"
        );
    }

    #[test]
    fn output_error_writes_prefix_and_trailing_newline() {
        let mut stdout = Vec::new();
        let mut stderr = Vec::new();
        assert_eq!(
            write_output(
                &Err(CliError::App(String::from("Something broke"))),
                &mut stdout,
                &mut stderr
            ),
            ExitCode::FAILURE,
            "an application error must return failure"
        );
        assert_eq!(
            stderr, b"Error: Something broke\n",
            "stderr must preserve the error prefix and newline"
        );
        assert!(stdout.is_empty(), "errors must leave stdout empty");
    }

    #[test]
    fn output_broken_pipe_is_success() {
        let mut stderr = Vec::new();
        assert_eq!(
            write_output(
                &Ok(String::from("Session started")),
                &mut FailingWriter(ErrorKind::BrokenPipe),
                &mut stderr
            ),
            ExitCode::SUCCESS,
            "a closed stdout pipe must not turn success into failure"
        );
        assert!(
            stderr.is_empty(),
            "a closed stdout pipe must not emit an error"
        );
    }

    #[test]
    fn output_other_stdout_error_is_failure() {
        let mut stderr = Vec::new();
        assert_eq!(
            write_output(
                &Ok(String::from("Session started")),
                &mut FailingWriter(ErrorKind::PermissionDenied),
                &mut stderr
            ),
            ExitCode::FAILURE,
            "stdout failures other than BrokenPipe must fail"
        );
        assert!(
            stderr.is_empty(),
            "stdout write failure must not add new error text"
        );
    }

    #[test]
    fn output_stderr_error_is_failure() {
        for kind in [ErrorKind::BrokenPipe, ErrorKind::PermissionDenied] {
            let mut stdout = Vec::new();
            assert_eq!(
                write_output(
                    &Err(CliError::App(String::from("Something broke"))),
                    &mut stdout,
                    &mut FailingWriter(kind)
                ),
                ExitCode::FAILURE,
                "stderr failure {kind:?} must preserve failure status"
            );
            assert!(stdout.is_empty(), "stderr failure must leave stdout empty");
        }
    }
}
