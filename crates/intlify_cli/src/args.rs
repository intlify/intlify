// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! Top-level CLI argument recognition and precedence.
//!
//! This module owns global-option parsing, reserved-command recognition,
//! first-error selection, and the reporter pre-scan needed for machine-readable
//! argument failures. It performs no configuration I/O or command execution.

use std::collections::HashSet;

use crate::error::CliError;
use crate::output::Reporter;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ParsedCommand {
    Fmt,
    Reserved(&'static str),
    Unknown(String),
}

impl ParsedCommand {
    pub(crate) fn resolved_name(&self) -> Option<&str> {
        match self {
            Self::Fmt => Some("fmt"),
            Self::Reserved(command) => Some(command),
            Self::Unknown(_) => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ParsedArgs {
    pub(crate) help: bool,
    pub(crate) version: bool,
    pub(crate) reporter: Reporter,
    pub(crate) command: Option<ParsedCommand>,
    pub(crate) error: Option<CliError>,
}

pub(crate) fn parse_args(args: &[String]) -> ParsedArgs {
    let help = args.iter().any(|arg| arg == "--help" || arg == "-h");
    let version = args.iter().any(|arg| arg == "--version" || arg == "-V");
    // Reporter detection is a pre-scan so input errors after `--reporter json`
    // can still be emitted as machine-readable envelopes.
    let mut parsed = ParsedArgs {
        help,
        version,
        reporter: scan_json_reporter(args).unwrap_or(Reporter::Text),
        command: None,
        error: None,
    };

    let mut seen_options = HashSet::<&'static str>::new();
    let mut positionals = Vec::<String>::new();
    let mut index = 0;

    while index < args.len() {
        let arg = &args[index];

        if arg == "--help" || arg == "-h" {
            record_flag(&mut parsed, &mut seen_options, "--help");
            index += 1;
            continue;
        }

        if arg == "--version" || arg == "-V" {
            record_flag(&mut parsed, &mut seen_options, "--version");
            index += 1;
            continue;
        }

        if arg == "--config" {
            index = parse_config_option(&mut parsed, &mut seen_options, args, index);
            continue;
        }

        if arg.starts_with("--config=") {
            record_flag(&mut parsed, &mut seen_options, "--config");
            index += 1;
            continue;
        }

        if arg == "--reporter" {
            index = parse_value_option(
                &mut parsed,
                &mut seen_options,
                args,
                index,
                "--reporter",
                parse_reporter_value,
            );
            continue;
        }

        if let Some(value) = arg.strip_prefix("--reporter=") {
            record_value_option(
                &mut parsed,
                &mut seen_options,
                "--reporter",
                value,
                parse_reporter_value,
            );
            index += 1;
            continue;
        }

        if arg.starts_with('-') && arg != "-" {
            record_first_error(&mut parsed, CliError::unknown_option(arg));
            index += 1;
            continue;
        }

        positionals.push(arg.clone());
        index += 1;
    }

    parsed.command = parse_command_path(&positionals);
    parsed
}

fn parse_value_option(
    parsed: &mut ParsedArgs,
    seen_options: &mut HashSet<&'static str>,
    args: &[String],
    index: usize,
    option: &'static str,
    parse_value: impl FnOnce(&str) -> Option<CliError>,
) -> usize {
    match args.get(index + 1) {
        Some(value) if !value.starts_with('-') => {
            record_value_option(parsed, seen_options, option, value, parse_value);
            index + 2
        }
        _ => {
            record_first_error(parsed, CliError::missing_option_value(option));
            index + 1
        }
    }
}

/// Check `--config` and step over its value. The top level takes the option
/// for every command and keeps no value: `fmt` reads it with its own
/// arguments.
fn parse_config_option(
    parsed: &mut ParsedArgs,
    seen_options: &mut HashSet<&'static str>,
    args: &[String],
    index: usize,
) -> usize {
    match args.get(index + 1) {
        Some(value) if !value.starts_with('-') => {
            record_flag(parsed, seen_options, "--config");
            index + 2
        }
        _ => {
            record_first_error(parsed, CliError::missing_option_value("--config"));
            index + 1
        }
    }
}

fn record_flag(
    parsed: &mut ParsedArgs,
    seen_options: &mut HashSet<&'static str>,
    option: &'static str,
) {
    if !seen_options.insert(option) {
        record_first_error(parsed, CliError::duplicate_option(option));
    }
}

fn record_value_option(
    parsed: &mut ParsedArgs,
    seen_options: &mut HashSet<&'static str>,
    option: &'static str,
    value: &str,
    parse_value: impl FnOnce(&str) -> Option<CliError>,
) {
    if !seen_options.insert(option) {
        record_first_error(parsed, CliError::duplicate_option(option));
        return;
    }

    if let Some(error) = parse_value(value) {
        record_first_error(parsed, error);
    }
}

fn parse_reporter_value(value: &str) -> Option<CliError> {
    match value {
        "text" | "json" => None,
        reporter => Some(CliError::reporter_not_supported(reporter)),
    }
}

fn parse_command_path(positionals: &[String]) -> Option<ParsedCommand> {
    let command = positionals.first()?;
    match command.as_str() {
        "fmt" => Some(ParsedCommand::Fmt),
        "lint" => Some(ParsedCommand::Reserved("lint")),
        "check" => Some(ParsedCommand::Reserved("check")),
        "init" => Some(ParsedCommand::Reserved("init")),
        command => Some(ParsedCommand::Unknown(command.to_owned())),
    }
}

fn record_first_error(parsed: &mut ParsedArgs, error: CliError) {
    if parsed.error.is_none() {
        parsed.error = Some(error);
    }
}

fn scan_json_reporter(args: &[String]) -> Option<Reporter> {
    args.iter().enumerate().find_map(|(index, arg)| {
        if arg == "--reporter=json" {
            return Some(Reporter::Json);
        }
        if arg == "--reporter" && args.get(index + 1).is_some_and(|value| value == "json") {
            return Some(Reporter::Json);
        }
        None
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &[&str]) -> ParsedArgs {
        parse_args(&args.iter().copied().map(str::to_owned).collect::<Vec<_>>())
    }

    #[test]
    fn parses_global_options_after_a_command() {
        let parsed = parse(&["fmt", "--reporter", "json"]);

        assert_eq!(parsed.command, Some(ParsedCommand::Fmt));
        assert_eq!(parsed.reporter, Reporter::Json);
        assert!(parsed.error.is_none());
    }

    #[test]
    fn accepts_config_before_and_after_a_command() {
        for args in [
            &["--config", "intlify.config.json", "fmt"][..],
            &["fmt", "--config=intlify.config.jsonc"],
        ] {
            let parsed = parse(args);

            assert_eq!(parsed.command, Some(ParsedCommand::Fmt), "{args:?}");
            assert!(parsed.error.is_none(), "{args:?}");
        }
    }

    #[test]
    fn rejects_a_second_config() {
        for args in [
            &["--config", "a.json", "--config", "b.json"][..],
            &["--config=a.json", "--config", "b.json"],
        ] {
            let parsed = parse(args);

            assert!(
                matches!(
                    parsed.error,
                    Some(CliError {
                        code: "duplicate_cli_option",
                        ..
                    })
                ),
                "{args:?}"
            );
        }
    }

    #[test]
    fn keeps_first_unknown_positional_as_command() {
        let parsed = parse(&["file.mf2", "extra"]);

        assert_eq!(
            parsed.command,
            Some(ParsedCommand::Unknown("file.mf2".to_owned()))
        );
    }

    #[test]
    fn rejects_clustered_short_options() {
        let parsed = parse(&["-hV"]);

        assert!(matches!(
            parsed.error,
            Some(CliError {
                code: "unknown_cli_option",
                ..
            })
        ));
    }

    #[test]
    fn messages_is_an_unknown_command() {
        let parsed = parse(&["messages", "emit"]);

        assert_eq!(
            parsed.command,
            Some(ParsedCommand::Unknown("messages".to_owned()))
        );
        assert!(parsed.error.is_none());
    }

    #[test]
    fn target_and_check_are_unknown_options_at_the_top_level() {
        for option in ["--target", "--check"] {
            let parsed = parse(&[option, "lint"]);

            assert!(
                matches!(
                    parsed.error,
                    Some(CliError {
                        code: "unknown_cli_option",
                        ..
                    })
                ),
                "{option}"
            );
        }
    }
}
