// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! Library facade and top-level routing for the `intlify` CLI.
//!
//! This crate root owns help/version precedence, command dispatch, and the
//! environment/stdin adaptation used by the binary. Commands return an owned
//! [`CliRunResult`]; writing process streams and selecting the OS exit status
//! remain the binary entry point's responsibility.

mod args;
mod command;
pub mod config;
mod error;
mod fmt;
mod input;
pub mod messages;
mod output;
mod paths;
mod resource;
pub mod schema;
#[cfg(test)]
mod test_support;
pub mod version;

use std::env;
use std::io;
use std::path::Path;

use args::{parse_args, MessagesCommand, ParsedArgs, ParsedCommand};
use command::{reserved_command, top_level_help};
use error::CliError;
use output::{render_error, render_reserved_command};

pub use output::CliRunResult;

pub fn run_env() -> CliRunResult {
    let raw_args = env::args().skip(1).collect::<Vec<_>>();
    let cwd = env::current_dir().unwrap_or_else(|_| Path::new(".").to_path_buf());
    if fmt::argv_requests_stdin(&raw_args) && !argv_has_help_or_version(&raw_args) {
        let stdin = io::stdin();
        let mut stdin = stdin.lock();
        return fmt::run_with_reader(&raw_args, &cwd, &mut stdin);
    }
    run_with_stdin(raw_args, cwd, [])
}

pub fn run<I, S>(args: I, cwd: impl AsRef<Path>) -> CliRunResult
where
    I: IntoIterator<Item = S>,
    S: Into<String>,
{
    let raw_args = args.into_iter().map(Into::into).collect::<Vec<_>>();
    run_with_slice(&raw_args, cwd.as_ref(), &[])
}

pub fn run_with_stdin<I, S>(args: I, cwd: impl AsRef<Path>, stdin: impl AsRef<[u8]>) -> CliRunResult
where
    I: IntoIterator<Item = S>,
    S: Into<String>,
{
    let raw_args = args.into_iter().map(Into::into).collect::<Vec<_>>();
    run_with_slice(&raw_args, cwd.as_ref(), stdin.as_ref())
}

fn run_with_slice(raw_args: &[String], cwd: &Path, stdin: &[u8]) -> CliRunResult {
    let parsed = parse_args(raw_args);

    // The experimental commands are compiled only with the `experimental`
    // feature, which releases do not enable, and take their arguments whole,
    // help included. A version request without help, before `--`, is
    // answered below, as for every other command.
    #[cfg(feature = "experimental")]
    if parsed.help || !asks_version(raw_args) {
        if let Some(output) = intlify_workflow::command::run(raw_args, cwd) {
            return CliRunResult {
                exit_code: output.exit_code,
                stdout: output.stdout,
                stderr: output.stderr,
            };
        }
    }

    // Help and version are intentionally resolved before argument errors so
    // discovery or invalid future command operands never block those exits.
    if parsed.help {
        return if fmt::is_fmt_invocation(raw_args) {
            CliRunResult::success(command::fmt_help())
        } else {
            match parsed.command.as_ref() {
                Some(ParsedCommand::Fmt) => CliRunResult::success(command::fmt_help()),
                Some(ParsedCommand::Reserved(command)) => {
                    CliRunResult::success(command::reserved_help(command))
                }
                Some(ParsedCommand::Messages(MessagesCommand::Namespace)) => {
                    CliRunResult::success(command::messages_help())
                }
                Some(ParsedCommand::Messages(MessagesCommand::Emit(_))) => {
                    CliRunResult::success(command::messages_emit_help())
                }
                Some(ParsedCommand::Messages(MessagesCommand::Prune)) => {
                    CliRunResult::success(command::reserved_help("messages prune"))
                }
                Some(ParsedCommand::Unknown(_)) | None => {
                    CliRunResult::success(root_help(raw_args))
                }
            }
        };
    }

    if parsed.version {
        return CliRunResult::success(version_output(raw_args, &parsed));
    }

    if raw_args.is_empty() {
        return CliRunResult::success(top_level_help());
    }

    if fmt::is_fmt_invocation(raw_args) {
        return fmt::run(raw_args, cwd, stdin);
    }

    let project_root = config::discover_project_root(cwd);

    if let Some(error) = parsed.error {
        let command = parsed
            .command
            .as_ref()
            .and_then(ParsedCommand::resolved_name)
            .unwrap_or("intlify");
        return render_error(error, parsed.reporter, command, &project_root);
    }

    if parsed.command.is_none() {
        return CliRunResult::success(top_level_help());
    }

    match parsed.command {
        // `fmt` reads its own arguments; an invocation that reaches here names
        // it after something only its own parser reports.
        Some(ParsedCommand::Fmt) => fmt::run(raw_args, cwd, stdin),
        // Commands without concrete engines retain placeholders so integrations
        // can depend on their public names without receiving a silent no-op.
        Some(ParsedCommand::Reserved(command)) => {
            render_reserved_command(reserved_command(command), parsed.reporter, &project_root)
        }
        Some(ParsedCommand::Messages(MessagesCommand::Namespace)) => {
            CliRunResult::success(command::messages_help())
        }
        Some(ParsedCommand::Messages(MessagesCommand::Emit(arguments))) => messages::emit::run(
            &arguments,
            parsed.reporter,
            parsed.config_path.as_deref(),
            cwd,
        ),
        Some(ParsedCommand::Messages(MessagesCommand::Prune)) => render_reserved_command(
            command::reserved_messages_prune(),
            parsed.reporter,
            &project_root,
        ),
        Some(ParsedCommand::Unknown(command)) => render_error(
            CliError::unknown_command(&command),
            parsed.reporter,
            "intlify",
            &project_root,
        ),
        None => CliRunResult::success(top_level_help()),
    }
}

/// The help of the command line: as one JSON document when `--json` asks
/// for it in a build with the experimental commands, and else as text.
#[cfg(feature = "experimental")]
fn root_help(args: &[String]) -> String {
    if intlify_workflow::command::wants_json(args) {
        format!("{}\n", intlify_workflow::help::root_json(command::OTHERS))
    } else {
        top_level_help()
    }
}

/// The help of the command line.
#[cfg(not(feature = "experimental"))]
fn root_help(_args: &[String]) -> String {
    top_level_help()
}

/// The version of the command line: as `{"version": …}` when `--json` asks
/// for it in a build with the experimental commands, unless `args` name one
/// of the other commands, and else as it is.
fn version_output(args: &[String], parsed: &ParsedArgs) -> String {
    #[cfg(feature = "experimental")]
    if intlify_workflow::command::wants_json(args) && !names_other_command(args, parsed) {
        return format!("{}\n", serde_json::json!({ "version": version::VERSION }));
    }
    let _ = (args, parsed);
    format!("{}\n", version::VERSION)
}

/// Whether `args` name one of the other commands (`fmt`, `messages`,
/// `lint`, `check`), which print the version as text in every build.
#[cfg(feature = "experimental")]
fn names_other_command(args: &[String], parsed: &ParsedArgs) -> bool {
    fmt::is_fmt_invocation(args)
        || matches!(
            parsed.command,
            Some(ParsedCommand::Reserved(_) | ParsedCommand::Messages(_))
        )
}

/// Whether `args` ask for the version before `--`, after which every
/// argument is an operand of the command.
#[cfg(feature = "experimental")]
fn asks_version(args: &[String]) -> bool {
    args.iter()
        .take_while(|arg| *arg != "--")
        .any(|arg| arg == "--version" || arg == "-V")
}

fn argv_has_help_or_version(args: &[String]) -> bool {
    args.iter()
        .any(|arg| matches!(arg.as_str(), "--help" | "-h" | "--version" | "-V"))
}
