// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! The experimental `init`, `identity`, `sync` and `import` commands, from
//! command-line arguments to output text.
//!
//! `intlify init` writes what a project needs before its first update: the
//! configuration file, an empty registry, and a section of `AGENTS.md` for
//! coding agents; then it says what to do next.
//! `intlify identity init` creates an empty registry where none is kept,
//! `intlify identity update` updates it from the current sources, and
//! `intlify identity confirm` takes the developer's explicit choices and
//! updates it in the same run: `--continue <place> --from <ID>` keeps an
//! active ID through its edit, `--allocate <place>` gives the declaration a
//! new ID, and `--restore <place> --from <ID>` gives a retired ID back to
//! it. Each reads the configuration file named by
//! `--config`, or `intlify.config.json` in the working directory, and the
//! profile named by `--profile` when the file declares more than one.

use std::fmt::Write as _;
use std::iter::Peekable;
use std::path::{Path, PathBuf};
use std::slice;

use crate::config::read_config;
use crate::identity::{
    self, intlify_line, option_words, Choice, ChoiceKind, IdentityFailure, UpdateOutcome,
    UpdateReport, Warning,
};
use crate::project::STATE_DIR;
use crate::scaffold::{self, AgentsChange, Request, AGENTS_FILE};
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

/// Run the command `args` names, from `cwd`, when it is one of the
/// experimental commands. Any other command is not this module's, and gives
/// `None`.
pub fn run(args: &[String], cwd: &Path) -> Option<CommandOutput> {
    let (first, rest) = args.split_first()?;
    let (parsed, help) = match first.as_str() {
        "init" => return Some(init(rest, cwd)),
        "identity" => (parse(rest, None), identity_help()),
        "sync" => (parse(rest, Some(Operation::Sync)), sync_help()),
        "import" => (parse(rest, Some(Operation::Import)), import_help()),
        _ => return None,
    };
    Some(match parsed {
        Ok(Parsed::Help(operation)) => CommandOutput::success(match (first.as_str(), operation) {
            ("identity", Some(Operation::Init)) => identity_init_help(),
            ("identity", Some(Operation::Update)) => identity_update_help(),
            ("identity", Some(Operation::Confirm)) => identity_confirm_help(),
            _ => help,
        }),
        Ok(Parsed::Run {
            operation,
            config,
            profile,
            choices,
        }) => {
            let options = suggested_options(&config, profile.as_deref());
            execute(
                operation,
                &cwd.join(config),
                profile.as_deref(),
                &choices,
                &options,
            )
        }
        Err(message) => CommandOutput {
            exit_code: 2,
            stdout: String::new(),
            stderr: format!("error: {message}\n\n{help}"),
        },
    })
}

/// Run `intlify init` with `args`, the arguments after the command, from
/// `cwd`.
fn init(args: &[String], cwd: &Path) -> CommandOutput {
    let request = match parse_init(args) {
        Ok(Some(request)) => request,
        Ok(None) => return CommandOutput::success(init_help()),
        Err(message) => {
            return CommandOutput {
                exit_code: 2,
                stdout: String::new(),
                stderr: format!("error: {message}\n\n{}", init_help()),
            }
        }
    };
    let config = request.config.clone();
    let written = Request {
        config: cwd.join(&request.config),
        ..request
    };
    match scaffold::scaffold(&written) {
        Ok(report) => CommandOutput::success(initialized(&config, &report)),
        Err(failure) => CommandOutput::failure(1, &failure.to_string()),
    }
}

/// The request the arguments of `intlify init` make, or `None` for help.
fn parse_init(args: &[String]) -> Result<Option<Request>, String> {
    if args.iter().any(|arg| arg == "-h" || arg == "--help") {
        return Ok(None);
    }
    let mut request = Request {
        config: PathBuf::from(DEFAULT_CONFIG),
        project: None,
        source_locale: "en".to_owned(),
        target_locales: Vec::new(),
        agents: true,
    };
    let (mut config, mut project, mut source) = (None, None, None);
    let mut iter = args.iter().peekable();
    while let Some(arg) = iter.next() {
        let (name, inline) = match arg.split_once('=') {
            Some((name, value)) if name.starts_with("--") => (name, Some(value.to_owned())),
            _ => (arg.as_str(), None),
        };
        match name {
            "--no-agents" if inline.is_none() => request.agents = false,
            "--config" | "--project" | "--source-locale" | "--target-locale" => {
                let value = value_of(name, inline, &mut iter)?;
                let slot = match name {
                    "--config" => &mut config,
                    "--project" => &mut project,
                    "--source-locale" => &mut source,
                    _ => {
                        request.target_locales.push(value);
                        continue;
                    }
                };
                if slot.replace(value).is_some() {
                    return Err(format!("{name} is given twice"));
                }
            }
            other if other.starts_with('-') => return Err(format!("unknown option {other}")),
            other => return Err(format!("unexpected argument `{other}`")),
        }
    }
    if let Some(config) = config {
        request.config = PathBuf::from(config);
    }
    request.project = project;
    if let Some(source) = source {
        request.source_locale = source;
    }
    Ok(Some(request))
}

/// What `intlify init` wrote, and what to do next, for a configuration
/// named `config` on the command line.
fn initialized(config: &Path, report: &scaffold::Report) -> String {
    let project = &report.config;
    let mut out = format!(
        "Created {} with the profile `{}`:\n",
        config.display(),
        project.profile
    );
    for (member, value) in [
        ("projectId", project.owner.identity().as_str().to_owned()),
        ("selectionScope", project.scope.as_str().to_owned()),
        ("requestedLocales", project.requested_locales.join(", ")),
        (
            "defaultRequestedLocale",
            project.default_requested_locale.clone(),
        ),
        ("defaultSourceLocale", project.default_source_locale.clone()),
    ] {
        let _ = writeln!(out, "  {member:<23} {value}");
    }
    let _ = writeln!(out, "Created an empty identity registry in {STATE_DIR}.");
    if let Some(change) = report.agents {
        let _ = writeln!(
            out,
            "{}",
            match change {
                AgentsChange::Created =>
                    format!("Created {AGENTS_FILE} with the Intlify section for coding agents."),
                AgentsChange::Added =>
                    format!("Added the Intlify section for coding agents to {AGENTS_FILE}."),
                AgentsChange::Updated => format!("Updated the Intlify section in {AGENTS_FILE}."),
                AgentsChange::Unchanged =>
                    format!("{AGENTS_FILE} already has the Intlify section."),
            }
        );
    }
    let options = suggested_options(config, None);
    let command = |words: &str| intlify_line(words, &options);
    let plugin = if config == Path::new(DEFAULT_CONFIG) {
        "intlify({ devUpdates: true })".to_owned()
    } else {
        format!(
            "intlify({{ config: {}, devUpdates: true }})",
            serde_json::Value::String(config.display().to_string())
        )
    };
    let _ = write!(
        out,
        "\nNext:\n  1. Add the plugin to the Vite configuration (Intlify builds only with Vite for now, Vite+ included):\n       import intlify from 'intlify/vite'\n       plugins: [{plugin}]\n  2. Write UI text in the source, as node_modules/intlify/README.md shows.\n  3. After editing UI text, run `{update}`.\n  4. To translate, run `{sync}`, fill each candidate in {WORK_SET}, and run `{import}`.\n  5. Build with Vite. A build stops while a requested locale lacks a translation.\n",
        update = command("identity update"),
        sync = command("sync"),
        import = command("import"),
    );
    out
}

/// The options a command the output suggests is given, so that it reads
/// the same configuration and profile.
fn suggested_options(config: &Path, profile: Option<&str>) -> Vec<String> {
    let mut options = Vec::new();
    if config != Path::new(DEFAULT_CONFIG) {
        options.extend(option_words("--config", &config.display().to_string()));
    }
    if let Some(profile) = profile {
        options.extend(option_words("--profile", profile));
    }
    options
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Operation {
    Init,
    Update,
    Confirm,
    Sync,
    Import,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Parsed {
    /// Help, for the operation the line names if it names one.
    Help(Option<Operation>),
    Run {
        operation: Operation,
        config: PathBuf,
        profile: Option<String>,
        choices: Vec<Choice>,
    },
}

/// One choice as the command line names it, before its parts are checked.
struct Named<'a> {
    flag: &'a str,
    place: String,
    from: Option<String>,
    reason: Option<String>,
}

/// Parse the arguments after the command. A top-level command is its own
/// operation; `identity` takes `init`, `update` or `confirm`. Each
/// `--continue` or `--restore` of a confirmation is followed by its `--from`,
/// and each choice, an `--allocate` included, by its `--reason` if any.
fn parse(args: &[String], command: Option<Operation>) -> Result<Parsed, String> {
    // Help wins over anything else on the line, an error included. It is
    // the help of the `identity` operation the line names, if it names one.
    if args.iter().any(|arg| arg == "-h" || arg == "--help") {
        return Ok(Parsed::Help(named_operation(args)));
    }
    let mut operation = command;
    let mut config = None;
    let mut profile = None;
    let mut named: Vec<Named<'_>> = Vec::new();
    let mut iter = args.iter().peekable();
    while let Some(arg) = iter.next() {
        let (name, inline) = match arg.split_once('=') {
            Some((name, value)) if name.starts_with("--") => (name, Some(value.to_owned())),
            _ => (arg.as_str(), None),
        };
        match name {
            "--config" | "--profile" => {
                let value = value_of(name, inline, &mut iter)?;
                let slot = if name == "--config" {
                    &mut config
                } else {
                    &mut profile
                };
                if slot.replace(value).is_some() {
                    return Err(format!("{name} is given twice"));
                }
            }
            "--continue" | "--allocate" | "--restore" | "--from" | "--reason" => {
                let value = value_of(name, inline, &mut iter)?;
                match name {
                    "--from" => {
                        match named
                            .last_mut()
                            .filter(|choice| choice.flag != "--allocate" && choice.from.is_none())
                        {
                            Some(choice) => choice.from = Some(value),
                            None => return Err(
                                "--from belongs after a --continue <place> or a --restore <place>"
                                    .to_owned(),
                            ),
                        }
                    }
                    "--reason" => match named.last_mut().filter(|choice| choice.reason.is_none()) {
                        Some(choice) => choice.reason = Some(value),
                        None => return Err(
                            "--reason belongs after a --continue, --allocate or --restore <place>"
                                .to_owned(),
                        ),
                    },
                    flag => named.push(Named {
                        flag,
                        place: value,
                        from: None,
                        reason: None,
                    }),
                }
            }
            "init" | "update" | "confirm" if operation.is_none() && command.is_none() => {
                operation = Some(match name {
                    "init" => Operation::Init,
                    "update" => Operation::Update,
                    _ => Operation::Confirm,
                });
            }
            other if other.starts_with('-') => return Err(format!("unknown option {other}")),
            other => return Err(format!("unexpected argument `{other}`")),
        }
    }
    let first = named.first().map(|choice| choice.flag);
    let mut choices = Vec::with_capacity(named.len());
    for choice in named {
        let kind = match (choice.flag, choice.from) {
            ("--allocate", _) => ChoiceKind::Allocate,
            (flag, None) => return Err(format!("{flag} {} needs a --from <ID>", choice.place)),
            ("--continue", Some(from)) => ChoiceKind::Continue(from),
            (_, Some(from)) => ChoiceKind::Restore(from),
        };
        choices.push(Choice {
            place: choice.place,
            kind,
            reason: choice.reason,
        });
    }
    match (operation, first) {
        (Some(Operation::Confirm), None) => {
            Err("confirm needs a --continue, --allocate or --restore <place>".to_owned())
        }
        (Some(Operation::Confirm), Some(_)) | (_, None) => Ok(()),
        (_, Some(flag)) => Err(format!("{flag} is only for `identity confirm`")),
    }?;
    match operation {
        None => Ok(Parsed::Help(None)),
        Some(operation) => Ok(Parsed::Run {
            operation,
            config: PathBuf::from(config.unwrap_or_else(|| DEFAULT_CONFIG.to_owned())),
            profile,
            choices,
        }),
    }
}

/// The options that take a value, as `--name value` or `--name=value`.
const VALUED: [&str; 10] = [
    "--config",
    "--profile",
    "--project",
    "--source-locale",
    "--target-locale",
    "--continue",
    "--allocate",
    "--restore",
    "--from",
    "--reason",
];

/// The value of the option `name`: what follows its `=`, or else the next
/// argument unless that is an option too, so that a missing value is not
/// taken from the option after it. A value that starts with `-` is written
/// after `=`.
fn value_of(
    name: &str,
    inline: Option<String>,
    iter: &mut Peekable<slice::Iter<'_, String>>,
) -> Result<String, String> {
    let value = inline
        .or_else(|| iter.next_if(|next| !next.starts_with('-')).cloned())
        .unwrap_or_default();
    if value.is_empty() {
        return Err(format!("{name} needs a value"));
    }
    Ok(value)
}

/// The `identity` operation `args` name, if they name one. The value of an
/// option is not an operation, though it may be spelled like one.
fn named_operation(args: &[String]) -> Option<Operation> {
    let mut iter = args.iter().peekable();
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "init" => return Some(Operation::Init),
            "update" => return Some(Operation::Update),
            "confirm" => return Some(Operation::Confirm),
            option if VALUED.contains(&option) => {
                iter.next_if(|next| !next.starts_with('-'));
            }
            _ => {}
        }
    }
    None
}

fn execute(
    operation: Operation,
    config_path: &Path,
    profile: Option<&str>,
    choices: &[Choice],
    options: &[String],
) -> CommandOutput {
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
        Operation::Update => updated(identity::update(&config), options, &[]),
        // Nothing of a stopped confirmation is kept, so the commands it
        // suggests name these choices again, but for any it refused.
        Operation::Confirm => updated(identity::confirm(&config, choices), options, choices),
        Operation::Sync => match sync::sync(&config) {
            Ok(0) => CommandOutput::success(
                "Every requested locale is translated; there is no work set to fill.\n".to_owned(),
            ),
            Ok(count) => CommandOutput::success(format!(
                "Wrote {count} untranslated message(s) to {WORK_SET}.\nFill each candidate in MF2 and run `{}`.\n",
                intlify_line("import", options)
            )),
            Err(failure) => CommandOutput::failure(1, &failure.to_string()),
        },
        Operation::Import => match sync::import(&config) {
            Ok(imported) => {
                let mut output = CommandOutput::success(format!(
                    "Imported {} translation(s) into {STORE_DIR}.\n",
                    imported.count
                ));
                if !imported.warnings.is_empty() {
                    output.stderr = format!(
                        "warning: {} translation(s) ask something of a call that the source does not:\n",
                        imported.warnings.len()
                    );
                    for warning in &imported.warnings {
                        let _ = writeln!(output.stderr, "  {warning}");
                    }
                }
                output
            }
            Err(failure) => CommandOutput::failure(1, &failure.to_string()),
        },
    }
}

/// What an update or a confirmation of `choices` printed: what it did on
/// standard output, and the warnings its analysis gave on standard error. A
/// command the report of a stopped one suggests is given `options` first.
fn updated(
    result: Result<UpdateOutcome, IdentityFailure>,
    options: &[String],
    choices: &[Choice],
) -> CommandOutput {
    match result {
        Ok(outcome) => CommandOutput {
            exit_code: 0,
            stdout: reported(&outcome.report),
            stderr: warned(&outcome.warnings),
        },
        Err(failure) => CommandOutput::failure(1, &failure.report_with(options, choices)),
    }
}

/// What an update did.
fn reported(report: &UpdateReport) -> String {
    match report {
        UpdateReport::Unchanged => "The identity registry is up to date.\n".to_owned(),
        UpdateReport::Updated(changes) => {
            let mut out = format!("Updated the identity registry in {STATE_DIR}:\n");
            for (label, count) in [
                ("kept", changes.kept),
                ("continued", changes.continued.len()),
                ("allocated", changes.allocated.len()),
                ("restored", changes.restored.len()),
                ("retired", changes.retired.len()),
            ] {
                let _ = writeln!(out, "  {label:<10} {count}");
            }
            if !(changes.continued.is_empty()
                && changes.allocated.is_empty()
                && changes.restored.is_empty()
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
            for (id, place) in &changes.restored {
                let _ = writeln!(out, "restored   {id}  {place}");
            }
            for id in &changes.retired {
                let _ = writeln!(out, "retired    {id}");
            }
            out
        }
    }
}

/// The warnings an analysis gave, each at its place; nothing when it gave
/// none.
fn warned(warnings: &[Warning]) -> String {
    if warnings.is_empty() {
        return String::new();
    }
    let mut out = format!(
        "warning: the sources have {} diagnostic(s) that stop nothing:\n",
        warnings.len()
    );
    for warning in warnings {
        let _ = writeln!(out, "  {warning}");
    }
    out
}

fn init_help() -> String {
    concat!(
        "Usage: intlify init [options]\n",
        "\n",
        "Create the configuration file and an empty identity registry, and add a section for\n",
        "coding agents to AGENTS.md, without asking anything (experimental). Nothing is\n",
        "written over an existing configuration file or registry.\n",
        "\n",
        "Options:\n",
        "      --source-locale <locale>\n",
        "                             The locale UI text is written in (default: en).\n",
        "      --target-locale <locale>\n",
        "                             A locale to translate UI text into; repeat it for each.\n",
        "      --project <id>         The project's ID (default: the package.json name, else\n",
        "                             the directory's name).\n",
        "      --config <path>        The configuration file to create (default:\n",
        "                             intlify.config.json).\n",
        "      --no-agents            Leave AGENTS.md alone.\n",
        "  -h, --help                 Show help.\n"
    )
    .to_owned()
}

fn identity_init_help() -> String {
    concat!(
        "Usage: intlify identity init [options]\n",
        "\n",
        "Create an empty identity registry in .intlify/registry (experimental). `intlify init`\n",
        "does this too, after it writes the configuration file.\n",
        "\n",
        "Options:\n",
        "      --config <path>        Read this configuration file (default: intlify.config.json).\n",
        "      --profile <id>         Use this profile when the file declares several.\n",
        "  -h, --help                 Show help.\n"
    )
    .to_owned()
}

fn identity_update_help() -> String {
    concat!(
        "Usage: intlify identity update [options]\n",
        "\n",
        "Read the sources under src and give each new message an ID in .intlify/registry\n",
        "(experimental). Run it after editing UI text. It stops on blocking diagnostics, and\n",
        "where an edit may have moved a message it prints the `intlify identity confirm`\n",
        "commands to choose with. Warnings go to standard error.\n",
        "\n",
        "Options:\n",
        "      --config <path>        Read this configuration file (default: intlify.config.json).\n",
        "      --profile <id>         Use this profile when the file declares several.\n",
        "  -h, --help                 Show help.\n"
    )
    .to_owned()
}

fn identity_confirm_help() -> String {
    concat!(
        "Usage: intlify identity confirm <choice>... [options]\n",
        "\n",
        "Choose IDs for the declarations `intlify identity update` stopped at, and update in\n",
        "the same run (experimental). A place is path:line:column, as the update printed it.\n",
        "\n",
        "Choices:\n",
        "      --continue <place> --from <ID>\n",
        "                             Keep the ID through the edit to the declaration there.\n",
        "      --allocate <place>     Give the declaration there a new ID.\n",
        "      --restore <place> --from <ID>\n",
        "                             Give a retired ID back to the declaration there.\n",
        "      --reason <text>        Why, kept in the registry, after its choice.\n",
        "\n",
        "Options:\n",
        "      --config <path>        Read this configuration file (default: intlify.config.json).\n",
        "      --profile <id>         Use this profile when the file declares several.\n",
        "  -h, --help                 Show help.\n"
    )
    .to_owned()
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
        "  confirm                     Choose IDs for declarations, as your choice, and update.\n",
        "\n",
        "Options:\n",
        "      --continue <place>     For confirm: keep an ID through the edit to the declaration\n",
        "                             at path:line:column.\n",
        "      --allocate <place>     For confirm: give the declaration there a new ID.\n",
        "      --restore <place>      For confirm: give a retired ID back to the declaration there.\n",
        "      --from <ID>            For confirm: the ID kept or given back, after its --continue\n",
        "                             or --restore.\n",
        "      --reason <text>        For confirm: why, kept in the registry, after its choice.\n",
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
    use crate::place::Place;

    fn parse_identity(args: &[String]) -> Result<Parsed, String> {
        parse(args, None)
    }

    fn args(text: &str) -> Vec<String> {
        text.split_whitespace().map(str::to_owned).collect()
    }

    #[test]
    fn an_update_prints_what_it_did_and_warns_on_standard_error() {
        let warning = |line, reason: &str, explained: Option<(Option<&str>, &str, &str)>| Warning {
            place: Place {
                path: "src/search.ts".to_owned(),
                line,
                column: 17,
                text: "'record.name'".to_owned(),
            },
            reason: reason.to_owned(),
            explained: explained.map(|(about, meaning, fix)| crate::identity::Explained {
                about: about.map(str::to_owned),
                meaning: meaning.to_owned(),
                fix: fix.to_owned(),
            }),
        };
        let output = updated(
            Ok(UpdateOutcome {
                report: UpdateReport::Unchanged,
                warnings: vec![
                    warning(
                        4,
                        "attribute-value-dynamic",
                        Some((None, "It is kept.", "Wrap it.")),
                    ),
                    warning(
                        9,
                        "parameter-extra",
                        Some((Some("$size"), "It is extra.", "Remove it.")),
                    ),
                    warning(12, "the ja translation formats $count differently", None),
                ],
            }),
            &[],
            &[],
        );
        assert_eq!(output.exit_code, 0);
        assert_eq!(output.stdout, "The identity registry is up to date.\n");
        assert_eq!(
            output.stderr,
            concat!(
                "warning: the sources have 3 diagnostic(s) that stop nothing:\n",
                "  src/search.ts:4:17  'record.name'\n    attribute-value-dynamic: It is kept.\n    fix: Wrap it.\n",
                "  src/search.ts:9:17  'record.name'\n    parameter-extra ($size): It is extra.\n    fix: Remove it.\n",
                "  src/search.ts:12:17  'record.name'\n    the ja translation formats $count differently\n",
            )
        );
    }

    #[test]
    fn an_update_without_warnings_prints_nothing_on_standard_error() {
        let output = updated(
            Ok(UpdateOutcome {
                report: UpdateReport::Unchanged,
                warnings: vec![],
            }),
            &[],
            &[],
        );
        assert_eq!((output.exit_code, output.stderr.as_str()), (0, ""));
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
                choices: vec![],
            })
        );
        assert_eq!(
            parse_identity(&args("--profile=web-app init")),
            Ok(Parsed::Run {
                operation: Operation::Init,
                config: PathBuf::from(DEFAULT_CONFIG),
                profile: Some("web-app".to_owned()),
                choices: vec![],
            })
        );
        assert_eq!(parse_identity(&args("")), Ok(Parsed::Help(None)));
        assert_eq!(
            parse_identity(&args("update --help")),
            Ok(Parsed::Help(Some(Operation::Update)))
        );
        assert_eq!(
            parse_identity(&args("update --force -h")),
            Ok(Parsed::Help(Some(Operation::Update)))
        );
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
            (
                "confirm",
                "confirm needs a --continue, --allocate or --restore <place>",
            ),
            (
                "confirm --from 0a1b",
                "--from belongs after a --continue <place> or a --restore <place>",
            ),
            (
                "confirm --reason why",
                "--reason belongs after a --continue, --allocate or --restore <place>",
            ),
            (
                "confirm --continue src/a.ts:1:2",
                "--continue src/a.ts:1:2 needs a --from <ID>",
            ),
            (
                "confirm --restore src/a.ts:1:2",
                "--restore src/a.ts:1:2 needs a --from <ID>",
            ),
            (
                "confirm --continue src/a.ts:1:2 --from 0a1b --from 2c3d",
                "--from belongs after a --continue <place> or a --restore <place>",
            ),
            (
                "confirm --allocate src/a.ts:1:2 --from 0a1b",
                "--from belongs after a --continue <place> or a --restore <place>",
            ),
            (
                "confirm --continue src/a.ts:1:2 --from 0a1b --reason a --reason b",
                "--reason belongs after a --continue, --allocate or --restore <place>",
            ),
            ("confirm --allocate", "--allocate needs a value"),
            ("confirm --restore=", "--restore needs a value"),
            ("confirm --continue", "--continue needs a value"),
            (
                "confirm --continue= --from 0a1b",
                "--continue needs a value",
            ),
            (
                "update --continue src/a.ts:1:2 --from 0a1b",
                "--continue is only for `identity confirm`",
            ),
            (
                "update --allocate src/a.ts:1:2",
                "--allocate is only for `identity confirm`",
            ),
            (
                "--continue src/a.ts:1:2 --from 0a1b",
                "--continue is only for `identity confirm`",
            ),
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
    fn a_confirmation_reads_each_choice_with_its_from_and_reason() {
        let choice = |place: &str, from: &str, reason: Option<&str>| Choice {
            place: place.to_owned(),
            kind: ChoiceKind::Continue(from.to_owned()),
            reason: reason.map(str::to_owned),
        };
        assert_eq!(
            parse_identity(&args(
                "confirm --continue src/a.ts:1:2 --from 0a1b --reason=moved --continue=src/b.ts:3:4 --from=2c3d"
            )),
            Ok(Parsed::Run {
                operation: Operation::Confirm,
                config: PathBuf::from(DEFAULT_CONFIG),
                profile: None,
                choices: vec![
                    choice("src/a.ts:1:2", "0a1b", Some("moved")),
                    choice("src/b.ts:3:4", "2c3d", None),
                ],
            })
        );
    }

    #[test]
    fn a_confirmation_reads_allocations_and_restores_with_their_reasons() {
        assert_eq!(
            parse_identity(&args(
                "confirm --allocate src/a.ts:1:2 --reason new --restore=src/b.ts:3:4 --from 0a1b --allocate=src/c.ts:5:6"
            )),
            Ok(Parsed::Run {
                operation: Operation::Confirm,
                config: PathBuf::from(DEFAULT_CONFIG),
                profile: None,
                choices: vec![
                    Choice {
                        place: "src/a.ts:1:2".to_owned(),
                        kind: ChoiceKind::Allocate,
                        reason: Some("new".to_owned()),
                    },
                    Choice {
                        place: "src/b.ts:3:4".to_owned(),
                        kind: ChoiceKind::Restore("0a1b".to_owned()),
                        reason: None,
                    },
                    Choice {
                        place: "src/c.ts:5:6".to_owned(),
                        kind: ChoiceKind::Allocate,
                        reason: None,
                    },
                ],
            })
        );
    }

    #[test]
    fn each_choice_is_named_again_as_it_was_given() {
        let named = |kind, reason: Option<&str>| {
            Choice {
                place: "src/a.ts:1:2".to_owned(),
                kind,
                reason: reason.map(str::to_owned),
            }
            .options()
        };
        assert_eq!(
            named(ChoiceKind::Continue("0a1b".to_owned()), Some("moved")),
            [
                "--continue",
                "src/a.ts:1:2",
                "--from",
                "0a1b",
                "--reason=moved"
            ]
        );
        assert_eq!(
            named(ChoiceKind::Allocate, None),
            ["--allocate", "src/a.ts:1:2"]
        );
        assert_eq!(
            named(ChoiceKind::Restore("0a1b".to_owned()), None),
            ["--restore", "src/a.ts:1:2", "--from", "0a1b"]
        );
    }

    #[test]
    fn a_choice_named_again_reads_back_as_the_same_choice() {
        // A reason that reads like an option stays one reason.
        for reason in ["--help", "Wrapped in intent()", "-h"] {
            let choice = Choice {
                place: "src/a.ts:1:2".to_owned(),
                kind: ChoiceKind::Allocate,
                reason: Some(reason.to_owned()),
            };
            let mut line = vec!["confirm".to_owned()];
            line.extend(choice.options());
            assert_eq!(
                parse_identity(&line),
                Ok(Parsed::Run {
                    operation: Operation::Confirm,
                    config: PathBuf::from(DEFAULT_CONFIG),
                    profile: None,
                    choices: vec![choice],
                }),
                "{reason}"
            );
        }
    }

    #[test]
    fn a_suggested_command_reads_the_same_configuration_and_profile() {
        assert_eq!(
            suggested_options(Path::new("conf/intlify.config.json"), Some("web-app")),
            [
                "--config",
                "conf/intlify.config.json",
                "--profile",
                "web-app"
            ]
        );
    }

    #[test]
    fn the_default_configuration_is_not_named_again() {
        assert!(suggested_options(Path::new(DEFAULT_CONFIG), None).is_empty());
    }

    #[test]
    fn a_missing_configuration_fails_without_writing() {
        let dir = tempfile::tempdir().unwrap();
        let output = run(&args("identity init"), dir.path()).unwrap();
        assert_eq!(output.exit_code, 1);
        assert!(output.stderr.contains("intlify.config.json"));
        assert!(!dir.path().join(".intlify").exists());
    }

    #[test]
    fn each_identity_command_has_its_own_help() {
        let help = |line: &str| run(&args(line), Path::new(".")).unwrap();
        for (line, usage) in [
            ("identity --help", "Usage: intlify identity <command>"),
            ("identity init --help", "Usage: intlify identity init"),
            ("identity update -h", "Usage: intlify identity update"),
            (
                "identity confirm --help --allocate x",
                "Usage: intlify identity confirm",
            ),
            ("sync --help", "Usage: intlify sync"),
            ("import --help", "Usage: intlify import"),
            ("init --help --nonsense", "Usage: intlify init"),
            (
                "identity --profile init update --help",
                "Usage: intlify identity update",
            ),
            (
                "identity --config init --help",
                "Usage: intlify identity <command>",
            ),
            (
                "identity --profile --config init --help",
                "Usage: intlify identity <command>",
            ),
        ] {
            let output = help(line);
            assert_eq!(output.exit_code, 0, "{line}");
            assert!(
                output.stdout.starts_with(usage),
                "{line}: {}",
                output.stdout
            );
        }
    }

    #[test]
    fn init_reads_its_options_in_both_spellings() {
        assert_eq!(
            parse_init(&args("")).unwrap().unwrap(),
            Request {
                config: PathBuf::from(DEFAULT_CONFIG),
                project: None,
                source_locale: "en".to_owned(),
                target_locales: vec![],
                agents: true,
            }
        );
        assert_eq!(
            parse_init(&args(
                "--source-locale ja --target-locale en --target-locale=fr --project=storefront --config conf/intlify.json --no-agents"
            ))
            .unwrap()
            .unwrap(),
            Request {
                config: PathBuf::from("conf/intlify.json"),
                project: Some("storefront".to_owned()),
                source_locale: "ja".to_owned(),
                target_locales: vec!["en".to_owned(), "fr".to_owned()],
                agents: false,
            }
        );
        assert_eq!(parse_init(&args("--target-locale ja --help")), Ok(None));
        for (line, message) in [
            ("--target-locale", "--target-locale needs a value"),
            ("--project=", "--project needs a value"),
            (
                "--source-locale en --source-locale ja",
                "--source-locale is given twice",
            ),
            ("--no-agents=yes", "unknown option --no-agents"),
            ("--force", "unknown option --force"),
            // The one profile is `app`; it is renamed in the file.
            ("--profile web", "unknown option --profile"),
            ("now", "unexpected argument `now`"),
        ] {
            assert_eq!(parse_init(&args(line)), Err(message.to_owned()), "{line}");
        }
    }

    #[test]
    fn init_says_what_it_wrote_and_what_to_do_next() {
        let dir = tempfile::tempdir().unwrap();
        let output = run(&args("init --project mail --target-locale ja"), dir.path()).unwrap();
        assert_eq!((output.exit_code, output.stderr.as_str()), (0, ""));
        assert_eq!(
            output.stdout,
            concat!(
                "Created intlify.config.json with the profile `app`:\n",
                "  projectId               mail\n",
                "  selectionScope          mail.web\n",
                "  requestedLocales        en, ja\n",
                "  defaultRequestedLocale  en\n",
                "  defaultSourceLocale     en\n",
                "Created an empty identity registry in .intlify/registry.\n",
                "Created AGENTS.md with the Intlify section for coding agents.\n",
                "\n",
                "Next:\n",
                "  1. Add the plugin to the Vite configuration (Intlify builds only with Vite for now, Vite+ included):\n",
                "       import intlify from 'intlify/vite'\n",
                "       plugins: [intlify({ devUpdates: true })]\n",
                "  2. Write UI text in the source, as node_modules/intlify/README.md shows.\n",
                "  3. After editing UI text, run `intlify identity update`.\n",
                "  4. To translate, run `intlify sync`, fill each candidate in .intlify/work-set.json, and run `intlify import`.\n",
                "  5. Build with Vite. A build stops while a requested locale lacks a translation.\n",
            )
        );
        let again = run(&args("init"), dir.path()).unwrap();
        assert_eq!(again.exit_code, 1);
        assert!(
            again.stderr.starts_with("error: ")
                && again
                    .stderr
                    .contains("intlify.config.json already exists, so nothing was written"),
            "{}",
            again.stderr
        );
        let update = run(&args("identity update"), dir.path()).unwrap();
        assert_eq!(update.exit_code, 0, "{}", update.stderr);
    }

    #[test]
    fn init_names_another_configuration_in_what_to_do_next() {
        let dir = tempfile::tempdir().unwrap();
        let output = run(
            &args("init --project mail --config web.json --no-agents"),
            dir.path(),
        )
        .unwrap();
        assert_eq!(output.exit_code, 0, "{}", output.stderr);
        assert!(output
            .stdout
            .starts_with("Created web.json with the profile `app`:\n"));
        assert!(!output.stdout.contains("AGENTS.md"));
        assert!(output
            .stdout
            .contains("plugins: [intlify({ config: \"web.json\", devUpdates: true })]"));
        assert!(output
            .stdout
            .contains("run `intlify identity update --config web.json`"));
        assert!(output
            .stdout
            .contains("run `intlify sync --config web.json`, fill"));
        assert!(output
            .stdout
            .contains("run `intlify import --config web.json`"));
        assert!(!dir.path().join(AGENTS_FILE).exists());
    }

    #[test]
    fn init_reports_each_change_to_the_agents_file() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join(AGENTS_FILE), "# Rules\n").unwrap();
        let output = run(&args("init --project mail"), dir.path()).unwrap();
        assert!(
            output
                .stdout
                .contains("Added the Intlify section for coding agents to AGENTS.md.\n"),
            "{}",
            output.stdout
        );
        for (change, line) in [
            (
                AgentsChange::Updated,
                "Updated the Intlify section in AGENTS.md.\n",
            ),
            (
                AgentsChange::Unchanged,
                "AGENTS.md already has the Intlify section.\n",
            ),
        ] {
            let config = read_config(&dir.path().join(DEFAULT_CONFIG), None).unwrap();
            let text = initialized(
                Path::new(DEFAULT_CONFIG),
                &scaffold::Report {
                    config,
                    agents: Some(change),
                },
            );
            assert!(text.contains(line), "{text}");
        }
    }

    #[test]
    fn a_usage_error_of_init_shows_its_help() {
        let output = run(&args("init --force"), Path::new(".")).unwrap();
        assert_eq!(output.exit_code, 2);
        assert!(output
            .stderr
            .starts_with("error: unknown option --force\n\nUsage: intlify init"));
    }

    #[test]
    fn an_option_is_not_read_as_the_value_of_another() {
        for (line, message) in [
            ("update --config --profile web", "--config needs a value"),
            ("confirm --continue --from 0a1b", "--continue needs a value"),
            (
                "confirm --allocate src/a.ts:1:2 --reason --profile web",
                "--reason needs a value",
            ),
        ] {
            assert_eq!(
                parse_identity(&args(line)),
                Err(message.to_owned()),
                "{line}"
            );
        }
        for (line, message) in [
            ("--config --no-agents", "--config needs a value"),
            ("--project --target-locale ja", "--project needs a value"),
        ] {
            assert_eq!(parse_init(&args(line)), Err(message.to_owned()), "{line}");
        }
        assert_eq!(
            parse_init(&args("--config=-web.json"))
                .unwrap()
                .unwrap()
                .config,
            PathBuf::from("-web.json")
        );
        let dir = tempfile::tempdir().unwrap();
        let output = run(
            &args("init --project mail --config --no-agents"),
            dir.path(),
        )
        .unwrap();
        assert_eq!(output.exit_code, 2);
        assert!(
            output.stderr.starts_with("error: --config needs a value\n"),
            "{}",
            output.stderr
        );
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
    }

    #[test]
    fn a_suggested_command_quotes_what_the_shell_would_split() {
        let dir = tempfile::tempdir().unwrap();
        let line = |words: &str| {
            let mut line = args(words);
            line.extend(["--config".to_owned(), "web config.json".to_owned()]);
            line
        };
        let init = run(
            &line("init --project mail --target-locale ja --no-agents"),
            dir.path(),
        )
        .unwrap();
        assert_eq!(init.exit_code, 0, "{}", init.stderr);
        assert!(
            init.stdout
                .contains("run `intlify identity update --config 'web config.json'`"),
            "{}",
            init.stdout
        );
        assert!(
            init.stdout
                .contains("plugins: [intlify({ config: \"web config.json\", devUpdates: true })]"),
            "{}",
            init.stdout
        );
        std::fs::create_dir(dir.path().join("src")).unwrap();
        std::fs::write(
            dir.path().join("src/app.ts"),
            "import { intent } from 'intlify'\nexport const save = intent('Save')\n",
        )
        .unwrap();
        let update = run(&line("identity update"), dir.path()).unwrap();
        assert_eq!(update.exit_code, 0, "{}", update.stderr);
        let sync = run(&line("sync"), dir.path()).unwrap();
        assert_eq!(sync.exit_code, 0, "{}", sync.stderr);
        assert!(
            sync.stdout.ends_with(
                "Fill each candidate in MF2 and run `intlify import --config 'web config.json'`.\n"
            ),
            "{}",
            sync.stdout
        );
    }

    #[test]
    fn a_suggested_command_keeps_a_value_that_starts_with_a_dash() {
        let dir = tempfile::tempdir().unwrap();
        let init = run(
            &args("init --project mail --target-locale ja --config=-web.json --no-agents"),
            dir.path(),
        )
        .unwrap();
        assert_eq!(init.exit_code, 0, "{}", init.stderr);
        // The command it suggests runs as it is written.
        let suggested = init
            .stdout
            .split("run `intlify ")
            .nth(1)
            .and_then(|rest| rest.split('`').next())
            .unwrap();
        assert_eq!(suggested, "identity update --config=-web.json");
        std::fs::create_dir(dir.path().join("src")).unwrap();
        std::fs::write(
            dir.path().join("src/app.ts"),
            "import { intent } from 'intlify'\nexport const save = intent('Save')\n",
        )
        .unwrap();
        let update = run(&args(suggested), dir.path()).unwrap();
        assert_eq!(update.exit_code, 0, "{}", update.stderr);
        let sync = run(&args("sync --config=-web.json"), dir.path()).unwrap();
        assert_eq!(sync.exit_code, 0, "{}", sync.stderr);
        assert!(
            sync.stdout
                .ends_with("run `intlify import --config=-web.json`.\n"),
            "{}",
            sync.stdout
        );
        // A profile's ID is any name the file declares.
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join(DEFAULT_CONFIG),
            r#"{ "schemaVersion": "0", "profiles": { "-web": { "projectId": "mail", "selectionScope": "mail.web", "requestedLocales": ["en", "ja"], "defaultRequestedLocale": "en", "defaultSourceLocale": "en" } } }"#,
        )
        .unwrap();
        std::fs::create_dir(dir.path().join("src")).unwrap();
        std::fs::write(
            dir.path().join("src/app.ts"),
            "import { intent } from 'intlify'\nexport const save = intent('Save')\n",
        )
        .unwrap();
        for line in [
            "identity init --profile=-web",
            "identity update --profile=-web",
        ] {
            let output = run(&args(line), dir.path()).unwrap();
            assert_eq!(output.exit_code, 0, "{line}: {}", output.stderr);
        }
        let sync = run(&args("sync --profile=-web"), dir.path()).unwrap();
        assert_eq!(sync.exit_code, 0, "{}", sync.stderr);
        assert!(
            sync.stdout
                .ends_with("run `intlify import --profile=-web`.\n"),
            "{}",
            sync.stdout
        );
    }
}
