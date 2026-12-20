// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! The experimental `init`, `identity`, `sync`, `import` and `status`
//! commands, from command-line arguments to output text.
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

use serde_json::json;

use crate::config::read_config;
use crate::identity::{
    self, intlify_line, option_words, Choice, ChoiceKind, IdentityFailure, UpdateOutcome,
    UpdateReport, Warning,
};
use crate::project::STATE_DIR;
use crate::report::{self, Report};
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
/// `None`. `--reporter json`, before or after the command, makes it report
/// in one JSON document on standard output.
pub fn run(args: &[String], cwd: &Path) -> Option<CommandOutput> {
    let (reporter, args) = reporter_of(args);
    let (first, rest) = args.split_first()?;
    let help = match first.as_str() {
        "init" => init_help(),
        "identity" => identity_help(),
        "sync" => sync_help(),
        "import" => import_help(),
        "status" => status_help(),
        _ => return None,
    };
    let reporter = match reporter {
        Ok(reporter) => reporter,
        // The reporter is what is wrong, so the error is reported as text.
        Err(message) => return Some(usage(Reporter::Text, first, cwd, &message, &help)),
    };
    if first == "init" {
        return Some(init(rest, cwd, reporter));
    }
    let parsed = match first.as_str() {
        "identity" => parse(rest, None),
        "sync" => parse(rest, Some(Operation::Sync)),
        "import" => parse(rest, Some(Operation::Import)),
        _ => parse(rest, Some(Operation::Status)),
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
                reporter,
            )
        }
        Err(message) => usage(reporter, first, cwd, &message, &help),
    })
}

/// How a command reports.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Reporter {
    /// Sentences, on standard output and standard error.
    Text,
    /// One JSON document on standard output.
    Json,
}

/// The reporter `--reporter` names, wherever it is on the line, and the
/// arguments without it.
fn reporter_of(args: &[String]) -> (Result<Reporter, String>, Vec<String>) {
    let mut rest = Vec::with_capacity(args.len());
    let mut named = None;
    let (mut twice, mut missing) = (false, false);
    let mut iter = args.iter().peekable();
    while let Some(arg) = iter.next() {
        if arg == "--reporter" {
            match iter.next_if(|next| !next.starts_with('-')) {
                Some(value) => twice |= named.replace(value.clone()).is_some(),
                None => missing = true,
            }
        } else if let Some(value) = arg.strip_prefix("--reporter=") {
            twice |= named.replace(value.to_owned()).is_some();
        } else {
            rest.push(arg.clone());
        }
    }
    let reporter = if missing {
        Err("--reporter needs a value".to_owned())
    } else if twice {
        Err("--reporter is given twice".to_owned())
    } else {
        match named.as_deref() {
            None | Some("text") => Ok(Reporter::Text),
            Some("json") => Ok(Reporter::Json),
            Some(other) => Err(format!("--reporter takes text or json, not `{other}`")),
        }
    };
    (reporter, rest)
}

/// A usage error of `command`, run from `cwd`: with its help as text, or as
/// a JSON report.
fn usage(
    reporter: Reporter,
    command: &str,
    cwd: &Path,
    message: &str,
    help: &str,
) -> CommandOutput {
    match reporter {
        Reporter::Text => CommandOutput {
            exit_code: 2,
            stdout: String::new(),
            stderr: format!("error: {message}\n\n{help}"),
        },
        Reporter::Json => {
            let mut report = Report::new(command, cwd);
            report.summary = json!({ "status": "error" });
            report.errors.push(report::usage_error(message));
            reported_json(2, &report)
        }
    }
}

/// `report` as the output of a command that ended with `exit_code`.
fn reported_json(exit_code: i32, report: &Report) -> CommandOutput {
    CommandOutput {
        exit_code,
        stdout: report.line(),
        stderr: String::new(),
    }
}

/// The directory of the configuration file at `config`, which a JSON report
/// names as the project root.
fn root_of(config: &Path) -> PathBuf {
    config
        .parent()
        .map_or_else(|| PathBuf::from("."), Path::to_path_buf)
}

/// Run `intlify init` with `args`, the arguments after the command, from
/// `cwd`.
fn init(args: &[String], cwd: &Path, reporter: Reporter) -> CommandOutput {
    let request = match parse_init(args) {
        Ok(Some(request)) => request,
        Ok(None) => return CommandOutput::success(init_help()),
        Err(message) => return usage(reporter, "init", cwd, &message, &init_help()),
    };
    let config = request.config.clone();
    let written = Request {
        config: cwd.join(&request.config),
        ..request
    };
    let outcome = scaffold::scaffold(&written);
    if reporter == Reporter::Text {
        return match outcome {
            Ok(report) => CommandOutput::success(initialized(&config, &report)),
            Err(failure) => CommandOutput::failure(1, &failure.to_string()),
        };
    }
    let mut report = Report::new("init", &root_of(&written.config));
    match outcome {
        Ok(done) => {
            report.results.push(initialized_json(&config, &done));
            reported_json(0, &report)
        }
        Err(failure) => {
            let (error, diagnostics) = report::scaffold_error(&failure);
            report.summary = json!({ "status": "error" });
            report.errors.push(error);
            report.diagnostics = diagnostics;
            reported_json(1, &report)
        }
    }
}

/// What `intlify init` wrote, and what to do next, as a JSON result.
fn initialized_json(config: &Path, done: &scaffold::Report) -> serde_json::Value {
    let project = &done.config;
    let options = suggested_options(config, None);
    let command = |words: &[&str]| -> Vec<String> {
        let mut command: Vec<String> = std::iter::once("intlify")
            .chain(words.iter().copied())
            .map(str::to_owned)
            .collect();
        command.extend(options.iter().cloned());
        command
    };
    json!({
        "config": config.display().to_string(),
        "profile": project.profile,
        "projectId": project.owner.identity().as_str(),
        "selectionScope": project.scope.as_str(),
        "requestedLocales": project.requested_locales,
        "defaultRequestedLocale": project.default_requested_locale,
        "defaultSourceLocale": project.default_source_locale,
        "registry": STATE_DIR,
        "agents": done.agents.map(|change| match change {
            AgentsChange::Created => "created",
            AgentsChange::Added => "added",
            AgentsChange::Updated => "updated",
            AgentsChange::Unchanged => "unchanged",
        }),
        "next": {
            "plugin": plugin_call(config),
            "commands": [
                command(&["identity", "update"]),
                command(&["sync"]),
                command(&["import"]),
            ],
        },
    })
}

/// The call that adds the plugin, reading the configuration file `config`.
fn plugin_call(config: &Path) -> String {
    if config == Path::new(DEFAULT_CONFIG) {
        "intlify({ devUpdates: true })".to_owned()
    } else {
        format!(
            "intlify({{ config: {}, devUpdates: true }})",
            serde_json::Value::String(config.display().to_string())
        )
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
    let plugin = plugin_call(config);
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
    Status,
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
    reporter: Reporter,
) -> CommandOutput {
    if reporter == Reporter::Json {
        return execute_json(operation, config_path, profile, choices, options);
    }
    let config = match read_config(config_path, profile) {
        Ok(config) => config,
        Err(failure) => return CommandOutput::failure(1, &failure.to_string()),
    };
    match operation {
        Operation::Init => match identity::init(&config) {
            Ok(_) => CommandOutput::success(format!(
                "Created an empty identity registry in {STATE_DIR}.\n"
            )),
            Err(failure) => CommandOutput::failure(1, &failure.report_with(options, &[])),
        },
        Operation::Update => updated(identity::update(&config), options, &[]),
        // Nothing of a stopped confirmation is kept, so the commands it
        // suggests name these choices again, but for any it refused.
        Operation::Confirm => updated(identity::confirm(&config, choices), options, choices),
        Operation::Sync => match sync::sync(&config) {
            Ok(synced) => CommandOutput::success(synced_text(&synced, options)),
            Err(failure) => CommandOutput::failure(1, &failure.report_with(options)),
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
            Err(failure) => CommandOutput::failure(1, &failure.report_with(options)),
        },
        Operation::Status => match sync::list(&config) {
            Ok((messages, warnings)) => CommandOutput {
                exit_code: 0,
                stdout: listed_text(&messages, options),
                stderr: warned(&warnings),
            },
            Err(failure) => CommandOutput::failure(1, &failure.report_with(options)),
        },
    }
}

/// What a sync wrote, what it kept of the filled candidates before it, and
/// what to do next; the command it suggests carries `options`.
fn synced_text(synced: &sync::Synced, options: &[String]) -> String {
    let mut out = if synced.items == 0 {
        "Every requested locale is translated; there is no work set to fill.\n".to_owned()
    } else {
        format!(
            "Wrote {} untranslated message(s) to {WORK_SET}.\n",
            synced.items
        )
    };
    if synced.kept > 0 {
        let _ = writeln!(
            out,
            "Kept {} filled candidate(s) from the work set that was there.",
            synced.kept
        );
    }
    if synced.dropped > 0 {
        let _ = writeln!(
            out,
            "Dropped {} filled candidate(s) whose message changed or needs no translation now.",
            synced.dropped
        );
    }
    if synced.items > 0 {
        let _ = writeln!(
            out,
            "Fill each candidate in MF2 and run `{}`.",
            intlify_line("import", options)
        );
    }
    out
}

/// Each message with the state of its translations, and whether any lacks
/// a current one; the commands it suggests carry `options`, so they read the
/// same configuration and profile.
fn listed_text(messages: &[sync::Listed], options: &[String]) -> String {
    if messages.is_empty() {
        return "The sources declare no message.\n".to_owned();
    }
    let mut out = format!("{} message(s) in the sources:\n", messages.len());
    let mut lacking = 0;
    for listed in messages {
        let message = &listed.message;
        let states = listed
            .locales
            .iter()
            .map(|(locale, state)| format!("{locale} {}", state.as_str()))
            .collect::<Vec<_>>()
            .join(", ");
        let _ = writeln!(
            out,
            "  {}  {}\n    {}  {states}",
            message.place, message.text, message.intent_id
        );
        if listed.locales.iter().any(|(_, state)| {
            !matches!(
                state,
                sync::LocaleState::Source | sync::LocaleState::Translated
            )
        }) {
            lacking += 1;
        }
    }
    if lacking == 0 {
        out.push_str("Every message has a current translation in each requested locale.\n");
    } else {
        let _ = writeln!(
            out,
            "{lacking} message(s) lack a current translation; run `{}`, fill each candidate in {WORK_SET}, and run `{}`.",
            intlify_line("sync", options),
            intlify_line("import", options)
        );
    }
    out
}

/// Run `operation` as `execute` does, reporting in one JSON document.
fn execute_json(
    operation: Operation,
    config_path: &Path,
    profile: Option<&str>,
    choices: &[Choice],
    options: &[String],
) -> CommandOutput {
    let name = match operation {
        Operation::Init => "identity init",
        Operation::Update => "identity update",
        Operation::Confirm => "identity confirm",
        Operation::Sync => "sync",
        Operation::Import => "import",
        Operation::Status => "status",
    };
    let mut report = Report::new(name, &root_of(config_path));
    let failed = |mut report: Report, error: serde_json::Value, diagnostics| {
        report.summary = json!({ "status": "error" });
        report.errors.push(error);
        report.diagnostics = diagnostics;
        reported_json(1, &report)
    };
    let config = match read_config(config_path, profile) {
        Ok(config) => config,
        Err(failure) => return failed(report, report::config_error(&failure), Vec::new()),
    };
    match operation {
        Operation::Init => match identity::init(&config) {
            Ok(_) => {
                report.summary = json!({ "status": "ok", "registry": STATE_DIR });
                reported_json(0, &report)
            }
            Err(failure) => {
                let (error, diagnostics) = report::identity_error(&failure, options, &[]);
                failed(report, error, diagnostics)
            }
        },
        Operation::Update | Operation::Confirm => {
            let taken = if operation == Operation::Confirm {
                choices
            } else {
                &[]
            };
            let result = if operation == Operation::Confirm {
                identity::confirm(&config, choices)
            } else {
                identity::update(&config)
            };
            match result {
                Ok(outcome) => {
                    report.summary = updated_summary(&outcome.report);
                    report.results = changes(&outcome.report);
                    report.diagnostics = outcome
                        .warnings
                        .iter()
                        .map(|warning| {
                            report::diagnostic(
                                "warning",
                                &warning.place,
                                &warning.reason,
                                warning.explained.as_ref(),
                            )
                        })
                        .collect();
                    reported_json(0, &report)
                }
                Err(failure) => {
                    let (error, diagnostics) = report::identity_error(&failure, options, taken);
                    failed(report, error, diagnostics)
                }
            }
        }
        Operation::Sync => match sync::sync(&config) {
            Ok(synced) => {
                report.summary = json!({
                    "status": "ok",
                    "items": synced.items,
                    "kept": synced.kept,
                    "dropped": synced.dropped,
                    "workSet": (synced.items > 0).then_some(WORK_SET),
                });
                reported_json(0, &report)
            }
            Err(failure) => {
                let (error, diagnostics) = report::sync_error(&failure, options);
                failed(report, error, diagnostics)
            }
        },
        Operation::Import => match sync::import(&config) {
            Ok(imported) => {
                report.summary = json!({ "status": "ok", "imported": imported.count });
                report.diagnostics = imported
                    .warnings
                    .iter()
                    .map(|warning| {
                        json!({
                            "severity": "warning",
                            "code": null,
                            "about": null,
                            "message": warning,
                            "fix": null,
                            "place": null,
                        })
                    })
                    .collect();
                reported_json(0, &report)
            }
            Err(failure) => {
                let (error, diagnostics) = report::sync_error(&failure, options);
                failed(report, error, diagnostics)
            }
        },
        Operation::Status => match sync::list(&config) {
            Ok((messages, warnings)) => {
                report.summary = listed_summary(&messages);
                report.results = messages.iter().map(listed_json).collect();
                report.diagnostics = warnings
                    .iter()
                    .map(|warning| {
                        report::diagnostic(
                            "warning",
                            &warning.place,
                            &warning.reason,
                            warning.explained.as_ref(),
                        )
                    })
                    .collect();
                reported_json(0, &report)
            }
            Err(failure) => {
                let (error, diagnostics) = report::sync_error(&failure, options);
                failed(report, error, diagnostics)
            }
        },
    }
}

/// How many messages there are, and how many of their translations are in
/// each state, as a JSON summary.
fn listed_summary(messages: &[sync::Listed]) -> serde_json::Value {
    let count = |wanted: sync::LocaleState| {
        messages
            .iter()
            .flat_map(|listed| listed.locales.iter())
            .filter(|(_, state)| *state == wanted)
            .count()
    };
    json!({
        "status": "ok",
        "messages": messages.len(),
        "translated": count(sync::LocaleState::Translated),
        "missing": count(sync::LocaleState::Missing),
        "stale": count(sync::LocaleState::Stale),
        "invalid": count(sync::LocaleState::Invalid),
    })
}

/// One message, its place, and the state of its translation into each
/// requested locale, as a JSON result.
fn listed_json(listed: &sync::Listed) -> serde_json::Value {
    let message = &listed.message;
    let mut parts = message.place.rsplitn(3, ':');
    let (column, line, path) = (parts.next(), parts.next(), parts.next());
    let number = |part: Option<&str>| part.and_then(|part| part.parse::<usize>().ok());
    let mut locales = serde_json::Map::new();
    for (locale, state) in &listed.locales {
        locales.insert(locale.clone(), json!(state.as_str()));
    }
    json!({
        "id": message.intent_id,
        "revision": message.revision,
        "place": {
            "path": path,
            "line": number(line),
            "column": number(column),
            "text": message.text,
        },
        "source": message.mf2_source,
        "usage": message.usage,
        "locales": locales,
    })
}

/// What an update did, as a JSON summary: its status, and how many of each
/// change it made.
fn updated_summary(report: &UpdateReport) -> serde_json::Value {
    match report {
        UpdateReport::Unchanged => json!({ "status": "unchanged" }),
        UpdateReport::Updated(changes) => json!({
            "status": "updated",
            "kept": changes.kept,
            "continued": changes.continued.len(),
            "allocated": changes.allocated.len(),
            "restored": changes.restored.len(),
            "retired": changes.retired.len(),
        }),
    }
}

/// Each ID an update continued, allocated, restored or retired, with the
/// place of its declaration.
fn changes(report: &UpdateReport) -> Vec<serde_json::Value> {
    let UpdateReport::Updated(changes) = report else {
        return Vec::new();
    };
    let placed = |change: &str, list: &[(String, crate::place::Place)]| -> Vec<serde_json::Value> {
        list.iter()
            .map(|(id, at)| json!({ "change": change, "id": id, "place": report::place(at) }))
            .collect()
    };
    let mut results = placed("continued", &changes.continued);
    results.extend(placed("allocated", &changes.allocated));
    results.extend(placed("restored", &changes.restored));
    results.extend(
        changes
            .retired
            .iter()
            .map(|id| json!({ "change": "retired", "id": id, "place": null })),
    );
    results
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
        "      --reporter <text|json> Report as text, or as one JSON document on standard output.\n",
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
        "      --reporter <text|json> Report as text, or as one JSON document on standard output.\n",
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
        "      --reporter <text|json> Report as text, or as one JSON document on standard output.\n",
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
        "      --reporter <text|json> Report as text, or as one JSON document on standard output.\n",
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
        "      --reporter <text|json> Report as text, or as one JSON document on standard output.\n",
        "  -h, --help                 Show help.\n"
    )
    .to_owned()
}

fn status_help() -> String {
    concat!(
        "Usage: intlify status [options]\n",
        "\n",
        "Show each message the sources declare, where it is, its ID, and the state of its\n",
        "translation into each requested locale: source, translated, missing, stale (only an\n",
        "earlier revision is translated), or invalid. Nothing is written (experimental).\n",
        "\n",
        "Options:\n",
        "      --config <path>        Read this configuration file (default: intlify.config.json).\n",
        "      --profile <id>         Use this profile when the file declares several.\n",
        "      --reporter <text|json> Report as text, or as one JSON document on standard output.\n",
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
        "      --reporter <text|json> Report as text, or as one JSON document on standard output.\n",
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
        "      --reporter <text|json> Report as text, or as one JSON document on standard output.\n",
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

    /// The one JSON document `output` holds on standard output.
    fn json_of(output: &CommandOutput) -> serde_json::Value {
        assert!(output.stderr.is_empty(), "{}", output.stderr);
        assert_eq!(output.stdout.matches('\n').count(), 1, "{}", output.stdout);
        serde_json::from_str(&output.stdout).unwrap()
    }

    #[test]
    fn the_reporter_is_read_before_or_after_the_command() {
        assert_eq!(
            reporter_of(&args("--reporter json sync")),
            (Ok(Reporter::Json), args("sync"))
        );
        assert_eq!(
            reporter_of(&args("sync --reporter=json --profile web")),
            (Ok(Reporter::Json), args("sync --profile web"))
        );
        assert_eq!(
            reporter_of(&args("sync")),
            (Ok(Reporter::Text), args("sync"))
        );
        assert_eq!(
            reporter_of(&args("sync --reporter text")).0,
            Ok(Reporter::Text)
        );
        // The value of another option is never read as an option, and an
        // option is never read as the value of another.
        let line = "identity confirm --allocate src/a.ts:1:1 --reason=--reporter";
        assert_eq!(reporter_of(&args(line)), (Ok(Reporter::Text), args(line)));
        assert_eq!(
            reporter_of(&args("sync --profile --reporter json")),
            (Ok(Reporter::Json), args("sync --profile"))
        );
        for (line, message) in [
            ("sync --reporter", "--reporter needs a value"),
            ("sync --reporter --profile web", "--reporter needs a value"),
            (
                "--reporter json sync --reporter json",
                "--reporter is given twice",
            ),
            (
                "sync --reporter xml",
                "--reporter takes text or json, not `xml`",
            ),
        ] {
            assert_eq!(
                reporter_of(&args(line)).0,
                Err(message.to_owned()),
                "{line}"
            );
        }
    }

    #[test]
    fn a_usage_error_is_reported_by_the_reporter_unless_the_reporter_is_wrong() {
        let dir = tempfile::tempdir().unwrap();
        let output = run(&args("--reporter json sync --force"), dir.path()).unwrap();
        assert_eq!(output.exit_code, 2);
        let report = json_of(&output);
        assert_eq!(report["command"], "sync");
        assert_eq!(report["summary"], json!({ "status": "error" }));
        assert_eq!(
            report["errors"],
            json!([{ "kind": "usage", "code": "invalid_arguments", "message": "unknown option --force" }])
        );
        let output = run(&args("init --force --reporter json"), dir.path()).unwrap();
        assert_eq!(
            (output.exit_code, json_of(&output)["command"].clone()),
            (2, json!("init"))
        );
        let output = run(&args("sync --reporter xml"), dir.path()).unwrap();
        assert_eq!(output.exit_code, 2);
        assert!(output
            .stderr
            .starts_with("error: --reporter takes text or json, not `xml`\n\nUsage: intlify sync"));
        // Help stays text.
        let output = run(&args("--reporter json identity update --help"), dir.path()).unwrap();
        assert!(output.stdout.starts_with("Usage: intlify identity update"));
    }

    #[test]
    fn each_command_reports_in_one_json_document() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("src")).unwrap();
        let unit = |text: &str| {
            std::fs::write(
                dir.path().join("src/app.ts"),
                format!("export function render(name: string): void {{\n  const heading = document.querySelector('#heading')!\n  heading.textContent = {text}\n}}\n"),
            )
            .unwrap();
        };
        unit("'Team inbox'");
        let json = |line: &str| json_of(&run(&args(line), dir.path()).unwrap());

        let init = json("init --project mail --target-locale ja --no-agents --reporter json");
        let root = std::path::absolute(dir.path())
            .unwrap()
            .display()
            .to_string()
            .replace('\\', "/");
        assert_eq!(init["projectRoot"], root);
        assert_eq!(
            (init["command"].clone(), init["summary"].clone()),
            (json!("init"), json!({ "status": "ok" }))
        );
        let result = &init["results"][0];
        assert_eq!(result["projectId"], "mail");
        assert_eq!(result["requestedLocales"], json!(["en", "ja"]));
        assert_eq!(result["agents"], serde_json::Value::Null);
        assert_eq!(result["registry"], ".intlify/registry");
        assert_eq!(
            result["next"]["commands"],
            json!([
                ["intlify", "identity", "update"],
                ["intlify", "sync"],
                ["intlify", "import"]
            ])
        );
        let again = run(&args("init --reporter json"), dir.path()).unwrap();
        assert_eq!(again.exit_code, 1);
        let again = json_of(&again);
        assert_eq!(again["summary"], json!({ "status": "error" }));
        assert_eq!(again["errors"][0]["code"], "config_exists");

        let early = run(&args("sync --reporter json"), dir.path()).unwrap();
        assert_eq!(
            json_of(&early)["errors"][0]["code"],
            "identity_update_required"
        );
        let update = json("--reporter json identity update");
        assert_eq!(update["command"], "identity update");
        assert_eq!(
            update["summary"],
            json!({ "status": "updated", "kept": 0, "continued": 0, "allocated": 1, "restored": 0, "retired": 0 })
        );
        assert_eq!(update["results"][0]["change"], "allocated");
        assert_eq!(update["results"][0]["place"]["path"], "src/app.ts");
        assert_eq!(
            json("identity update --reporter json")["summary"],
            json!({ "status": "unchanged" })
        );

        assert_eq!(
            json("sync --reporter json")["summary"],
            json!({ "status": "ok", "items": 1, "kept": 0, "dropped": 0, "workSet": ".intlify/work-set.json" })
        );
        let import = run(&args("import --reporter json"), dir.path()).unwrap();
        assert_eq!(import.exit_code, 1);
        let import = json_of(&import);
        assert_eq!(import["errors"][0]["kind"], "import");
        assert_eq!(import["errors"][0]["code"], "candidates_rejected");
        let problem = &import["errors"][0]["details"]["problems"][0];
        assert_eq!(
            (problem["problem"].clone(), problem["locale"].clone()),
            (json!("invalid"), json!("ja"))
        );
        assert_eq!(problem["reason"], "the candidate is empty");
        // An item left out, and one no message asks for, are named too.
        let path = dir.path().join(WORK_SET);
        let mut work: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        let mut stray = work.clone();
        stray["items"][0]["intentId"] = json!("0".repeat(32));
        stray["items"][0]["candidate"] = json!("受信トレイ");
        std::fs::write(&path, stray.to_string()).unwrap();
        let refused = json_of(&run(&args("import --reporter json"), dir.path()).unwrap());
        let problems: Vec<serde_json::Value> = refused["errors"][0]["details"]["problems"]
            .as_array()
            .unwrap()
            .iter()
            .map(|problem| problem["problem"].clone())
            .collect();
        assert_eq!(problems, [json!("missing"), json!("unsolicited")]);
        // Fill the work set, and the import takes it.
        work["items"][0]["candidate"] = json!("受信トレイ");
        std::fs::write(&path, work.to_string()).unwrap();
        assert_eq!(
            json("import --reporter json")["summary"],
            json!({ "status": "ok", "imported": 1 })
        );
        assert_eq!(
            json("sync --reporter json")["summary"],
            json!({ "status": "ok", "items": 0, "kept": 0, "dropped": 0, "workSet": null })
        );
        let missing = run(&args("import --reporter json"), dir.path()).unwrap();
        assert_eq!(json_of(&missing)["errors"][0]["code"], "io_failed");
        std::fs::write(&path, "{").unwrap();
        let unreadable = run(&args("import --reporter json"), dir.path()).unwrap();
        assert_eq!(
            json_of(&unreadable)["errors"][0]["code"],
            "work_set_unreadable"
        );
        std::fs::remove_file(&path).unwrap();

        // A warning is a diagnostic of its own severity.
        unit("'Team inbox'\n  heading.title = name");
        let warned = json("identity update --reporter json");
        assert_eq!(warned["summary"]["status"], "updated");
        assert_eq!(warned["diagnostics"][0]["severity"], "warning");
        assert_eq!(warned["diagnostics"][0]["code"], "attribute-value-dynamic");

        unit("'Hello, ' + name");
        let blocked = run(&args("identity update --reporter json"), dir.path()).unwrap();
        assert_eq!(blocked.exit_code, 1);
        let blocked = json_of(&blocked);
        assert_eq!(blocked["errors"][0]["code"], "blocking_diagnostics");
        assert_eq!(blocked["diagnostics"][0]["severity"], "error");
        assert_eq!(blocked["diagnostics"][0]["code"], "sink-value-dynamic");
        assert_eq!(blocked["diagnostics"][0]["place"]["line"], 3);
        assert!(blocked["diagnostics"][0]["fix"]
            .as_str()
            .unwrap()
            .contains("`intent("));
    }

    #[test]
    fn a_configuration_problem_is_reported_in_json_with_its_problems() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join(DEFAULT_CONFIG), "{}").unwrap();
        let output = run(&args("sync --reporter json"), dir.path()).unwrap();
        assert_eq!(output.exit_code, 1);
        let report = json_of(&output);
        assert_eq!(report["summary"], json!({ "status": "error" }));
        assert_eq!(report["errors"][0]["code"], "config_invalid");
        assert_eq!(
            report["errors"][0]["details"]["problems"]
                .as_array()
                .map(Vec::len),
            Some(2)
        );
        let output = run(&args("identity init --reporter json"), dir.path()).unwrap();
        assert_eq!(json_of(&output)["command"], "identity init");
    }

    #[test]
    fn init_names_what_it_did_to_the_agents_file_in_json() {
        let dir = tempfile::tempdir().unwrap();
        let output = run(&args("init --project mail --reporter json"), dir.path()).unwrap();
        assert_eq!(json_of(&output)["results"][0]["agents"], "created");
        let config = read_config(&dir.path().join(DEFAULT_CONFIG), None).unwrap();
        for (change, name) in [
            (AgentsChange::Added, "added"),
            (AgentsChange::Updated, "updated"),
            (AgentsChange::Unchanged, "unchanged"),
        ] {
            let result = initialized_json(
                Path::new(DEFAULT_CONFIG),
                &scaffold::Report {
                    config: config.clone(),
                    agents: Some(change),
                },
            );
            assert_eq!(result["agents"], name);
        }
    }

    #[test]
    fn identity_init_reports_the_registry_it_made_and_what_stops_it() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join(DEFAULT_CONFIG),
            r#"{ "schemaVersion": "0", "profiles": { "app": { "projectId": "mail", "selectionScope": "mail.web", "requestedLocales": ["en"], "defaultRequestedLocale": "en", "defaultSourceLocale": "en" } } }"#,
        )
        .unwrap();
        let before = run(&args("sync --reporter json"), dir.path()).unwrap();
        assert_eq!(json_of(&before)["errors"][0]["code"], "registry_absent");
        let made = run(&args("identity init --reporter json"), dir.path()).unwrap();
        assert_eq!(made.exit_code, 0);
        assert_eq!(
            json_of(&made)["summary"],
            json!({ "status": "ok", "registry": ".intlify/registry" })
        );
        let again = run(&args("identity init --reporter json"), dir.path()).unwrap();
        assert_eq!(again.exit_code, 1);
        assert_eq!(json_of(&again)["errors"][0]["code"], "registry_exists");
    }

    #[test]
    fn each_change_of_an_update_is_a_result_with_its_place() {
        let at = |line| crate::place::Place {
            path: "src/app.ts".to_owned(),
            line,
            column: 3,
            text: "'a'".to_owned(),
        };
        let report = UpdateReport::Updated(crate::identity::Changes {
            kept: 4,
            continued: vec![("c".to_owned(), at(1))],
            allocated: vec![("a".to_owned(), at(2))],
            restored: vec![("r".to_owned(), at(3))],
            retired: vec!["x".to_owned()],
        });
        assert_eq!(
            updated_summary(&report),
            json!({ "status": "updated", "kept": 4, "continued": 1, "allocated": 1, "restored": 1, "retired": 1 })
        );
        let place =
            |line| json!({ "path": "src/app.ts", "line": line, "column": 3, "text": "'a'" });
        assert_eq!(
            changes(&report),
            [
                json!({ "change": "continued", "id": "c", "place": place(1) }),
                json!({ "change": "allocated", "id": "a", "place": place(2) }),
                json!({ "change": "restored", "id": "r", "place": place(3) }),
                json!({ "change": "retired", "id": "x", "place": null }),
            ]
        );
        assert!(changes(&UpdateReport::Unchanged).is_empty());
    }

    #[test]
    fn status_shows_each_message_and_the_state_of_its_translations() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("src")).unwrap();
        let unit = |text: &str| {
            std::fs::write(
                dir.path().join("src/app.ts"),
                format!("export function render(): void {{\n  const heading = document.querySelector('#heading')!\n  heading.textContent = {text}\n}}\n"),
            )
            .unwrap();
        };
        unit("'Team inbox'");
        let quiet = |line: &str| {
            let output = run(&args(line), dir.path()).unwrap();
            assert_eq!(output.exit_code, 0, "{line}: {}", output.stderr);
        };
        quiet("init --project mail --target-locale ja --no-agents");
        let before = run(&args("status"), dir.path()).unwrap();
        assert_eq!(before.exit_code, 1);
        assert!(
            before.stderr.contains("run `intlify identity update`"),
            "{}",
            before.stderr
        );
        quiet("identity update");
        let status = run(&args("status"), dir.path()).unwrap();
        assert_eq!((status.exit_code, status.stderr.as_str()), (0, ""));
        let lines: Vec<&str> = status.stdout.lines().collect();
        assert_eq!(lines[0], "1 message(s) in the sources:");
        assert_eq!(lines[1], "  src/app.ts:3:25  'Team inbox'");
        assert!(
            lines[2].ends_with("  en source, ja missing"),
            "{}",
            lines[2]
        );
        assert!(lines[3].starts_with("1 message(s) lack a current translation; run `intlify sync`"));
        // The commands it suggests read the same configuration.
        std::fs::copy(dir.path().join(DEFAULT_CONFIG), dir.path().join("web.json")).unwrap();
        let configured = run(&args("status --config web.json"), dir.path()).unwrap();
        assert!(
            configured.stdout.ends_with(
                "run `intlify sync --config web.json`, fill each candidate in .intlify/work-set.json, and run `intlify import --config web.json`.\n"
            ),
            "{}",
            configured.stdout
        );

        quiet("sync");
        let path = dir.path().join(WORK_SET);
        let mut work: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        work["items"][0]["candidate"] = json!("受信トレイ");
        std::fs::write(&path, work.to_string()).unwrap();
        quiet("import");
        let status = run(&args("status"), dir.path()).unwrap();
        assert!(
            status.stdout.contains(", ja translated\n"),
            "{}",
            status.stdout
        );
        assert!(status
            .stdout
            .ends_with("Every message has a current translation in each requested locale.\n"));

        // A translation edited by hand that a build refuses is invalid.
        let store = dir.path().join(".intlify/store/ja.json");
        let text = std::fs::read_to_string(&store).unwrap();
        std::fs::write(&store, text.replace("受信トレイ", "{$missing}")).unwrap();
        let invalid = json_of(&run(&args("status --reporter json"), dir.path()).unwrap());
        assert_eq!(
            invalid["results"][0]["locales"],
            json!({ "en": "source", "ja": "invalid" })
        );
        assert_eq!(
            (
                invalid["summary"]["invalid"].clone(),
                invalid["summary"]["translated"].clone()
            ),
            (json!(1), json!(0))
        );
        std::fs::write(&store, text).unwrap();

        unit("'Team inbox!'");
        quiet("identity update");
        let text = run(&args("status"), dir.path()).unwrap();
        assert!(text.stdout.contains(", ja stale\n"), "{}", text.stdout);
        assert!(
            text.stdout
                .contains("1 message(s) lack a current translation;"),
            "{}",
            text.stdout
        );
        let stale = json_of(&run(&args("status --reporter json"), dir.path()).unwrap());
        assert_eq!(stale["command"], "status");
        assert_eq!(
            stale["summary"],
            json!({ "status": "ok", "messages": 1, "translated": 0, "missing": 0, "stale": 1, "invalid": 0 })
        );
        let result = &stale["results"][0];
        assert_eq!(result["locales"], json!({ "en": "source", "ja": "stale" }));
        assert_eq!(
            result["place"],
            json!({ "path": "src/app.ts", "line": 3, "column": 25, "text": "'Team inbox!'" })
        );
        assert_eq!(result["source"], "{{Team inbox!}}");
        assert_eq!(result["usage"], "text-content");

        // It gives the warnings of the analysis too.
        unit("'Team inbox!'\n  heading.innerHTML = 'Read the <b>docs</b>'");
        quiet("identity update");
        let warned = run(&args("status"), dir.path()).unwrap();
        assert!(
            warned.stderr.contains("text-unfollowed"),
            "{}",
            warned.stderr
        );
        let warned = json_of(&run(&args("status --reporter json"), dir.path()).unwrap());
        assert_eq!(warned["diagnostics"][0]["code"], "text-unfollowed");
    }

    #[test]
    fn sync_keeps_each_filled_candidate_whose_message_did_not_change() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("src")).unwrap();
        let unit = |save: &str| {
            std::fs::write(
                dir.path().join("src/app.ts"),
                format!("export function render(): void {{\n  const heading = document.querySelector('#heading')!\n  heading.textContent = 'Team inbox'\n  const save = document.querySelector('#save')!\n  save.textContent = {save}\n}}\n"),
            )
            .unwrap();
        };
        unit("'Save'");
        let quiet = |line: &str| {
            let output = run(&args(line), dir.path()).unwrap();
            assert_eq!(output.exit_code, 0, "{line}: {}", output.stderr);
            output
        };
        quiet("init --project mail --target-locale ja --no-agents");
        quiet("identity update");
        quiet("sync");
        let path = dir.path().join(WORK_SET);
        let work = || -> serde_json::Value {
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap()
        };
        let candidates = || -> std::collections::BTreeMap<String, String> {
            work()["items"]
                .as_array()
                .unwrap()
                .iter()
                .map(|item| {
                    (
                        item["source"].as_str().unwrap().to_owned(),
                        item["candidate"].as_str().unwrap().to_owned(),
                    )
                })
                .collect()
        };
        let mut filled = work();
        for item in filled["items"].as_array_mut().unwrap() {
            let candidate = if item["source"] == "Team inbox" {
                "受信トレイ"
            } else {
                "保存"
            };
            item["candidate"] = json!(candidate);
        }
        std::fs::write(&path, filled.to_string()).unwrap();

        let again = quiet("sync");
        assert!(
            again
                .stdout
                .contains("\nKept 2 filled candidate(s) from the work set that was there.\n"),
            "{}",
            again.stdout
        );
        assert_eq!(
            candidates(),
            std::collections::BTreeMap::from([
                ("Save".to_owned(), "保存".to_owned()),
                ("Team inbox".to_owned(), "受信トレイ".to_owned()),
            ])
        );

        // A message whose text changed is to translate again; what was filled
        // for its earlier text is dropped, and the sync says so.
        unit("'Save draft'");
        quiet("identity update");
        let changed = json_of(&run(&args("sync --reporter json"), dir.path()).unwrap());
        assert_eq!(
            (
                changed["summary"]["items"].clone(),
                changed["summary"]["kept"].clone(),
                changed["summary"]["dropped"].clone()
            ),
            (json!(2), json!(1), json!(1))
        );
        assert_eq!(
            candidates(),
            std::collections::BTreeMap::from([
                ("Save draft".to_owned(), String::new()),
                ("Team inbox".to_owned(), "受信トレイ".to_owned()),
            ])
        );

        // A work set that cannot be read is not replaced.
        std::fs::write(&path, "{ not json").unwrap();
        let broken = run(&args("sync"), dir.path()).unwrap();
        assert_eq!(broken.exit_code, 1, "{}", broken.stderr);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "{ not json");
    }

    // Windows has no read permission to take away.
    #[cfg(unix)]
    #[test]
    fn sync_does_not_replace_a_work_set_it_may_not_read() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("src")).unwrap();
        std::fs::write(
            dir.path().join("src/app.ts"),
            "import { intent } from 'intlify'\nexport const save = intent('Save')\n",
        )
        .unwrap();
        for line in [
            "init --project mail --target-locale ja --no-agents",
            "identity update",
            "sync",
        ] {
            let output = run(&args(line), dir.path()).unwrap();
            assert_eq!(output.exit_code, 0, "{line}: {}", output.stderr);
        }
        let path = dir.path().join(WORK_SET);
        let written = std::fs::read_to_string(&path).unwrap();
        let filled = written.replace("\"candidate\": \"\"", "\"candidate\": \"保存\"");
        assert_ne!(filled, written);
        std::fs::write(&path, &filled).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o200)).unwrap();
        // A user who may read any file reads it anyway.
        if std::fs::read(&path).is_ok() {
            return;
        }
        let output = run(&args("sync --reporter json"), dir.path()).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
        assert_eq!(output.exit_code, 1);
        assert_eq!(json_of(&output)["errors"][0]["code"], "io_failed");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), filled);
    }

    #[test]
    fn a_sync_says_what_it_kept_and_dropped_of_what_was_filled() {
        let synced = |items, kept, dropped| sync::Synced {
            items,
            kept,
            dropped,
        };
        assert_eq!(
            synced_text(&synced(2, 1, 1), &args("--config web.json")),
            "Wrote 2 untranslated message(s) to .intlify/work-set.json.\nKept 1 filled candidate(s) from the work set that was there.\nDropped 1 filled candidate(s) whose message changed or needs no translation now.\nFill each candidate in MF2 and run `intlify import --config web.json`.\n"
        );
        assert_eq!(
            synced_text(&synced(0, 0, 2), &[]),
            "Every requested locale is translated; there is no work set to fill.\nDropped 2 filled candidate(s) whose message changed or needs no translation now.\n"
        );
        assert_eq!(
            synced_text(&synced(3, 0, 0), &[]),
            "Wrote 3 untranslated message(s) to .intlify/work-set.json.\nFill each candidate in MF2 and run `intlify import`.\n"
        );
    }

    #[test]
    fn status_says_so_when_the_sources_declare_no_message() {
        let messages: Vec<sync::Listed> = Vec::new();
        assert_eq!(
            listed_text(&messages, &[]),
            "The sources declare no message.\n"
        );
        assert_eq!(
            listed_summary(&messages),
            json!({ "status": "ok", "messages": 0, "translated": 0, "missing": 0, "stale": 0, "invalid": 0 })
        );
    }

    #[test]
    fn status_calls_a_translation_a_build_refuses_for_its_locale_invalid() {
        // The engine's `Intl` takes no private use tag as a locale, so a
        // build refuses a translation into one that formats a number; a text
        // alone constructs no locale service and is taken.
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("src")).unwrap();
        std::fs::write(
            dir.path().join("src/app.ts"),
            "import { intent } from 'intlify'\n\nexport function render(n: number): void {\n  const heading = document.querySelector('#heading')!\n  heading.textContent = 'Team inbox'\n  const count = document.querySelector('#count')!\n  count.textContent = intent('{$n :number} drafts', { n })\n}\n",
        )
        .unwrap();
        for line in [
            "init --project mail --target-locale x-demo --no-agents",
            "identity update",
            "sync",
        ] {
            let output = run(&args(line), dir.path()).unwrap();
            assert_eq!(output.exit_code, 0, "{line}: {}", output.stderr);
        }
        let path = dir.path().join(WORK_SET);
        let mut work: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        for item in work["items"].as_array_mut().unwrap() {
            let candidate = if item["source"] == "Team inbox" {
                "Demo inbox"
            } else {
                "{$n :number} demo drafts"
            };
            item["candidate"] = json!(candidate);
        }
        std::fs::write(&path, work.to_string()).unwrap();
        let import = run(&args("import"), dir.path()).unwrap();
        assert_eq!(import.exit_code, 0, "{}", import.stderr);
        let listed = json_of(&run(&args("status --reporter json"), dir.path()).unwrap());
        let states: std::collections::BTreeMap<String, serde_json::Value> = listed["results"]
            .as_array()
            .unwrap()
            .iter()
            .map(|result| {
                (
                    result["place"]["text"].as_str().unwrap().to_owned(),
                    result["locales"]["x-demo"].clone(),
                )
            })
            .collect();
        assert_eq!(
            states,
            std::collections::BTreeMap::from([
                ("'Team inbox'".to_owned(), json!("translated")),
                ("'{$n :number} drafts'".to_owned(), json!("invalid")),
            ])
        );
    }

    #[test]
    fn a_stopped_command_says_how_to_recover_with_the_options_it_was_given() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("src")).unwrap();
        std::fs::write(
            dir.path().join("src/app.ts"),
            "export function render(): void {\n  const heading = document.querySelector('#heading')!\n  heading.textContent = 'Team inbox'\n}\n",
        )
        .unwrap();
        let output = |line: &str| run(&args(line), dir.path()).unwrap();
        let init = output("init --config web.json --project mail --target-locale ja --no-agents");
        assert_eq!(init.exit_code, 0, "{}", init.stderr);
        assert_eq!(output("identity update --config web.json").exit_code, 0);
        assert_eq!(output("sync --config web.json").exit_code, 0);

        // Without a registry, each names the command that makes one for
        // the configuration it read.
        std::fs::remove_dir_all(dir.path().join(STATE_DIR)).unwrap();
        for line in [
            "identity update --config web.json",
            "sync --config web.json",
            "import --config web.json",
            "status --config web.json",
        ] {
            let stopped = output(line);
            assert_eq!(stopped.exit_code, 1, "{line}");
            assert!(
                stopped
                    .stderr
                    .contains("run `intlify identity init --config web.json` first"),
                "{line}: {}",
                stopped.stderr
            );
        }
        assert_eq!(output("identity init --config web.json").exit_code, 0);
        // A registry made for another project is not this one's, even before
        // its first update.
        let config = dir.path().join("web.json");
        let text = std::fs::read_to_string(&config).unwrap();
        std::fs::write(
            &config,
            text.replace("\"projectId\": \"mail\"", "\"projectId\": \"post\""),
        )
        .unwrap();
        let other = output("sync --config web.json");
        assert!(
            other
                .stderr
                .contains("the kept registry does not fit this project"),
            "{}",
            other.stderr
        );
        std::fs::write(&config, &text).unwrap();
        let again = output("identity init --config web.json");
        assert!(
            again
                .stderr
                .contains("; use `intlify identity update --config web.json`"),
            "{}",
            again.stderr
        );
        assert_eq!(output("identity update --config web.json").exit_code, 0);

        // After the scope changed, sync and status say what an update says.
        std::fs::write(&config, text.replace("\"mail.web\"", "\"mail.other\"")).unwrap();
        for line in [
            "identity update --config web.json",
            "sync --config web.json",
            "status --config web.json",
        ] {
            let stopped = output(line);
            assert_eq!(stopped.exit_code, 1, "{line}");
            assert!(
                stopped.stderr.contains("the kept registry does not fit this project")
                    && stopped.stderr.contains(
                        "run `intlify identity init --config web.json` and `intlify identity update --config web.json`"
                    ),
                "{line}: {}",
                stopped.stderr
            );
        }
        for line in [
            "sync --config web.json --reporter json",
            "status --config web.json --reporter json",
        ] {
            let report = json_of(&output(line));
            assert_eq!(
                report["errors"][0]["code"], "registry_does_not_fit",
                "{line}"
            );
            assert!(
                report["errors"][0]["message"]
                    .as_str()
                    .unwrap()
                    .contains("run `intlify identity init --config web.json`"),
                "{line}: {}",
                report["errors"][0]["message"]
            );
        }

        // After an update, a changed `projectId` is caught where the kept
        // inventory is admitted, since the analysis context holds it; that
        // failure says how to recover too.
        std::fs::write(
            &config,
            text.replace("\"projectId\": \"mail\"", "\"projectId\": \"post\""),
        )
        .unwrap();
        for line in [
            "identity update --config web.json",
            "sync --config web.json",
            "status --config web.json",
        ] {
            let stopped = output(line);
            assert_eq!(stopped.exit_code, 1, "{line}");
            assert!(
                stopped.stderr.contains("the kept inventory is not admitted")
                    && stopped.stderr.contains(
                        "run `intlify identity init --config web.json` and `intlify identity update --config web.json`"
                    ),
                "{line}: {}",
                stopped.stderr
            );
        }
    }

    #[test]
    fn a_stopped_update_names_its_warnings_too() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("src")).unwrap();
        std::fs::write(
            dir.path().join("src/app.ts"),
            "export function render(name: string): void {\n  const heading = document.querySelector('#heading')!\n  heading.textContent = 'Hello, ' + name\n  heading.innerHTML = 'Read the <b>docs</b>'\n}\n",
        )
        .unwrap();
        let init = run(&args("init --project mail --no-agents"), dir.path()).unwrap();
        assert_eq!(init.exit_code, 0, "{}", init.stderr);
        let text = run(&args("identity update"), dir.path()).unwrap();
        assert_eq!(text.exit_code, 1);
        let warning = text
            .stderr
            .find(
                "\nwarning: the sources have 1 diagnostic(s) that stop nothing:\n  src/app.ts:4:23",
            )
            .expect("the warning follows the blocking diagnostics");
        assert!(
            text.stderr[..warning].contains("sink-value-dynamic"),
            "{}",
            text.stderr
        );
        assert!(
            text.stderr[warning..].contains("text-unfollowed"),
            "{}",
            text.stderr
        );
        let report = json_of(&run(&args("identity update --reporter json"), dir.path()).unwrap());
        let found: Vec<(serde_json::Value, serde_json::Value)> = report["diagnostics"]
            .as_array()
            .unwrap()
            .iter()
            .map(|diagnostic| (diagnostic["severity"].clone(), diagnostic["code"].clone()))
            .collect();
        assert_eq!(
            found,
            [
                (json!("error"), json!("sink-value-dynamic")),
                (json!("warning"), json!("text-unfollowed")),
            ]
        );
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
