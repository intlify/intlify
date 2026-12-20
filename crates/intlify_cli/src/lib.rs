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

use args::{parse_args, MessagesCommand, ParsedCommand};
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
    // `intlify help <command>...` asks for what `intlify <command>... --help`
    // does, in a build with the experimental commands.
    #[cfg(feature = "experimental")]
    let asked_help = help_path(raw_args);
    #[cfg(feature = "experimental")]
    let raw_args = asked_help.as_deref().unwrap_or(raw_args);
    let parsed = parse_args(raw_args);

    // The experimental commands are compiled only with the `experimental`
    // feature, which releases do not enable, and take their arguments whole,
    // help included. A version request without help is answered below, as
    // for every other command.
    #[cfg(feature = "experimental")]
    if parsed.help || !parsed.version {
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
        return CliRunResult::success(version_output(raw_args));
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
/// for it in a build with the experimental commands, and else as it is.
fn version_output(args: &[String]) -> String {
    #[cfg(feature = "experimental")]
    if intlify_workflow::command::wants_json(args) {
        return format!("{}\n", serde_json::json!({ "version": version::VERSION }));
    }
    let _ = args;
    format!("{}\n", version::VERSION)
}

/// `args` with `help` taken out and `--help` added before `--`, when the
/// first word of `args` is `help`; the options around it stay. The word after
/// an option that reads a value is that value, not the first word.
#[cfg(feature = "experimental")]
fn help_path(args: &[String]) -> Option<Vec<String>> {
    let mut index = 0;
    while let Some(arg) = args.get(index) {
        if arg == "--" {
            return None;
        }
        if !arg.starts_with('-') || arg == "-" {
            break;
        }
        // `--target` of `messages emit` is the one option that reads a
        // value and that the table of the experimental commands does not
        // know; it knows `--reporter`, which those commands name `--json`.
        let reads_a_value = arg.strip_prefix("--").is_some_and(|name| {
            !name.contains('=')
                && (name == "target" || intlify_workflow::command::reads_a_value(name))
        });
        index += 1;
        if reads_a_value && args.get(index).is_some_and(|next| !next.starts_with('-')) {
            index += 1;
        }
    }
    if args.get(index)? != "help" {
        return None;
    }
    let mut asked = args.to_vec();
    asked.remove(index);
    let end = asked
        .iter()
        .position(|arg| arg == "--")
        .unwrap_or(asked.len());
    asked.insert(end, "--help".to_owned());
    Some(asked)
}

fn argv_has_help_or_version(args: &[String]) -> bool {
    args.iter()
        .any(|arg| matches!(arg.as_str(), "--help" | "-h" | "--version" | "-V"))
}
