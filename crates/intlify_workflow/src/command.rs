// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! The `identity` commands, from command-line arguments to output text.
//!
//! `intlify identity init` creates an empty registry where none is kept, and
//! `intlify identity update` updates it from the current sources. Both read
//! the configuration file named by `--config`, or `intlify.config.json` in
//! the working directory, and the profile named by `--profile` when the file
//! declares more than one.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use crate::config::read_config;
use crate::identity::{self, UpdateReport, STATE_DIR};
use crate::sync::{self, STORE_DIR, WORK_SET};

/// The name of the configuration file read when none is named.
pub const DEFAULT_CONFIG: &str = "intlify.config.json";

/// What a command printed and how it ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandOutput {
    /// The process exit code: 0 on success, 1 when the operation failed, 2
    /// for a usage error.
    pub exit_code: i32,
    /// Text for standard output.
    pub stdout: String,
    /// Text for standard error.
    pub stderr: String,
}

impl CommandOutput {
    fn success(stdout: String) -> Self {
        Self {
            exit_code: 0,
            stdout,
            stderr: String::new(),
        }
    }

    fn failure(exit_code: i32, message: &str) -> Self {
        Self {
            exit_code,
            stdout: String::new(),
            stderr: format!("error: {message}\n"),
        }
    }
}

/// Run the command `args` names, from `cwd`, when it is an `identity`
/// command. Any other command is not this module's, and gives `None`.
pub fn run(args: &[String], cwd: &Path) -> Option<CommandOutput> {
    let (first, rest) = args.split_first()?;
    let (parsed, help) = match first.as_str() {
        "identity" => (parse(rest, None), identity_help()),
        "sync" => (parse(rest, Some(Operation::Sync)), sync_help()),
        "import" => (parse(rest, Some(Operation::Import)), import_help()),
        _ => return None,
    };
    Some(match parsed {
        Ok(Parsed::Help) => CommandOutput::success(help),
        Ok(Parsed::Run {
            operation,
            config,
            profile,
        }) => execute(operation, &cwd.join(config), profile.as_deref()),
        Err(message) => CommandOutput {
            exit_code: 2,
            stdout: String::new(),
            stderr: format!("error: {message}\n\n{help}"),
        },
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Operation {
    Init,
    Update,
    Sync,
    Import,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Parsed {
    Help,
    Run {
        operation: Operation,
        config: PathBuf,
        profile: Option<String>,
    },
}

/// Parse the arguments after the command. A top-level command is its own
/// operation; `identity` takes `init` or `update`.
fn parse(args: &[String], command: Option<Operation>) -> Result<Parsed, String> {
    // Help wins over anything else on the line, an error included.
    if args.iter().any(|arg| arg == "-h" || arg == "--help") {
        return Ok(Parsed::Help);
    }
    let mut operation = command;
    let mut config = None;
    let mut profile = None;
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        let (name, inline) = match arg.split_once('=') {
            Some((name, value)) if name.starts_with("--") => (name, Some(value.to_owned())),
            _ => (arg.as_str(), None),
        };
        match name {
            "--config" | "--profile" => {
                let value = match inline {
                    Some(value) => value,
                    None => iter
                        .next()
                        .cloned()
                        .ok_or_else(|| format!("{name} needs a value"))?,
                };
                if value.is_empty() {
                    return Err(format!("{name} needs a value"));
                }
                let slot = if name == "--config" {
                    &mut config
                } else {
                    &mut profile
                };
                if slot.replace(value).is_some() {
                    return Err(format!("{name} is given twice"));
                }
            }
            "init" | "update" if operation.is_none() && command.is_none() => {
                operation = Some(if name == "init" {
                    Operation::Init
                } else {
                    Operation::Update
                });
            }
            other if other.starts_with('-') => return Err(format!("unknown option {other}")),
            other => return Err(format!("unexpected argument `{other}`")),
        }
    }
    match operation {
        None => Ok(Parsed::Help),
        Some(operation) => Ok(Parsed::Run {
            operation,
            config: PathBuf::from(config.unwrap_or_else(|| DEFAULT_CONFIG.to_owned())),
            profile,
        }),
    }
}

fn execute(operation: Operation, config_path: &Path, profile: Option<&str>) -> CommandOutput {
    let config = match read_config(config_path, profile) {
        Ok(config) => config,
        Err(failure) => return CommandOutput::failure(1, &failure.to_string()),
    };
    match operation {
        Operation::Init => match identity::init(&config) {
            Ok(_) => CommandOutput::success(format!(
                "Created an empty identity registry in {STATE_DIR}.\n"
            )),
            Err(failure) => CommandOutput::failure(1, &failure.to_string()),
        },
        Operation::Update => match identity::update(&config) {
            Ok(UpdateReport::Unchanged) => {
                CommandOutput::success("The identity registry is up to date.\n".to_owned())
            }
            Ok(UpdateReport::Updated(changes)) => {
                let mut out = format!("Updated the identity registry in {STATE_DIR}:\n");
                for (label, count) in [
                    ("kept", changes.kept),
                    ("continued", changes.continued.len()),
                    ("allocated", changes.allocated.len()),
                    ("retired", changes.retired.len()),
                ] {
                    let _ = writeln!(out, "  {label:<10} {count}");
                }
                if !(changes.continued.is_empty()
                    && changes.allocated.is_empty()
                    && changes.retired.is_empty())
                {
                    out.push('\n');
                }
                for (id, place) in &changes.continued {
                    let _ = writeln!(out, "continued  {id}  {place}");
                }
                for (id, place) in &changes.allocated {
                    let _ = writeln!(out, "allocated  {id}  {place}");
                }
                for id in &changes.retired {
                    let _ = writeln!(out, "retired    {id}");
                }
                CommandOutput::success(out)
            }
            Err(failure) => CommandOutput::failure(1, &failure.to_string()),
        },
        Operation::Sync => match sync::sync(&config) {
            Ok(0) => CommandOutput::success(
                "Every requested locale is translated; there is no work set to fill.\n".to_owned(),
            ),
            Ok(count) => CommandOutput::success(format!(
                "Wrote {count} untranslated message(s) to {WORK_SET}.\nFill each candidate in MF2 and run `intlify import`.\n"
            )),
            Err(failure) => CommandOutput::failure(1, &failure.to_string()),
        },
        Operation::Import => match sync::import(&config) {
            Ok(count) => CommandOutput::success(format!(
                "Imported {count} translation(s) into {STORE_DIR}.\n"
            )),
            Err(failure) => CommandOutput::failure(1, &failure.to_string()),
        },
    }
}

fn identity_help() -> String {
    concat!(
        "Usage: intlify identity <command> [options]\n",
        "\n",
        "Keep the project's identity registry in .intlify/registry (experimental).\n",
        "\n",
        "Commands:\n",
        "  init                        Create an empty identity registry.\n",
        "  update                      Update the registry from the current sources.\n",
        "\n",
        "Options:\n",
        "      --config <path>        Read this configuration file (default: intlify.config.json).\n",
        "      --profile <id>         Use this profile when the file declares several.\n",
        "  -h, --help                 Show help.\n"
    )
    .to_owned()
}

fn sync_help() -> String {
    concat!(
        "Usage: intlify sync [options]\n",
        "\n",
        "Write the untranslated messages to .intlify/work-set.json (experimental).\n",
        "\n",
        "Options:\n",
        "      --config <path>        Read this configuration file (default: intlify.config.json).\n",
        "      --profile <id>         Use this profile when the file declares several.\n",
        "  -h, --help                 Show help.\n"
    )
    .to_owned()
}

fn import_help() -> String {
    concat!(
        "Usage: intlify import [options]\n",
        "\n",
        "Validate the filled .intlify/work-set.json into .intlify/store (experimental).\n",
        "\n",
        "Options:\n",
        "      --config <path>        Read this configuration file (default: intlify.config.json).\n",
        "      --profile <id>         Use this profile when the file declares several.\n",
        "  -h, --help                 Show help.\n"
    )
    .to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse_identity(args: &[String]) -> Result<Parsed, String> {
        parse(args, None)
    }

    fn args(text: &str) -> Vec<String> {
        text.split_whitespace().map(str::to_owned).collect()
    }

    #[test]
    fn other_commands_are_not_this_modules() {
        assert_eq!(run(&args("fmt src"), Path::new(".")), None);
        assert_eq!(run(&[], Path::new(".")), None);
    }

    #[test]
    fn options_are_read_in_both_spellings() {
        assert_eq!(
            parse_identity(&args(
                "update --config conf/intlify.config.json --profile web-app"
            )),
            Ok(Parsed::Run {
                operation: Operation::Update,
                config: PathBuf::from("conf/intlify.config.json"),
                profile: Some("web-app".to_owned()),
            })
        );
        assert_eq!(
            parse_identity(&args("--profile=web-app init")),
            Ok(Parsed::Run {
                operation: Operation::Init,
                config: PathBuf::from(DEFAULT_CONFIG),
                profile: Some("web-app".to_owned()),
            })
        );
        assert_eq!(parse_identity(&args("")), Ok(Parsed::Help));
        assert_eq!(parse_identity(&args("update --help")), Ok(Parsed::Help));
        assert_eq!(parse_identity(&args("update --force -h")), Ok(Parsed::Help));
    }

    #[test]
    fn a_usage_error_names_what_is_wrong() {
        for (line, message) in [
            ("update --config", "--config needs a value"),
            ("update --config=", "--config needs a value"),
            ("update --profile a --profile b", "--profile is given twice"),
            ("update --force", "unknown option --force"),
            ("update init", "unexpected argument `init`"),
            ("sync", "unexpected argument `sync`"),
        ] {
            assert_eq!(
                parse_identity(&args(line)),
                Err(message.to_owned()),
                "{line}"
            );
        }
        let output = run(&args("identity update --force"), Path::new(".")).unwrap();
        assert_eq!(output.exit_code, 2);
        assert!(output.stderr.starts_with("error: unknown option --force\n"));
    }

    #[test]
    fn a_missing_configuration_fails_without_writing() {
        let dir = tempfile::tempdir().unwrap();
        let output = run(&args("identity init"), dir.path()).unwrap();
        assert_eq!(output.exit_code, 1);
        assert!(output.stderr.contains("intlify.config.json"));
        assert!(!dir.path().join(".intlify").exists());
    }
}
