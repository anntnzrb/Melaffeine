//! Menu-bar application entry point: installs diagnostics and launches the app.

use std::process::ExitCode;

fn main() -> ExitCode {
    if let Err(error) = tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .try_init()
    {
        tracing::warn!(%error, "failed to initialize diagnostic subscriber");
    }
    melaffeine_ffi::launch::run()
}
