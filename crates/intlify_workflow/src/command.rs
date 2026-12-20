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
//! `--config`, or `intlify.config.json` in the working directory or the one
//! `--cwd` names, and the profile named by `--profile` when the file
//! declares more than one. The commands, their options and their help come
//! from one table.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use serde_json::json;

use crate::args::{self, Asked, Given, Misuse};
use crate::config::read_config;
use crate::help;
use crate::identity::{
    self, intlify_line, option_words, shell_word, Choice, ChoiceKind, IdentityFailure,
    UpdateOutcome, UpdateReport, Warning,
};
use crate::project::STATE_DIR;
use crate::report::{self, next_json, Context, Failure, Next};
use crate::scaffold::{self, AgentsChange, Request, AGENTS_FILE};
use crate::sync::{self, SyncError, STORE_DIR, WORK_SET};
use crate::table::{self, Command};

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

/// What a command's standard output is connected to.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Terminal {
    /// Whether standard output is a terminal, where a JSON document is
    /// indented for a reader.
    pub stdout: bool,
}

/// Run the command `args` names, from `cwd`, when it is one of the
/// experimental commands, as [`run_on`] does with standard output that is
/// not a terminal.
pub fn run(args: &[String], cwd: &Path) -> Option<CommandOutput> {
    run_on(args, cwd, Terminal::default())
}

/// Run the command `args` names, from `cwd`, when it is one of the
/// experimental commands, writing to `terminal`. Any other command is not
/// this module's, and gives `None`. `--json`, before or after the command,
/// makes it report in one JSON document: on standard output when it
/// succeeds, indented when that is a terminal, and on one line on standard
/// error when it fails.
pub fn run_on(args: &[String], cwd: &Path, terminal: Terminal) -> Option<CommandOutput> {
    let asked = args::read(args)?;
    let reporter = if args::wants_json(args) {
        Reporter::Json
    } else {
        Reporter::Text
    };
    let mut output = match asked {
        Ok(Asked::Help(command)) => helped(command, reporter),
        Ok(Asked::Run(given)) => run_given(&given, cwd, reporter),
        Err(misuse) => misused(&misuse, reporter),
    };
    if reporter == Reporter::Json && terminal.stdout {
        if let Ok(document) = serde_json::from_str::<serde_json::Value>(&output.stdout) {
            output.stdout = format!("{document:#}\n");
        }
    }
    Some(output)
}

/// Whether `args` ask for JSON with `--json`, before `--`; the last of
/// `--json`, `--json=true`, `--json=false` and `--no-json` says.
pub fn wants_json(args: &[String]) -> bool {
    args::wants_json(args)
}

/// How a command reports.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Reporter {
    /// Sentences, on standard output and standard error.
    Text,
    /// One JSON document on standard output.
    Json,
}

/// The help of `command`, as text or as one JSON document.
fn helped(command: &Command, reporter: Reporter) -> CommandOutput {
    CommandOutput::success(match reporter {
        Reporter::Text => help::text(command),
        Reporter::Json => format!("{}\n", help::json(command)),
    })
}

/// A usage error: what is wrong, and the command that shows the help to
/// read; or the same as an error document.
fn misused(misuse: &Misuse, reporter: Reporter) -> CommandOutput {
    match reporter {
        Reporter::Text => CommandOutput {
            exit_code: 2,
            stdout: String::new(),
            stderr: format!(
                "error: {}\n\nFor help, run:\n    {} --help\n",
                misuse.message,
                misuse.command.name()
            ),
        },
        Reporter::Json => failed(&report::usage_failure(misuse)),
    }
}

/// The output of a command that failed as `failure` says, with `--json`:
/// nothing on standard output, and the error document on standard error.
fn failed(failure: &Failure) -> CommandOutput {
    CommandOutput {
        exit_code: failure.exit_code(),
        stdout: String::new(),
        stderr: failure.line(),
    }
}

/// The output of a command that succeeded, with `--json`: `document` on
/// standard output.
fn succeeded(document: &serde_json::Value) -> CommandOutput {
    CommandOutput::success(format!("{document}\n"))
}

/// Run the command `given` names, with its options, from `cwd`. A group
/// named without a command below it shows its help.
fn run_given(given: &Given, cwd: &Path, reporter: Reporter) -> CommandOutput {
    let command = given.command;
    if command.children().next().is_some() {
        return helped(command, reporter);
    }
    let dir = given.value(&table::CWD);
    let root = match dir {
        Some(dir) if !cwd.join(dir).is_dir() => {
            let message = format!(
                "Can't use --cwd {}: it is not a directory.",
                shell_word(dir)
            );
            return misused(&Misuse::new(command, message), reporter);
        }
        Some(dir) => cwd.join(dir),
        None => cwd.to_path_buf(),
    };
    let config = PathBuf::from(given.value_or_default(&table::CONFIG).unwrap_or_default());
    let profile = given.value(&table::PROFILE);
    let options = suggested_options(dir, &config, profile);
    let located = suggested_options(dir, &config, None);
    let config_path = root.join(&config);
    let project = root_of(&config_path);
    let words = command.path.join(" ");
    let own = own_words(given);
    let context = Context {
        words: &words,
        root: &project,
        options: &options,
        located: &located,
        own: &own,
    };
    let operation = match command.path {
        ["init"] => return init(given, &config_path, &config, &context, reporter),
        ["identity", "init"] => Operation::Init,
        ["identity", "update"] => Operation::Update,
        ["identity", "confirm"] => Operation::Confirm,
        ["sync"] => Operation::Sync,
        ["import"] => Operation::Import,
        _ => Operation::Status,
    };
    let choices = if operation == Operation::Confirm {
        match choices(given) {
            Ok(choices) => choices,
            Err(message) => return misused(&Misuse::new(command, message), reporter),
        }
    } else {
        Vec::new()
    };
    execute(
        operation,
        &config_path,
        profile,
        &choices,
        &context,
        reporter,
    )
}

/// The directory of the configuration file at `config`, which the paths of
/// a JSON document are relative to.
fn root_of(config: &Path) -> PathBuf {
    config
        .parent()
        .map_or_else(|| PathBuf::from("."), Path::to_path_buf)
}

/// Run `intlify init` with the options `given`, writing the configuration
/// file to `config_path`. `config` is the file as it is named, and
/// `context` where the command runs.
fn init(
    given: &Given,
    config_path: &Path,
    config: &Path,
    context: &Context<'_>,
    reporter: Reporter,
) -> CommandOutput {
    let request = init_request(given, config_path.to_path_buf());
    let outcome = scaffold::scaffold(&request);
    match (outcome, reporter) {
        (Ok(report), Reporter::Text) => {
            CommandOutput::success(initialized(config, &report, context.located))
        }
        (Ok(report), Reporter::Json) => {
            succeeded(&initialized_json(config, &report, context.located))
        }
        (Err(failure), reporter) => {
            let refused = report::scaffold_failure(&failure, context, &init_again(given, context));
            match reporter {
                Reporter::Text => CommandOutput::failure(refused.exit_code(), &failure.to_string()),
                Reporter::Json => failed(&refused),
            }
        }
    }
}

/// `intlify init` as `given`, in the same directory and with the same
/// configuration file, for running it again with a project's ID, which it
/// leaves for the recovery to name.
fn init_again(given: &Given, context: &Context<'_>) -> Vec<String> {
    let mut argv: Vec<String> = ["intlify", "init"].map(str::to_owned).to_vec();
    argv.extend(context.located.iter().cloned());
    if let Some(source) = given.value(&table::SOURCE_LOCALE) {
        argv.extend(option_words("--source-locale", source));
    }
    let targets = given.list(&table::TARGET_LOCALE);
    if !targets.is_empty() {
        argv.extend(option_words("--target-locale", &targets.join(",")));
    }
    if !given.switch(&table::AGENTS) {
        argv.push("--no-agents".to_owned());
    }
    argv
}

/// What the options `given` to `intlify init` ask it to write, with the
/// configuration file at `config`.
fn init_request(given: &Given, config: PathBuf) -> Request {
    Request {
        config,
        project: given.value(&table::PROJECT).map(str::to_owned),
        source_locale: given
            .value_or_default(&table::SOURCE_LOCALE)
            .unwrap_or_default()
            .to_owned(),
        target_locales: given.list(&table::TARGET_LOCALE),
        agents: given.switch(&table::AGENTS),
    }
}

/// What `intlify init` wrote, and what to do next, as a JSON document; each
/// command it suggests is given `options`.
fn initialized_json(
    config: &Path,
    done: &scaffold::Report,
    options: &[String],
) -> serde_json::Value {
    let project = &done.config;
    json!({
        "config": {
            "path": report::slashed(config),
            "profile": project.profile,
            "projectId": project.owner.identity().as_str(),
            "selectionScope": project.scope.as_str(),
            "requestedLocales": project.requested_locales,
            "defaultRequestedLocale": project.default_requested_locale,
            "defaultSourceLocale": project.default_source_locale,
        },
        "registry": { "path": STATE_DIR },
        "agents": done.agents.map(|change| json!({
            "path": AGENTS_FILE,
            "outcome": match change {
                AgentsChange::Created => "created",
                AgentsChange::Added => "added",
                AgentsChange::Updated => "updated",
                AgentsChange::Unchanged => "unchanged",
            },
        })),
        "plugin": plugin_call(config),
        "outcome": "created",
        "warnings": [],
        "next": next_json(&[
            Next::of(
                "identity update",
                options,
                "After adding the plugin to the Vite configuration, and after each edit of UI text",
            ),
            Next::of("sync", options, "To translate"),
            Next::of("import", options, "After filling each candidate in .intlify/work-set.json"),
        ]),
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

/// What `intlify init` wrote, and what to do next, for a configuration
/// named `config` on the command line; each command it suggests is given
/// `options`.
fn initialized(config: &Path, report: &scaffold::Report, options: &[String]) -> String {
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
    let command = |words: &str| intlify_line(words, options);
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

/// The options `given` names that only its command takes, as words in the
/// order given, for a command that runs it again: the choices of
/// `identity confirm`, for one.
fn own_words(given: &Given) -> Vec<String> {
    let mut words = Vec::new();
    for (opt, value) in &given.options {
        if table::GLOBALS.iter().any(|global| global.name == opt.name) {
            continue;
        }
        let name = format!("--{}", opt.name);
        match opt.takes {
            table::Takes::Switch if value == "false" => words.push(format!("--no-{}", opt.name)),
            table::Takes::Nothing | table::Takes::Switch => words.push(name),
            table::Takes::Value | table::Takes::List | table::Takes::Each => {
                words.extend(option_words(&name, value));
            }
        }
    }
    words
}

/// The options a command the output suggests is given, so that it runs in
/// the same directory and reads the same configuration and profile.
fn suggested_options(dir: Option<&str>, config: &Path, profile: Option<&str>) -> Vec<String> {
    let mut options = Vec::new();
    if let Some(dir) = dir {
        options.extend(option_words("--cwd", dir));
    }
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

/// One choice as the command line names it, before its parts are checked.
struct Named {
    /// `continue`, `allocate` or `restore`.
    flag: &'static str,
    place: String,
    from: Option<String>,
    reason: Option<String>,
}

/// The choices of `identity confirm`, in the order `given` names them: each
/// `--continue` or `--restore` takes the `--from` after it, and each choice
/// the `--reason` after it, if any.
fn choices(given: &Given) -> Result<Vec<Choice>, String> {
    let mut named: Vec<Named> = Vec::new();
    for (opt, value) in &given.options {
        let last = named.last_mut();
        match (opt.name, last) {
            ("continue" | "allocate" | "restore", _) => named.push(Named {
                flag: opt.name,
                place: value.clone(),
                from: None,
                reason: None,
            }),
            ("from", None) => {
                return Err(
                    "Can't use --from without a --continue or --restore before it.".to_owned(),
                )
            }
            ("from", Some(choice)) if choice.flag == "allocate" => {
                return Err(format!(
                    "Can't use --from with --allocate {}.",
                    shell_word(&choice.place)
                ))
            }
            ("from", Some(choice)) if choice.from.is_some() => {
                return Err(format!(
                    "Can't use --from twice with --{} {}.",
                    choice.flag,
                    shell_word(&choice.place)
                ))
            }
            ("from", Some(choice)) => choice.from = Some(value.clone()),
            ("reason", None) => {
                return Err("Can't use --reason without a choice before it.".to_owned())
            }
            ("reason", Some(choice)) if choice.reason.is_some() => {
                return Err(format!(
                    "Can't use --reason twice with --{} {}.",
                    choice.flag,
                    shell_word(&choice.place)
                ))
            }
            ("reason", Some(choice)) => choice.reason = Some(value.clone()),
            _ => {}
        }
    }
    if named.is_empty() {
        return Err(
            "Can't confirm without a choice: give a --continue, --allocate or --restore."
                .to_owned(),
        );
    }
    named
        .into_iter()
        .map(|choice| {
            let kind = match (choice.flag, choice.from) {
                ("allocate", _) => ChoiceKind::Allocate,
                (flag, None) => {
                    return Err(format!(
                        "Can't use --{flag} {} without a --from.",
                        shell_word(&choice.place)
                    ))
                }
                ("continue", Some(from)) => ChoiceKind::Continue(from),
                (_, Some(from)) => ChoiceKind::Restore(from),
            };
            Ok(Choice {
                place: choice.place,
                kind,
                reason: choice.reason,
            })
        })
        .collect()
}

/// Run `operation` with the configuration at `config_path`, read for
/// `profile`, and the `choices` of a confirmation, where `context` says.
fn execute(
    operation: Operation,
    config_path: &Path,
    profile: Option<&str>,
    choices: &[Choice],
    context: &Context<'_>,
    reporter: Reporter,
) -> CommandOutput {
    if reporter == Reporter::Json {
        return execute_json(operation, config_path, profile, choices, context);
    }
    let options = context.options;
    let config = match read_config(config_path, profile) {
        Ok(config) => config,
        Err(failure) => {
            let code = report::config_failure(&failure, context).exit_code();
            return CommandOutput::failure(code, &failure.to_string());
        }
    };
    let sync_failed = |failure: &SyncError| {
        let code = report::sync_failure(failure, context).exit_code();
        CommandOutput::failure(code, &failure.report_with(options))
    };
    match operation {
        Operation::Init => match identity::init(&config) {
            Ok(_) => CommandOutput::success(format!(
                "Created an empty identity registry in {STATE_DIR}.\n"
            )),
            Err(failure) => {
                let code = report::identity_failure(&failure, context, &[]).exit_code();
                CommandOutput::failure(code, &failure.report_with(options, &[]))
            }
        },
        Operation::Update => updated(identity::update(&config), context, &[]),
        // Nothing of a stopped confirmation is kept, so the commands it
        // suggests name these choices again, but for any it refused.
        Operation::Confirm => updated(identity::confirm(&config, choices), context, choices),
        Operation::Sync => match sync::sync(&config) {
            Ok(synced) => CommandOutput::success(synced_text(&synced, options)),
            Err(failure) => sync_failed(&failure),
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
                    for (subject, warning) in &imported.warnings {
                        let _ = writeln!(output.stderr, "  {subject}: {warning}");
                    }
                }
                output
            }
            Err(failure) => sync_failed(&failure),
        },
        Operation::Status => match sync::list(&config) {
            Ok((messages, warnings)) => CommandOutput {
                exit_code: 0,
                stdout: listed_text(&messages, options),
                stderr: warned(&warnings),
            },
            Err(failure) => sync_failed(&failure),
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
    let mut missing = 0;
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
        if lacking(listed) {
            missing += 1;
        }
    }
    if missing == 0 {
        out.push_str("Every message has a current translation in each requested locale.\n");
    } else {
        let _ = writeln!(
            out,
            "{missing} message(s) lack a current translation; run `{}`, fill each candidate in {WORK_SET}, and run `{}`.",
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
    context: &Context<'_>,
) -> CommandOutput {
    let options = context.options;
    let config = match read_config(config_path, profile) {
        Ok(config) => config,
        Err(failure) => return failed(&report::config_failure(&failure, context)),
    };
    match operation {
        Operation::Init => match identity::init(&config) {
            Ok(_) => succeeded(&json!({
                "registry": { "path": STATE_DIR },
                "outcome": "created",
                "warnings": [],
                "next": next_json(&[Next::of(
                    "identity update",
                    options,
                    "To give each message in the sources an ID",
                )]),
            })),
            Err(failure) => failed(&report::identity_failure(&failure, context, &[])),
        },
        Operation::Update | Operation::Confirm => {
            let (result, taken) = if operation == Operation::Confirm {
                (identity::confirm(&config, choices), choices)
            } else {
                (identity::update(&config), &[][..])
            };
            match result {
                Ok(outcome) => succeeded(&updated_json(&outcome)),
                Err(failure) => failed(&report::identity_failure(&failure, context, taken)),
            }
        }
        Operation::Sync => match sync::sync(&config) {
            Ok(synced) => succeeded(&synced_json(&synced, options)),
            Err(failure) => failed(&report::sync_failure(&failure, context)),
        },
        Operation::Import => match sync::import(&config) {
            Ok(imported) => succeeded(&json!({
                "store": { "path": STORE_DIR, "imported": imported.count },
                "outcome": "imported",
                "warnings": imported
                    .warnings
                    .iter()
                    .map(|(subject, warning)| report::import_warning(subject, warning))
                    .collect::<Vec<_>>(),
                "next": [],
            })),
            Err(failure) => failed(&report::sync_failure(&failure, context)),
        },
        Operation::Status => match sync::list(&config) {
            Ok((messages, warnings)) => succeeded(&listed_json(&messages, &warnings, options)),
            Err(failure) => failed(&report::sync_failure(&failure, context)),
        },
    }
}

/// What a sync wrote, and the import to run after filling it, as a JSON
/// document; the import is given `options`.
fn synced_json(synced: &sync::Synced, options: &[String]) -> serde_json::Value {
    let written = synced.items > 0;
    let next = if written {
        vec![Next::of(
            "import",
            options,
            "After filling each candidate in .intlify/work-set.json",
        )]
    } else {
        Vec::new()
    };
    json!({
        "workSet": {
            "path": written.then_some(WORK_SET),
            "items": synced.items,
            "kept": synced.kept,
            "dropped": synced.dropped,
        },
        "outcome": if written {
            "written"
        } else if synced.removed {
            "removed"
        } else {
            "unchanged"
        },
        "warnings": [],
        "next": next_json(&next),
    })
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
        "messages": messages.len(),
        "translated": count(sync::LocaleState::Translated),
        "missing": count(sync::LocaleState::Missing),
        "stale": count(sync::LocaleState::Stale),
        "invalid": count(sync::LocaleState::Invalid),
    })
}

/// Whether `listed` lacks a current translation in some requested locale.
fn lacking(listed: &sync::Listed) -> bool {
    listed.locales.iter().any(|(_, state)| {
        !matches!(
            state,
            sync::LocaleState::Source | sync::LocaleState::Translated
        )
    })
}

/// Each message with the state of its translations, the warnings of the
/// analysis, and the sync to run when a message lacks a current
/// translation, as a JSON document; the sync is given `options`.
fn listed_json(
    messages: &[sync::Listed],
    warnings: &[Warning],
    options: &[String],
) -> serde_json::Value {
    let next = if messages.iter().any(lacking) {
        vec![Next::of(
            "sync",
            options,
            "To translate each message that lacks a current translation",
        )]
    } else {
        Vec::new()
    };
    json!({
        "messages": messages.iter().map(message_json).collect::<Vec<_>>(),
        "summary": listed_summary(messages),
        "warnings": warnings.iter().map(report::warning).collect::<Vec<_>>(),
        "next": next_json(&next),
    })
}

/// One message, its place, and the state of its translation into each
/// requested locale.
fn message_json(listed: &sync::Listed) -> serde_json::Value {
    let message = &listed.message;
    let mut locales = serde_json::Map::new();
    for (locale, state) in &listed.locales {
        locales.insert(locale.clone(), json!(state.as_str()));
    }
    json!({
        "id": message.intent_id,
        "revision": message.revision,
        "place": report::place_of(&message.place, &message.text),
        "source": message.mf2_source,
        "usage": message.usage,
        "locales": locales,
    })
}

/// What an update did, as a JSON document: each change with its place, how
/// many of each it made, and the warnings of the analysis.
fn updated_json(outcome: &UpdateOutcome) -> serde_json::Value {
    let (name, counts) = match &outcome.report {
        UpdateReport::Unchanged => ("unchanged", serde_json::Value::Null),
        UpdateReport::Updated(changes) => (
            "updated",
            json!({
                "kept": changes.kept,
                "continued": changes.continued.len(),
                "allocated": changes.allocated.len(),
                "restored": changes.restored.len(),
                "retired": changes.retired.len(),
            }),
        ),
    };
    json!({
        "registry": {
            "path": STATE_DIR,
            "changes": changes(&outcome.report),
            "counts": counts,
        },
        "outcome": name,
        "warnings": outcome.warnings.iter().map(report::warning).collect::<Vec<_>>(),
        "next": [],
    })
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
/// command the report of a stopped one suggests is given the context's
/// options first.
fn updated(
    result: Result<UpdateOutcome, IdentityFailure>,
    context: &Context<'_>,
    choices: &[Choice],
) -> CommandOutput {
    match result {
        Ok(outcome) => CommandOutput {
            exit_code: 0,
            stdout: reported(&outcome.report),
            stderr: warned(&outcome.warnings),
        },
        Err(failure) => CommandOutput::failure(
            report::identity_failure(&failure, context, choices).exit_code(),
            &failure.report_with(context.options, choices),
        ),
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::place::Place;

    /// What `line` asks of `intlify identity confirm`: its choices, or the
    /// usage error it makes.
    fn confirmed(line: &str) -> Result<Vec<Choice>, String> {
        match args::read(&args(&format!("identity confirm {line}"))) {
            Some(Ok(Asked::Run(given))) => choices(&given),
            Some(Err(misuse)) => Err(misuse.message),
            other => panic!("{line}: {other:?}"),
        }
    }

    /// The usage error `line` makes.
    fn misuse(line: &str) -> String {
        match args::read(&args(line)) {
            Some(Err(misuse)) => misuse.message,
            Some(Ok(Asked::Run(given))) if given.command.path == ["identity", "confirm"] => {
                choices(&given).unwrap_err()
            }
            other => panic!("{line}: {other:?}"),
        }
    }

    /// What `test` gives in the context of `identity update`, run where the
    /// configuration file is, with no options.
    fn in_context<T>(test: impl FnOnce(&Context<'_>) -> T) -> T {
        test(&Context {
            words: "identity update",
            root: Path::new("."),
            options: &[],
            located: &[],
            own: &[],
        })
    }

    #[test]
    fn the_options_only_a_command_takes_are_repeated_as_given() {
        let given = |line: &str| match args::read(&args(line)) {
            Some(Ok(Asked::Run(given))) => given,
            other => panic!("{line}: {other:?}"),
        };
        assert_eq!(
            own_words(&given(
                "identity confirm --json --allocate src/a.ts:1:1 --reason=-why --profile web"
            )),
            ["--allocate", "src/a.ts:1:1", "--reason=-why"]
        );
        assert_eq!(
            own_words(&given("init --no-agents --target-locale ja,fr --cwd app")),
            [
                "--no-agents",
                "--target-locale",
                "ja",
                "--target-locale",
                "fr"
            ]
        );
        assert_eq!(own_words(&given("init --agents")), ["--agents"]);
    }

    #[test]
    fn a_confirmation_that_needs_a_profile_is_suggested_with_its_choices() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join(DEFAULT_CONFIG),
            r#"{ "schemaVersion": "0", "profiles": { "a": {}, "b": {} } }"#,
        )
        .unwrap();
        let output = run(
            &args("identity confirm --allocate src/a.ts:1:1 --json"),
            dir.path(),
        )
        .unwrap();
        let error = error_of(&output);
        assert_eq!(error["reason"], "profile_required");
        assert_eq!(
            error["next"][0]["argv"],
            json!([
                "intlify",
                "identity",
                "confirm",
                "--allocate",
                "src/a.ts:1:1",
                "--profile",
                "a"
            ])
        );
    }

    #[test]
    fn a_sync_that_removed_the_work_set_says_so() {
        let synced = |items, removed| sync::Synced {
            items,
            kept: 0,
            dropped: 0,
            removed,
        };
        let outcome = |synced: &sync::Synced| synced_json(synced, &[])["outcome"].clone();
        assert_eq!(outcome(&synced(0, true)), "removed");
        assert_eq!(outcome(&synced(0, false)), "unchanged");
        assert_eq!(outcome(&synced(2, false)), "written");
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
        let output = in_context(|context| {
            updated(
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
                context,
                &[],
            )
        });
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
        let output = in_context(|context| {
            updated(
                Ok(UpdateOutcome {
                    report: UpdateReport::Unchanged,
                    warnings: vec![],
                }),
                context,
                &[],
            )
        });
        assert_eq!((output.exit_code, output.stderr.as_str()), (0, ""));
    }

    #[test]
    fn other_commands_are_not_this_modules() {
        assert_eq!(run(&args("fmt src"), Path::new(".")), None);
        assert_eq!(run(&[], Path::new(".")), None);
    }

    #[test]
    fn a_usage_error_names_what_is_wrong() {
        for (line, message) in [
            ("identity update --config", "Can't use --config without a value."),
            ("identity update --config=", "Can't use --config without a value."),
            ("identity update --profile a --profile b", "Can't use --profile twice."),
            ("identity update --force", "Unknown option --force for intlify identity update."),
            ("identity update init", "Unexpected argument init for intlify identity update."),
            ("identity sync", "Unknown command sync for intlify identity."),
            (
                "identity confirm",
                "Can't confirm without a choice: give a --continue, --allocate or --restore.",
            ),
            (
                "identity confirm --from 0a1b",
                "Can't use --from without a --continue or --restore before it.",
            ),
            (
                "identity confirm --reason why",
                "Can't use --reason without a choice before it.",
            ),
            (
                "identity confirm --continue src/a.ts:1:2",
                "Can't use --continue src/a.ts:1:2 without a --from.",
            ),
            (
                "identity confirm --restore src/a.ts:1:2",
                "Can't use --restore src/a.ts:1:2 without a --from.",
            ),
            (
                "identity confirm --continue src/a.ts:1:2 --from 0a1b --from 2c3d",
                "Can't use --from twice with --continue src/a.ts:1:2.",
            ),
            (
                "identity confirm --allocate src/a.ts:1:2 --from 0a1b",
                "Can't use --from with --allocate src/a.ts:1:2.",
            ),
            (
                "identity confirm --continue src/a.ts:1:2 --from 0a1b --reason a --reason b",
                "Can't use --reason twice with --continue src/a.ts:1:2.",
            ),
            ("identity confirm --allocate", "Can't use --allocate without a value."),
            ("identity confirm --restore=", "Can't use --restore without a value."),
            ("identity confirm --continue", "Can't use --continue without a value."),
            (
                "identity confirm --continue= --from 0a1b",
                "Can't use --continue without a value.",
            ),
            (
                "identity update --continue src/a.ts:1:2 --from 0a1b",
                "Unknown option --continue for intlify identity update. It is an option of intlify identity confirm.",
            ),
            (
                "identity update --allocate src/a.ts:1:2",
                "Unknown option --allocate for intlify identity update. It is an option of intlify identity confirm.",
            ),
            (
                "identity --continue src/a.ts:1:2 --from 0a1b",
                "Unknown option --continue for intlify identity. It is an option of intlify identity confirm.",
            ),
        ] {
            assert_eq!(misuse(line), message, "{line}");
        }
        let output = run(&args("identity update --force"), Path::new(".")).unwrap();
        assert_eq!(output.exit_code, 2);
        assert_eq!(output.stdout, "");
        assert_eq!(
            output.stderr,
            "error: Unknown option --force for intlify identity update.\n\nFor help, run:\n    intlify identity update --help\n"
        );
        // A choice the confirmation cannot read is a usage error too.
        let output = run(&args("identity confirm --from 0a1b"), Path::new(".")).unwrap();
        assert_eq!(
            output.stderr,
            "error: Can't use --from without a --continue or --restore before it.\n\nFor help, run:\n    intlify identity confirm --help\n"
        );
    }

    #[test]
    fn a_confirmation_reads_each_choice_with_its_from_and_reason() {
        let choice = |place: &str, from: &str, reason: Option<&str>| Choice {
            place: place.to_owned(),
            kind: ChoiceKind::Continue(from.to_owned()),
            reason: reason.map(str::to_owned),
        };
        assert_eq!(
            confirmed(
                "--continue src/a.ts:1:2 --from 0a1b --reason=moved --continue=src/b.ts:3:4 --from=2c3d"
            ),
            Ok(vec![
                choice("src/a.ts:1:2", "0a1b", Some("moved")),
                choice("src/b.ts:3:4", "2c3d", None),
            ])
        );
        // A reason may come before the --from of its choice.
        assert_eq!(
            confirmed("--continue src/a.ts:1:2 --reason moved --from 0a1b"),
            Ok(vec![choice("src/a.ts:1:2", "0a1b", Some("moved"))])
        );
    }

    #[test]
    fn a_confirmation_reads_allocations_and_restores_with_their_reasons() {
        assert_eq!(
            confirmed(
                "--allocate src/a.ts:1:2 --reason new --restore=src/b.ts:3:4 --from 0a1b --allocate=src/c.ts:5:6"
            ),
            Ok(vec![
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
            ])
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
            let mut line = args("identity confirm");
            line.extend(choice.options());
            match args::read(&line) {
                Some(Ok(Asked::Run(given))) => {
                    assert_eq!(choices(&given), Ok(vec![choice]), "{reason}");
                }
                other => panic!("{reason}: {other:?}"),
            }
        }
    }

    #[test]
    fn a_suggested_command_reads_the_same_configuration_and_profile() {
        assert_eq!(
            suggested_options(
                Some("apps/web"),
                Path::new("conf/intlify.config.json"),
                Some("web-app")
            ),
            [
                "--cwd",
                "apps/web",
                "--config",
                "conf/intlify.config.json",
                "--profile",
                "web-app"
            ]
        );
    }

    #[test]
    fn the_default_configuration_is_not_named_again() {
        assert!(suggested_options(None, Path::new(DEFAULT_CONFIG), None).is_empty());
    }

    #[test]
    fn a_missing_configuration_fails_without_writing() {
        let dir = tempfile::tempdir().unwrap();
        let output = run(&args("identity init"), dir.path()).unwrap();
        assert_eq!(output.exit_code, 2);
        assert!(output.stderr.contains("intlify.config.json"));
        let error = error_of(&run(&args("identity init --json"), dir.path()).unwrap());
        assert_eq!(
            (error["status"].clone(), error["reason"].clone()),
            (json!("action_required"), json!("config_missing"))
        );
        assert_eq!(error["data"]["path"], "intlify.config.json");
        assert_eq!(error["next"][0]["argv"], json!(["intlify", "init"]));
        // The file `init` writes has one profile, which it does not name;
        // a path is relative to the configuration file's directory.
        let error = error_of(
            &run(
                &args("sync --json --profile web --config conf/intlify.json"),
                dir.path(),
            )
            .unwrap(),
        );
        assert_eq!(error["data"]["path"], "intlify.json");
        assert_eq!(
            error["next"][0]["argv"],
            json!(["intlify", "init", "--config", "conf/intlify.json"])
        );
        assert!(!dir.path().join(".intlify").exists());
    }

    #[test]
    fn init_names_how_to_run_it_again_when_it_needs_the_projects_id() {
        let dir = tempfile::tempdir().unwrap();
        let line = "init --project Acme! --source-locale en --target-locale ja,fr --no-agents";
        let text = run(&args(line), dir.path()).unwrap();
        assert_eq!(text.exit_code, 2, "{}", text.stderr);
        let error = error_of(&run(&args(&format!("{line} --json")), dir.path()).unwrap());
        assert_eq!(error["reason"], "invalid_project");
        assert_eq!(
            error["next"][0]["argv"],
            json!([
                "intlify",
                "init",
                "--source-locale",
                "en",
                "--target-locale",
                "ja,fr",
                "--no-agents",
                "--project",
                "<PROJECT>"
            ])
        );
        let error = error_of(&run(&args("init --project Acme! --json"), dir.path()).unwrap());
        assert_eq!(
            error["next"][0]["argv"],
            json!(["intlify", "init", "--project", "<PROJECT>"])
        );
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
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

    /// What `line`, the arguments after `intlify init`, ask it to write.
    fn init_request_of(line: &str) -> Request {
        match args::read(&args(&format!("init {line}"))) {
            Some(Ok(Asked::Run(given))) => {
                let config = given.value_or_default(&table::CONFIG).unwrap();
                init_request(&given, PathBuf::from(config))
            }
            other => panic!("{line}: {other:?}"),
        }
    }

    #[test]
    fn init_reads_its_options_in_both_spellings() {
        assert_eq!(
            init_request_of(""),
            Request {
                config: PathBuf::from(DEFAULT_CONFIG),
                project: None,
                source_locale: "en".to_owned(),
                target_locales: vec![],
                agents: true,
            }
        );
        assert_eq!(
            init_request_of(
                "--source-locale ja --target-locale en --target-locale=fr,de --project=storefront --config conf/intlify.json --no-agents"
            ),
            Request {
                config: PathBuf::from("conf/intlify.json"),
                project: Some("storefront".to_owned()),
                source_locale: "ja".to_owned(),
                target_locales: vec!["en".to_owned(), "fr".to_owned(), "de".to_owned()],
                agents: false,
            }
        );
        assert!(init_request_of("--agents=true").agents);
        assert!(!init_request_of("--agents=false").agents);
        for (line, message) in [
            (
                "init --target-locale",
                "Can't use --target-locale without a value.",
            ),
            ("init --project=", "Can't use --project without a value."),
            (
                "init --source-locale en --source-locale ja",
                "Can't use --source-locale twice.",
            ),
            (
                "init --no-agents=yes",
                "Can't use --no-agents=yes. --no-agents takes no value.",
            ),
            ("init --force", "Unknown option --force for intlify init."),
            // The one profile it writes is renamed in the file.
            (
                "init --profile web",
                "Unknown option --profile for intlify init.",
            ),
            ("init now", "Unexpected argument now for intlify init."),
        ] {
            assert_eq!(misuse(line), message, "{line}");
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
                &[],
            );
            assert!(text.contains(line), "{text}");
        }
    }

    #[test]
    fn a_usage_error_points_to_the_help_of_its_command() {
        let output = run(&args("init --force"), Path::new(".")).unwrap();
        assert_eq!(output.exit_code, 2);
        assert_eq!(
            output.stderr,
            "error: Unknown option --force for intlify init.\n\nFor help, run:\n    intlify init --help\n"
        );
        let output = run(&args("identity uptade"), Path::new(".")).unwrap();
        assert_eq!(
            output.stderr,
            "error: Unknown command uptade for intlify identity. Did you mean update?\n\nFor help, run:\n    intlify identity --help\n"
        );
    }

    /// The one JSON document a command that succeeded wrote on standard
    /// output, with nothing on standard error.
    fn json_of(output: &CommandOutput) -> serde_json::Value {
        assert_eq!(output.exit_code, 0, "{}", output.stderr);
        assert!(output.stderr.is_empty(), "{}", output.stderr);
        assert_eq!(output.stdout.matches('\n').count(), 1, "{}", output.stdout);
        serde_json::from_str(&output.stdout).unwrap()
    }

    /// The one error document a command that failed wrote on standard
    /// error, on one line, with nothing on standard output.
    fn error_of(output: &CommandOutput) -> serde_json::Value {
        assert_ne!(output.exit_code, 0, "{}", output.stdout);
        assert!(output.stdout.is_empty(), "{}", output.stdout);
        assert_eq!(output.stderr.matches('\n').count(), 1, "{}", output.stderr);
        let error: serde_json::Value = serde_json::from_str(&output.stderr).unwrap();
        assert_eq!(error["retryable"], false);
        let status = if output.exit_code == 2 {
            "action_required"
        } else {
            "error"
        };
        assert_eq!(error["status"], status, "{error}");
        error
    }

    #[test]
    fn json_is_asked_for_before_or_after_the_command() {
        let dir = tempfile::tempdir().unwrap();
        for line in ["--json identity init", "identity init --json=true"] {
            let output = run(&args(line), dir.path()).unwrap();
            assert_eq!(error_of(&output)["reason"], "config_missing", "{line}");
        }
        for line in [
            "identity init",
            "identity init --json --no-json",
            "identity init --json=false",
        ] {
            let output = run(&args(line), dir.path()).unwrap();
            assert!(output.stderr.starts_with("error: "), "{line}");
            assert_eq!(output.stdout, "", "{line}");
        }
        // The command line's other commands report with --reporter; these
        // name --json instead.
        let output = run(&args("sync --reporter json"), dir.path()).unwrap();
        assert_eq!(output.exit_code, 2);
        assert!(output.stderr.starts_with(
            "error: Unknown option --reporter for intlify sync. Did you mean --json?\n"
        ));
        // A reason that reads like the switch is still a reason.
        let line = "identity confirm --allocate src/a.ts:1:1 --reason=--json";
        assert!(!args::wants_json(&args(line)));
    }

    #[test]
    fn a_document_on_a_terminal_is_indented_and_an_error_stays_one_line() {
        let dir = tempfile::tempdir().unwrap();
        let terminal = Terminal { stdout: true };
        let help = run_on(&args("sync --help --json"), dir.path(), terminal).unwrap();
        assert!(
            help.stdout.starts_with("{\n  \"path\": \"intlify sync\","),
            "{}",
            help.stdout
        );
        assert!(help.stdout.ends_with("}\n"));
        let piped = run(&args("sync --help --json"), dir.path()).unwrap();
        assert_eq!(piped.stdout.matches('\n').count(), 1);
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&help.stdout).unwrap(),
            serde_json::from_str::<serde_json::Value>(&piped.stdout).unwrap()
        );
        let failed = run_on(&args("sync --json"), dir.path(), terminal).unwrap();
        assert_eq!(failed.stderr.matches('\n').count(), 1);
        // Text is text on a terminal too.
        let text = run_on(&args("sync --help"), dir.path(), terminal).unwrap();
        assert!(text.stdout.starts_with("Usage: intlify sync"));
    }

    #[test]
    fn a_usage_error_is_reported_as_json_when_json_is_asked_for() {
        let dir = tempfile::tempdir().unwrap();
        let output = run(&args("--json sync --force"), dir.path()).unwrap();
        assert_eq!(output.exit_code, 2);
        assert_eq!(
            error_of(&output),
            json!({
                "status": "action_required",
                "reason": "unknown_option",
                "message": "Unknown option --force for intlify sync.",
                "next": [{
                    "command": "intlify sync --help",
                    "argv": ["intlify", "sync", "--help"],
                    "when": "To see what the command takes",
                }],
                "data": { "option": "--force" },
                "issues": [],
                "retryable": false,
            })
        );
        let error = error_of(&run(&args("sync --reporter json --json"), dir.path()).unwrap());
        assert_eq!(
            error["data"],
            json!({ "option": "--reporter", "suggestion": "--json" })
        );
        let error = error_of(&run(&args("sync --jsn --json"), dir.path()).unwrap());
        assert_eq!(
            error["data"],
            json!({ "option": "--jsn", "suggestion": "--json" })
        );
        let error = error_of(&run(&args("identity uptade --json"), dir.path()).unwrap());
        assert_eq!(
            (error["reason"].clone(), error["data"]["suggestion"].clone()),
            (json!("unknown_command"), json!("update"))
        );
        let error =
            error_of(&run(&args("identity confirm --from 0a1b --json"), dir.path()).unwrap());
        assert_eq!(
            (error["reason"].clone(), error["next"][0]["command"].clone()),
            (
                json!("invalid_arguments"),
                json!("intlify identity confirm --help")
            )
        );
        let output = run(&args("sync --json=yes"), dir.path()).unwrap();
        assert_eq!(output.exit_code, 2);
        assert!(output
            .stderr
            .starts_with("error: Can't use --json=yes. Use --json or --no-json.\n"));
        // Help is JSON too.
        let output = run(&args("--json identity update --help"), dir.path()).unwrap();
        let help = json_of(&output);
        assert_eq!(help["path"], "intlify identity update");
        assert_eq!(help["options"], json!([]));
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
        let error = |line: &str| error_of(&run(&args(line), dir.path()).unwrap());
        let commands = |document: &serde_json::Value| -> Vec<String> {
            document["next"]
                .as_array()
                .unwrap()
                .iter()
                .map(|next| next["command"].as_str().unwrap().to_owned())
                .collect()
        };

        let init = json("init --project mail --target-locale ja --no-agents --json");
        assert_eq!(init["outcome"], "created");
        assert_eq!(init["config"]["path"], "intlify.config.json");
        assert_eq!(init["config"]["projectId"], "mail");
        assert_eq!(init["config"]["requestedLocales"], json!(["en", "ja"]));
        assert_eq!(init["agents"], serde_json::Value::Null);
        assert_eq!(init["registry"], json!({ "path": ".intlify/registry" }));
        assert_eq!(init["plugin"], "intlify({ devUpdates: true })");
        assert_eq!(
            commands(&init),
            ["intlify identity update", "intlify sync", "intlify import"]
        );
        assert_eq!(init["warnings"], json!([]));
        let again = error("init --json");
        assert_eq!(
            (again["reason"].clone(), again["data"]["path"].clone()),
            (json!("config_exists"), json!("intlify.config.json"))
        );

        let early = run(&args("sync --json"), dir.path()).unwrap();
        assert_eq!(early.exit_code, 2);
        let early = error_of(&early);
        assert_eq!(early["reason"], "identity_update_required");
        assert_eq!(commands(&early), ["intlify identity update"]);
        let update = json("--json identity update");
        assert_eq!(update["outcome"], "updated");
        assert_eq!(
            update["registry"]["counts"],
            json!({ "kept": 0, "continued": 0, "allocated": 1, "restored": 0, "retired": 0 })
        );
        assert_eq!(update["registry"]["changes"][0]["change"], "allocated");
        assert_eq!(
            update["registry"]["changes"][0]["place"]["path"],
            "src/app.ts"
        );
        let unchanged = json("identity update --json");
        assert_eq!(
            (
                unchanged["outcome"].clone(),
                unchanged["registry"]["counts"].clone()
            ),
            (json!("unchanged"), serde_json::Value::Null)
        );

        let sync = json("sync --json");
        assert_eq!(
            (sync["workSet"].clone(), sync["outcome"].clone()),
            (
                json!({ "path": ".intlify/work-set.json", "items": 1, "kept": 0, "dropped": 0 }),
                json!("written")
            )
        );
        assert_eq!(commands(&sync), ["intlify import"]);
        let import = run(&args("import --json"), dir.path()).unwrap();
        assert_eq!(import.exit_code, 1);
        let import = error_of(&import);
        assert_eq!(import["reason"], "candidates_rejected");
        let issue = &import["issues"][0];
        assert_eq!(
            (issue["reason"].clone(), issue["locale"].clone()),
            (json!("candidate_invalid"), json!("ja"))
        );
        assert_eq!(issue["message"], "the candidate is empty");
        assert_eq!(commands(&import), ["intlify import"]);
        // An item left out, and one no message asks for, are named too.
        let path = dir.path().join(WORK_SET);
        let mut work: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        let mut stray = work.clone();
        stray["items"][0]["intentId"] = json!("0".repeat(32));
        stray["items"][0]["candidate"] = json!("受信トレイ");
        std::fs::write(&path, stray.to_string()).unwrap();
        let refused = error("import --json");
        let reasons: Vec<serde_json::Value> = refused["issues"]
            .as_array()
            .unwrap()
            .iter()
            .map(|issue| issue["reason"].clone())
            .collect();
        assert_eq!(
            reasons,
            [json!("candidate_missing"), json!("entry_unsolicited")]
        );
        // Fill the work set, and the import takes it.
        work["items"][0]["candidate"] = json!("受信トレイ");
        std::fs::write(&path, work.to_string()).unwrap();
        let imported = json("import --json");
        assert_eq!(
            (imported["store"].clone(), imported["outcome"].clone()),
            (
                json!({ "path": ".intlify/store", "imported": 1 }),
                json!("imported")
            )
        );
        let nothing = json("sync --json");
        assert_eq!(
            (
                nothing["workSet"].clone(),
                nothing["outcome"].clone(),
                nothing["next"].clone()
            ),
            (
                json!({ "path": null, "items": 0, "kept": 0, "dropped": 0 }),
                json!("unchanged"),
                json!([])
            )
        );
        let missing = run(&args("import --json"), dir.path()).unwrap();
        assert_eq!(missing.exit_code, 2);
        let missing = error_of(&missing);
        assert_eq!(missing["reason"], "work_set_missing");
        assert_eq!(commands(&missing), ["intlify sync"]);
        std::fs::write(&path, "{").unwrap();
        assert_eq!(error("import --json")["reason"], "work_set_unreadable");
        std::fs::remove_file(&path).unwrap();

        // A warning names its reason and place.
        unit("'Team inbox'\n  heading.title = name");
        let warned = json("identity update --json");
        assert_eq!(warned["outcome"], "updated");
        assert_eq!(warned["warnings"][0]["reason"], "attribute-value-dynamic");
        assert_eq!(warned["warnings"][0]["place"]["line"], 4);

        unit("'Hello, ' + name");
        let blocked = run(&args("identity update --json"), dir.path()).unwrap();
        assert_eq!(blocked.exit_code, 1);
        let blocked = error_of(&blocked);
        assert_eq!(blocked["reason"], "blocking_diagnostics");
        assert_eq!(blocked["issues"][0]["reason"], "sink-value-dynamic");
        assert_eq!(blocked["issues"][0]["field"], "src/app.ts:3:25");
        assert_eq!(blocked["issues"][0]["place"]["line"], 3);
        assert!(blocked["issues"][0]["fix"]
            .as_str()
            .unwrap()
            .contains("`intent("));
    }

    #[test]
    fn a_configuration_problem_is_reported_in_json_with_its_problems() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join(DEFAULT_CONFIG), "{}").unwrap();
        let output = run(&args("sync --json"), dir.path()).unwrap();
        assert_eq!(output.exit_code, 1);
        let error = error_of(&output);
        assert_eq!(
            (error["status"].clone(), error["reason"].clone()),
            (json!("error"), json!("invalid_config"))
        );
        assert_eq!(error["message"], "the configuration has 2 problems");
        let fields: Vec<&str> = error["issues"]
            .as_array()
            .unwrap()
            .iter()
            .map(|issue| issue["field"].as_str().unwrap())
            .collect();
        assert_eq!(fields, ["schemaVersion", "profiles"]);
        assert_eq!(error["issues"][0]["reason"], "invalid_value");
        let output = run(&args("identity init --json"), dir.path()).unwrap();
        assert_eq!(error_of(&output)["reason"], "invalid_config");
    }

    #[test]
    fn init_names_what_it_did_to_the_agents_file_in_json() {
        let dir = tempfile::tempdir().unwrap();
        let output = run(&args("init --project mail --json"), dir.path()).unwrap();
        assert_eq!(
            json_of(&output)["agents"],
            json!({ "path": "AGENTS.md", "outcome": "created" })
        );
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
                &[],
            );
            assert_eq!(result["agents"]["outcome"], name);
        }
        let output = run(
            &args("init --project mail --no-agents --json"),
            tempfile::tempdir().unwrap().path(),
        )
        .unwrap();
        assert_eq!(json_of(&output)["agents"], serde_json::Value::Null);
    }

    #[test]
    fn identity_init_reports_the_registry_it_made_and_what_stops_it() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join(DEFAULT_CONFIG),
            r#"{ "schemaVersion": "0", "profiles": { "app": { "projectId": "mail", "selectionScope": "mail.web", "requestedLocales": ["en"], "defaultRequestedLocale": "en", "defaultSourceLocale": "en" } } }"#,
        )
        .unwrap();
        let before = run(&args("sync --json"), dir.path()).unwrap();
        assert_eq!(before.exit_code, 2);
        let error = error_of(&before);
        assert_eq!(error["reason"], "registry_missing");
        assert_eq!(error["data"]["path"], ".intlify/registry");
        assert_eq!(
            error["next"][0]["argv"],
            json!(["intlify", "identity", "init"])
        );
        let made = run(&args("identity init --json"), dir.path()).unwrap();
        assert_eq!(
            json_of(&made),
            json!({
                "registry": { "path": ".intlify/registry" },
                "outcome": "created",
                "warnings": [],
                "next": [{
                    "command": "intlify identity update",
                    "argv": ["intlify", "identity", "update"],
                    "when": "To give each message in the sources an ID",
                }],
            })
        );
        let again = run(&args("identity init --json"), dir.path()).unwrap();
        assert_eq!(again.exit_code, 1);
        let error = error_of(&again);
        assert_eq!(error["reason"], "registry_exists");
        assert_eq!(error["next"][0]["command"], "intlify identity update");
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
        let outcome = |report: &UpdateReport| UpdateOutcome {
            report: report.clone(),
            warnings: vec![],
        };
        assert_eq!(
            updated_json(&outcome(&report))["registry"]["counts"],
            json!({ "kept": 4, "continued": 1, "allocated": 1, "restored": 1, "retired": 1 })
        );
        let unchanged = updated_json(&outcome(&UpdateReport::Unchanged));
        assert_eq!(
            (
                unchanged["outcome"].clone(),
                unchanged["registry"]["counts"].clone()
            ),
            (json!("unchanged"), serde_json::Value::Null)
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
        // Before an update, the registry gives no message an ID yet.
        let before = run(&args("status"), dir.path()).unwrap();
        assert_eq!(before.exit_code, 2);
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
        let invalid = json_of(&run(&args("status --json"), dir.path()).unwrap());
        assert_eq!(
            invalid["messages"][0]["locales"],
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
        let stale = json_of(&run(&args("status --json"), dir.path()).unwrap());
        // A read names no outcome.
        assert!(stale.get("outcome").is_none());
        assert_eq!(
            stale["summary"],
            json!({ "messages": 1, "translated": 0, "missing": 0, "stale": 1, "invalid": 0 })
        );
        assert_eq!(stale["next"][0]["argv"], json!(["intlify", "sync"]));
        let result = &stale["messages"][0];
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
        let warned = json_of(&run(&args("status --json"), dir.path()).unwrap());
        assert_eq!(warned["warnings"][0]["reason"], "text-unfollowed");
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
        let changed = json_of(&run(&args("sync --json"), dir.path()).unwrap());
        assert_eq!(
            changed["workSet"],
            json!({ "path": ".intlify/work-set.json", "items": 2, "kept": 1, "dropped": 1 })
        );
        assert_eq!(changed["outcome"], "written");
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
        let output = run(&args("sync --json"), dir.path()).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
        assert_eq!(output.exit_code, 1);
        assert_eq!(error_of(&output)["reason"], "io_failed");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), filled);
    }

    #[test]
    fn a_sync_says_what_it_kept_and_dropped_of_what_was_filled() {
        let synced = |items, kept, dropped| sync::Synced {
            items,
            kept,
            dropped,
            removed: false,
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
            listed_json(&messages, &[], &[]),
            json!({
                "messages": [],
                "summary": { "messages": 0, "translated": 0, "missing": 0, "stale": 0, "invalid": 0 },
                "warnings": [],
                "next": [],
            })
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
        let listed = json_of(&run(&args("status --json"), dir.path()).unwrap());
        let states: std::collections::BTreeMap<String, serde_json::Value> = listed["messages"]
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
            assert_eq!(stopped.exit_code, 2, "{line}");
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
            "sync --config web.json --json",
            "status --config web.json --json",
        ] {
            let error = error_of(&output(line));
            assert_eq!(error["reason"], "registry_does_not_fit", "{line}");
            let commands: Vec<&str> = error["next"]
                .as_array()
                .unwrap()
                .iter()
                .map(|next| next["command"].as_str().unwrap())
                .collect();
            assert_eq!(
                commands,
                [
                    "intlify identity init --config web.json",
                    "intlify identity update --config web.json"
                ],
                "{line}"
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
        let error = error_of(&run(&args("identity update --json"), dir.path()).unwrap());
        assert_eq!(error["reason"], "blocking_diagnostics");
        let reasons = |key: &str| -> Vec<serde_json::Value> {
            error[key]
                .as_array()
                .unwrap()
                .iter()
                .map(|item| item["reason"].clone())
                .collect()
        };
        assert_eq!(reasons("issues"), [json!("sink-value-dynamic")]);
        assert_eq!(reasons("warnings"), [json!("text-unfollowed")]);
        assert_eq!(
            error["next"][0]["argv"],
            json!(["intlify", "identity", "update"])
        );
    }

    #[test]
    fn an_option_is_not_read_as_the_value_of_another() {
        for (line, message) in [
            (
                "identity update --config --profile web",
                "Can't use --config without a value.",
            ),
            (
                "identity confirm --continue --from 0a1b",
                "Can't use --continue without a value.",
            ),
            (
                "identity confirm --allocate src/a.ts:1:2 --reason --profile web",
                "Can't use --reason without a value.",
            ),
            (
                "init --config --no-agents",
                "Can't use --config without a value.",
            ),
            (
                "init --project --target-locale ja",
                "Can't use --project without a value.",
            ),
        ] {
            assert_eq!(misuse(line), message, "{line}");
        }
        assert_eq!(
            init_request_of("--config=-web.json").config,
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
            output
                .stderr
                .starts_with("error: Can't use --config without a value.\n"),
            "{}",
            output.stderr
        );
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
    }

    #[test]
    fn cwd_names_the_directory_a_command_runs_in() {
        let dir = tempfile::tempdir().unwrap();
        let app = dir.path().join("apps/web");
        std::fs::create_dir_all(app.join("src")).unwrap();
        std::fs::write(
            app.join("src/app.ts"),
            "import { intent } from 'intlify'\nexport const save = intent('Save')\n",
        )
        .unwrap();
        let init = run(
            &args("--cwd apps/web init --project mail --target-locale ja --no-agents"),
            dir.path(),
        )
        .unwrap();
        assert_eq!(init.exit_code, 0, "{}", init.stderr);
        assert!(app.join(DEFAULT_CONFIG).is_file());
        assert!(!dir.path().join(DEFAULT_CONFIG).exists());
        // What it suggests runs in the same directory.
        assert!(
            init.stdout
                .contains("run `intlify identity update --cwd apps/web`"),
            "{}",
            init.stdout
        );
        let update = run(&args("identity update --cwd apps/web"), dir.path()).unwrap();
        assert_eq!(update.exit_code, 0, "{}", update.stderr);
        let sync = run(&args("sync --cwd=apps/web"), dir.path()).unwrap();
        assert_eq!(sync.exit_code, 0, "{}", sync.stderr);
        assert!(app.join(WORK_SET).is_file());
        assert!(
            sync.stdout
                .ends_with("run `intlify import --cwd apps/web`.\n"),
            "{}",
            sync.stdout
        );
        // A usage error after the directory is chosen is one too, and names
        // no directory.
        let output = run(
            &args("identity confirm --cwd apps/web --from 0a1b --json"),
            dir.path(),
        )
        .unwrap();
        assert_eq!((output.exit_code, output.stdout.as_str()), (2, ""));
        let error = error_of(&output);
        assert_eq!(error["status"], "action_required");
        assert_eq!(
            error["next"][0]["argv"],
            json!(["intlify", "identity", "confirm", "--help"])
        );
        // A directory that is not there, or a file, is a usage error.
        for target in ["apps/none", "apps/web/src/app.ts"] {
            let output = run(&args(&format!("sync --cwd {target}")), dir.path()).unwrap();
            assert_eq!(output.exit_code, 2, "{target}");
            assert_eq!(
                output.stderr,
                format!("error: Can't use --cwd {target}: it is not a directory.\n\nFor help, run:\n    intlify sync --help\n")
            );
        }
    }

    #[test]
    fn a_group_without_a_command_below_it_shows_its_help() {
        let dir = tempfile::tempdir().unwrap();
        for line in [
            "identity",
            "identity --config web.json",
            "--profile web identity",
        ] {
            let output = run(&args(line), dir.path()).unwrap();
            assert_eq!(output.exit_code, 0, "{line}");
            assert!(
                output
                    .stdout
                    .starts_with("Usage: intlify identity <command> [options]\n"),
                "{line}: {}",
                output.stdout
            );
        }
        let output = run(&args("identity --json"), dir.path()).unwrap();
        assert_eq!(json_of(&output)["path"], "intlify identity");
        // Nothing is read: no configuration is there.
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
    }

    #[test]
    fn an_import_names_each_warning_with_its_item() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("src")).unwrap();
        std::fs::write(
            dir.path().join("src/app.ts"),
            "import { intent } from 'intlify'\nexport function used(name: string): string {\n  return intent('Used by {$name}', { name })\n}\n",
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
        let filled = std::fs::read_to_string(&path).unwrap().replace(
            "\"candidate\": \"\"",
            "\"candidate\": \"{$name :number} が使用中\"",
        );
        std::fs::write(&path, filled).unwrap();
        let imported = json_of(&run(&args("import --json"), dir.path()).unwrap());
        assert_eq!(imported["store"]["imported"], 1);
        let warning = &imported["warnings"][0];
        assert_eq!(
            (warning["reason"].clone(), warning["locale"].clone()),
            (json!("number_function_on_text"), json!("ja"))
        );
        assert_eq!(warning["place"]["path"], "src/app.ts");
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
