// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! Operating-system process boundary for the `intlify` executable.
//!
//! The binary delegates all CLI semantics to `intlify_cli`, writes the returned
//! stdout/stderr bytes, and converts the logical result into an [`ExitCode`].
//! It intentionally contains no argument, configuration, or command logic.

use std::io::{self, Write};
use std::process::ExitCode;

fn main() -> ExitCode {
    let result = intlify_cli::run_env();
    // Treat broken pipes or failed redirects as process failures instead of
    // silently returning the command's logical exit code with truncated output.
    if write_streams(&result).is_err() {
        return ExitCode::FAILURE;
    }

    match u8::try_from(result.exit_code) {
        Ok(code) => ExitCode::from(code),
        Err(_) => ExitCode::FAILURE,
    }
}

fn write_streams(result: &intlify_cli::CliRunResult) -> io::Result<()> {
    let stdout = || write_to(io::stdout(), &result.stdout);
    let stderr = || write_to(io::stderr(), &result.stderr);
    if result.stderr_first {
        stderr()?;
        stdout()
    } else {
        stdout()?;
        stderr()
    }
}

/// Write `text` to `stream`, all of it before anything written after.
fn write_to(mut stream: impl Write, text: &str) -> io::Result<()> {
    if text.is_empty() {
        return Ok(());
    }
    stream.write_all(text.as_bytes())?;
    stream.flush()
}
