// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! The experimental `init`, `registry`, `sync`, `import`, `status` and
//! `release` commands, from command-line arguments to output text.
//!
//! `intlify init` writes what a project needs before its first update: the
//! configuration file, an empty registry, and a section of `AGENTS.md` for
//! coding agents; then it says what to do next.
//! `intlify registry init` creates an empty registry where none is kept,
//! `intlify registry update` updates it from the current sources, and
//! `intlify registry confirm` takes the developer's explicit choices and
//! updates it in the same run: `--continue <place> --from <ID>` keeps an
//! active ID through its edit, `--allocate <place>` gives the declaration a
//! new ID, and `--restore <place> --from <ID>` gives a retired ID back to
//! it. Each reads the configuration file named by
//! `--config`, or `intlify.config.json` in the working directory or the one
//! `--cwd` names, and the profile named by `--profile` when the file
//! declares more than one. `intlify release verify` reads no configuration:
//! it checks the output a production build wrote, in `dist` or the
//! directory it is given, against the Release manifest there. The commands,
//! their options and their help come from one table.

use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use intlify_store::CandidateWarning;
use intlify_sync::place_key;
use serde_json::json;

use crate::args::{self, Asked, Given, Misuse};
use crate::config::{read_config, ProjectConfig};
use crate::defer::{self, Page};
use crate::deferral;
use crate::deferred::{is_deferrable, Record, DEFERRABLE, RECORD};
use crate::diagnostics::codes;
use crate::findings::{Findings, Onward};
use crate::fit::{fitted, Form, MOST};
use crate::help;
use crate::html::is_page;
use crate::identity::{
    self, intlify_line, option_words, shell_word, stops_a_check, Choice, ChoiceKind,
    IdentityFailure, UpdateOutcome, UpdateReport, Warning,
};
use crate::place::Place;
use crate::project::{self, STATE_DIR};
use crate::release::{self, Verification, MANIFEST_FILE};
use crate::report::{self, next_json, Context, Failure, InitAgain, Next};
use crate::scaffold::{self, Request, SectionChange, AGENTS_FILE, CLAUDE_FILE, CLAUDE_IMPORT};
use crate::scope::{self, NoScope, Scope, WHOLE};
use crate::sources::SOURCE_DIR;
use crate::status::{check_failed, listed_json, listed_text, Shows};
use crate::sync::{self, SyncError, STORE_DIR, WORK_SET};
use crate::table::{self, Command, Opt};
use crate::text;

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
    /// Whether standard error is written first, which shows where both go
    /// to one place: a receipt comes before the line a script reads.
    pub stderr_first: bool,
}

impl CommandOutput {
    fn success(stdout: String) -> Self {
        Self {
            exit_code: 0,
            stdout,
            stderr: String::new(),
            stderr_first: false,
        }
    }

    /// The output of a command that ended with `exit_code` and has only
    /// `stderr` to say, for a reader.
    fn stopped(exit_code: i32, stderr: String) -> Self {
        Self {
            exit_code,
            stdout: String::new(),
            stderr,
            stderr_first: false,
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
        Ok(Asked::Run(given)) => run_given(&given, cwd, reporter, terminal),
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
    let failure = report::usage_failure(misuse);
    match reporter {
        Reporter::Text => {
            let onward = Onward::from(&failure.found, &[]);
            let said = text::error(&failure, Form::WHOLE, None, &onward);
            CommandOutput::stopped(failure.exit_code(), said)
        }
        Reporter::Json => failed(&failure),
    }
}

/// The output of a command that failed as `failure` says, with `--json`:
/// nothing on standard output, and the error document on standard error.
fn failed(failure: &Failure) -> CommandOutput {
    CommandOutput::stopped(failure.exit_code(), failure.line())
}

/// The output of a command that succeeded, with `--json`: `document` on
/// standard output.
fn succeeded(document: &serde_json::Value) -> CommandOutput {
    CommandOutput::success(format!("{document}\n"))
}

/// The output of the command of `context`, which failed as `failure` says.
fn stopped(failure: &Failure, context: &Context<'_>, reporter: Reporter) -> CommandOutput {
    match reporter {
        Reporter::Text => failed_text(failure, context),
        Reporter::Json => failed(failure),
    }
}

/// The output of a command that failed as `failure` says, for a reader: the
/// error on standard error, whose lists point at the command that shows more
/// of them.
fn failed_text(failure: &Failure, context: &Context<'_>) -> CommandOutput {
    let onward = Onward::from(&failure.found, context.options);
    // A list that goes on has to come to an end.
    fitted(failure.found.places_on(), 1, |form| {
        let said = text::error(failure, form, Some(&context.as_json()), &onward);
        CommandOutput::stopped(failure.exit_code(), said)
    })
}

/// The command that shows the messages at `places`, each with its ID, given
/// `options`: those of their files, or, where these are many, of every file.
/// Where each `is_new`, none has a translation, and the list of the project
/// has those first.
fn messages_at<'a>(
    places: impl Iterator<Item = &'a Place>,
    is_new: bool,
    options: &[String],
) -> Next {
    let mut files: BTreeSet<&str> = places.map(|place| place.path.as_str()).collect();
    if is_new {
        files.clear();
    } else if files.len() > text::SHOWN {
        files = BTreeSet::from([SOURCE_DIR]);
    }
    let words = files.iter().flat_map(|file| option_words("--path", file));
    let words: Vec<String> = words.chain(options.iter().cloned()).collect();
    Next::of("status", &words, "to see them all")
}

/// The output of a command that succeeded, for a reader: `receipt` on
/// standard error, and after it on standard output, when that is not a
/// terminal, each file or directory the command `wrote`, on a line of its own.
fn receipted(terminal: Terminal, wrote: &[&str], receipt: String) -> CommandOutput {
    let mut stdout = String::new();
    if !terminal.stdout {
        for path in wrote {
            stdout.push_str(path);
            stdout.push('\n');
        }
    }
    CommandOutput {
        exit_code: 0,
        stdout,
        stderr: receipt,
        stderr_first: true,
    }
}

/// Run the command `given` names, with its options, from `cwd`. A group
/// named without a command below it shows its help.
fn run_given(given: &Given, cwd: &Path, reporter: Reporter, terminal: Terminal) -> CommandOutput {
    let command = given.command;
    if command.children().next().is_some() {
        return helped(command, reporter);
    }
    let dir = given.value(&table::CWD);
    let root = match dir {
        Some(dir) if !cwd.join(dir).is_dir() => {
            let message = format!(
                "Can't use --cwd {}: it is not a directory.",
                shell_word(&text::echoed(dir))
            );
            return misused(&Misuse::new(command, message), reporter);
        }
        Some(dir) => cwd.join(dir),
        None => cwd.to_path_buf(),
    };
    if command.path == ["release", "verify"] {
        return verify_release(given, &root, dir, reporter, terminal);
    }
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
        config: &config_path,
        options: &options,
        located: &located,
        own: &own,
        scope: &WHOLE,
    };
    let operation = match command.path {
        ["init"] => return init(given, &root, &config, &context, reporter, terminal),
        ["registry", "init"] => Operation::Init,
        ["registry", "update"] => Operation::Update,
        ["registry", "confirm"] => Operation::Confirm,
        ["sync"] => Operation::Sync,
        ["import"] => Operation::Import,
        path => {
            let asked = match path {
                ["defer"] => defer_asked(given),
                _ => status_asked(given, reporter),
            };
            match asked {
                Ok(operation) => operation,
                Err(message) => return misused(&Misuse::new(command, message), reporter),
            }
        }
    };
    let revise = given.list(&table::REVISE);
    let choices = if operation == Operation::Confirm {
        match choices(given) {
            Ok(choices) => choices,
            Err(message) => return misused(&Misuse::new(command, message), reporter),
        }
    } else {
        Vec::new()
    };
    let config = match read_config(&config_path, profile) {
        Ok(config) => config,
        Err(failure) => {
            return stopped(
                &report::config_failure(&failure, &context),
                &context,
                reporter,
            )
        }
    };
    let (scope, pages) = match scope_of(given, operation, &root, &config_path, &config) {
        Ok(scope) => scope,
        Err(NoScope {
            message,
            suggestion,
        }) => {
            let misuse = Misuse {
                suggestion,
                ..Misuse::new(command, message)
            };
            return misused(&misuse, reporter);
        }
    };
    let named = Named {
        choices: &choices,
        revise: &revise,
        pages: &pages,
    };
    let context = Context {
        scope: &scope,
        ..context
    };
    match reporter {
        Reporter::Json => execute_json(operation, &config, &named, &context),
        Reporter::Text => execute(operation, &config, &named, &context, terminal),
    }
}

/// The part of the project of `config`, read from the file `config_file`, that
/// `given` names for `operation`, which runs in `dir`, and the pages it names
/// for that to put off besides `index.html`. Of such pages, a command knows
/// those that the record has, and `intlify defer` those it is given as well.
fn scope_of(
    given: &Given,
    operation: Operation,
    dir: &Path,
    config_file: &Path,
    config: &ProjectConfig,
) -> Result<(Scope, Vec<Page>), NoScope> {
    let (paths, kind) = (given.list(&table::PATH), given.value(&table::KIND));
    let from = given.value(&table::NEXT);
    let pages = if operation == Operation::Defer {
        scope::pages(&paths, &config.root, dir)?
    } else {
        Vec::new()
    };
    let known: Vec<String> = if paths.is_empty() && from.is_none() {
        Vec::new()
    } else {
        let record = Record::read(&config.root).unwrap_or_default();
        let named = pages.iter().map(|page| page.path.as_str());
        let known = record.paths().filter(|path| is_page(path)).chain(named);
        known.map(str::to_owned).collect()
    };
    let scope = Scope::read(&paths, kind, from, dir, config_file, config, &known)?;
    Ok((scope, pages))
}

/// What `given` asks `intlify defer` to do. Nothing is put off unless a person
/// said how much of the project to put off.
fn defer_asked(given: &Given) -> Result<Operation, String> {
    let all = given.switch(&table::ALL);
    let part = [&table::PATH, &table::KIND];
    let part = part
        .into_iter()
        .find(|option| given.value(option).is_some());
    match (all, part) {
        (false, None) => {
            Err("Can't defer without a choice: give --all, a --path, or a --kind. Which text to ship as it is written is for a person to decide.".to_owned())
        }
        (true, Some(part)) => Err(format!(
            "Can't use --all with --{}: --all puts off every place.",
            part.name
        )),
        _ => match given.value(&table::KIND) {
            Some(kind) if codes().contains(&kind) && !is_deferrable(kind) => {
                let why = match kind {
                    "text-undecided-rest" => "each string it stands for is put off as text-undecided, or as markup-text-undecided where it is markup",
                    _ if stops_a_check(kind) => "it has to be fixed, and cannot be put off",
                    _ => "it stops nothing, so there is nothing to put off",
                };
                let can = DEFERRABLE.join(", ");
                Err(format!("Can't use --kind {kind}: {why}. These can be put off: {can}."))
            }
            _ => Ok(Operation::Defer),
        },
    }
}

/// What `given` asks `intlify status` to do, for `reporter` to report.
fn status_asked(given: &Given, reporter: Reporter) -> Result<Operation, String> {
    let check = given.switch(&table::CHECK);
    let is_given = |option: &Opt| given.value(option).is_some();
    if reporter == Reporter::Json && is_given(&table::NEXT) {
        return Err("Can't use --next with --json, which lists all there is.".to_owned());
    }
    if check {
        if let Some(part) = [&table::PATH, &table::KIND, &table::NEXT]
            .into_iter()
            .find(|option| is_given(option))
        {
            return Err(format!(
                "Can't use --check with --{}: a check is of the whole project.",
                part.name
            ));
        }
    }
    let deferred = given.switch(&table::DEFERRED);
    if deferred && check {
        return Err("Can't use --check with --deferred: run each by itself.".to_owned());
    }
    if deferred && is_given(&table::NEXT) && !is_given(&table::KIND) {
        return Err("Can't use --next with --deferred without a --kind: only the places of one kind go on from a place.".to_owned());
    }
    let status = |shows: Shows| Operation::Status { check, shows };
    let lists = [
        // What is put off is listed by kind, one of them or each.
        (
            &table::KIND,
            is_given(&table::KIND) && !deferred,
            status(Shows::Kind),
        ),
        (
            &table::KEPT,
            given.switch(&table::KEPT),
            status(Shows::Kept),
        ),
        (
            &table::UNASKED,
            given.switch(&table::UNASKED),
            status(Shows::Unasked),
        ),
        (&table::DEFERRED, deferred, Operation::Deferred),
    ];
    let mut asked = lists.into_iter().filter(|(_, is_asked, _)| *is_asked);
    match (asked.next(), asked.next()) {
        (Some((one, ..)), Some((other, ..))) => Err(format!(
            "Can't use --{} with --{}: each is listed in place of the messages.",
            one.name, other.name
        )),
        (Some((.., operation)), None) => Ok(operation),
        _ => Ok(status(Shows::Messages)),
    }
}

/// Check the output in the directory `given` names, `dist` unless it names
/// one, below `root`, against its Release manifest; `cwd` is `--cwd` as it
/// was given, which a command the output suggests repeats.
fn verify_release(
    given: &Given,
    root: &Path,
    cwd: Option<&str>,
    reporter: Reporter,
    terminal: Terminal,
) -> CommandOutput {
    let directory = given.operand.as_deref().unwrap_or(table::DIR.default);
    let options = cwd.map_or_else(Vec::new, |dir| option_words("--cwd", dir));
    let failure = match release::verify(&root.join(directory)) {
        Err(unverifiable) => report::release_unverifiable(directory, &unverifiable, &options),
        Ok(verification) if verification.problems.is_empty() => {
            return match reporter {
                Reporter::Json => succeeded(&verified_json(directory, &verification)),
                Reporter::Text => receipted(
                    terminal,
                    &[verification.manifest.identity.as_str()],
                    verified_text(directory, &verification),
                ),
            };
        }
        Ok(verification) => report::release_mismatch(directory, &verification),
    };
    match reporter {
        Reporter::Json => failed(&failure),
        Reporter::Text => {
            let words = verify_line(given.operand.as_deref(), &options);
            let all = Next::words(words, "to see them all");
            let onward = Onward::from(&failure.found, &[]);
            fitted(0, 0, |form| {
                let said = text::error(&failure, form, Some(&all), &onward);
                CommandOutput::stopped(failure.exit_code(), said)
            })
        }
    }
}

/// `intlify release verify` with `operand`, if any, and `options`, as JSON:
/// the command that shows every problem it finds. An operand that starts
/// with `-` comes after `--`.
fn verify_line(operand: Option<&str>, options: &[String]) -> Vec<String> {
    let mut argv: Vec<String> = ["intlify", "release", "verify"].map(str::to_owned).to_vec();
    let last = match operand {
        Some(operand) if operand.starts_with('-') => vec!["--".to_owned(), operand.to_owned()],
        Some(operand) => {
            argv.push(operand.to_owned());
            Vec::new()
        }
        None => Vec::new(),
    };
    argv.extend(options.iter().cloned());
    argv.push("--json".to_owned());
    argv.extend(last);
    argv
}

/// What `intlify release verify` checked in `directory`, for a reader.
fn verified_text(directory: &str, verification: &Verification) -> String {
    format!(
        "Verified {} in {directory} against {MANIFEST_FILE}\nThe Release's identity is {}\n",
        text::count(verification.manifest.outputs.len(), "file", "files"),
        verification.manifest.identity
    )
}

/// What `intlify release verify` checked in `directory`, as one JSON
/// document: the Release's identities and each file, by its path below
/// `directory`.
fn verified_json(directory: &str, verification: &Verification) -> serde_json::Value {
    let manifest = &verification.manifest;
    let files: Vec<serde_json::Value> = manifest
        .outputs
        .iter()
        .map(|output| {
            json!({
                "path": output.file,
                "roles": output.roles,
                "locales": output.locales,
                "integrity": output.integrity,
            })
        })
        .collect();
    json!({
        "release": {
            "directory": directory,
            "identity": manifest.identity,
            "link": manifest.link,
            "files": files,
        },
        "warnings": [],
        "next": [],
    })
}

/// The directory of the configuration file at `config`, which the paths of
/// a JSON document are relative to.
fn root_of(config: &Path) -> PathBuf {
    config
        .parent()
        .map_or_else(|| PathBuf::from("."), Path::to_path_buf)
}

/// Run `intlify init` in `dir` with the options `given`, writing the
/// configuration file that `config` names from there, as `context` says too.
fn init(
    given: &Given,
    dir: &Path,
    config: &Path,
    context: &Context<'_>,
    reporter: Reporter,
    terminal: Terminal,
) -> CommandOutput {
    let request = init_request(given, context.config.to_path_buf());
    let written = match scaffold::scaffold(&request) {
        Ok(report) => report,
        Err(failure) => {
            let refused = report::scaffold_failure(&failure, context, &init_again(given, context));
            return stopped(&refused, context, reporter);
        }
    };
    let registered = given
        .switch(&table::REGISTER)
        .then(|| identity::update(&written.config))
        .transpose();
    // From here on, the update is the command to run again.
    let update = Context {
        words: "registry update",
        options: context.located,
        own: &[],
        ..*context
    };
    match (registered, reporter) {
        (Ok(outcome), Reporter::Text) => {
            let warnings = outcome.as_ref().map(|outcome| &outcome.warnings[..]);
            let found = Findings::new(&[], warnings.unwrap_or_default(), &WHOLE);
            let onward = Onward::from(&found, context.located).before_steps();
            fitted(0, 0, |form| {
                receipted(
                    terminal,
                    &[config.display().to_string().as_str()],
                    initialized(
                        dir,
                        config,
                        &written,
                        outcome.as_ref(),
                        (&found, &onward, form),
                        context.located,
                    ),
                )
            })
        }
        (Ok(outcome), Reporter::Json) => succeeded(&initialized_json(
            config,
            &written,
            outcome.as_ref(),
            context.located,
        )),
        (Err(failure), Reporter::Text) => {
            let stopped = report::unregistered(&failure, &update);
            let found = &stopped.found;
            let onward = Onward::from(found, update.options).before_steps();
            fitted(0, 0, |form| {
                let why = text::error(&stopped, form, Some(&update.as_json()), &onward);
                CommandOutput {
                    exit_code: stopped.exit_code(),
                    ..receipted(
                        terminal,
                        &[config.display().to_string().as_str()],
                        uninitialized(dir, config, &written, (&why, found), update.options),
                    )
                }
            })
        }
        (Err(failure), Reporter::Json) => {
            let mut stopped = report::unregistered(&failure, &update);
            stopped.data.extend(written_json(config, &written, None));
            failed(&stopped)
        }
    }
}

/// `intlify init` as `given`, in the same directory and with the same
/// configuration file.
fn init_again(given: &Given, context: &Context<'_>) -> InitAgain {
    let mut argv: Vec<String> = ["intlify", "init"].map(str::to_owned).to_vec();
    argv.extend(context.located.iter().cloned());
    if let Some(source) = given.value(&table::SOURCE_LOCALE) {
        argv.extend(option_words("--source-locale", source));
    }
    let targets = given.list(&table::TARGET_LOCALE);
    if !targets.is_empty() {
        argv.extend(option_words("--target-locale", &targets.join(",")));
    }
    for opt in [&table::AGENTS, &table::REGISTER] {
        if !given.switch(opt) {
            argv.push(format!("--no-{}", opt.name));
        }
    }
    InitAgain {
        words: argv,
        project: given
            .value(&table::PROJECT)
            .map_or_else(Vec::new, |project| option_words("--project", project)),
    }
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
        text_check: given.switch(&table::REGISTER),
    }
}

/// What `intlify init` wrote, what the update that followed it did, unless
/// it was not to run, and what to do next, as a JSON document; each command
/// it suggests is given `options`.
fn initialized_json(
    config: &Path,
    written: &scaffold::Report,
    outcome: Option<&UpdateOutcome>,
    options: &[String],
) -> serde_json::Value {
    let warnings = outcome.map_or(&[][..], |outcome| &outcome.warnings);
    let mut document = written_json(config, written, outcome.map(|outcome| &outcome.report));
    let deferred = outcome.map(deferral::updated_json);
    document.insert("deferred".to_owned(), json!(deferred));
    document.insert("outcome".to_owned(), json!("created"));
    document.insert("warnings".to_owned(), json!(report::warnings(warnings)));
    let when = if outcome.is_none() {
        "To give each message in the sources an ID, and after each edit of UI text"
    } else if warnings.iter().any(Warning::stops_a_check) {
        "After settling each warning, and after each edit of UI text"
    } else {
        "After each edit of UI text"
    };
    document.insert(
        "next".to_owned(),
        json!(next_json(&[
            Next::of("registry update", options, when),
            Next::of("sync", options, "To translate"),
            Next::of(
                "import",
                options,
                "After filling each candidate in .intlify/work-set.json",
            ),
        ])),
    );
    document.into()
}

/// What `intlify init` wrote, as the members of a JSON document: the
/// configuration, the registry with what `registered` it, the files coding
/// agents read, and the call that adds the plugin.
fn written_json(
    config: &Path,
    written: &scaffold::Report,
    registered: Option<&UpdateReport>,
) -> serde_json::Map<String, serde_json::Value> {
    let project = &written.config;
    let section = |file: &str, change: Option<SectionChange>| {
        change.map(|change| report::section_json(file, change))
    };
    let mut members = serde_json::Map::new();
    for (name, value) in [
        (
            "config",
            json!({
                "path": report::slashed(config),
                "profile": project.profile,
                "projectId": project.owner.identity().as_str(),
                "selectionScope": project.scope.as_str(),
                "requestedLocales": project.requested_locales,
                "defaultRequestedLocale": project.default_requested_locale,
                "defaultSourceLocale": project.default_source_locale,
                "sources": {
                    "exclude": project
                        .exclude
                        .patterns()
                        .iter()
                        .map(crate::exclude::Pattern::as_str)
                        .collect::<Vec<_>>(),
                    "textCheck": if project.text_check { "warn" } else { "off" },
                },
            }),
        ),
        (
            "registry",
            registry_json(registered.unwrap_or(&UpdateReport::Unchanged)),
        ),
        ("agents", json!(section(AGENTS_FILE, written.agents))),
        ("claude", json!(section(CLAUDE_FILE, written.claude))),
        ("plugin", json!(plugin_call(config))),
    ] {
        members.insert(name.to_owned(), value);
    }
    members
}

/// `items` joined by `, ` and broken into lines of at most 80 characters,
/// each after the first indented by `indent` spaces, where the first starts.
fn wrapped(items: &[&str], indent: usize) -> String {
    let mut out = String::new();
    let mut column = indent;
    for (index, item) in items.iter().enumerate() {
        let separator = if index + 1 < items.len() { "," } else { "" };
        let width = item.chars().count() + separator.len();
        if index > 0 {
            if column + 1 + width > 80 {
                out.push('\n');
                out.push_str(&" ".repeat(indent));
                column = indent;
            } else {
                out.push(' ');
                column += 1;
            }
        }
        out.push_str(item);
        out.push_str(separator);
        column += width;
    }
    out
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

/// What `intlify init`, run in `dir`, wrote, what the update that followed it
/// did, unless it was not to run, with the warnings it `found`, in a form, and
/// what to do next; each command it suggests is given `options`.
fn initialized(
    dir: &Path,
    config: &Path,
    written: &scaffold::Report,
    outcome: Option<&UpdateOutcome>,
    (found, onward, form): (&Findings, &Onward<'_>, Form),
    options: &[String],
) -> String {
    let mut out = created(config, written);
    if let Some(UpdateReport::Updated(changes)) = outcome.map(|outcome| &outcome.report) {
        let given: Vec<String> = changes
            .allocated
            .iter()
            .map(|(id, place)| format!("{id}  {place}"))
            .collect();
        let _ = writeln!(
            out,
            "Created an identity registry in {STATE_DIR}, with an ID for {}",
            text::count(given.len(), "message", "messages")
        );
        // None of them has a translation, and each of those is shown.
        let all = Next::of("status", options, "to see them all");
        out.push_str(&text::shown(&given, Some(&all), form));
    } else {
        let _ = writeln!(out, "Created an empty identity registry in {STATE_DIR}");
        if !written.config.root.join(SOURCE_DIR).is_dir() {
            let _ = writeln!(
                out,
                "Found no {SOURCE_DIR} directory beside {}, where Intlify reads sources",
                config.display()
            );
        }
    }
    let deferred = outcome.map_or_else(String::new, |outcome| {
        deferral::after_update(outcome, options)
    });
    for part in [found.warnings_text(form), onward.below(form), deferred] {
        if !part.is_empty() {
            let _ = write!(out, "\n{part}");
        }
    }
    let more = onward.more(form);
    out.push_str(&steps_after_init(
        dir,
        config,
        more.as_ref(),
        found,
        options,
    ));
    out
}

/// What `intlify init`, run in `dir`, wrote before the update that followed it
/// stopped, which stays, `why` that stopped, and what to do next, with how to
/// settle what it `found`. Each command it suggests is given `options`.
fn uninitialized(
    dir: &Path,
    config: &Path,
    written: &scaffold::Report,
    (why, found): (&str, &Findings),
    options: &[String],
) -> String {
    let mut out = created(config, written);
    let _ = writeln!(
        out,
        "Created an empty identity registry in {STATE_DIR}\nAll of this stays, so do not run intlify init again\n"
    );
    out.push_str(why);
    out.push_str(&steps_after_init(dir, config, None, found, options));
    out
}

/// The files `intlify init` wrote, but for the registry: the configuration,
/// with what it holds, and those coding agents read.
fn created(config: &Path, written: &scaffold::Report) -> String {
    let project = &written.config;
    let mut out = format!(
        "Created {} with the profile {}\n",
        config.display(),
        project.profile
    );
    let excluded: Vec<&str> = project
        .exclude
        .patterns()
        .iter()
        .map(crate::exclude::Pattern::as_str)
        .collect();
    let echoed = |given: &str| text::echoed(given).into_owned();
    let locales: Vec<String> = project
        .requested_locales
        .iter()
        .map(|locale| echoed(locale))
        .collect();
    let mut members = vec![
        ("projectId", echoed(project.owner.identity().as_str())),
        ("selectionScope", echoed(project.scope.as_str())),
        ("requestedLocales", text::names(&locales)),
        (
            "defaultRequestedLocale",
            echoed(&project.default_requested_locale),
        ),
        (
            "defaultSourceLocale",
            echoed(&project.default_source_locale),
        ),
        ("sources.exclude", wrapped(&excluded, 26)),
    ];
    if !project.text_check {
        members.push(("sources.textCheck", "off".to_owned()));
    }
    for (member, value) in members {
        let _ = writeln!(out, "  {member:<23} {value}");
    }
    for (file, section, had, change) in [
        (
            AGENTS_FILE,
            "the Intlify section for coding agents".to_owned(),
            "has the Intlify section for coding agents".to_owned(),
            written.agents,
        ),
        (
            CLAUDE_FILE,
            format!("the line {CLAUDE_IMPORT}"),
            // By the line, or as a link to the file.
            format!("has Claude Code read {AGENTS_FILE}"),
            written.claude,
        ),
    ] {
        let Some(change) = change else { continue };
        let said = match change {
            SectionChange::Created => format!("Created {file} with {section}"),
            SectionChange::Added => format!("Added {section} to {file}"),
            SectionChange::Updated => format!("Updated {section} in {file}"),
            SectionChange::Unchanged => format!("{file} already {had}"),
            SectionChange::LeftPath => {
                format!("Left {file} alone, which holds nothing but a path, as Git writes a link where links are off; if it is no link, write {section} in its place, and if it is one to another file than the {AGENTS_FILE} beside it, add the line to that file yourself, with the path from its directory, unless it has the line already")
            }
            SectionChange::Left => {
                format!("Left {file} alone, a link to another file than the {AGENTS_FILE} beside it; add {section} to that file yourself, with the path from its directory, unless it has the line already")
            }
        };
        let _ = writeln!(out, "{said}");
    }
    out
}

/// The names a configuration of Vite may have, in the order Vite looks for
/// them.
const VITE_CONFIGS: [&str; 6] = [
    "vite.config.js",
    "vite.config.mjs",
    "vite.config.ts",
    "vite.config.cjs",
    "vite.config.mts",
    "vite.config.cts",
];

/// The configuration that Vite reads in `dir`, or the one to write there.
fn vite_config(dir: &Path) -> &'static str {
    VITE_CONFIGS
        .into_iter()
        .find(|name| dir.join(name).is_file())
        .unwrap_or("vite.config.ts")
}

/// What to do after `intlify init`, which wrote `config` as named from `dir`,
/// where it runs, and whose update told of what it `found`; `more` lists what
/// that left out, and each command is given `options`. Whether to settle only a
/// part now is for a person to decide, so no command that does it is named.
fn steps_after_init(
    dir: &Path,
    config: &Path,
    more: Option<&Next>,
    found: &Findings,
    options: &[String],
) -> String {
    let command = |words: &str| intlify_line(words, options);
    let mut plugin = vec!["import intlify from 'intlify/vite'".to_owned()];
    if config != Path::new(DEFAULT_CONFIG) {
        // It is `dir`, unless the configuration of Vite says another.
        plugin.push("// `config` is a path from the `root` of Vite".to_owned());
    }
    plugin.push(format!("plugins: [{}]", plugin_call(config)));
    let mut steps = Vec::new();
    if let Some(more) = more {
        steps.push((more.when.clone(), vec![more.line()]));
    }
    if found.warns_of_a_stop() {
        steps.push((
            "Settle each warning as its fix says; this file helps decide about each string"
                .to_owned(),
            vec!["node_modules/intlify/AGENTS.md".to_owned()],
        ));
    }
    steps.extend([
        (
            format!(
                "Add the plugin in {} (Vite and Vite+ only for now)",
                vite_config(dir)
            ),
            plugin,
        ),
        (
            "Write UI text in the source, as \"Getting started\" in this file shows".to_owned(),
            vec!["node_modules/intlify/README.md".to_owned()],
        ),
        (
            "After editing UI text, give each new message an ID".to_owned(),
            vec![command("registry update")],
        ),
        (
            "To translate, write the work set, fill each candidate in it, and import it".to_owned(),
            vec![command("sync"), command("import")],
        ),
        (
            "Build with Vite; a build stops while a requested locale lacks a translation"
                .to_owned(),
            vec![],
        ),
    ]);
    if found.may_be_put_off() {
        steps.push((
            "Whether to settle only a part of the text now is for a person to decide; \"Putting off what is not settled\" in this file shows how"
                .to_owned(),
            vec!["node_modules/intlify/README.md".to_owned()],
        ));
    }
    text::next_steps(&steps)
}

/// The options `given` names that only its command takes, as words in the
/// order given, for a command that runs it again: the choices of
/// `registry confirm`, for one. Where a list went on from is not among them,
/// as what runs again starts at the first.
fn own_words(given: &Given) -> Vec<String> {
    let mut words = Vec::new();
    for (opt, value) in &given.options {
        let is_global = table::GLOBALS.iter().any(|global| global.name == opt.name);
        if is_global || opt.name == table::NEXT.name {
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
    /// With `check`, a translation that is not current or a warning of the
    /// analysis fails the command.
    Status {
        check: bool,
        shows: Shows,
    },
    /// List each place whose author put it off.
    Deferred,
    Defer,
}

/// What the command line names for a command to work on.
#[derive(Clone, Copy)]
struct Named<'a> {
    /// The choices of a confirmation.
    choices: &'a [Choice],
    /// The places of the messages whose translations a sync is to revise.
    revise: &'a [String],
    /// The pages to put the text of off, besides `index.html`.
    pages: &'a [Page],
}

/// One choice as the command line names it, before its parts are checked.
struct NamedChoice {
    /// `continue`, `allocate` or `restore`.
    flag: &'static str,
    place: String,
    from: Option<String>,
    reason: Option<String>,
}

impl NamedChoice {
    /// The option it was given by, as an error names it.
    fn echoed(&self) -> String {
        let place = text::echoed(&self.place);
        format!("--{} {}", self.flag, shell_word(&place))
    }
}

/// The choices of `registry confirm`, in the order `given` names them: each
/// `--continue` or `--restore` takes the `--from` after it, and each choice
/// the `--reason` after it, if any.
fn choices(given: &Given) -> Result<Vec<Choice>, String> {
    let mut named: Vec<NamedChoice> = Vec::new();
    for (opt, value) in &given.options {
        let last = named.last_mut();
        match (opt.name, last) {
            ("continue" | "allocate" | "restore", _) => named.push(NamedChoice {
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
                return Err(format!("Can't use --from with {}.", choice.echoed()))
            }
            ("from", Some(choice)) if choice.from.is_some() => {
                return Err(format!("Can't use --from twice with {}.", choice.echoed()))
            }
            ("from", Some(choice)) => choice.from = Some(value.clone()),
            ("reason", None) => {
                return Err("Can't use --reason without a choice before it.".to_owned())
            }
            ("reason", Some(choice)) if choice.reason.is_some() => {
                return Err(format!(
                    "Can't use --reason twice with {}.",
                    choice.echoed()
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
            let shown = choice.echoed();
            let kind = match (choice.flag, choice.from) {
                ("allocate", _) => ChoiceKind::Allocate,
                (_, None) => return Err(format!("Can't use {shown} without a --from.")),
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

/// Run `operation` on the project of `config` and on what the command line
/// `named`, where `context` says, writing to `terminal`.
fn execute(
    operation: Operation,
    config: &ProjectConfig,
    named: &Named<'_>,
    context: &Context<'_>,
    terminal: Terminal,
) -> CommandOutput {
    let options = context.options;
    let sync_failed =
        |failure: &SyncError| failed_text(&report::sync_failure(failure, context), context);
    match operation {
        Operation::Init => match identity::init(config) {
            Ok(_) => receipted(
                terminal,
                &[STATE_DIR],
                format!(
                    "Created an empty identity registry in {STATE_DIR}\n{}",
                    text::next_steps(&[(
                        "After editing UI text, give each new message an ID".to_owned(),
                        vec![intlify_line("registry update", options)],
                    )])
                ),
            ),
            Err(failure) => failed_text(&report::identity_failure(&failure, context, &[]), context),
        },
        Operation::Update => updated(identity::update(config), context, &[], terminal),
        // Nothing of a stopped confirmation is kept, so the commands it
        // suggests name these choices again, but for any it refused.
        Operation::Confirm => updated(
            identity::confirm(config, named.choices),
            context,
            named.choices,
            terminal,
        ),
        Operation::Sync => match sync::sync(config, named.revise) {
            Ok(synced) => synced_output(&synced, options, terminal),
            Err(failure) => sync_failed(&failure),
        },
        Operation::Import => match sync::import(config) {
            Ok(imported) => imported_output(&imported, options, terminal),
            Err(failure) => sync_failed(&failure),
        },
        Operation::Status { check, shows } => match sync::list(config) {
            Ok(listing) => listed_text(&listing, context, terminal, check, shows),
            Err(failure) => sync_failed(&failure),
        },
        Operation::Deferred => match project::deferral(config) {
            Ok((deferral, stopping)) => {
                CommandOutput::stopped(0, deferral::listed_text(&deferral, stopping, context))
            }
            Err(failure) => failed_text(&report::identity_failure(&failure, context, &[]), context),
        },
        Operation::Defer => match defer::defer(config, context.scope, named.pages) {
            Ok(put_off) => receipted(
                terminal,
                (put_off.added().places > 0).then_some(RECORD).as_slice(),
                put_off.text(context),
            ),
            Err(failure) => failed_text(&report::identity_failure(&failure, context, &[]), context),
        },
    }
}

/// What the command writes of an import: where it put what it took, and
/// [`imported_text`].
fn imported_output(
    imported: &sync::Imported,
    options: &[String],
    terminal: Terminal,
) -> CommandOutput {
    let written = (imported.count > 0).then_some(STORE_DIR);
    fitted(imported.warnings.len(), 0, |form| {
        receipted(
            terminal,
            written.as_slice(),
            imported_text(imported, options, form),
        )
    })
}

/// What an import took into the Store, what it left, how much is put off, and
/// the translations its author is told something of, those told the same
/// together, as many of them as a report in `form` has rows: as there is room
/// for, as the import cannot be run again to show the rest. A command it names
/// is given `options`.
fn imported_text(imported: &sync::Imported, options: &[String], form: Form) -> String {
    let deferred = deferral::after(imported.deferred, options);
    let left = text::count(imported.left, "optional item", "optional items");
    if imported.count == 0 {
        let rest = if imported.left > 0 {
            format!("; {left} may stay empty")
        } else {
            String::new()
        };
        return format!("No candidate is filled in {WORK_SET}, so nothing was imported{rest}\n")
            + &deferred;
    }
    let mut receipt = format!(
        "Imported {} into {STORE_DIR}\n",
        text::count(imported.count, "translation", "translations")
    );
    if imported.left > 0 {
        let _ = writeln!(receipt, "Left {left} empty");
    }
    receipt.push_str(&deferred);
    let mut asking = Vec::new();
    let mut unchanged = Vec::new();
    for (subject, warning) in &imported.warnings {
        let path = place_key(&subject.place).0;
        match warning {
            CandidateWarning::NumberFunction(_) => {
                asking.push((path, format!("{subject}: {warning}")));
            }
            CandidateWarning::Unchanged => unchanged.push((path, subject.to_string())),
        }
    }
    let mut most = form.rows;
    let mut warn = |items: &[(&str, String)], one: &str, many: &str, fix: &str| {
        if items.is_empty() {
            return;
        }
        let _ = writeln!(
            receipt,
            "\nWarning: {} {}\n  fix: {fix}",
            text::count(items.len(), "translation", "translations"),
            if items.len() == 1 { one } else { many },
        );
        let (shown, others) = items.split_at(items.len().min(most));
        most -= shown.len();
        for (_, item) in shown {
            let _ = writeln!(receipt, "    {item}");
        }
        if !others.is_empty() {
            let _ = writeln!(
                receipt,
                "    and {} more{}",
                others.len(),
                text::files(others.iter().map(|(path, _)| *path), form.items)
            );
        }
    };
    warn(
        &asking,
        "asks something of a call that its source does not",
        "ask something of a call that their source does not",
        &report::number_fix(options),
    );
    warn(
        &unchanged,
        "is the same as its source",
        "are the same as their source",
        &report::unchanged_fix(options),
    );
    receipt
}

/// What the command writes of a sync: the work set, if it wrote one, and
/// [`synced_text`].
fn synced_output(synced: &sync::Synced, options: &[String], terminal: Terminal) -> CommandOutput {
    let written = (synced.items() > 0).then_some(WORK_SET);
    fitted(0, 0, |form| {
        receipted(
            terminal,
            written.as_slice(),
            synced_text(synced, options, form),
        )
    })
}

/// What a sync wrote, what it kept of the filled candidates before it, how
/// much is put off, and what to do next, as a report in `form` says it; the
/// command it suggests carries `options`.
fn synced_text(synced: &sync::Synced, options: &[String], form: Form) -> String {
    let written = synced.items() > 0;
    let mut out = if written {
        format!("Wrote {} to {WORK_SET}\n", written_items(synced))
    } else if synced.removed {
        format!("Nothing is left to translate, so {WORK_SET} was removed\n")
    } else {
        "Nothing is left to translate; there is no work set to fill\n".to_owned()
    };
    let untranslated = &synced.untranslated;
    let (first, others) = untranslated.split_at(untranslated.len().min(form.items));
    for place in first {
        let _ = writeln!(out, "The message at {place} has no translation to revise");
    }
    if !others.is_empty() {
        let _ = writeln!(
            out,
            "{}{} of the places named {} no translation to revise",
            others.len(),
            if first.is_empty() { "" } else { " more" },
            if others.len() == 1 { "has" } else { "have" }
        );
    }
    if synced.kept > 0 {
        let _ = writeln!(
            out,
            "Kept {} from the work set that was there",
            text::count(synced.kept, "filled candidate", "filled candidates")
        );
    }
    if synced.dropped > 0 {
        let _ = writeln!(
            out,
            "Dropped {} whose message or translation changed, or that no item needs now",
            text::count(synced.dropped, "filled candidate", "filled candidates")
        );
    }
    out.push_str(&deferral::after(synced.deferred, options));
    if written {
        out.push_str(&text::next_steps(&[(
            to_fill(synced).to_owned(),
            vec![intlify_line("import", options)],
        )]));
    } else if !synced.refused.is_empty() {
        let refused: Vec<&str> = synced.refused.iter().map(String::as_str).collect();
        out.push_str(&text::next_steps(&[(
            report::refused_locales_fix(&refused),
            Vec::new(),
        )]));
    }
    out
}

/// The items a sync wrote, by what a build does without each.
fn written_items(synced: &sync::Synced) -> String {
    let parts: Vec<String> = [
        (synced.required, "item to translate", "items to translate"),
        (
            synced.revisions,
            "translation to revise",
            "translations to revise",
        ),
        (synced.optional, "optional item", "optional items"),
    ]
    .into_iter()
    .filter(|(items, ..)| *items > 0)
    .map(|(items, one, many)| text::count(items, one, many))
    .collect();
    match parts.as_slice() {
        [first, second, third] => format!("{first}, {second}, and {third}"),
        parts => parts.join(" and "),
    }
}

/// What to do with the work set a sync wrote: only the candidate of an item
/// a build stops without has to be filled.
fn to_fill(synced: &sync::Synced) -> &'static str {
    if synced.required == synced.items() {
        "Fill each candidate in MF2, then import the work set"
    } else {
        "Fill each candidate in MF2 (one marked optional may stay empty), then import the work set"
    }
}

/// Run `operation` as `execute` does, reporting in one JSON document.
fn execute_json(
    operation: Operation,
    config: &ProjectConfig,
    named: &Named<'_>,
    context: &Context<'_>,
) -> CommandOutput {
    let options = context.options;
    match operation {
        Operation::Init => match identity::init(config) {
            Ok(_) => succeeded(&json!({
                "registry": { "path": STATE_DIR },
                "outcome": "created",
                "warnings": [],
                "next": next_json(&[Next::of(
                    "registry update",
                    options,
                    "To give each message in the sources an ID",
                )]),
            })),
            Err(failure) => failed(&report::identity_failure(&failure, context, &[])),
        },
        Operation::Update | Operation::Confirm => {
            let (result, taken) = if operation == Operation::Confirm {
                (identity::confirm(config, named.choices), named.choices)
            } else {
                (identity::update(config), &[][..])
            };
            match result {
                Ok(outcome) => succeeded(&updated_json(&outcome)),
                Err(failure) => failed(&report::identity_failure(&failure, context, taken)),
            }
        }
        Operation::Sync => match sync::sync(config, named.revise) {
            Ok(synced) => succeeded(&synced_json(&synced, options)),
            Err(failure) => failed(&report::sync_failure(&failure, context)),
        },
        Operation::Import => match sync::import(config) {
            Ok(imported) => succeeded(&json!({
                "store": {
                    "path": STORE_DIR,
                    "imported": imported.count,
                    "left": imported.left,
                },
                "deferred": deferral::json(imported.deferred),
                "outcome": if imported.count > 0 { "imported" } else { "unchanged" },
                "warnings": report::import_warnings(&imported.warnings, options),
                "next": [],
            })),
            Err(failure) => failed(&report::sync_failure(&failure, context)),
        },
        Operation::Status { check, shows } => match sync::list(config) {
            Ok(listing) => match check_failed(&listing, options, check, shows) {
                Some(failure) => failed(&failure),
                None => succeeded(&listed_json(&listing, context, shows)),
            },
            Err(failure) => failed(&report::sync_failure(&failure, context)),
        },
        Operation::Deferred => match project::deferral(config) {
            Ok((deferral, _)) => succeeded(&deferral::listed_json(&deferral, context)),
            Err(failure) => failed(&report::identity_failure(&failure, context, &[])),
        },
        Operation::Defer => match defer::defer(config, context.scope, named.pages) {
            Ok(put_off) => succeeded(&put_off.json(context)),
            Err(failure) => failed(&report::identity_failure(&failure, context, &[])),
        },
    }
}

/// What a sync wrote, and the import to run after filling it, as a JSON
/// document; the import is given `options`.
fn synced_json(synced: &sync::Synced, options: &[String]) -> serde_json::Value {
    let written = synced.items() > 0;
    let next = if written {
        vec![Next::of(
            "import",
            options,
            if synced.required == synced.items() {
                "After filling each candidate in .intlify/work-set.json"
            } else {
                "After filling each candidate in .intlify/work-set.json (one marked optional may stay empty)"
            },
        )]
    } else {
        Vec::new()
    };
    json!({
        "workSet": {
            "path": written.then_some(WORK_SET),
            "items": synced.items(),
            "required": synced.required,
            "optional": synced.optional,
            "revisions": synced.revisions,
            "untranslated": synced.untranslated,
            "kept": synced.kept,
            "dropped": synced.dropped,
        },
        "deferred": deferral::json(synced.deferred),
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

/// What an update did, as a JSON document: each change with its place, how
/// many of each it made, how much is put off, and the warnings of the analysis.
fn updated_json(outcome: &UpdateOutcome) -> serde_json::Value {
    json!({
        "registry": registry_json(&outcome.report),
        "deferred": deferral::updated_json(outcome),
        // The record of what is put off is a file it writes too.
        "outcome": match (&outcome.report, &outcome.removed) {
            (UpdateReport::Unchanged, None) => "unchanged",
            _ => "updated",
        },
        "warnings": report::warnings(&outcome.warnings),
        "next": [],
    })
}

/// The registry and what an update did to it, as JSON: each change, and how
/// many of each it made, or `null` for both when it made none.
fn registry_json(report: &UpdateReport) -> serde_json::Value {
    json!({
        "path": STATE_DIR,
        "changes": changes(report),
        "counts": match report {
            UpdateReport::Unchanged => serde_json::Value::Null,
            UpdateReport::Updated(changes) => json!({
                "kept": changes.kept,
                "continued": changes.continued.len(),
                "allocated": changes.allocated.len(),
                "restored": changes.restored.len(),
                "retired": changes.retired.len(),
            }),
        },
    })
}

/// Each ID an update continued, allocated, restored or retired, with the
/// place of its declaration, or where that was and its text.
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
    results.extend(changes.retired.iter().map(|retired| {
        json!({
            "change": "retired",
            "id": retired.id,
            "place": null,
            "removedFrom": retired.was.location,
            "text": retired.text,
        })
    }));
    results
}

/// What an update or a confirmation of `choices` printed: what it did and
/// the warnings its analysis gave on standard error, and the registry on
/// standard output when that is not a terminal, with the record of what is put
/// off where it took something out of that. A command the report of a stopped
/// one suggests is given the context's options first.
fn updated(
    result: Result<UpdateOutcome, IdentityFailure>,
    context: &Context<'_>,
    choices: &[Choice],
    terminal: Terminal,
) -> CommandOutput {
    match result {
        Ok(outcome) => {
            let found = Findings::new(&[], &outcome.warnings, &WHOLE);
            let onward = Onward::from(&found, context.options);
            let retired = match &outcome.report {
                UpdateReport::Updated(changes) => changes.retirements(),
                UpdateReport::Unchanged => Vec::new(),
            };
            fitted(retired.len(), room_for(&retired), |form| {
                let mut receipt = reported(&outcome.report, form, context.options);
                for part in [
                    found.warnings_text(form),
                    onward.below(form),
                    deferral::after_update(&outcome, context.options),
                    text::steps(onward.more(form).as_slice(), 1, form),
                ] {
                    if !part.is_empty() {
                        let _ = write!(receipt, "\n{part}");
                    }
                }
                let record = outcome.removed.as_ref().map(|_| RECORD);
                let wrote = [STATE_DIR].into_iter().chain(record);
                receipted(terminal, &wrote.collect::<Vec<_>>(), receipt)
            })
        }
        Err(failure) => failed_text(
            &report::identity_failure(&failure, context, choices),
            context,
        ),
    }
}

/// How many of the first of `lines` a quarter of a report has room for, and a
/// few in any case, which come before all else too.
fn room_for(lines: &[String]) -> usize {
    let mut room = MOST / 4;
    let fits = |line: &&String| {
        let size = line.len() + "  \n".len();
        let fits = size <= room;
        room = room.saturating_sub(size);
        fits
    };
    lines.iter().take_while(fits).count().max(text::SHOWN)
}

/// What an update did, in `form`, whose rows are the retired IDs; the command
/// that shows each message is given `options`.
fn reported(report: &UpdateReport, form: Form, options: &[String]) -> String {
    match report {
        UpdateReport::Unchanged => "The identity registry is up to date\n".to_owned(),
        UpdateReport::Updated(changes) => {
            let mut out = format!("Updated the identity registry in {STATE_DIR}\n");
            for (label, count) in [
                ("kept", changes.kept),
                ("continued", changes.continued.len()),
                ("allocated", changes.allocated.len()),
                ("restored", changes.restored.len()),
                ("retired", changes.retired.len()),
            ] {
                let _ = writeln!(out, "  {label:<10} {count}");
            }
            let (mut items, mut places) = (Vec::new(), Vec::new());
            for (label, list, is_new) in [
                ("continued", &changes.continued, false),
                ("allocated", &changes.allocated, true),
                ("restored ", &changes.restored, false),
            ] {
                items.extend(
                    list.iter()
                        .map(|(id, place)| format!("{label}  {id}  {place}")),
                );
                places.extend(list.iter().map(|(_, place)| (place, is_new)));
            }
            if !items.is_empty() {
                let left_out = places.get(form.items..).unwrap_or_default();
                let is_new = left_out.iter().all(|(_, is_new)| *is_new);
                let left_out = left_out.iter().map(|(place, _)| *place);
                out.push('\n');
                out.push_str(&text::shown(
                    &items,
                    Some(&messages_at(left_out, is_new, options)),
                    form,
                ));
            }
            if !changes.retired.is_empty() {
                out.push('\n');
                out.push_str(&changes.retired_text(form));
            }
            out
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;
    use crate::deferred::Deferred;
    use crate::fit::{FAILED, LINE};
    use crate::identity::About;
    use crate::limits::CAPTURE_LIMITS;
    use crate::project::LAST_UPDATE;

    /// What `line` asks of `intlify registry confirm`: its choices, or the
    /// usage error it makes.
    fn confirmed(line: &str) -> Result<Vec<Choice>, String> {
        match args::read(&args(&format!("registry confirm {line}"))) {
            Some(Ok(Asked::Run(given))) => choices(&given),
            Some(Err(misuse)) => Err(misuse.message),
            other => panic!("{line}: {other:?}"),
        }
    }

    /// The usage error `line` makes.
    fn misuse(line: &str) -> String {
        match args::read(&args(line)) {
            Some(Err(misuse)) => misuse.message,
            Some(Ok(Asked::Run(given))) if given.command.path == ["registry", "confirm"] => {
                choices(&given).unwrap_err()
            }
            other => panic!("{line}: {other:?}"),
        }
    }

    /// What `test` gives in the context of `registry update`, run where the
    /// configuration file is, with no options.
    fn in_context<T>(test: impl FnOnce(&Context<'_>) -> T) -> T {
        test(&Context {
            words: "registry update",
            root: Path::new("."),
            config: Path::new(DEFAULT_CONFIG),
            options: &[],
            located: &[],
            own: &[],
            scope: &WHOLE,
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
                "registry confirm --json --allocate src/a.ts:1:1 --reason=-why --profile web"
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
            &args("registry confirm --allocate src/a.ts:1:1 --json"),
            dir.path(),
        )
        .unwrap();
        let error = error_of(&output);
        assert_eq!(error["reason"], "profile_required");
        assert_eq!(
            error["next"][0]["argv"],
            json!([
                "intlify",
                "registry",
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
        let synced = |required, removed| sync::Synced {
            required,
            removed,
            ..sync::Synced::default()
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
                about: about.map(|name| About::Name(name.to_owned())),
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
                            "markup-not-assembled",
                            Some((None, "It is text.", "Assemble it.")),
                        ),
                        warning(
                            9,
                            "parameter-extra",
                            Some((Some("$size"), "It is extra.", "Remove it.")),
                        ),
                        warning(
                            10,
                            "markup-not-assembled",
                            Some((None, "It is text.", "Assemble it.")),
                        ),
                        warning(12, "the ja translation formats $count differently", None),
                    ],
                    deferred: Deferred::default(),
                    removed: None,
                }),
                context,
                &[],
                Terminal::default(),
            )
        });
        assert_eq!(output.exit_code, 0);
        // Piped, standard output names the registry; what the update did and
        // its warnings are on standard error, each kind once, with every
        // place it is at.
        assert_eq!(output.stdout, ".intlify/registry\n");
        assert_eq!(
            output.stderr,
            concat!(
                "The identity registry is up to date\n",
                "\n",
                "Warning: The project has 4 warnings that stop a production build\n",
                "  markup-not-assembled: It is text.\n",
                "  fix: Assemble it.\n",
                "    src/search.ts:4:17  'record.name'\n",
                "    src/search.ts:10:17  'record.name'\n",
                "  parameter-extra: It is extra.\n",
                "  fix: Remove it.\n",
                "    src/search.ts:9:17  ($size)  'record.name'\n",
                "  the ja translation formats $count differently\n",
                "    src/search.ts:12:17  'record.name'\n",
            )
        );
    }

    #[test]
    fn an_update_without_warnings_says_only_what_it_did() {
        let outcome = || {
            Ok(UpdateOutcome {
                report: UpdateReport::Unchanged,
                warnings: vec![],
                deferred: Deferred::default(),
                removed: None,
            })
        };
        let output = in_context(|context| updated(outcome(), context, &[], Terminal::default()));
        assert_eq!(
            (output.exit_code, output.stderr.as_str()),
            (0, "The identity registry is up to date\n")
        );
        // On a terminal, the receipt is all.
        let shown =
            in_context(|context| updated(outcome(), context, &[], Terminal { stdout: true }));
        assert_eq!(shown.stdout, "");
    }

    #[test]
    fn other_commands_are_not_this_modules() {
        assert_eq!(run(&args("fmt src"), Path::new(".")), None);
        assert_eq!(run(&[], Path::new(".")), None);
    }

    #[test]
    fn a_usage_error_names_what_is_wrong() {
        for (line, message) in [
            ("registry update --config", "Can't use --config without a value."),
            ("registry update --config=", "Can't use --config without a value."),
            ("registry update --profile a --profile b", "Can't use --profile twice."),
            ("registry update --force", "Unknown option --force for intlify registry update."),
            ("registry update init", "Unexpected argument init for intlify registry update."),
            ("registry sync", "Unknown command sync for intlify registry."),
            (
                "registry confirm",
                "Can't confirm without a choice: give a --continue, --allocate or --restore.",
            ),
            (
                "registry confirm --from 0a1b",
                "Can't use --from without a --continue or --restore before it.",
            ),
            (
                "registry confirm --reason why",
                "Can't use --reason without a choice before it.",
            ),
            (
                "registry confirm --continue src/a.ts:1:2",
                "Can't use --continue src/a.ts:1:2 without a --from.",
            ),
            (
                "registry confirm --restore src/a.ts:1:2",
                "Can't use --restore src/a.ts:1:2 without a --from.",
            ),
            (
                "registry confirm --continue src/a.ts:1:2 --from 0a1b --from 2c3d",
                "Can't use --from twice with --continue src/a.ts:1:2.",
            ),
            (
                "registry confirm --allocate src/a.ts:1:2 --from 0a1b",
                "Can't use --from with --allocate src/a.ts:1:2.",
            ),
            (
                "registry confirm --continue src/a.ts:1:2 --from 0a1b --reason a --reason b",
                "Can't use --reason twice with --continue src/a.ts:1:2.",
            ),
            ("registry confirm --allocate", "Can't use --allocate without a value."),
            ("registry confirm --restore=", "Can't use --restore without a value."),
            ("registry confirm --continue", "Can't use --continue without a value."),
            (
                "registry confirm --continue= --from 0a1b",
                "Can't use --continue without a value.",
            ),
            (
                "registry update --continue src/a.ts:1:2 --from 0a1b",
                "Unknown option --continue for intlify registry update. It is an option of intlify registry confirm.",
            ),
            (
                "registry update --allocate src/a.ts:1:2",
                "Unknown option --allocate for intlify registry update. It is an option of intlify registry confirm.",
            ),
            (
                "registry --continue src/a.ts:1:2 --from 0a1b",
                "Unknown option --continue for intlify registry. It is an option of intlify registry confirm.",
            ),
        ] {
            assert_eq!(misuse(line), message, "{line}");
        }
        let output = run(&args("registry update --force"), Path::new(".")).unwrap();
        assert_eq!(output.exit_code, 2);
        assert_eq!(output.stdout, "");
        assert_eq!(
            output.stderr,
            "Error: Unknown option --force for intlify registry update.\n\nTo see what the command takes, run:\n    intlify registry update --help\n"
        );
        // A choice the confirmation cannot read is a usage error too.
        let output = run(&args("registry confirm --from 0a1b"), Path::new(".")).unwrap();
        assert_eq!(
            output.stderr,
            "Error: Can't use --from without a --continue or --restore before it.\n\nTo see what the command takes, run:\n    intlify registry confirm --help\n"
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
            let mut line = args("registry confirm");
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
        let output = run(&args("registry init"), dir.path()).unwrap();
        assert_eq!(output.exit_code, 2);
        assert!(output.stderr.contains("intlify.config.json"));
        let error = error_of(&run(&args("registry init --json"), dir.path()).unwrap());
        assert_eq!(
            (error["status"].clone(), error["reason"].clone()),
            (json!("action_required"), json!("config_missing"))
        );
        assert_eq!(error["data"]["path"], "intlify.config.json");
        // The command may have been run beside a project that has one.
        assert_eq!(
            error["message"],
            "Couldn't find the configuration file intlify.config.json. Run the command in the directory that holds it, or name it with --cwd or --config."
        );
        assert_eq!(
            error["next"][0]["argv"],
            json!(["intlify", "init", "--target-locale", "<LOCALE>"])
        );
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
            json!([
                "intlify",
                "init",
                "--config",
                "conf/intlify.json",
                "--target-locale",
                "<LOCALE>"
            ])
        );
        assert!(!dir.path().join(".intlify").exists());
    }

    #[test]
    fn init_names_how_to_run_it_again_when_it_needs_the_projects_id() {
        let dir = tempfile::tempdir().unwrap();
        let line = "init --project Acme! --source-locale en --target-locale ja,fr --no-register --no-agents";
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
                "--no-register",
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
    fn init_names_how_to_leave_a_guide_it_cannot_read_with_the_project_it_was_given() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("CLAUDE.md"), b"# Rules \xff\n").unwrap();
        for (line, project) in [
            ("init --json", None),
            ("init --project acme --json", Some("acme")),
        ] {
            let error = error_of(&run(&args(line), dir.path()).unwrap());
            let project = project.map_or_else(Vec::new, |id| vec!["--project", id]);
            assert_eq!(
                error["next"][0]["argv"],
                json!([vec!["intlify", "init"], project, vec!["--no-agents"]].concat()),
                "{line}"
            );
        }
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    fn each_identity_command_has_its_own_help() {
        let help = |line: &str| run(&args(line), Path::new(".")).unwrap();
        for (line, usage) in [
            ("registry --help", "Usage: intlify registry <command>"),
            ("registry init --help", "Usage: intlify registry init"),
            ("registry update -h", "Usage: intlify registry update"),
            (
                "registry confirm --help --allocate x",
                "Usage: intlify registry confirm",
            ),
            ("sync --help", "Usage: intlify sync"),
            ("defer --help", "Usage: intlify defer"),
            ("import --help", "Usage: intlify import"),
            ("init --help --nonsense", "Usage: intlify init"),
            (
                "registry --profile init update --help",
                "Usage: intlify registry update",
            ),
            (
                "registry --config init --help",
                "Usage: intlify registry <command>",
            ),
            (
                "registry --profile --config init --help",
                "Usage: intlify registry <command>",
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
                text_check: true,
            }
        );
        assert_eq!(
            init_request_of(
                "--source-locale ja --target-locale en --target-locale=fr,de --project=storefront --config conf/intlify.json --no-agents --no-register"
            ),
            Request {
                config: PathBuf::from("conf/intlify.json"),
                project: Some("storefront".to_owned()),
                source_locale: "ja".to_owned(),
                target_locales: vec!["en".to_owned(), "fr".to_owned(), "de".to_owned()],
                agents: false,
                text_check: false,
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
    fn a_list_is_wrapped_at_eighty_characters_under_where_it_starts() {
        assert_eq!(wrapped(&[], 26), "");
        assert_eq!(wrapped(&["a"], 26), "a");
        assert_eq!(wrapped(&["a", "b"], 26), "a, b");
        // Two of 21 characters with their commas fit after the indent; a
        // third does not.
        let long = "x".repeat(20);
        assert_eq!(
            wrapped(&[&long, &long, &long], 26),
            format!("{long}, {long},\n{}{long}", " ".repeat(26))
        );
        // A line ends at 80 characters exactly.
        let fits = "y".repeat(80 - 26 - 3);
        assert_eq!(wrapped(&["a", &fits], 26), format!("a, {fits}"));
        let over = "y".repeat(80 - 26 - 2);
        assert_eq!(
            wrapped(&["a", &over], 26),
            format!("a,\n{}{over}", " ".repeat(26))
        );
    }

    #[test]
    fn init_says_what_it_wrote_and_what_to_do_next() {
        let dir = tempfile::tempdir().unwrap();
        let output = run(&args("init --project mail --target-locale ja"), dir.path()).unwrap();
        // Piped, standard output names the configuration file alone.
        assert_eq!(
            (output.exit_code, output.stdout.as_str()),
            (0, "intlify.config.json\n")
        );
        assert_eq!(
            output.stderr,
            concat!(
                "Created intlify.config.json with the profile app\n",
                "  projectId               mail\n",
                "  selectionScope          mail.web\n",
                "  requestedLocales        en, ja\n",
                "  defaultRequestedLocale  en\n",
                "  defaultSourceLocale     en\n",
                "  sources.exclude         **/*.test.*, **/*.spec.*, **/__tests__/**,\n",
                "                          **/__mocks__/**\n",
                "Created AGENTS.md with the Intlify section for coding agents\n",
                "Created an empty identity registry in .intlify/registry\n",
                "Found no src directory beside intlify.config.json, where Intlify reads sources\n",
                "\n",
                "Next steps:\n",
                "  Add the plugin in vite.config.ts (Vite and Vite+ only for now):\n",
                "    import intlify from 'intlify/vite'\n",
                "    plugins: [intlify({ devUpdates: true })]\n",
                "  Write UI text in the source, as \"Getting started\" in this file shows:\n",
                "    node_modules/intlify/README.md\n",
                "  After editing UI text, give each new message an ID:\n",
                "    intlify registry update\n",
                "  To translate, write the work set, fill each candidate in it, and import it:\n",
                "    intlify sync\n",
                "    intlify import\n",
                "  Build with Vite; a build stops while a requested locale lacks a translation\n",
            )
        );
        for line in output.stderr.lines() {
            assert!(line.chars().count() <= 80, "{line}");
        }
        let again = run(&args("init"), dir.path()).unwrap();
        assert_eq!(again.exit_code, 1);
        assert_eq!(
            again.stderr,
            "Error: Can't create the configuration file intlify.config.json. It is already there.\n\nTo give each message in the sources an ID, run:\n    intlify registry update\nTo start over, remove it and the .intlify/registry directory beside it.\n"
        );
        let update = run(&args("registry update"), dir.path()).unwrap();
        assert_eq!(update.exit_code, 0, "{}", update.stderr);
    }

    #[test]
    fn init_says_when_no_sources_are_beside_the_configuration() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("src")).unwrap();
        std::fs::create_dir(dir.path().join("conf")).unwrap();
        let said = |options: &str| {
            let words = args(&format!("init --project mail --no-agents {options}"));
            let output = run(&words, dir.path()).unwrap();
            assert_eq!(output.exit_code, 0, "{}", output.stderr);
            output.stderr
        };
        let beside = said("--config web.json");
        assert!(!beside.contains("Found no src directory"), "{beside}");
        // The src of the directory it runs in is not the one it reads.
        let away = said("--config conf/web.json --no-register");
        assert!(
            away.contains(
                "\nCreated an empty identity registry in .intlify/registry\nFound no src directory beside conf"
            ),
            "{away}"
        );
    }

    #[test]
    fn init_names_the_configuration_that_vite_reads() {
        let named = |files: &[&str]| {
            let dir = tempfile::tempdir().unwrap();
            for file in files {
                std::fs::write(dir.path().join(file), "").unwrap();
            }
            let output = run(&args("init --project mail --no-agents"), dir.path()).unwrap();
            assert_eq!(output.exit_code, 0, "{}", output.stderr);
            let (_, after) = output.stderr.split_once("Add the plugin in ").unwrap();
            after.split(' ').next().unwrap().to_owned()
        };
        assert_eq!(named(&["vite.config.mjs"]), "vite.config.mjs");
        // The first that Vite looks for, of more than one.
        assert_eq!(
            named(&["vite.config.ts", "vite.config.js"]),
            "vite.config.js"
        );
        assert_eq!(named(&["vite.config.json"]), "vite.config.ts");
    }

    #[test]
    fn init_looks_for_the_configuration_of_vite_where_it_runs() {
        let dir = tempfile::tempdir().unwrap();
        for part in ["conf", "app"] {
            std::fs::create_dir(dir.path().join(part)).unwrap();
        }
        std::fs::write(dir.path().join("vite.config.mts"), "").unwrap();
        std::fs::write(dir.path().join("conf/vite.config.mjs"), "").unwrap();
        std::fs::write(dir.path().join("app/vite.config.cjs"), "").unwrap();
        let said = |options: &str| {
            let words = args(&format!("init --project mail --no-agents {options}"));
            let output = run(&words, dir.path()).unwrap();
            assert_eq!(output.exit_code, 0, "{}", output.stderr);
            let (_, after) = output.stderr.split_once("Add the plugin in ").unwrap();
            let file = after.split(' ').next().unwrap().to_owned();
            let call = after.lines().find(|line| line.contains("plugins: "));
            (file, call.unwrap().trim().to_owned())
        };
        // Both say it from there, wherever the configuration of Intlify is.
        assert_eq!(
            said("--config conf/web.json"),
            (
                "vite.config.mts".to_owned(),
                "plugins: [intlify({ config: \"conf/web.json\", devUpdates: true })]".to_owned()
            )
        );
        assert_eq!(
            said("--cwd app"),
            (
                "vite.config.cjs".to_owned(),
                "plugins: [intlify({ devUpdates: true })]".to_owned()
            )
        );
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
        assert_eq!(output.stdout, "web.json\n");
        assert!(output
            .stderr
            .starts_with("Created web.json with the profile app\n"));
        assert!(!output.stderr.contains("AGENTS.md"));
        for line in [
            concat!(
                "    import intlify from 'intlify/vite'\n",
                "    // `config` is a path from the `root` of Vite\n",
                "    plugins: [intlify({ config: \"web.json\", devUpdates: true })]\n",
            ),
            "    intlify registry update --config web.json\n",
            "    intlify sync --config web.json\n",
            "    intlify import --config web.json\n",
        ] {
            assert!(output.stderr.contains(line), "{line}");
        }
        assert!(!dir.path().join(AGENTS_FILE).exists());
    }

    #[test]
    fn init_reports_each_change_to_the_agents_file() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join(AGENTS_FILE), "# Rules\n").unwrap();
        let output = run(&args("init --project mail"), dir.path()).unwrap();
        assert!(
            output
                .stderr
                .contains("Added the Intlify section for coding agents to AGENTS.md\n"),
            "{}",
            output.stderr
        );
        let config = read_config(&dir.path().join(DEFAULT_CONFIG), None).unwrap();
        for (agents, claude, lines) in [
            (
                Some(SectionChange::Updated),
                None,
                "Updated the Intlify section for coding agents in AGENTS.md\n",
            ),
            (
                Some(SectionChange::Unchanged),
                Some(SectionChange::Added),
                "AGENTS.md already has the Intlify section for coding agents\nAdded the line @AGENTS.md to CLAUDE.md\n",
            ),
            (
                Some(SectionChange::Created),
                Some(SectionChange::Unchanged),
                "CLAUDE.md already has Claude Code read AGENTS.md\n",
            ),
            (
                Some(SectionChange::Created),
                Some(SectionChange::Left),
                "Left CLAUDE.md alone, a link to another file than the AGENTS.md beside it; add the line @AGENTS.md to that file yourself, with the path from its directory, unless it has the line already\n",
            ),
            (
                Some(SectionChange::Created),
                Some(SectionChange::LeftPath),
                "Left CLAUDE.md alone, which holds nothing but a path, as Git writes a link where links are off; if it is no link, write the line @AGENTS.md in its place, and if it is one to another file than the AGENTS.md beside it, add the line to that file yourself, with the path from its directory, unless it has the line already\n",
            ),
        ] {
            let text = created(
                Path::new(DEFAULT_CONFIG),
                &scaffold::Report {
                    config: config.clone(),
                    agents,
                    claude,
                },
            );
            assert!(text.ends_with(lines), "{text}");
        }
    }

    /// A project with `source` as its one source file, and `init` run in it
    /// with `options`.
    fn initialized_with(source: &str, options: &str) -> (tempfile::TempDir, CommandOutput) {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("src")).unwrap();
        std::fs::write(dir.path().join("src/app.ts"), source).unwrap();
        let output = run(&args(&format!("init --project mail {options}")), dir.path()).unwrap();
        (dir, output)
    }

    /// Text shown where Intlify follows it, and a string only its author can
    /// decide about.
    const HEADED: &str = "export function render(): string[] {\n  const heading = document.querySelector('h1')!\n  heading.textContent = 'Team inbox'\n  return ['Primary', 'Social']\n}\n";

    #[test]
    fn init_gives_each_message_an_id_and_names_each_string_to_decide_about() {
        let (dir, output) = initialized_with(HEADED, "--no-agents");
        assert_eq!(
            (output.exit_code, output.stdout.as_str()),
            (0, "intlify.config.json\n")
        );
        let given = output
            .stderr
            .split_once(
                "Created an identity registry in .intlify/registry, with an ID for 1 message\n",
            )
            .unwrap_or_else(|| panic!("{}", output.stderr))
            .1;
        let (item, rest) = given.split_once('\n').unwrap();
        assert!(item.ends_with("  src/app.ts:3:25  'Team inbox'"), "{item}");
        assert!(
            rest.starts_with(
                "\nWarning: The project has 2 warnings that stop a production build\n"
            ),
            "{rest}"
        );
        // What to do about them comes first of what is left to do.
        assert!(
            rest.contains("\nNext steps:\n  Settle each warning as its fix says; this file helps decide about each string:\n    node_modules/intlify/AGENTS.md\n  Add the plugin"),
            "{rest}"
        );
        // Nothing is left for an update to do.
        let update = run(&args("registry update --json"), dir.path()).unwrap();
        assert_eq!(json_of(&update)["outcome"], "unchanged");
    }

    #[test]
    fn init_writes_what_an_update_does_in_json() {
        let (_dir, output) = initialized_with(HEADED, "--json");
        assert_eq!((output.exit_code, output.stderr.as_str()), (0, ""));
        let document = json_of(&output);
        assert_eq!(document["outcome"], "created");
        assert_eq!(document["registry"]["counts"]["allocated"], 1);
        assert_eq!(
            document["registry"]["changes"][0]["place"]["text"],
            "'Team inbox'"
        );
        let warnings = document["warnings"].as_array().unwrap();
        assert_eq!(warnings.len(), 1);
        assert_eq!(
            (&warnings[0]["reason"], &warnings[0]["count"]),
            (&json!("text-undecided"), &json!(2))
        );
        assert_eq!(
            [0, 1].map(|place| &warnings[0]["places"][place]["text"]),
            ["'Primary'", "'Social'"]
        );
        assert_eq!(
            document["next"][0],
            json!({
                "command": "intlify registry update",
                "argv": ["intlify", "registry", "update"],
                "when": "After settling each warning, and after each edit of UI text",
            })
        );
        assert_eq!(document["config"]["sources"]["textCheck"], "warn");
        // Without a warning to settle, only an edit asks for the update.
        let (_dir, output) = initialized_with("export const COUNT = 1\n", "--json");
        let document = json_of(&output);
        assert_eq!(document["next"][0]["when"], "After each edit of UI text");
        assert_eq!(
            document["registry"],
            json!({ "path": ".intlify/registry", "changes": [], "counts": null })
        );
    }

    /// Text where Intlify knows it is shown and cannot follow it, beside a
    /// string to decide about.
    const STOPPED: &str = "export function render(items: string[]): void {\n  document.body.innerHTML = '<h1>Team inbox</h1>'\n  items.push('Primary')\n}\n";

    #[test]
    fn init_that_stops_at_the_sources_keeps_what_it_wrote_and_says_so_first() {
        let (dir, output) = initialized_with(STOPPED, "--config web.json");
        // The file it wrote is there, so its name is on standard output.
        assert_eq!(
            (output.exit_code, output.stdout.as_str()),
            (1, "web.json\n")
        );
        let (kept, stopped) = output.stderr.split_once("\n\n").unwrap();
        assert!(
            kept.starts_with("Created web.json with the profile app\n"),
            "{kept}"
        );
        assert!(
            kept.ends_with("\nCreated AGENTS.md with the Intlify section for coding agents\nCreated an empty identity registry in .intlify/registry\nAll of this stays, so do not run intlify init again"),
            "{kept}"
        );
        assert!(
            stopped
                .starts_with("Error: Couldn't read the sources. 1 diagnostic stops the command.\n"),
            "{stopped}"
        );
        // The error names the update, not `init`, as what to run again, and
        // what is left to do follows the warnings.
        assert!(
            stopped.contains("\nAfter fixing each issue, run:\n    intlify registry update --config web.json\n\nWarning: The project has 1 warning that stops a production build\n"),
            "{stopped}"
        );
        assert!(
            stopped.contains("\n\nNext steps:\n  Settle each warning as"),
            "{stopped}"
        );
        assert!(
            !output.stderr.contains("intlify init --"),
            "{}",
            output.stderr
        );
        for file in ["web.json", AGENTS_FILE, STATE_DIR] {
            assert!(dir.path().join(file).exists(), "{file}");
        }
        // Fixed, the update gives the message its ID.
        std::fs::write(dir.path().join("src/app.ts"), HEADED).unwrap();
        let update = run(
            &args("registry update --config web.json --json"),
            dir.path(),
        )
        .unwrap();
        assert_eq!(json_of(&update)["registry"]["counts"]["allocated"], 1);
    }

    #[test]
    fn init_that_stops_writes_what_it_made_into_the_error_document() {
        let (_dir, output) = initialized_with(STOPPED, "--json --target-locale ja");
        assert_eq!((output.exit_code, output.stdout.as_str()), (1, ""));
        let error = error_of(&output);
        assert_eq!(error["reason"], "blocking_diagnostics");
        assert_eq!(error["issues"][0]["places"][0]["line"], 2);
        assert_eq!(error["warnings"][0]["reason"], "text-undecided");
        let data = &error["data"];
        assert_eq!(data["config"]["path"], "intlify.config.json");
        assert_eq!(data["config"]["requestedLocales"], json!(["en", "ja"]));
        assert_eq!(
            data["registry"],
            json!({ "path": ".intlify/registry", "changes": [], "counts": null })
        );
        assert_eq!(data["agents"]["outcome"], "created");
        assert_eq!(data["claude"], serde_json::Value::Null);
        assert_eq!(data["plugin"], "intlify({ devUpdates: true })");
        assert_eq!(
            error["next"],
            json!([{
                "command": "intlify registry update",
                "argv": ["intlify", "registry", "update"],
                "when": "After fixing each issue",
            }])
        );
    }

    #[test]
    fn init_names_the_update_whatever_stops_it() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("src")).unwrap();
        // A file larger than any that is read.
        let bytes = usize::try_from(CAPTURE_LIMITS.unit_bytes).unwrap() + 1;
        std::fs::write(dir.path().join("src/app.ts"), " ".repeat(bytes)).unwrap();
        let output = run(&args("init --project mail --json"), dir.path()).unwrap();
        assert_eq!(output.exit_code, 1);
        let error = error_of(&output);
        assert_eq!(error["reason"], "sources_not_captured");
        assert_eq!(
            error["next"],
            json!([{
                "command": "intlify registry update",
                "argv": ["intlify", "registry", "update"],
                "when": "After fixing that",
            }])
        );
    }

    #[test]
    fn init_without_an_update_reads_no_source_and_turns_the_check_off() {
        let (dir, output) = initialized_with(STOPPED, "--no-register --no-agents");
        assert_eq!(output.exit_code, 0, "{}", output.stderr);
        assert!(
            output.stderr.contains("\n  sources.textCheck       off\nCreated an empty identity registry in .intlify/registry\n\nNext steps:\n  Add the plugin"),
            "{}",
            output.stderr
        );
        // The update reads them later, and asks about no string.
        std::fs::write(dir.path().join("src/app.ts"), HEADED).unwrap();
        let update = json_of(&run(&args("registry update --json"), dir.path()).unwrap());
        assert_eq!(update["registry"]["counts"]["allocated"], 1);
        assert_eq!(update["warnings"], json!([]));

        let (_dir, output) = initialized_with(STOPPED, "--no-register --json");
        let document = json_of(&output);
        assert_eq!(document["config"]["sources"]["textCheck"], "off");
        assert_eq!(document["registry"]["counts"], serde_json::Value::Null);
        assert_eq!(
            document["next"][0]["when"],
            "To give each message in the sources an ID, and after each edit of UI text"
        );
    }

    #[test]
    fn a_usage_error_points_to_the_help_of_its_command() {
        let output = run(&args("init --force"), Path::new(".")).unwrap();
        assert_eq!(output.exit_code, 2);
        assert_eq!(
            output.stderr,
            "Error: Unknown option --force for intlify init.\n\nTo see what the command takes, run:\n    intlify init --help\n"
        );
        let output = run(&args("registry uptade"), Path::new(".")).unwrap();
        assert_eq!(
            output.stderr,
            "Error: Unknown command uptade for intlify registry. Did you mean update?\n\nTo see what the command takes, run:\n    intlify registry --help\n"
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
        for line in ["--json registry init", "registry init --json=true"] {
            let output = run(&args(line), dir.path()).unwrap();
            assert_eq!(error_of(&output)["reason"], "config_missing", "{line}");
        }
        for line in [
            "registry init",
            "registry init --json --no-json",
            "registry init --json=false",
        ] {
            let output = run(&args(line), dir.path()).unwrap();
            assert!(output.stderr.starts_with("Error: "), "{line}");
            assert_eq!(output.stdout, "", "{line}");
        }
        // The command line's other commands report with --reporter; these
        // name --json instead.
        let output = run(&args("sync --reporter json"), dir.path()).unwrap();
        assert_eq!(output.exit_code, 2);
        assert!(output.stderr.starts_with(
            "Error: Unknown option --reporter for intlify sync. Did you mean --json?\n"
        ));
        // A reason that reads like the switch is still a reason.
        let line = "registry confirm --allocate src/a.ts:1:1 --reason=--json";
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
        let error = error_of(&run(&args("registry uptade --json"), dir.path()).unwrap());
        assert_eq!(
            (error["reason"].clone(), error["data"]["suggestion"].clone()),
            (json!("unknown_command"), json!("update"))
        );
        let error =
            error_of(&run(&args("registry confirm --from 0a1b --json"), dir.path()).unwrap());
        assert_eq!(
            (error["reason"].clone(), error["next"][0]["command"].clone()),
            (
                json!("invalid_arguments"),
                json!("intlify registry confirm --help")
            )
        );
        let output = run(&args("sync --json=yes"), dir.path()).unwrap();
        assert_eq!(output.exit_code, 2);
        assert!(output
            .stderr
            .starts_with("Error: Can't use --json=yes. Use --json or --no-json.\n"));
        // Help is JSON too.
        let output = run(&args("--json registry update --help"), dir.path()).unwrap();
        let help = json_of(&output);
        assert_eq!(help["path"], "intlify registry update");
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
        unit("''");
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
        assert_eq!(
            init["registry"],
            json!({ "path": ".intlify/registry", "changes": [], "counts": null })
        );
        assert_eq!(init["plugin"], "intlify({ devUpdates: true })");
        assert_eq!(
            commands(&init),
            ["intlify registry update", "intlify sync", "intlify import"]
        );
        assert_eq!(init["warnings"], json!([]));
        let again = error("init --json");
        assert_eq!(
            (again["reason"].clone(), again["data"]["path"].clone()),
            (json!("config_exists"), json!("intlify.config.json"))
        );
        unit("'Team inbox'");

        let early = run(&args("sync --json"), dir.path()).unwrap();
        assert_eq!(early.exit_code, 2);
        let early = error_of(&early);
        assert_eq!(early["reason"], "identity_update_required");
        assert_eq!(commands(&early), ["intlify registry update"]);
        assert_eq!(
            early["issues"],
            json!([{
                "reason": "identity_not_established",
                "message": "the registry holds no identity for it yet",
                "fix": null,
                "count": 1,
                "places": [{ "path": "src/app.ts", "line": 3, "column": 25, "text": "'Team inbox'" }],
            }])
        );
        let update = json("--json registry update");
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
        let unchanged = json("registry update --json");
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
                json!({ "path": ".intlify/work-set.json", "items": 1, "required": 1, "optional": 0, "revisions": 0, "untranslated": [], "kept": 0, "dropped": 0 }),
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
                json!({ "path": ".intlify/store", "imported": 1, "left": 0 }),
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
                json!({ "path": null, "items": 0, "required": 0, "optional": 0, "revisions": 0, "untranslated": [], "kept": 0, "dropped": 0 }),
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
        std::fs::write(
            dir.path().join("src/app.ts"),
            "import { intent } from 'intlify'\nexport function render(): void {\n  const heading = document.querySelector('#heading')!\n  heading.textContent = 'Team inbox'\n  heading.title = intent('Read the {#b}docs{/b}')\n}\n",
        )
        .unwrap();
        let warned = json("registry update --json");
        assert_eq!(warned["outcome"], "updated");
        assert_eq!(warned["warnings"][0]["reason"], "markup-not-assembled");
        assert_eq!(warned["warnings"][0]["places"][0]["line"], 5);

        unit("'Hello, ' + name");
        let blocked = run(&args("registry update --json"), dir.path()).unwrap();
        assert_eq!(blocked.exit_code, 1);
        let blocked = error_of(&blocked);
        assert_eq!(blocked["reason"], "blocking_diagnostics");
        assert_eq!(blocked["issues"][0]["reason"], "sink-value-dynamic");
        assert_eq!(blocked["issues"][0]["count"], 1);
        let place = &blocked["issues"][0]["places"][0];
        assert_eq!(
            [&place["path"], &place["line"], &place["column"]],
            [&json!("src/app.ts"), &json!(3), &json!(25)]
        );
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
        assert_eq!(
            error["message"],
            "Can't use the configuration file intlify.config.json. It has 2 problems."
        );
        let fields: Vec<&str> = error["issues"]
            .as_array()
            .unwrap()
            .iter()
            .map(|issue| issue["field"].as_str().unwrap())
            .collect();
        assert_eq!(fields, ["schemaVersion", "profiles"]);
        assert_eq!(error["issues"][0]["reason"], "invalid_value");
        let output = run(&args("registry init --json"), dir.path()).unwrap();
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
        assert_eq!(json_of(&output)["claude"], serde_json::Value::Null);
        let config = read_config(&dir.path().join(DEFAULT_CONFIG), None).unwrap();
        for (change, name) in [
            (SectionChange::Added, "added"),
            (SectionChange::Updated, "updated"),
            (SectionChange::Unchanged, "unchanged"),
            (SectionChange::Left, "left"),
            (SectionChange::LeftPath, "left"),
        ] {
            let result = written_json(
                Path::new(DEFAULT_CONFIG),
                &scaffold::Report {
                    config: config.clone(),
                    agents: Some(change),
                    claude: Some(change),
                },
                None,
            );
            for (member, file) in [("agents", AGENTS_FILE), ("claude", CLAUDE_FILE)] {
                assert_eq!(result[member], json!({ "path": file, "outcome": name }));
            }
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
            error["next"][1]["argv"],
            json!(["intlify", "registry", "init"])
        );
        let made = run(&args("registry init --json"), dir.path()).unwrap();
        assert_eq!(
            json_of(&made),
            json!({
                "registry": { "path": ".intlify/registry" },
                "outcome": "created",
                "warnings": [],
                "next": [{
                    "command": "intlify registry update",
                    "argv": ["intlify", "registry", "update"],
                    "when": "To give each message in the sources an ID",
                }],
            })
        );
        let again = run(&args("registry init --json"), dir.path()).unwrap();
        assert_eq!(again.exit_code, 1);
        let error = error_of(&again);
        assert_eq!(error["reason"], "registry_exists");
        assert_eq!(error["next"][0]["command"], "intlify registry update");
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
            retired: vec![
                crate::test_support::retired_at("x", &at(4)),
                crate::identity::Retired {
                    id: "y".to_owned(),
                    was: crate::place::Former {
                        location: "src/old.ts:5:3".to_owned(),
                        is_read: false,
                    },
                    text: "'b'".to_owned(),
                },
            ],
        });
        let outcome = |report: &UpdateReport| UpdateOutcome {
            report: report.clone(),
            warnings: vec![],
            deferred: Deferred::default(),
            removed: None,
        };
        assert_eq!(
            updated_json(&outcome(&report))["registry"]["counts"],
            json!({ "kept": 4, "continued": 1, "allocated": 1, "restored": 1, "retired": 2 })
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
                json!({
                    "change": "retired",
                    "id": "x",
                    "place": null,
                    "removedFrom": "src/app.ts:4:3",
                    "text": "'a'",
                }),
                json!({
                    "change": "retired",
                    "id": "y",
                    "place": null,
                    "removedFrom": "src/old.ts:5:3",
                    "text": "'b'",
                }),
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
        unit("''");
        let quiet = |line: &str| {
            let output = run(&args(line), dir.path()).unwrap();
            assert_eq!(output.exit_code, 0, "{line}: {}", output.stderr);
        };
        quiet("init --project mail --target-locale ja --no-agents");
        // Before an update, the registry gives a new message no ID yet.
        unit("'Team inbox'");
        let before = run(&args("status"), dir.path()).unwrap();
        assert_eq!(before.exit_code, 2);
        assert!(
            before
                .stderr
                .contains("To give each new message an ID, run:\n    intlify registry update\n"),
            "{}",
            before.stderr
        );
        quiet("registry update");
        let status = run(&args("status"), dir.path()).unwrap();
        assert_eq!(status.exit_code, 0);
        // Piped, the table separates its cells with tabs.
        let lines: Vec<&str> = status.stdout.lines().collect();
        assert_eq!(lines[0], "Place\tText\tID\ten\tja");
        assert!(
            lines[1].starts_with("src/app.ts:3:25\t'Team inbox'\t")
                && lines[1].ends_with("\tsource\tmissing"),
            "{}",
            lines[1]
        );
        assert_eq!(lines.len(), 2);
        assert_eq!(
            status.stderr,
            "1 message lacks a current translation\n\nNext steps:\n  To translate, write the work set, fill each candidate in it, and import it:\n    intlify sync\n    intlify import\n"
        );
        // The commands it suggests read the same configuration.
        std::fs::copy(dir.path().join(DEFAULT_CONFIG), dir.path().join("web.json")).unwrap();
        let configured = run(&args("status --config web.json"), dir.path()).unwrap();
        assert!(
            configured.stderr.ends_with(
                "    intlify sync --config web.json\n    intlify import --config web.json\n"
            ),
            "{}",
            configured.stderr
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
            status.stdout.ends_with("\tsource\ttranslated\n"),
            "{}",
            status.stdout
        );
        assert_eq!(
            status.stderr,
            "Every message has a current translation in each requested locale\n"
        );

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
        quiet("registry update");
        let text = run(&args("status"), dir.path()).unwrap();
        assert!(
            text.stdout.ends_with("\tsource\tstale\n"),
            "{}",
            text.stdout
        );
        assert!(
            text.stderr
                .starts_with("1 message lacks a current translation\n"),
            "{}",
            text.stderr
        );
        let stale = json_of(&run(&args("status --json"), dir.path()).unwrap());
        // A read names no outcome.
        assert!(stale.get("outcome").is_none());
        assert_eq!(
            stale["summary"],
            json!({ "messages": 1, "translated": 0, "fallback": 0, "missing": 0, "stale": 1, "invalid": 0 })
        );
        assert_eq!(stale["next"][0]["argv"], json!(["intlify", "sync"]));
        let result = &stale["messages"][0];
        assert_eq!(result["locales"], json!({ "en": "source", "ja": "stale" }));
        assert_eq!(
            result["place"],
            json!({ "path": "src/app.ts", "line": 3, "column": 25, "text": "'Team inbox!'" })
        );
        // As the work set writes it.
        assert_eq!(result["source"], "Team inbox!");
        assert_eq!(result["usage"], "text-content");

        // It gives the warnings of the analysis too.
        std::fs::write(
            dir.path().join("src/app.ts"),
            "import { intent } from 'intlify'\nexport function render(): void {\n  const heading = document.querySelector('#heading')!\n  heading.textContent = 'Team inbox!'\n  heading.title = intent('Read the {#b}docs{/b}')\n}\n",
        )
        .unwrap();
        quiet("registry update");
        let warned = run(&args("status"), dir.path()).unwrap();
        assert!(
            warned.stderr.contains("markup-not-assembled"),
            "{}",
            warned.stderr
        );
        let warned = json_of(&run(&args("status --json"), dir.path()).unwrap());
        assert_eq!(warned["warnings"][0]["reason"], "markup-not-assembled");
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
        quiet("registry update");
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
                .stderr
                .contains("\nKept 2 filled candidates from the work set that was there\n"),
            "{}",
            again.stderr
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
        quiet("registry update");
        let changed = json_of(&run(&args("sync --json"), dir.path()).unwrap());
        assert_eq!(
            changed["workSet"],
            json!({ "path": ".intlify/work-set.json", "items": 2, "required": 2, "optional": 0, "revisions": 0, "untranslated": [], "kept": 1, "dropped": 1 })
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
            "registry update",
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
        let synced = |required, kept, dropped| sync::Synced {
            required,
            kept,
            dropped,
            ..sync::Synced::default()
        };
        assert_eq!(
            synced_text(&synced(2, 1, 1), &args("--config web.json"), Form::WHOLE),
            "Wrote 2 items to translate to .intlify/work-set.json\nKept 1 filled candidate from the work set that was there\nDropped 1 filled candidate whose message or translation changed, or that no item needs now\n\nNext steps:\n  Fill each candidate in MF2, then import the work set:\n    intlify import --config web.json\n"
        );
        assert_eq!(
            synced_text(&synced(0, 0, 2), &[], Form::WHOLE),
            "Nothing is left to translate; there is no work set to fill\nDropped 2 filled candidates whose message or translation changed, or that no item needs now\n"
        );
        assert_eq!(
            synced_text(&synced(3, 0, 0), &[], Form::WHOLE),
            "Wrote 3 items to translate to .intlify/work-set.json\n\nNext steps:\n  Fill each candidate in MF2, then import the work set:\n    intlify import\n"
        );
    }

    #[test]
    fn status_warns_of_a_fallback_the_configuration_writes_to_no_effect() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("src")).unwrap();
        std::fs::write(
            dir.path().join("src/app.ts"),
            "export function render(): void {\n  const heading = document.querySelector('#heading')!\n  heading.textContent = 'Team inbox'\n}\n",
        )
        .unwrap();
        for line in [
            "init --project mail --target-locale ja --no-agents",
            "registry update",
        ] {
            let output = run(&args(line), dir.path()).unwrap();
            assert_eq!(output.exit_code, 0, "{line}: {}", output.stderr);
        }
        let path = dir.path().join(DEFAULT_CONFIG);
        let text = std::fs::read_to_string(&path).unwrap();
        let written = text.replacen(
            "\"projectId\"",
            "\"messageFallback\": { \"ja\": [\"en\"] },\n      \"projectId\"",
            1,
        );
        assert_ne!(written, text);
        std::fs::write(&path, written).unwrap();
        let listed = json_of(&run(&args("status --json"), dir.path()).unwrap());
        let warning = &listed["warnings"][0];
        assert_eq!(warning["reason"], "fallback_unused");
        assert_eq!(warning["places"][0]["about"], "messageFallback.ja");
        assert_eq!(warning["places"][0]["path"], DEFAULT_CONFIG);
        let text = run(&args("status"), dir.path()).unwrap().stderr;
        assert!(
            text.contains(&format!("    {DEFAULT_CONFIG}:"))
                && text.contains("  (messageFallback.ja)  "),
            "{text}"
        );
    }

    /// A project in a new directory whose one message, `'Team inbox'`, has
    /// an ID and no translation into `ja`; `unit` adds lines to the function
    /// that shows it.
    fn checked_project(unit: &str) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("src")).unwrap();
        std::fs::write(
            dir.path().join("src/app.ts"),
            format!("import {{ intent }} from 'intlify'\nexport function render(): void {{\n  const heading = document.querySelector('#heading')!\n  heading.textContent = 'Team inbox'\n{unit}}}\n"),
        )
        .unwrap();
        for line in [
            "init --project mail --target-locale ja --no-agents",
            "registry update",
        ] {
            let output = run(&args(line), dir.path()).unwrap();
            assert_eq!(output.exit_code, 0, "{line}: {}", output.stderr);
        }
        dir
    }

    /// Translate each message of the project in `dir` through the work set,
    /// keeping the markup `{#b}…{/b}` of a message that has it.
    fn translate_all(dir: &Path) {
        assert_eq!(run(&args("sync"), dir).unwrap().exit_code, 0);
        let path = dir.join(WORK_SET);
        let mut work: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        for item in work["items"].as_array_mut().unwrap() {
            let marked = item["source"]
                .as_str()
                .is_some_and(|source| source.contains("{#b}"));
            item["candidate"] = json!(if marked {
                "{#b}受信トレイ{/b}"
            } else {
                "受信トレイ"
            });
        }
        std::fs::write(&path, work.to_string()).unwrap();
        let imported = run(&args("import"), dir).unwrap();
        assert_eq!(imported.exit_code, 0, "{}", imported.stderr);
    }

    #[test]
    fn a_status_check_fails_on_a_translation_that_is_not_current() {
        let dir = checked_project("");
        let text = run(&args("status --check"), dir.path()).unwrap();
        assert_eq!(text.exit_code, 1);
        // The table is written as without the check, and the failure last.
        assert!(
            text.stdout.ends_with("\tsource\tmissing\n"),
            "{}",
            text.stdout
        );
        assert!(
            text.stderr.ends_with(
                "    intlify import\n\nError: The check failed: 1 message lacks a current translation.\n"
            ),
            "{}",
            text.stderr
        );
        let error = error_of(&run(&args("status --check --json"), dir.path()).unwrap());
        assert_eq!(error["reason"], "check_failed");
        assert_eq!(
            error["message"],
            "The check failed: 1 message lacks a current translation."
        );
        let issue = &error["issues"][0];
        assert_eq!(issue["reason"], "translation_missing");
        assert_eq!(issue["locale"], "ja");
        assert_eq!(issue["message"], "'Team inbox' has no translation in ja");
        assert_eq!(issue["place"]["path"], "src/app.ts");
        assert_eq!(error["data"]["summary"]["missing"], 1);
        assert_eq!(error["next"][0]["argv"], json!(["intlify", "sync"]));
        // Without the check, status succeeds as before.
        assert_eq!(run(&args("status"), dir.path()).unwrap().exit_code, 0);
        assert_eq!(
            run(&args("status --check=false"), dir.path())
                .unwrap()
                .exit_code,
            0
        );
    }

    #[test]
    fn a_failed_check_names_in_its_document_what_recovers_with_the_options_it_was_given() {
        let dir = checked_project("");
        let check = run(&args("status --check --json --profile app"), dir.path()).unwrap();
        let next = &error_of(&check)["next"];
        assert_eq!(next[0]["command"], "intlify sync --profile app");
    }

    #[test]
    fn a_status_check_passes_when_everything_is_translated_and_nothing_warns() {
        let dir = checked_project("");
        translate_all(dir.path());
        let text = run(&args("status --check"), dir.path()).unwrap();
        assert_eq!(text.exit_code, 0, "{}", text.stderr);
        assert!(!text.stderr.contains("Error:"), "{}", text.stderr);
        let listed = json_of(&run(&args("status --check --json"), dir.path()).unwrap());
        assert_eq!(listed["summary"]["translated"], 1);
    }

    #[test]
    fn a_status_check_fails_on_a_warning_of_the_analysis_and_not_of_the_configuration() {
        let dir = checked_project("  heading.title = intent('Read the {#b}docs{/b}')\n");
        translate_all(dir.path());
        let text = run(&args("status --check"), dir.path()).unwrap();
        assert_eq!(text.exit_code, 1);
        assert!(
            text.stderr
                .ends_with("Error: The check failed: 1 warning remains.\n"),
            "{}",
            text.stderr
        );
        let error = error_of(&run(&args("status --check --json"), dir.path()).unwrap());
        assert_eq!(error["issues"], json!([]));
        assert_eq!(error["warnings"][0]["reason"], "markup-not-assembled");
        // Nothing to translate, so no sync to run.
        assert_eq!(error["next"], json!([]));
        // A fallback the configuration writes to no effect is a warning too,
        // but no reason to stop.
        let dir = checked_project("");
        translate_all(dir.path());
        let path = dir.path().join(DEFAULT_CONFIG);
        let config = std::fs::read_to_string(&path).unwrap();
        std::fs::write(
            &path,
            config.replacen(
                "\"projectId\"",
                "\"coverage\": { \"defaultMode\": \"fallback-allowed\" },\n      \"projectId\"",
                1,
            ),
        )
        .unwrap();
        let text = run(&args("status --check"), dir.path()).unwrap();
        assert_eq!(text.exit_code, 0, "{}", text.stderr);
        assert!(
            text.stderr.contains("fallback_unused: ")
                && text.stderr.contains("  (coverage.defaultMode)  "),
            "{}",
            text.stderr
        );
    }

    #[test]
    fn text_in_the_page_is_warned_of_until_it_is_marked_to_stay_as_written() {
        let dir = checked_project("");
        translate_all(dir.path());
        let page = dir.path().join(crate::html::PAGE);
        std::fs::write(
            &page,
            "<!doctype html>\n<title>Inbox</title>\n<nav translate=\"no\">English</nav>\n",
        )
        .unwrap();
        let updated = run(&args("registry update"), dir.path()).unwrap();
        assert_eq!(updated.exit_code, 0, "{}", updated.stderr);
        assert!(
            updated.stderr.contains("index.html:2:8  'Inbox'"),
            "{}",
            updated.stderr
        );
        assert!(updated.stderr.contains("page-text"), "{}", updated.stderr);
        let text = run(&args("status --check"), dir.path()).unwrap();
        assert_eq!(text.exit_code, 1);
        assert!(
            text.stderr
                .ends_with("Error: The check failed: 1 warning remains.\n"),
            "{}",
            text.stderr
        );
        let error = error_of(&run(&args("status --check --json"), dir.path()).unwrap());
        assert_eq!(error["warnings"][0]["reason"], "page-text");
        assert_eq!(error["warnings"][0]["places"][0]["path"], "index.html");
        assert_eq!(error["warnings"].as_array().unwrap().len(), 1);
        assert_eq!(error["warnings"][0]["count"], 1);
        // Marked to stay as written, the title is not warned of.
        std::fs::write(&page, "<title translate=\"no\">Inbox</title>\n").unwrap();
        let text = run(&args("status --check"), dir.path()).unwrap();
        assert_eq!(text.exit_code, 0, "{}", text.stderr);
        assert!(!text.stderr.contains("page-text"), "{}", text.stderr);
        // A page that is there and not read fails the check too, as its
        // text is not checked.
        std::fs::write(&page, b"<title>Inbox\xff</title>\n").unwrap();
        let text = run(&args("status --check"), dir.path()).unwrap();
        assert_eq!(text.exit_code, 1, "{}", text.stderr);
        assert!(
            text.stderr.contains("\n  page-unread: ")
                && text
                    .stderr
                    .contains("\n    index.html:1:1  it is not UTF-8 text\n"),
            "{}",
            text.stderr
        );
    }

    #[test]
    fn a_command_that_stops_at_a_diagnostic_also_names_the_text_of_the_page() {
        let dir = checked_project("");
        let unit = dir.path().join("src/app.ts");
        let source = std::fs::read_to_string(&unit).unwrap();
        let blocked = source.replace("'Team inbox'", "'Team ' + String(1)");
        assert_ne!(blocked, source);
        std::fs::write(&unit, blocked).unwrap();
        std::fs::write(dir.path().join(crate::html::PAGE), "<title>Inbox</title>\n").unwrap();
        for line in ["registry update", "sync", "status"] {
            let text = run(&args(line), dir.path()).unwrap();
            assert_eq!(text.exit_code, 1, "{line}");
            assert_eq!(
                text.stderr.matches("\n  page-text: ").count(),
                1,
                "{line}: {}",
                text.stderr
            );
            assert_eq!(
                text.stderr
                    .matches("\n    index.html:1:8  'Inbox'\n")
                    .count(),
                1,
                "{line}: {}",
                text.stderr
            );
            let error = error_of(&run(&args(&format!("{line} --json")), dir.path()).unwrap());
            assert_eq!(error["reason"], "blocking_diagnostics", "{line}");
            assert_eq!(error["issues"][0]["reason"], "sink-value-dynamic", "{line}");
            assert_eq!(error["warnings"].as_array().unwrap().len(), 1, "{line}");
            assert_eq!(error["warnings"][0]["reason"], "page-text", "{line}");
        }
    }

    /// A project of a text and a count written in `source`, translated into
    /// each of `targets`. The engine's `Intl` takes no private use tag, such
    /// as `x-demo`, as a locale, so a build refuses a definition in one that
    /// formats a number; a text alone constructs no locale service and is
    /// taken.
    fn inbox_translated(source: &str, targets: &str) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("src")).unwrap();
        std::fs::write(
            dir.path().join("src/app.ts"),
            "import { intent } from 'intlify'\n\nexport function render(n: number): void {\n  const heading = document.querySelector('#heading')!\n  heading.textContent = 'Team inbox'\n  const count = document.querySelector('#count')!\n  count.textContent = intent('{$n :number} drafts', { n })\n}\n",
        )
        .unwrap();
        for line in [
            &format!("init --project mail --source-locale {source} --target-locale {targets} --no-agents"),
            "registry update",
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
        dir
    }

    /// Let `locale` of the project in `dir` fall back in `order`, and
    /// request it when it is not requested.
    fn let_fall_back(dir: &Path, locale: &str, order: &serde_json::Value) {
        let path = dir.join(DEFAULT_CONFIG);
        let mut config: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        for profile in config["profiles"].as_object_mut().unwrap().values_mut() {
            let requested = profile["requestedLocales"].as_array_mut().unwrap();
            if !requested.contains(&json!(locale)) {
                requested.push(json!(locale));
            }
            profile["messageFallback"] = json!({ locale: order });
            profile["coverage"] = json!({
                "rules": [{ "requestedLocales": [locale], "mode": "fallback-allowed" }],
            });
        }
        std::fs::write(&path, config.to_string()).unwrap();
    }

    #[test]
    fn status_falls_back_past_a_source_a_build_refuses() {
        let dir = inbox_translated("x-demo", "en");
        let source = json!({ "kind": "intent-source-locale" });
        let_fall_back(dir.path(), "fr", &json!([source, "en"]));
        let status = run(&args("status"), dir.path()).unwrap();
        let french: Vec<(&str, &str)> = status
            .stdout
            .lines()
            .skip(1)
            .map(|line| {
                let cells: Vec<&str> = line.split('\t').collect();
                (cells[1], *cells.last().unwrap())
            })
            .collect();
        assert_eq!(
            french,
            [
                ("'Team inbox'", "fallback x-demo"),
                ("'{$n :number} drafts'", "fallback en"),
            ]
        );
        // Without another to stand in, a build stops, and so does a check.
        let source = json!({ "kind": "intent-source-locale" });
        let_fall_back(dir.path(), "fr", &json!([source]));
        let checked = error_of(&run(&args("status --check --json"), dir.path()).unwrap());
        assert_eq!(checked["issues"].as_array().unwrap().len(), 1);
        assert_eq!(
            checked["issues"][0]["message"],
            "'{$n :number} drafts' has no translation in fr; no fallback can be used (x-demo: not valid, as Intl does not accept x-demo as a locale)"
        );
    }

    #[test]
    fn status_asks_for_no_sync_where_every_locale_tried_is_one_a_build_refuses() {
        let dir = inbox_translated("en", "x-demo,x-other");
        let_fall_back(dir.path(), "x-demo", &json!(["x-other"]));
        let error = error_of(&run(&args("status --check --json"), dir.path()).unwrap());
        assert_eq!(error["issues"].as_array().unwrap().len(), 2);
        assert_eq!(error["next"], json!([]));
        let text = run(&args("status"), dir.path()).unwrap();
        assert!(!text.stderr.contains("intlify sync"), "{}", text.stderr);
        assert!(
            text.stderr
                .contains("`Intl` does not accept `x-demo`, `x-other`"),
            "{}",
            text.stderr
        );
    }

    #[test]
    fn a_sync_asks_for_no_translation_into_a_locale_no_build_takes() {
        let dir = inbox_translated("en", "x-demo");
        let nothing = "Nothing is left to translate; there is no work set to fill\n";
        // The build stops at the count, and no other translation mends it.
        let synced = run(&args("sync"), dir.path()).unwrap();
        assert_eq!(
            (synced.exit_code, synced.stderr),
            (
                0,
                format!(
                    "{nothing}\nNext steps:\n  {}\n",
                    report::refused_locales_fix(&["x-demo"])
                )
            )
        );
        // Nor does one where the count falls back to its source, and there
        // the build goes on.
        let_fall_back(dir.path(), "x-demo", &json!(["en"]));
        let listed = json_of(&run(&args("status --json"), dir.path()).unwrap());
        assert_eq!(listed["summary"]["fallback"], 1);
        assert_eq!(run(&args("sync"), dir.path()).unwrap().stderr, nothing);
    }

    #[test]
    fn a_sync_requires_the_translation_that_stands_in_for_a_locale_no_build_takes() {
        let dir = inbox_translated("en", "x-demo");
        // German may show the English, and a build stops for `x-demo` until
        // there is one in German.
        let path = dir.path().join(DEFAULT_CONFIG);
        let mut config: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        for profile in config["profiles"].as_object_mut().unwrap().values_mut() {
            profile["requestedLocales"] = json!(["en", "de", "x-demo"]);
            profile["messageFallback"] = json!({ "x-demo": ["de"], "de": ["en"] });
            profile["coverage"] = json!({ "defaultMode": "fallback-allowed" });
        }
        std::fs::write(&path, config.to_string()).unwrap();
        let synced = json_of(&run(&args("sync --json"), dir.path()).unwrap());
        assert_eq!(
            (
                synced["workSet"]["required"].clone(),
                synced["workSet"]["optional"].clone()
            ),
            (json!(1), json!(1))
        );
        let refused = error_of(&run(&args("import --json"), dir.path()).unwrap());
        assert_eq!(refused["issues"].as_array().unwrap().len(), 1);
        assert_eq!(
            (
                refused["issues"][0]["locale"].clone(),
                refused["issues"][0]["place"]["text"].clone()
            ),
            (json!("de"), json!("'{$n :number} drafts'"))
        );
        let path = dir.path().join(WORK_SET);
        let mut work: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        work["items"][0]["candidate"] = json!("{$n :number} Entwürfe");
        std::fs::write(&path, work.to_string()).unwrap();
        for line in ["import", "status --check"] {
            let output = run(&args(line), dir.path()).unwrap();
            assert_eq!(output.exit_code, 0, "{line}: {}", output.stderr);
        }
    }

    #[test]
    fn status_calls_a_translation_a_build_refuses_for_its_locale_invalid() {
        let dir = inbox_translated("en", "x-demo");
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
        assert_eq!(listed["summary"]["invalid"], 1);
        // No new translation mends it, so the check asks for another
        // locale, not for sync, and neither does the list.
        assert_eq!(listed["next"], json!([]));
        let text = run(&args("status --check"), dir.path()).unwrap();
        assert_eq!(text.exit_code, 1);
        assert!(!text.stderr.contains("intlify sync"), "{}", text.stderr);
        assert!(
            text.stderr
                .contains("  `Intl` does not accept `x-demo`, so a translation into it cannot"),
            "{}",
            text.stderr
        );
        let error = error_of(&run(&args("status --check --json"), dir.path()).unwrap());
        assert_eq!(error["next"], json!([]));
        assert_eq!(error["issues"][0]["reason"], "translation_invalid");
        assert_eq!(
            error["issues"][0]["message"],
            "'{$n :number} drafts' has a translation in x-demo, which `Intl` does not accept"
        );
        assert!(error["issues"][0]["fix"]
            .as_str()
            .unwrap()
            .ends_with("such as `en-x-demo` rather than `x-demo`."));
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
        assert_eq!(output("registry update --config web.json").exit_code, 0);
        assert_eq!(output("sync --config web.json").exit_code, 0);

        // Without a registry, each says to put back the one there was, and
        // names the command that makes one for the configuration it read.
        std::fs::remove_dir_all(dir.path().join(STATE_DIR)).unwrap();
        for line in [
            "registry update --config web.json",
            "sync --config web.json",
            "import --config web.json",
            "status --config web.json",
        ] {
            let stopped = output(line);
            assert_eq!(stopped.exit_code, 2, "{line}");
            assert!(
                stopped.stderr.starts_with(
                    concat!(
                        "Error: Couldn't find the identity registry in .intlify/registry.\n",
                        "\n",
                        "If the project had one, after putting .intlify back, such as from version control, so that each message keeps its ID and its translations, run:\n",
                        "    intlify registry update --config web.json\n",
                        "Only if it never had one, as every message then gets a new ID, run:\n",
                        "    intlify registry init --config web.json\n",
                    )
                ),
                "{line}: {}",
                stopped.stderr
            );
        }
        assert_eq!(output("registry init --config web.json").exit_code, 0);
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
                .starts_with("Error: Can't use the identity registry for this project: "),
            "{}",
            other.stderr
        );
        std::fs::write(&config, &text).unwrap();
        let again = output("registry init --config web.json");
        assert!(
            again.stderr.ends_with(
                "To update the registry that is there, run:\n    intlify registry update --config web.json\n"
            ),
            "{}",
            again.stderr
        );
        assert_eq!(output("registry update --config web.json").exit_code, 0);

        // After the scope changed, sync and status say what an update says.
        std::fs::write(&config, text.replace("\"mail.web\"", "\"mail.other\"")).unwrap();
        for line in [
            "registry update --config web.json",
            "sync --config web.json",
            "status --config web.json",
        ] {
            let stopped = output(line);
            assert_eq!(stopped.exit_code, 1, "{line}");
            assert!(
                stopped
                    .stderr
                    .starts_with("Error: Can't use the identity registry for this project: ")
                    && stopped.stderr.contains(
                        "\nAfter giving each profile the `projectId` and `selectionScope` the registry was made with, run:\n    intlify registry update --config web.json\nOnly when "
                    )
                    && stopped.stderr.ends_with(
                        ", run:\n    intlify registry init --config web.json\n    intlify registry update --config web.json\n"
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
                    "intlify registry update --config web.json",
                    "intlify registry init --config web.json",
                    "intlify registry update --config web.json"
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
            "registry update --config web.json",
            "sync --config web.json",
            "status --config web.json",
        ] {
            let stopped = output(line);
            assert_eq!(stopped.exit_code, 1, "{line}");
            assert!(
                stopped.stderr.starts_with(
                    "Error: Failed to admit what the identity registry keeps of the sources: "
                ) && stopped
                    .stderr
                    .contains("    intlify registry init --config web.json\n")
                    && stopped
                        .stderr
                        .contains("    intlify registry update --config web.json\n"),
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
            "import { intent } from 'intlify'\nexport function render(name: string): void {\n  const heading = document.querySelector('#heading')!\n  heading.textContent = 'Hello, ' + name\n  heading.title = intent('Read the {#b}docs{/b}')\n}\n",
        )
        .unwrap();
        let init = run(&args("init --project mail --no-agents"), dir.path()).unwrap();
        assert_eq!(init.exit_code, 1, "{}", init.stderr);
        let text = run(&args("registry update"), dir.path()).unwrap();
        assert_eq!(text.exit_code, 1);
        let warning = text
            .stderr
            .find("\nWarning: The project has 1 warning that stops a production build\n  markup-not-assembled: ")
            .expect("the warning follows the blocking diagnostics");
        assert!(
            text.stderr[..warning].contains("\n  sink-value-dynamic: ")
                && text.stderr[..warning].contains("\n    src/app.ts:4:25  'Hello, ' + name\n"),
            "{}",
            text.stderr
        );
        assert!(
            text.stderr[warning..].contains("\n    src/app.ts:5:26  'Read the {#b}docs{/b}'\n"),
            "{}",
            text.stderr
        );
        let error = error_of(&run(&args("registry update --json"), dir.path()).unwrap());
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
        assert_eq!(reasons("warnings"), [json!("markup-not-assembled")]);
        assert_eq!(
            error["next"][0]["argv"],
            json!(["intlify", "registry", "update"])
        );
    }

    #[test]
    fn an_option_is_not_read_as_the_value_of_another() {
        for (line, message) in [
            (
                "registry update --config --profile web",
                "Can't use --config without a value.",
            ),
            (
                "registry confirm --continue --from 0a1b",
                "Can't use --continue without a value.",
            ),
            (
                "registry confirm --allocate src/a.ts:1:2 --reason --profile web",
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
                .starts_with("Error: Can't use --config without a value.\n"),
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
            init.stderr
                .contains("\n    intlify registry update --cwd apps/web\n"),
            "{}",
            init.stderr
        );
        let update = run(&args("registry update --cwd apps/web"), dir.path()).unwrap();
        assert_eq!(update.exit_code, 0, "{}", update.stderr);
        let sync = run(&args("sync --cwd=apps/web"), dir.path()).unwrap();
        assert_eq!(sync.exit_code, 0, "{}", sync.stderr);
        assert!(app.join(WORK_SET).is_file());
        assert!(
            sync.stderr
                .ends_with("\n    intlify import --cwd apps/web\n"),
            "{}",
            sync.stderr
        );
        // A usage error after the directory is chosen is one too, and names
        // no directory.
        let output = run(
            &args("registry confirm --cwd apps/web --from 0a1b --json"),
            dir.path(),
        )
        .unwrap();
        assert_eq!((output.exit_code, output.stdout.as_str()), (2, ""));
        let error = error_of(&output);
        assert_eq!(error["status"], "action_required");
        assert_eq!(
            error["next"][0]["argv"],
            json!(["intlify", "registry", "confirm", "--help"])
        );
        // A directory that is not there, or a file, is a usage error.
        for target in ["apps/none", "apps/web/src/app.ts"] {
            let output = run(&args(&format!("sync --cwd {target}")), dir.path()).unwrap();
            assert_eq!(output.exit_code, 2, "{target}");
            assert_eq!(
                output.stderr,
                format!("Error: Can't use --cwd {target}: it is not a directory.\n\nTo see what the command takes, run:\n    intlify sync --help\n")
            );
        }
    }

    #[test]
    fn a_group_without_a_command_below_it_shows_its_help() {
        let dir = tempfile::tempdir().unwrap();
        for line in [
            "registry",
            "registry --config web.json",
            "--profile web registry",
        ] {
            let output = run(&args(line), dir.path()).unwrap();
            assert_eq!(output.exit_code, 0, "{line}");
            assert!(
                output
                    .stdout
                    .starts_with("Usage: intlify registry <command> [options]\n"),
                "{line}: {}",
                output.stdout
            );
        }
        let output = run(&args("registry --json"), dir.path()).unwrap();
        assert_eq!(json_of(&output)["path"], "intlify registry");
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
            "registry update",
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
        assert_eq!(warning["reason"], "number_function_on_text");
        assert_eq!(warning["places"][0]["locale"], "ja");
        assert_eq!(warning["places"][0]["path"], "src/app.ts");
    }

    #[test]
    fn an_import_takes_a_candidate_that_is_its_source_and_says_so() {
        let dir = project_of(2);
        for line in [
            "init --project mail --target-locale ja --target-locale en-GB --no-agents",
            "sync",
        ] {
            let output = run(&args(line), dir.path()).unwrap();
            assert_eq!(output.exit_code, 0, "{line}: {}", output.stderr);
        }
        let path = dir.path().join(WORK_SET);
        let mut set: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        for item in set["items"].as_array_mut().unwrap() {
            // One is translated into Japanese; every other candidate is the
            // source, which is a translation into the English of Britain.
            item["candidate"] = if item["locale"] == "ja" && item["source"] == "Text 0" {
                json!("文 0")
            } else {
                item["source"].clone()
            };
        }
        std::fs::write(&path, serde_json::to_vec(&set).unwrap()).unwrap();
        let imported = json_of(&run(&args("import --json"), dir.path()).unwrap());
        assert_eq!(imported["store"]["imported"], 4);
        let warnings = imported["warnings"].as_array().unwrap();
        assert_eq!(warnings.len(), 1, "{warnings:?}");
        assert_eq!(warnings[0]["reason"], "candidate_unchanged");
        assert_eq!(warnings[0]["count"], 1);
        assert_eq!(warnings[0]["places"][0]["locale"], "ja");
        assert_eq!(warnings[0]["places"][0]["text"], "'Text 1'");
        // It is a translation all the same.
        let checked = run(&args("status --check"), dir.path()).unwrap();
        assert_eq!(checked.exit_code, 0, "{}", checked.stderr);
    }

    /// A project in a new directory whose one unit writes `count` texts.
    fn project_of(count: usize) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("src")).unwrap();
        let mut unit = "export function render(): void {\n".to_owned();
        for n in 0..count {
            let _ = write!(
                unit,
                "  const e{n} = document.querySelector('#e{n}')!\n  e{n}.textContent = 'Text {n}'\n"
            );
        }
        unit.push_str("}\n");
        std::fs::write(dir.path().join("src/app.ts"), unit).unwrap();
        dir
    }

    #[test]
    fn an_import_counts_what_it_took_and_lists_what_asks_more_of_a_call() {
        let subject = |n: usize| intlify_sync::Subject {
            requirement: intlify_planning::Requirement {
                intent_id: format!("{n:032x}"),
                revision: "r1".to_owned(),
                locale: "ja".to_owned(),
            },
            place: format!("src/app.ts:{n}:9"),
            text: "'Save'".to_owned(),
        };
        let imported = |count: usize, warned: usize| sync::Imported {
            count,
            left: 0,
            deferred: Deferred::default(),
            warnings: (1..=warned)
                .map(|n| {
                    (
                        subject(n),
                        CandidateWarning::NumberFunction("count".to_owned()),
                    )
                })
                .collect(),
        };
        assert_eq!(
            imported_text(&imported(1, 0), &[], Form::WHOLE),
            "Imported 1 translation into .intlify/store\n"
        );
        // What it left empty is counted, and an import of nothing says so.
        let left = |count: usize, left: usize| sync::Imported {
            left,
            ..imported(count, 0)
        };
        assert_eq!(
            imported_text(&left(3, 2), &[], Form::WHOLE),
            "Imported 3 translations into .intlify/store\nLeft 2 optional items empty\n"
        );
        assert_eq!(
            imported_text(&left(0, 1), &[], Form::WHOLE),
            "No candidate is filled in .intlify/work-set.json, so nothing was imported; 1 optional item may stay empty\n"
        );
        assert_eq!(
            imported_text(&left(0, 0), &[], Form::WHOLE),
            "No candidate is filled in .intlify/work-set.json, so nothing was imported\n"
        );
        let one = imported_text(&imported(2, 1), &[], Form::WHOLE);
        assert!(
            one.starts_with(
                "Imported 2 translations into .intlify/store\n\nWarning: 1 translation asks something of a call that its source does not\n  fix: If the value is always a number, annotate it"
            ),
            "{one}"
        );
        // The work set is gone, so no other run could show the sixth.
        let six = imported_text(&imported(6, 6), &[], Form::WHOLE);
        let (_, warned) = six
            .split_once(
                "\nWarning: 6 translations ask something of a call that their source does not\n  fix: ",
            )
            .unwrap();
        let listed: Vec<&str> = warned.lines().skip(1).collect();
        assert_eq!(listed.len(), 6, "{six}");
        assert!(
            listed
                .iter()
                .all(|line| line.starts_with("    src/app.ts:")),
            "{six}"
        );
    }

    #[test]
    fn an_import_names_the_files_of_what_it_does_not_list() {
        let warned = |file: &str| {
            let subject = intlify_sync::Subject {
                requirement: intlify_planning::Requirement {
                    intent_id: "0a1b".to_owned(),
                    revision: "r1".to_owned(),
                    locale: "ja".to_owned(),
                },
                place: format!("src/{file}.ts:1:9"),
                text: "'Save'".to_owned(),
            };
            (subject, CandidateWarning::Unchanged)
        };
        let imported = sync::Imported {
            count: 4,
            left: 0,
            deferred: Deferred::default(),
            warnings: ["a", "b", "c", "d"].map(warned).to_vec(),
        };
        let last = |items: usize| {
            let form = Form {
                items,
                rows: 1,
                ..Form::WHOLE
            };
            let text = imported_text(&imported, &[], form);
            text.lines().last().unwrap().to_owned()
        };
        assert_eq!(
            last(5),
            "    and 3 more, in src/b.ts, src/c.ts, and src/d.ts"
        );
        // Of fewer files where a report has less room.
        assert_eq!(last(1), "    and 3 more, in src/b.ts and 2 more files");
    }

    #[test]
    fn an_import_lists_what_is_the_same_as_its_source_with_what_to_do() {
        let warned = |warnings: &[(usize, CandidateWarning)]| {
            let imported = sync::Imported {
                count: 4,
                left: 0,
                deferred: Deferred::default(),
                warnings: warnings
                    .iter()
                    .map(|(n, warning)| {
                        let subject = intlify_sync::Subject {
                            requirement: intlify_planning::Requirement {
                                intent_id: format!("{n:032x}"),
                                revision: "r1".to_owned(),
                                locale: "ja".to_owned(),
                            },
                            place: format!("src/app.ts:{n}:9"),
                            text: "'Save'".to_owned(),
                        };
                        (subject, warning.clone())
                    })
                    .collect(),
            };
            imported_text(&imported, &args("--profile web"), Form::WHOLE)
        };
        assert_eq!(
            warned(&[(3, CandidateWarning::Unchanged)]),
            concat!(
                "Imported 4 translations into .intlify/store\n",
                "\n",
                "Warning: 1 translation is the same as its source\n",
                "  fix: If the language writes it as the source does, such as `Name` in German, leave it. To translate it, run `intlify sync --profile web --revise` with its place. If it must read the same in every locale, such as a brand name, and has no placeholders, write it with `noIntent(text, reason)` in the source instead.\n",
                "    src/app.ts:3:9  'Save'  in ja\n",
            )
        );
        // Those told the same are together, whichever comes first.
        let both = warned(&[
            (1, CandidateWarning::Unchanged),
            (2, CandidateWarning::NumberFunction("n".to_owned())),
            (3, CandidateWarning::Unchanged),
        ]);
        let lines: Vec<&str> = both
            .lines()
            .map(|line| line.split_once(": the source").map_or(line, |(at, _)| at))
            .collect();
        assert_eq!(
            lines,
            [
                "Imported 4 translations into .intlify/store",
                "",
                "Warning: 1 translation asks something of a call that its source does not",
                lines[3],
                "    src/app.ts:2:9  'Save'  in ja",
                "",
                "Warning: 2 translations are the same as their source",
                lines[7],
                "    src/app.ts:1:9  'Save'  in ja",
                "    src/app.ts:3:9  'Save'  in ja",
            ]
        );
        assert!(
            lines[3].starts_with("  fix: If the value is always a number, annotate it")
                && lines[3].contains("; otherwise run `intlify sync --profile web --revise` with"),
            "{both}"
        );
        assert!(lines[7].starts_with("  fix: If the language"), "{both}");
    }

    #[test]
    fn a_sync_says_what_it_wrote_kept_and_dropped() {
        let synced = |required, kept, dropped| sync::Synced {
            required,
            kept,
            dropped,
            ..sync::Synced::default()
        };
        assert_eq!(
            synced_text(&synced(0, 0, 0), &[], Form::WHOLE),
            "Nothing is left to translate; there is no work set to fill\n"
        );
        // A work set that was there, with nothing left in it, is removed.
        assert_eq!(
            synced_text(
                &sync::Synced {
                    removed: true,
                    ..synced(0, 0, 1)
                },
                &[],
                Form::WHOLE
            ),
            "Nothing is left to translate, so .intlify/work-set.json was removed\nDropped 1 filled candidate whose message or translation changed, or that no item needs now\n"
        );
        assert_eq!(
            synced_text(&synced(1, 1, 2), &args("--cwd app"), Form::WHOLE),
            concat!(
                "Wrote 1 item to translate to .intlify/work-set.json\n",
                "Kept 1 filled candidate from the work set that was there\n",
                "Dropped 2 filled candidates whose message or translation changed, or that no item needs now\n",
                "\nNext steps:\n",
                "  Fill each candidate in MF2, then import the work set:\n",
                "    intlify import --cwd app\n",
            )
        );
        assert_eq!(
            synced_text(&synced(3, 2, 1), &[], Form::WHOLE)
                .lines()
                .nth(1),
            Some("Kept 2 filled candidates from the work set that was there")
        );
    }

    #[test]
    fn a_sync_tells_apart_what_has_to_be_filled_from_what_may_be() {
        let synced = |required, revisions, optional| sync::Synced {
            required,
            optional,
            revisions,
            ..sync::Synced::default()
        };
        let lines = |synced: &sync::Synced| -> Vec<String> {
            synced_text(synced, &[], Form::WHOLE)
                .lines()
                .filter(|line| !line.is_empty() && !line.starts_with("    "))
                .map(str::to_owned)
                .collect()
        };
        assert_eq!(
            lines(&synced(1, 2, 3)),
            [
                "Wrote 1 item to translate, 2 translations to revise, and 3 optional items to .intlify/work-set.json",
                "Next steps:",
                "  Fill each candidate in MF2 (one marked optional may stay empty), then import the work set:",
            ]
        );
        assert_eq!(
            lines(&synced(2, 0, 1))[0],
            "Wrote 2 items to translate and 1 optional item to .intlify/work-set.json"
        );
        assert_eq!(
            lines(&synced(0, 1, 0)),
            [
                "Wrote 1 translation to revise to .intlify/work-set.json",
                "Next steps:",
                "  Fill each candidate in MF2 (one marked optional may stay empty), then import the work set:",
            ]
        );
        let document = synced_json(&synced(1, 2, 3), &[]);
        assert_eq!(
            document["workSet"],
            json!({
                "path": WORK_SET, "items": 6, "required": 1, "optional": 3, "revisions": 2, "untranslated": [], "kept": 0, "dropped": 0,
            })
        );
        assert_eq!(
            document["next"][0]["when"],
            "After filling each candidate in .intlify/work-set.json (one marked optional may stay empty)"
        );
        assert_eq!(
            synced_json(&synced(1, 0, 0), &[])["next"][0]["when"],
            "After filling each candidate in .intlify/work-set.json"
        );
        // A place whose message has no translation gives nothing to revise.
        let nothing = sync::Synced {
            untranslated: vec!["src/app.ts:9:23".to_owned()],
            ..synced(2, 0, 0)
        };
        assert_eq!(
            lines(&nothing)[1],
            "The message at src/app.ts:9:23 has no translation to revise"
        );
        assert_eq!(
            synced_json(&nothing, &[])["workSet"]["untranslated"],
            json!(["src/app.ts:9:23"])
        );
    }

    /// How an update says to go on, that gave each message of `of` its ID as
    /// the label there says, in the file it is named with: the paths after
    /// `intlify status`.
    fn seen_by(of: &[(&str, &str)]) -> String {
        let named = |label: &str| -> Vec<(String, Place)> {
            let of = of.iter().filter(|(said, _)| *said == label);
            let of = of.map(|(_, path)| Place {
                path: (*path).to_owned(),
                line: 1,
                column: 1,
                text: "'Save'".to_owned(),
            });
            of.map(|place| ("0a1b".to_owned(), place)).collect()
        };
        let changes = identity::Changes {
            kept: 0,
            continued: named("continued"),
            allocated: named("allocated"),
            restored: named("restored"),
            retired: Vec::new(),
        };
        let said = reported(&UpdateReport::Updated(changes), Form::WHOLE, &[]);
        let (_, command) = said
            .split_once(" more; to see them all, run:\n    intlify status")
            .unwrap_or_else(|| panic!("{said}"));
        command.trim().to_owned()
    }

    #[test]
    fn the_new_messages_an_update_does_not_list_are_first_in_the_status_of_the_project() {
        // Those of any number of files, as none has a translation.
        let new = ["a", "b", "c", "d", "e", "f", "g"].map(|name| ("allocated", name));
        assert_eq!(seen_by(&new), "");
        assert_eq!(seen_by(&[("allocated", "src/a.ts"); 7]), "");
        // What it lists itself is not looked at.
        let listed = [("continued", "src/a.ts"); 5];
        assert_eq!(
            seen_by(&[&listed[..], &[("allocated", "src/b.ts")]].concat()),
            ""
        );
    }

    #[test]
    fn the_messages_a_shorter_report_of_an_update_does_not_list_are_seen_by_its_command() {
        let at = |path: &str| Place {
            path: path.to_owned(),
            line: 1,
            column: 9,
            text: "'Save'".to_owned(),
        };
        let continued =
            ["src/a.ts", "src/b.ts", "src/c.ts"].map(|path| ("0a1b".to_owned(), at(path)));
        let report = UpdateReport::Updated(identity::Changes {
            continued: continued.to_vec(),
            ..identity::Changes::default()
        });
        let ends = |items: usize| {
            let form = Form {
                items,
                ..Form::WHOLE
            };
            let said = reported(&report, form, &[]);
            let (_, listed) = said.split_once("  retired    0\n\n").unwrap();
            listed.to_owned()
        };
        assert_eq!(ends(3).matches("continued  0a1b  ").count(), 3);
        assert_eq!(
            ends(1),
            "  continued  0a1b  src/a.ts:1:9  'Save'\n  and 2 more; to see them all, run:\n    intlify status --path src/b.ts --path src/c.ts\n"
        );
        assert_eq!(
            ends(0),
            "  To see them all, run:\n    intlify status --path src/a.ts --path src/b.ts --path src/c.ts\n"
        );
    }

    #[test]
    fn a_message_that_may_have_its_translation_is_seen_with_its_file() {
        // The first five are listed: those that go on, then the new ones.
        let new = [("allocated", "src/a.ts"); 5];
        for (label, seen) in [
            ("continued", "--path src/a.ts --path src/b.ts"),
            ("restored", "--path src/b.ts"),
        ] {
            let others = [(label, "src/b.ts"); 6];
            assert_eq!(seen_by(&[&new[..], &others].concat()), seen, "{label}");
        }
        // Where the files are many, all of them are named at once.
        let many = ["a", "b", "c", "d", "e"].map(|name| ("continued", name));
        let others = ["f", "g", "h", "i", "j"].map(|name| ("continued", name));
        assert_eq!(
            seen_by(&[many, others].concat()),
            "--path f --path g --path h --path i --path j"
        );
        let one_more = [&many[..], &others, &[("continued", "k")]].concat();
        assert_eq!(seen_by(&one_more), "--path src");
    }

    #[test]
    fn an_update_lists_what_changed_below_its_counts() {
        let at = |line| Place {
            path: "src/app.ts".to_owned(),
            line,
            column: 9,
            text: "'Save'".to_owned(),
        };
        let mut changes = identity::Changes {
            kept: 3,
            continued: Vec::new(),
            allocated: Vec::new(),
            restored: Vec::new(),
            retired: Vec::new(),
        };
        let counts = "Updated the identity registry in .intlify/registry\n  kept       3\n  continued  0\n  allocated  0\n  restored   0\n  retired    0\n";
        assert_eq!(
            reported(&UpdateReport::Updated(changes.clone()), Form::WHOLE, &[]),
            counts
        );
        changes.restored.push(("0a1b".to_owned(), at(2)));
        changes
            .retired
            .push(crate::test_support::retired_at("2c3d", &at(7)));
        assert_eq!(
            reported(&UpdateReport::Updated(changes.clone()), Form::WHOLE, &[]),
            counts
                .replace("restored   0", "restored   1")
                .replace("retired    0", "retired    1")
                + "\n  restored   0a1b  src/app.ts:2:9  'Save'\n\n  retired    2c3d  was at src/app.ts:7:9  'Save'\n"
        );
        // The command that shows each is given the options of the update.
        // None shows an ID that is retired, so all of those are here.
        let five = |what: &str| -> Vec<(String, Place)> {
            (1..=5)
                .map(|line| (format!("{what}{line}"), at(line)))
                .collect()
        };
        changes.allocated = five("a");
        let gone = five("b");
        changes.retired.extend(
            gone.iter()
                .map(|(id, at)| crate::test_support::retired_at(id, at)),
        );
        let options = ["--config", "web.json"].map(str::to_owned);
        let cut = reported(&UpdateReport::Updated(changes), Form::WHOLE, &options);
        assert!(
            cut.contains(
                "\n  and 1 more; to see them all, run:\n    intlify status --path src/app.ts --config web.json\n\n  retired    2c3d  was at "
            ),
            "{cut}"
        );
        assert!(
            cut.ends_with(
                "  retired    b4  was at src/app.ts:4:9  'Save'\n  retired    b5  was at src/app.ts:5:9  'Save'\n"
            ),
            "{cut}"
        );
    }

    #[test]
    fn the_command_that_shows_every_message_is_given_the_options_of_the_run() {
        let messages: Vec<String> = (1..=text::SHOWN + 1)
            .map(|at| format!("  heading.textContent = 'Message {at}'\n"))
            .collect();
        let source = format!(
            "export function render(): void {{\n  const heading = document.querySelector('h1')!\n{}}}\n",
            messages.concat()
        );
        let more = "  and 1 more; to see them all, run:\n    intlify status --config web.json\n";
        let (dir, init) = initialized_with(&source, "--config web.json --no-agents");
        assert_eq!(init.exit_code, 0, "{}", init.stderr);
        assert!(init.stderr.contains(more), "{}", init.stderr);
        // So is that of an update that gives each its ID again.
        std::fs::remove_dir_all(dir.path().join(STATE_DIR)).unwrap();
        for command in ["registry init", "registry update"] {
            let output = run(&args(&format!("{command} --config web.json")), dir.path()).unwrap();
            assert_eq!(output.exit_code, 0, "{}", output.stderr);
            assert_eq!(
                output.stderr.contains(more),
                command == "registry update",
                "{}",
                output.stderr
            );
        }
    }

    #[test]
    fn identity_init_names_the_registry_it_made_when_piped() {
        let dir = project_of(0);
        let init = run(&args("init --project mail --no-agents"), dir.path()).unwrap();
        assert_eq!(init.exit_code, 0, "{}", init.stderr);
        std::fs::remove_dir_all(dir.path().join(STATE_DIR)).unwrap();
        let output = run(&args("registry init"), dir.path()).unwrap();
        assert_eq!(output.exit_code, 0, "{}", output.stderr);
        assert_eq!(output.stdout, ".intlify/registry\n");
        assert!(
            output
                .stderr
                .starts_with("Created an empty identity registry in .intlify/registry\n"),
            "{}",
            output.stderr
        );
    }

    #[test]
    fn a_long_list_shows_five_items_and_the_command_that_shows_them_all() {
        let dir = project_of(7);
        let init = run(
            &args("init --project mail --target-locale ja --no-agents"),
            dir.path(),
        )
        .unwrap();
        assert_eq!(init.exit_code, 0, "{}", init.stderr);
        assert!(
            init.stderr.contains(", with an ID for 7 messages\n")
                && init.stderr.contains(
                    "  and 2 more; to see them all, run:\n    intlify status\n\nNext steps:\n"
                ),
            "{}",
            init.stderr
        );
        assert_eq!(init.stderr.matches("  'Text").count(), 5, "{}", init.stderr);
        std::fs::remove_dir_all(dir.path().join(STATE_DIR)).unwrap();
        assert_eq!(
            run(&args("registry init"), dir.path()).unwrap().exit_code,
            0
        );
        let update = run(&args("registry update"), dir.path()).unwrap();
        assert_eq!(update.exit_code, 0, "{}", update.stderr);
        let rows = update
            .stderr
            .lines()
            .filter(|line| line.starts_with("  allocated  ") && line.contains("'Text"))
            .count();
        assert_eq!(rows, 5, "{}", update.stderr);
        assert!(
            update
                .stderr
                .ends_with("  and 2 more; to see them all, run:\n    intlify status\n"),
            "{}",
            update.stderr
        );
        let sync = run(&args("sync"), dir.path()).unwrap();
        assert_eq!(sync.exit_code, 0, "{}", sync.stderr);
        let import = run(&args("import"), dir.path()).unwrap();
        assert_eq!(import.exit_code, 1);
        assert!(
            import.stderr.starts_with(
                "Error: Couldn't import the work set. 7 items are not ready, so nothing was imported.\n"
            ),
            "{}",
            import.stderr
        );
        assert_eq!(
            import.stderr.matches(": the candidate is empty\n").count(),
            5
        );
        assert!(
            import
                .stderr
                .contains("  and 2 more; to see them all, run:\n    intlify import --json\n"),
            "{}",
            import.stderr
        );
    }

    #[test]
    fn on_a_terminal_the_status_aligns_its_table_and_nothing_names_what_was_written() {
        let dir = project_of(2);
        let terminal = Terminal { stdout: true };
        let init = run_on(
            &args("init --project mail --target-locale ja --no-agents"),
            dir.path(),
            terminal,
        )
        .unwrap();
        assert_eq!((init.exit_code, init.stdout.as_str()), (0, ""));
        for line in ["registry update", "sync"] {
            let output = run_on(&args(line), dir.path(), terminal).unwrap();
            assert_eq!(
                (output.exit_code, output.stdout.as_str()),
                (0, ""),
                "{line}"
            );
        }
        let status = run_on(&args("status"), dir.path(), terminal).unwrap();
        // What follows the table on the screen starts after a blank line.
        assert!(
            status
                .stderr
                .starts_with("\n2 messages lack a current translation\n"),
            "{}",
            status.stderr
        );
        let lines: Vec<&str> = status.stdout.lines().collect();
        assert!(
            lines[0].starts_with("Place            Text      ID  "),
            "{}",
            status.stdout
        );
        assert!(
            lines[1].starts_with("src/app.ts:3:20  'Text 0'  "),
            "{}",
            status.stdout
        );
        assert!(!status.stdout.contains('\t'));
        // Nothing to translate: the sync writes no work set, and names none.
        let dir = project_of(0);
        for line in ["init --project mail --no-agents", "registry update"] {
            assert_eq!(run(&args(line), dir.path()).unwrap().exit_code, 0, "{line}");
        }
        let sync = run(&args("sync"), dir.path()).unwrap();
        assert_eq!(
            (sync.stdout.as_str(), sync.stderr.as_str()),
            (
                "",
                "Nothing is left to translate; there is no work set to fill\n"
            )
        );
    }

    #[test]
    fn an_error_shows_two_commands_at_most() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join(DEFAULT_CONFIG),
            r#"{ "schemaVersion": "0", "profiles": { "a": {}, "b": {}, "c": {} } }"#,
        )
        .unwrap();
        let output = run(&args("sync"), dir.path()).unwrap();
        assert_eq!(output.exit_code, 2);
        assert_eq!(
            output.stderr,
            "Error: Can't tell which profile of intlify.config.json to read. It declares 3 profiles: a, b, c.\n\nTo use the profile a, run:\n    intlify sync --profile a\nTo use the profile b, run:\n    intlify sync --profile b\n"
        );
        // The error document names them all.
        let error = error_of(&run(&args("sync --json"), dir.path()).unwrap());
        assert_eq!(error["next"].as_array().map(Vec::len), Some(3));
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
            init.stderr
                .contains("\n    intlify registry update --config \"web config.json\"\n"),
            "{}",
            init.stderr
        );
        assert!(
            init.stderr
                .contains("plugins: [intlify({ config: \"web config.json\", devUpdates: true })]"),
            "{}",
            init.stderr
        );
        // Piped, standard output names the file as it was named.
        assert_eq!(init.stdout, "web config.json\n");
        std::fs::create_dir(dir.path().join("src")).unwrap();
        std::fs::write(
            dir.path().join("src/app.ts"),
            "import { intent } from 'intlify'\nexport const save = intent('Save')\n",
        )
        .unwrap();
        let update = run(&line("registry update"), dir.path()).unwrap();
        assert_eq!(update.exit_code, 0, "{}", update.stderr);
        let sync = run(&line("sync"), dir.path()).unwrap();
        assert_eq!(sync.exit_code, 0, "{}", sync.stderr);
        assert!(
            sync.stderr
                .ends_with("\n    intlify import --config \"web config.json\"\n"),
            "{}",
            sync.stderr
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
            .stderr
            .split("\n    intlify ")
            .find(|rest| rest.starts_with("registry update"))
            .and_then(|rest| rest.lines().next())
            .unwrap();
        assert_eq!(suggested, "registry update --config=-web.json");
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
            sync.stderr
                .ends_with("\n    intlify import --config=-web.json\n"),
            "{}",
            sync.stderr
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
            "registry init --profile=-web",
            "registry update --profile=-web",
        ] {
            let output = run(&args(line), dir.path()).unwrap();
            assert_eq!(output.exit_code, 0, "{line}: {}", output.stderr);
        }
        let sync = run(&args("sync --profile=-web"), dir.path()).unwrap();
        assert_eq!(sync.exit_code, 0, "{}", sync.stderr);
        assert!(
            sync.stderr
                .ends_with("\n    intlify import --profile=-web\n"),
            "{}",
            sync.stderr
        );
    }

    /// A build's output in `dir`: two files, and the manifest that names
    /// them, as a build writes it.
    fn release_output(dir: &Path) -> release::Manifest {
        std::fs::create_dir_all(dir.join("assets")).unwrap();
        let outputs = [("assets/index.js", "index"), ("assets/ja.js", "ja")]
            .iter()
            .map(|(file, code)| {
                std::fs::write(dir.join(file), code).unwrap();
                release::Output {
                    file: (*file).to_owned(),
                    roles: vec!["unit".to_owned()],
                    locales: Vec::new(),
                    integrity: release::digest(code.as_bytes()),
                }
            })
            .collect();
        let mut manifest = release::Manifest {
            format: release::FORMAT.to_owned(),
            revision: release::REVISION.to_owned(),
            identity: String::new(),
            link: release::digest(b"link"),
            basis: release::Basis {
                configuration: release::digest(b"configuration"),
                registry: release::digest(b"registry"),
                store: release::digest(b"store"),
                sources: release::digest(b"sources"),
            },
            specification: release::Specification::current(),
            source_locale: "en".to_owned(),
            locales: vec!["en".to_owned(), "ja".to_owned()],
            selections: Vec::new(),
            outputs,
        };
        manifest.identity = release::identity_of(&manifest).unwrap();
        std::fs::write(dir.join(MANIFEST_FILE), release::manifest_text(&manifest)).unwrap();
        manifest
    }

    fn ran(line: &str, cwd: &Path) -> CommandOutput {
        run(&args(line), cwd).unwrap()
    }

    #[test]
    fn a_release_as_its_manifest_names_it_is_verified() {
        let root = tempfile::tempdir().unwrap();
        let manifest = release_output(&root.path().join("dist"));
        let output = ran("release verify", root.path());
        assert_eq!(output.exit_code, 0, "{}", output.stderr);
        assert_eq!(output.stdout, format!("{}\n", manifest.identity));
        assert_eq!(
            output.stderr,
            format!(
                "Verified 2 files in dist against intlify-release.json\nThe Release's identity is {}\n",
                manifest.identity
            )
        );
        assert_eq!(
            json_of(&ran("release verify --json", root.path())),
            json!({
                "release": {
                    "directory": "dist",
                    "identity": manifest.identity,
                    "link": manifest.link,
                    "files": [
                        { "path": "assets/index.js", "roles": ["unit"], "locales": [], "integrity": manifest.outputs[0].integrity },
                        { "path": "assets/ja.js", "roles": ["unit"], "locales": [], "integrity": manifest.outputs[1].integrity },
                    ],
                },
                "warnings": [],
                "next": [],
            })
        );
    }

    #[test]
    fn a_release_is_verified_in_the_directory_named_below_the_working_one() {
        let root = tempfile::tempdir().unwrap();
        release_output(&root.path().join("app/build"));
        assert_eq!(
            ran("release verify build --cwd app", root.path()).exit_code,
            0
        );
        let output = ran("--cwd app release verify", root.path());
        assert_eq!(output.exit_code, 2, "{}", output.stderr);
        assert_eq!(
            output.stderr,
            concat!(
                "Error: Couldn't find the Release manifest dist/intlify-release.json.\n",
                "\n",
                "To check the output in another directory, run:\n",
                "    intlify release verify <DIR> --cwd app\n",
                "A production build writes intlify-release.json at the top of its output, so build first.\n",
            )
        );
        let error = error_of(&ran("release verify --json", root.path()));
        assert_eq!(error["reason"], "release_missing");
        assert_eq!(error["data"], json!({ "directory": "dist" }));
        assert_eq!(
            error["next"],
            json!([{
                "command": "intlify release verify <DIR>",
                "argv": ["intlify", "release", "verify", "<DIR>"],
                "when": "To check the output in another directory",
            }])
        );
    }

    #[test]
    fn a_release_that_differs_from_its_manifest_names_each_file() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("dist");
        let manifest = release_output(&dir);
        std::fs::write(dir.join("assets/index.js"), "indey").unwrap();
        std::fs::remove_file(dir.join("assets/ja.js")).unwrap();
        let output = ran("release verify", root.path());
        assert_eq!(output.exit_code, 1);
        assert_eq!(output.stdout, "");
        assert_eq!(
            output.stderr,
            concat!(
                "Error: The output in dist doesn't match its Release manifest. It has 2 problems.\n",
                "  assets/index.js differs from its digest\n",
                "  assets/ja.js is missing\n",
                "\n",
                "Build again, and keep every file the build writes together.\n",
            )
        );
        let error = error_of(&ran("release verify --json", root.path()));
        assert_eq!(error["reason"], "release_mismatch");
        assert_eq!(
            error["data"],
            json!({ "directory": "dist", "identity": manifest.identity })
        );
        assert_eq!(
            error["issues"],
            json!([
                { "field": "assets/index.js", "reason": "file_changed", "message": "assets/index.js differs from its digest" },
                { "field": "assets/ja.js", "reason": "file_missing", "message": "assets/ja.js is missing" },
            ])
        );
        assert_eq!(error["next"], json!([]));
    }

    #[test]
    fn a_release_whose_manifest_was_changed_names_its_identity() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("dist");
        let manifest = release_output(&dir);
        let written = release::digest(b"another");
        let text = release::manifest_text(&manifest).replace(&manifest.identity, &written);
        std::fs::write(dir.join(MANIFEST_FILE), text).unwrap();
        let error = error_of(&ran("release verify --json", root.path()));
        assert_eq!(
            error["issues"],
            json!([{
                "field": "identity",
                "reason": "identity_changed",
                "message": "intlify-release.json was changed after the build: its identity is not the digest of its content",
                "written": written,
                "computed": manifest.identity,
            }])
        );
    }

    #[test]
    fn a_manifest_that_cannot_be_read_is_a_failure_of_the_file_system() {
        let root = tempfile::tempdir().unwrap();
        let manifest = root.path().join("dist").join(MANIFEST_FILE);
        // A link that leads to itself leads nowhere the file system can say.
        #[cfg(unix)]
        {
            std::fs::create_dir_all(root.path().join("dist")).unwrap();
            std::os::unix::fs::symlink(MANIFEST_FILE, &manifest).unwrap();
            let error = error_of(&ran("release verify --json", root.path()));
            assert_eq!(error["reason"], "io_failed");
            assert_eq!(error["data"], json!({ "directory": "dist" }));
            std::fs::remove_file(&manifest).unwrap();
            // A manifest that leads out of the directory is not one to use.
            std::fs::write(root.path().join("elsewhere.json"), "{}").unwrap();
            std::os::unix::fs::symlink(root.path().join("elsewhere.json"), &manifest).unwrap();
            let error = error_of(&ran("release verify --json", root.path()));
            assert_eq!(error["reason"], "release_invalid");
            assert_eq!(
                error["message"],
                "Can't use the Release manifest dist/intlify-release.json. It leads outside dist through a link."
            );
            std::fs::remove_file(&manifest).unwrap();
        }
        // A manifest that is not a regular file is not one to use.
        std::fs::create_dir_all(&manifest).unwrap();
        let error = error_of(&ran("release verify --json", root.path()));
        assert_eq!(error["reason"], "release_invalid");
        assert_eq!(
            error["message"],
            "Can't use the Release manifest dist/intlify-release.json. It is not a regular file."
        );
        // Nor is one larger than any build writes.
        std::fs::remove_dir(&manifest).unwrap();
        std::fs::File::create(&manifest)
            .unwrap()
            .set_len(crate::release::MAX_MANIFEST_BYTES + 1)
            .unwrap();
        let error = error_of(&ran("release verify --json", root.path()));
        assert_eq!(error["reason"], "release_invalid");
        assert_eq!(
            error["message"],
            "Can't use the Release manifest dist/intlify-release.json. It is larger than 256 MiB."
        );
    }

    #[test]
    fn a_file_that_cannot_be_read_or_lies_outside_is_named() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("dist");
        let mut manifest = release_output(&dir);
        std::fs::remove_file(dir.join("assets/ja.js")).unwrap();
        std::fs::create_dir(dir.join("assets/ja.js")).unwrap();
        manifest.outputs.push(release::Output {
            file: "../secret.js".to_owned(),
            roles: vec!["unit".to_owned()],
            locales: Vec::new(),
            integrity: release::digest(b"secret"),
        });
        manifest.identity = release::identity_of(&manifest).unwrap();
        std::fs::write(dir.join(MANIFEST_FILE), release::manifest_text(&manifest)).unwrap();
        let error = error_of(&ran("release verify --json", root.path()));
        let reasons: Vec<(&str, &str)> = error["issues"]
            .as_array()
            .unwrap()
            .iter()
            .map(|issue| {
                (
                    issue["field"].as_str().unwrap(),
                    issue["reason"].as_str().unwrap(),
                )
            })
            .collect();
        assert_eq!(
            reasons,
            [
                ("assets/ja.js", "file_unreadable"),
                ("../secret.js", "file_outside")
            ]
        );
        let text = ran("release verify", root.path()).stderr;
        assert!(
            text.contains("  assets/ja.js can't be read: it is not a regular file\n"),
            "{text}"
        );
        assert!(text.contains("  ../secret.js is outside dist\n"), "{text}");
    }

    #[test]
    fn the_problems_of_a_release_fit_however_long_the_names_of_its_files_are() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("dist");
        let mut manifest = release_output(&dir);
        manifest.outputs = (0..7)
            .map(|n| release::Output {
                file: format!("assets/{n:02500}.js"),
                roles: vec!["unit".to_owned()],
                locales: Vec::new(),
                integrity: release::digest(b"gone"),
            })
            .collect();
        manifest.identity = release::identity_of(&manifest).unwrap();
        std::fs::write(dir.join(MANIFEST_FILE), release::manifest_text(&manifest)).unwrap();
        let output = ran("release verify", root.path());
        assert_eq!(output.exit_code, 1);
        assert!(size(&output) <= FAILED, "{}", size(&output));
        assert_eq!(output.stderr.matches("\n  assets/").count(), 3);
        assert!(output.stderr.contains(
            "\n  and 4 more; to see them all, run:\n    intlify release verify --json\n"
        ));
    }

    #[test]
    fn a_manifest_this_version_does_not_read_is_named() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("dist");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(MANIFEST_FILE), "not json").unwrap();
        let output = ran("release verify", root.path());
        assert_eq!(output.exit_code, 1);
        assert_eq!(
            output.stderr,
            "Error: Can't use the Release manifest dist/intlify-release.json. It is not JSON.\n"
        );
        assert_eq!(
            error_of(&ran("release verify --json", root.path()))["reason"],
            "release_invalid"
        );
    }

    #[test]
    fn the_problems_past_the_first_few_are_shown_by_the_same_command_as_json() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("-out");
        let mut manifest = release_output(&dir);
        for index in 0..6 {
            manifest.outputs.push(release::Output {
                file: format!("assets/gone{index}.js"),
                roles: vec!["unit".to_owned()],
                locales: Vec::new(),
                integrity: release::digest(b"gone"),
            });
        }
        manifest.identity = release::identity_of(&manifest).unwrap();
        std::fs::write(dir.join(MANIFEST_FILE), release::manifest_text(&manifest)).unwrap();
        let output = ran("release verify -- -out", root.path());
        assert_eq!(output.exit_code, 1);
        assert!(
            output.stderr.contains(
                "  and 1 more; to see them all, run:\n    intlify release verify --json -- -out\n"
            ),
            "{}",
            output.stderr
        );
    }

    #[test]
    fn the_command_that_shows_every_problem_keeps_the_directory_and_the_working_one() {
        let words = |operand: Option<&str>, options: &[&str]| {
            let options: Vec<String> = options.iter().map(|word| (*word).to_owned()).collect();
            verify_line(operand, &options).join(" ")
        };
        assert_eq!(words(None, &[]), "intlify release verify --json");
        assert_eq!(
            words(Some("build"), &["--cwd", "app"]),
            "intlify release verify build --cwd app --json"
        );
        assert_eq!(
            words(Some("-out"), &[]),
            "intlify release verify --json -- -out"
        );
    }

    /// How many bytes a command wrote for a reader.
    fn size(output: &CommandOutput) -> usize {
        output.stdout.len() + output.stderr.len()
    }

    #[test]
    fn a_value_as_long_as_a_report_is_said_back_in_part() {
        let word = "a".repeat(MOST);
        let place = format!("src/{word}.ts:1:1");
        let locale = format!("en-x{}", "-abcdefgh".repeat(MOST / 9));
        let locales: Vec<String> = (0..2_000).map(|n| format!("en-x-a{n}")).collect();
        let locales = locales.join(",");
        let twice = [&*word, &*word].join(",");
        let values = [&*word, &*place, &*locale, &*locales, &*twice];
        // Each way to give one to a command.
        let ways = |command: &Command| -> Vec<Vec<String>> {
            let options = command.options.iter().copied().chain(command.globals());
            let names = options.map(|opt| opt.name).chain(["no-json", "bogus"]);
            let named =
                names.flat_map(|name| values.map(|value| vec![format!("--{name}={value}")]));
            let words = ["", "-", "--"].map(|dashes| vec![format!("{dashes}{word}")]);
            named.chain(words).collect()
        };
        let confirm: Vec<Vec<String>> = [
            "--allocate=VALUE --allocate=VALUE",
            "--allocate=VALUE --continue=VALUE --from=a",
            "--continue=src/a.ts:1:1 --from=VALUE --continue=src/b.ts:1:1 --from=VALUE",
            "--allocate=VALUE --from=a",
            "--allocate=VALUE --reason=a --reason=b",
            "--continue=VALUE --from=a --from=b",
            "--restore=src/app.ts:4:25 --from=VALUE",
        ]
        .map(|line| args(&line.replace("VALUE", &place)))
        .into();
        let project = checked_project("");
        let mut shown = 0;
        for command in &table::COMMANDS {
            let more = match command.path {
                ["registry", "confirm"] => confirm.clone(),
                ["init"] => vec![args(&format!("--project={word} --target-locale={locales}"))],
                _ => Vec::new(),
            };
            for given in ways(command).into_iter().chain(more) {
                // Only a directory without a project is one to start in.
                let fresh = tempfile::tempdir().unwrap();
                let is_init = command.path == ["init"];
                let dir = if is_init { &fresh } else { &project }.path();
                let words = command.path.iter().map(|word| (*word).to_owned());
                let output = run(&words.chain(given.clone()).collect::<Vec<_>>(), dir).unwrap();
                // A command to run is whole, and one that repeats what was given
                // is as long.
                let commands = output
                    .stderr
                    .lines()
                    .filter(|line| line.starts_with("    "));
                let commands: usize = commands.map(|line| line.len() + 1).sum();
                let most = if output.exit_code == 0 { MOST } else { FAILED };
                let what = || format!("{} {:.60}", command.name(), given.join(" "));
                assert!(
                    size(&output) - commands <= most,
                    "{}: {}",
                    what(),
                    size(&output)
                );
                shown += usize::from(output.stderr.contains('…'));
            }
        }
        assert!(shown > 300, "{shown}");
    }

    #[test]
    fn what_is_told_of_a_new_configuration_has_a_part_of_each_long_value() {
        let dir = tempfile::tempdir().unwrap();
        let word = "a".repeat(MOST);
        let locale = |first: &str| format!("{first}-x{}", "-abcdefgh".repeat(MOST / 9));
        let line = format!(
            "init --no-agents --project={word} --source-locale={} --target-locale={}",
            locale("en"),
            locale("ja")
        );
        let output = ran(&line, dir.path());
        assert_eq!(output.exit_code, 0, "{:.400}", output.stderr);
        for member in [
            "projectId",
            "selectionScope",
            "requestedLocales",
            "defaultRequestedLocale",
            "defaultSourceLocale",
        ] {
            let has_it = |line: &&str| line.trim_start().starts_with(member);
            let line = output.stderr.lines().find(has_it).unwrap();
            assert!(line.contains('…') && line.len() < 2 * LINE, "{line:.400}");
        }
    }

    #[test]
    fn a_document_has_the_whole_of_a_value_that_its_message_has_a_part_of() {
        let word = "a".repeat(MOST);
        let project = checked_project("");
        for (line, member, whole) in [
            ("sync --VALUE", "option", format!("--{word}")),
            ("sync --revise=VALUE", "place", word.clone()),
            ("sync --profile=VALUE", "profile", word.clone()),
            ("release verify VALUE", "directory", word.clone()),
        ] {
            let output = ran(
                &format!("{line} --json").replace("VALUE", &word),
                project.path(),
            );
            let error = error_of(&output);
            assert!(error["message"].as_str().unwrap().len() <= FAILED, "{line}");
            assert_eq!(error["data"][member], whole, "{line}");
        }
    }

    /// What an update that retired `count` IDs, each in a file of its own,
    /// writes.
    fn retiring(count: usize) -> CommandOutput {
        retiring_beside(Vec::new(), count)
    }

    /// As [`retiring`], in a project with `warnings`.
    fn retiring_beside(warnings: Vec<Warning>, count: usize) -> CommandOutput {
        retiring_far(warnings, count, 3)
    }

    /// As [`retiring_beside`], with `letters` letters in the name of each file.
    fn retiring_far(warnings: Vec<Warning>, count: usize, letters: usize) -> CommandOutput {
        let gone = (0..count).map(|n| {
            let place = Place {
                path: format!("src/{n:0letters$}.ts"),
                line: 1,
                column: 9,
                text: "'Save'".to_owned(),
            };
            crate::test_support::retired_at(&format!("{n:032x}"), &place)
        });
        let changes = identity::Changes {
            kept: 0,
            continued: Vec::new(),
            allocated: Vec::new(),
            restored: Vec::new(),
            retired: gone.collect(),
        };
        let outcome = UpdateOutcome {
            report: UpdateReport::Updated(changes),
            warnings,
            deferred: Deferred::default(),
            removed: None,
        };
        in_context(|context| updated(Ok(outcome), context, &[], Terminal::default()))
    }

    #[test]
    fn an_update_lists_the_retired_ids_there_is_room_for_and_says_where_the_rest_are() {
        let few = retiring(100);
        assert_eq!(few.stderr.matches("  retired    0").count(), 100);
        assert!(
            few.stderr.ends_with("src/099.ts:1:9  'Save'\n"),
            "{}",
            few.stderr
        );
        let many = retiring(1_000);
        assert!(many.stderr.contains("  retired    1000\n"));
        let row = "  retired    00000000000000000000000000000000  was at src/000.ts:1:9  'Save'\n";
        assert!(size(&many) <= MOST && size(&many) + row.len() > MOST);
        let shown = many.stderr.matches("  was at src/").count();
        assert_eq!(
            many.stderr.lines().last().unwrap(),
            format!(
                "  and {} more, in src/{:03}.ts, src/{:03}.ts, src/{:03}.ts, src/{:03}.ts, src/{:03}.ts, and {} more files; until the next update, .intlify/registry/artifacts/update.json holds each as a \"retire\" decision",
                1_000 - shown,
                shown,
                shown + 1,
                shown + 2,
                shown + 3,
                shown + 4,
                1_000 - shown - 5
            )
        );
    }

    #[test]
    fn a_quarter_of_a_report_is_for_what_no_other_command_shows() {
        let line = |size: usize| "a".repeat(size - "  \n".len());
        let quarter = MOST / 4;
        assert_eq!(room_for(&vec![line(100); 60]), quarter / 100);
        assert_eq!(room_for(&vec![line(100); 30]), 30);
        assert_eq!(room_for(&vec![line(quarter / 10); 60]), 10);
        // A few are shown however long they are.
        assert_eq!(room_for(&vec![line(quarter); 60]), text::SHOWN);
        assert_eq!(room_for(&[]), text::SHOWN);
    }

    #[test]
    fn an_update_keeps_room_for_the_retired_ids_however_much_it_warns_of() {
        // The first five places of each of so many kinds leave less of it.
        let kinds = (0..70).map(|n| format!("kind-{n}"));
        let warnings = kinds.flat_map(|kind| {
            (1..=10).map(move |line| crate::test_support::warning(&kind, "src/a.ts", line))
        });
        let update = retiring_beside(warnings.clone().collect(), 1_000);
        assert!(size(&update) <= MOST);
        let row = "  retired    00000000000000000000000000000000  was at src/000.ts:1:9  'Save'\n";
        let shown = update.stderr.matches("  was at src/").count();
        assert!(shown >= MOST / 4 / row.len(), "{}", update.stderr);
        // A few are each there.
        let few = retiring_beside(warnings.collect(), 3);
        assert!(few.stderr.contains("\nTo list "), "{}", few.stderr);
        assert_eq!(few.stderr.matches("  was at src/").count(), 3);
    }

    #[test]
    fn an_update_lists_fewer_retired_ids_than_a_few_where_their_paths_are_long() {
        let warnings = [crate::test_support::warning("page-text", "src/a.ts", 1)];
        for (letters, shown, files) in [
            (2_000, 7, 0),
            (3_000, 3, 2),
            (5_000, 2, 1),
            (7_000, 1, 1),
            (15_000, 1, 0),
        ] {
            let update = retiring_far(warnings.to_vec(), 7, letters);
            let text = &update.stderr;
            assert!(size(&update) <= MOST, "{letters}: {}", size(&update));
            assert!(text.contains("\n    src/a.ts:1:1  'a'\n"), "{letters}");
            assert_eq!(text.matches("  was at src/").count(), shown, "{letters}");
            let others = text.lines().find(|line| line.starts_with("  and "));
            let named = others.map_or(0, |others| others.matches(".ts").count());
            assert_eq!(named, files, "{letters}");
        }
    }

    #[test]
    fn an_update_names_fewer_messages_commented_out_where_their_paths_are_long() {
        for (letters, shown) in [(16, 3), (1_800, 3), (2_000, 2), (2_500, 1), (3_500, 1)] {
            let far = |n: usize| Place {
                path: format!("src/{}{n}.ts", "a".repeat(letters)),
                line: 1,
                column: 9,
                text: "'Save'".to_owned(),
            };
            let item = identity::Unestablished::Declaration(far(0), "why".to_owned(), Vec::new());
            let commented = (1..=4).map(|n| (far(n), format!("id-{n}"))).collect();
            let stop = IdentityFailure::Unresolved(vec![item], commented);
            let output =
                in_context(|context| updated(Err(stop), context, &[], Terminal::default()));
            let headline = output.stderr.lines().next().unwrap();
            assert!(size(&output) <= FAILED, "{letters}: {}", size(&output));
            assert_eq!(headline.matches(".ts:1:9").count(), shown, "{letters}");
            let more = 4 - shown;
            let more = text::count(more, "more place", "more places");
            assert!(headline.contains(&format!("and {more}: if they are")));
        }
    }

    #[test]
    fn the_file_named_for_the_retired_ids_holds_each_until_the_next_update() {
        let dir = project_of(3);
        let output = |line: &str| {
            let output = run(&args(line), dir.path()).unwrap();
            assert_eq!(output.exit_code, 0, "{}", output.stderr);
            output.stderr
        };
        output("init --project mail --no-agents");
        let held = || -> Vec<String> {
            let text = std::fs::read_to_string(dir.path().join(LAST_UPDATE)).unwrap();
            let update: serde_json::Value = serde_json::from_str(&text).unwrap();
            let decisions = update["body"]["decisions"].as_array().unwrap();
            decisions
                .iter()
                .filter(|decision| decision["kind"] == "retire")
                .map(|decision| decision["intentId"]["value"].as_str().unwrap().to_owned())
                .collect()
        };
        assert!(held().is_empty());
        let unit = dir.path().join("src/app.ts");
        std::fs::write(&unit, "export const none = 1\n").unwrap();
        let told = output("registry update");
        let mut retired: Vec<String> = told
            .lines()
            .filter_map(|line| line.strip_prefix("  retired    ")?.split_once("  was at "))
            .map(|(id, _)| id.to_owned())
            .collect();
        let mut held_now = held();
        retired.sort();
        held_now.sort();
        assert_eq!(held_now.len(), 3);
        assert_eq!(held_now, retired);
        // One that changes nothing leaves them there.
        output("registry update");
        assert_eq!(held().len(), 3);
    }

    #[test]
    fn an_import_lists_the_translations_there_is_room_for() {
        let dir = project_of(400);
        let output = |line: &str| {
            let output = run(&args(line), dir.path()).unwrap();
            assert_eq!(output.exit_code, 0, "{}", output.stderr);
            output
        };
        output("init --project mail --target-locale de --no-agents");
        output("sync");
        // Each candidate is what its source is.
        let path = dir.path().join(WORK_SET);
        let mut set: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        for item in set["items"].as_array_mut().unwrap() {
            item["candidate"] = item["source"].clone();
        }
        std::fs::write(&path, set.to_string()).unwrap();
        let import = output("import");
        assert!(size(&import) <= MOST);
        let shown = import.stderr.matches("  in de\n").count();
        assert!((100..400).contains(&shown), "{}", import.stderr);
        assert!(
            import
                .stderr
                .contains("\nWarning: 400 translations are the same as their source\n"),
            "{}",
            import.stderr
        );
        assert!(
            import
                .stderr
                .contains(&format!("\n    and {} more, in src/app.ts\n", 400 - shown)),
            "{}",
            import.stderr
        );
        // Another would not fit.
        let row = import.stderr.lines().rev().nth(1).unwrap().len() + 1;
        assert!(size(&import) + row > MOST);
    }

    #[test]
    fn the_document_of_an_import_names_its_fix_with_the_options_it_was_given() {
        let dir = checked_project("");
        assert_eq!(run(&args("sync"), dir.path()).unwrap().exit_code, 0);
        let path = dir.path().join(WORK_SET);
        let mut set: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        set["items"][0]["candidate"] = set["items"][0]["source"].clone();
        std::fs::write(&path, set.to_string()).unwrap();
        let import = json_of(&run(&args("import --json --profile app"), dir.path()).unwrap());
        assert_eq!(import["warnings"][0]["reason"], "candidate_unchanged");
        let fix = import["warnings"][0]["fix"].as_str().unwrap();
        assert!(
            fix.contains("run `intlify sync --profile app --revise` with its place"),
            "{fix}"
        );
    }

    #[test]
    fn an_import_gives_the_room_to_what_asks_more_of_a_call_first() {
        let subject = |n: usize| intlify_sync::Subject {
            requirement: intlify_planning::Requirement {
                intent_id: format!("{n:032x}"),
                revision: "r1".to_owned(),
                locale: "ja".to_owned(),
            },
            place: format!("src/{}.ts:{n}:9", if n < 4 { "a" } else { "b" }),
            text: "'Save'".to_owned(),
        };
        let asks = CandidateWarning::NumberFunction("n".to_owned());
        let same = CandidateWarning::Unchanged;
        let imported = sync::Imported {
            count: 9,
            left: 0,
            deferred: Deferred::default(),
            warnings: (1..=8)
                .map(|n| (subject(n), if n % 2 == 0 { &asks } else { &same }.clone()))
                .collect(),
        };
        let lines = |most: usize| -> Vec<String> {
            let form = Form {
                rows: most,
                ..Form::WHOLE
            };
            let text = imported_text(&imported, &[], form);
            let lines = text.lines().filter_map(|line| line.strip_prefix("    "));
            lines
                .map(|line| line.split("  ").next().unwrap().to_owned())
                .collect()
        };
        assert_eq!(
            lines(5),
            [
                "src/a.ts:2:9",
                "src/b.ts:4:9",
                "src/b.ts:6:9",
                "src/b.ts:8:9",
                "src/a.ts:1:9",
                "and 3 more, in src/b.ts and src/a.ts",
            ]
        );
        assert_eq!(
            lines(0),
            [
                "and 4 more, in src/b.ts and src/a.ts",
                "and 4 more, in src/a.ts and src/b.ts"
            ]
        );
        // One that is left out is counted as well.
        assert_eq!(lines(7).last().unwrap(), "and 1 more, in src/b.ts");
        assert_eq!(lines(8).last().unwrap(), "src/b.ts:7:9");
    }

    #[test]
    fn a_sync_names_the_first_places_without_a_translation_to_revise() {
        let synced = |count: usize| {
            let places = (1..=count).map(|line| format!("src/app.ts:{line}:9"));
            let synced = sync::Synced {
                untranslated: places.collect(),
                ..sync::Synced::default()
            };
            synced_text(&synced, &[], Form::WHOLE)
        };
        let named = |text: &str| text.matches(" has no translation to revise\n").count();
        assert_eq!(named(&synced(5)), 5);
        assert!(!synced(5).contains("more of the places named"));
        let six = synced(6);
        assert!(
            six.contains(
                "The message at src/app.ts:5:9 has no translation to revise\n1 more of the places named has no translation to revise\n"
            ),
            "{six}"
        );
        let many = synced(700);
        assert!(
            many.contains(
                "The message at src/app.ts:5:9 has no translation to revise\n695 more of the places named have no translation to revise\n"
            ),
            "{many}"
        );
        assert_eq!(named(&many), 5);
        // Fewer where there is no room for that many.
        let far = |letters: usize| {
            let places = (1..=7).map(|n| format!("src/{n:0letters$}.ts:1:9"));
            let synced = sync::Synced {
                required: 1,
                untranslated: places.collect(),
                ..sync::Synced::default()
            };
            let output = synced_output(&synced, &[], Terminal::default());
            assert_eq!(output.stdout, format!("{WORK_SET}\n"));
            assert!(size(&output) <= MOST, "{letters}: {}", size(&output));
            output.stderr
        };
        for (letters, shown) in [(1, 5), (3_000, 5), (3_400, 4), (7_000, 2), (15_000, 1)] {
            let text = far(letters);
            assert_eq!(named(&text), shown, "{letters}");
            let others = format!(
                "\n{} more of the places named have no translation to revise\n",
                7 - shown
            );
            assert!(text.contains(&others), "{letters}");
        }
        let none = far(MOST);
        assert_eq!(named(&none), 0);
        assert!(
            none.contains("\n7 of the places named have no translation to revise\n"),
            "{none}"
        );
    }

    #[test]
    fn a_path_is_read_from_the_directory_the_command_runs_in_too() {
        let (dir, _) = initialized_with(HEADED, "--no-agents");
        let status = run(
            &args("status --json --config ../intlify.config.json --path app.ts"),
            &dir.path().join("src"),
        );
        assert_eq!(
            json_of(&status.unwrap())["filter"]["path"],
            json!(["src/app.ts"])
        );
    }

    #[test]
    fn a_document_names_what_is_close_to_what_an_option_names() {
        let (dir, _) = initialized_with(HEADED, "--no-agents");
        for (option, close) in [
            ("--path src/ap.ts", "src/app.ts"),
            ("--kind text-undecide", "text-undecided"),
        ] {
            let line = format!("status --json {option}");
            let refused = error_of(&run(&args(&line), dir.path()).unwrap());
            assert_eq!(refused["reason"], "invalid_arguments");
            assert_eq!(refused["data"], json!({ "suggestion": close }));
        }
    }

    #[test]
    fn a_switch_of_the_status_that_is_off_asks_for_nothing() {
        let (dir, _) = initialized_with(HEADED, "--no-agents");
        let status = |line: &str| {
            let output = run(&args(line), dir.path()).unwrap();
            assert_eq!(output.exit_code, 0, "{}", output.stderr);
            (output.stdout, output.stderr)
        };
        assert_eq!(
            status("status --path src --no-check --no-kept --no-unasked"),
            status("status --path src")
        );
    }

    #[test]
    fn a_list_goes_on_neither_in_a_document_nor_in_a_check() {
        let dir = project_of(1);
        let init = run(&args("init --project mail --no-agents"), dir.path()).unwrap();
        assert_eq!(init.exit_code, 0, "{}", init.stderr);
        let output = |line: &str| run(&args(line), dir.path()).unwrap();
        let document = output("status --json --next src/app.ts:1:1");
        assert_eq!(
            error_of(&document)["message"],
            "Can't use --next with --json, which lists all there is."
        );
        let check = output("status --check --next src/app.ts:1:1");
        assert_eq!(check.exit_code, 2);
        assert!(
            check.stderr.starts_with(
                "Error: Can't use --check with --next: a check is of the whole project.\n"
            ),
            "{}",
            check.stderr
        );
        assert_eq!(output("status --next src/app.ts:1:1").exit_code, 0);
    }

    /// A project with text nothing decides about in two sources and in two
    /// pages, with a value no one can translate, and with one message, whose
    /// first update stops.
    fn unsettled() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("src")).unwrap();
        for (path, text) in [
            ("index.html", "<p>Welcome</p>"),
            ("about.html", "<p>About us</p>"),
            ("src/labels.ts", "export const SAVE = 'Save all'\nexport const OPEN = 'Open file'\n"),
            (
                "src/app.ts",
                "export function render(name: () => string): void {\n  const heading = document.querySelector('h1')!\n  heading.textContent = 'Team inbox'\n  heading.title = name()\n}\n",
            ),
        ] {
            std::fs::write(dir.path().join(path), text).unwrap();
        }
        let init = run(
            &args("init --project mail --target-locale ja --no-agents"),
            dir.path(),
        )
        .unwrap();
        assert_eq!(init.exit_code, 1, "{}", init.stderr);
        dir
    }

    /// What `line` writes in the directory `dir`, which has to exit with `code`.
    fn exits(dir: &Path, line: &str, code: i32) -> (String, String) {
        let output = run(&args(line), dir).unwrap();
        assert_eq!(
            output.exit_code, code,
            "{line}: {}{}",
            output.stdout, output.stderr
        );
        (output.stdout, output.stderr)
    }

    #[test]
    fn a_project_whose_text_is_put_off_goes_through_each_command() {
        let dir = unsettled();
        let ran = |line: &str| exits(dir.path(), line, 0);
        let (path, said) = ran("defer --all");
        assert_eq!(path, format!("{RECORD}\n"));
        assert!(
            said.starts_with(concat!(
                "Deferred 4 places in 3 files, in .intlify/deferred/places.jsonl\n",
                "  text-undecided           2\n",
                "  attribute-value-dynamic  1\n",
                "  page-text                1\n",
            )),
            "{said}"
        );
        let deferred = "Deferred: 4 places in 3 files are not settled yet; `intlify status --deferred` lists them\n";
        let (_, told) = ran("registry update");
        assert!(told.contains(deferred), "{told}");
        // Nothing stops a command besides, which the list of them would say.
        let (_, listed) = ran("status --deferred");
        assert!(!listed.contains("not deferred"), "{listed}");
        // Each says it, whatever it does.
        assert!(ran("registry update").1.contains(deferred));
        assert!(ran("sync").1.contains(deferred));
        translate_all(dir.path());
        assert_eq!(ran("sync").1.matches(deferred).count(), 1);
        let (_, told) = ran("status --check");
        assert!(
            told.starts_with(
                "Deferred: 4 places in 3 files are not settled yet; --deferred lists them\n"
            ),
            "{told}"
        );
        assert!(told.contains("; what is deferred has none\n"), "{told}");
        assert!(!told.contains("Error:"), "{told}");
    }

    #[test]
    fn an_import_says_how_much_is_put_off_whether_it_takes_any_translation() {
        let dir = unsettled();
        let ran = |line: &str| exits(dir.path(), line, 0);
        ran("defer --all");
        ran("registry update");
        ran("sync");
        let fill = || {
            let path = dir.path().join(WORK_SET);
            let mut work: serde_json::Value =
                serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
            work["items"][0]["candidate"] = json!("受信トレイ");
            std::fs::write(&path, work.to_string()).unwrap();
        };
        let deferred = "Deferred: 4 places in 3 files are not settled yet; `intlify status --deferred` lists them\n";
        fill();
        let (_, told) = ran("import");
        let taken = "Imported 1 translation into .intlify/store\n";
        assert!(told.starts_with(&format!("{taken}{deferred}")), "{told}");
        // Nothing is, where what is to be revised stays as it is.
        ran("sync --revise src/app.ts:3:25");
        let (_, told) = ran("import");
        assert!(told.starts_with("No candidate is filled in "), "{told}");
        assert!(told.ends_with(&format!("\n{deferred}")), "{told}");
        fill();
        let document: serde_json::Value = serde_json::from_str(&ran("import --json").0).unwrap();
        assert_eq!(document["deferred"], json!({ "count": 4, "files": 3 }));
    }

    #[test]
    fn a_confirmation_takes_out_what_is_settled_and_says_how_much_is_put_off() {
        let dir = unsettled();
        exits(dir.path(), "defer --all", 0);
        exits(dir.path(), "registry update", 0);
        // One place is settled, and a message moves to another file, which
        // stops an update until its ID is chosen.
        let message = "  heading.textContent = 'Team inbox'\n";
        let unit = std::fs::read_to_string(dir.path().join("src/app.ts")).unwrap();
        assert!(unit.contains(message), "{unit}");
        let other = format!(
            "export function head(): void {{\n  const heading = document.querySelector('h1')!\n{message}}}\n"
        );
        for (path, text) in [
            ("src/app.ts", unit.replace(message, "")),
            ("src/head.ts", other),
            ("index.html", String::new()),
        ] {
            std::fs::write(dir.path().join(path), text).unwrap();
        }
        let record = || std::fs::read_to_string(dir.path().join(RECORD)).unwrap();
        let (_, told) = exits(dir.path(), "registry update", 2);
        assert!(told.contains("1 declaration needs an ID chosen."), "{told}");
        assert!(record().contains("index.html"), "{}", record());
        let confirm = "registry confirm --allocate src/head.ts:3:25";
        let (_, told) = exits(dir.path(), confirm, 0);
        assert!(
            told.contains(concat!(
                "\nDeferred: 3 places in 2 files are not settled yet; `intlify status --deferred` lists them\n",
                "Removed 1 deferred place from .intlify/deferred/places.jsonl, as it is gone from the sources\n",
            )),
            "{told}"
        );
        assert!(!record().contains("index.html"), "{}", record());
    }

    #[test]
    fn each_document_of_a_command_has_how_much_is_put_off() {
        let dir = unsettled();
        let document = |line: &str| json_of(&run(&args(line), dir.path()).unwrap());
        let put_off = json!({ "count": 4, "files": 3 });
        let deferred = document("defer --all --json");
        assert_eq!(
            deferred["deferred"],
            json!({ "path": ".intlify/deferred/places.jsonl", "count": 4, "files": 3 })
        );
        assert_eq!(deferred["outcome"], "deferred");
        let updated = document("registry update --json");
        assert_eq!(
            updated["deferred"],
            json!({ "count": 4, "files": 3, "removed": [] })
        );
        assert_eq!(document("sync --json")["deferred"], put_off);
        translate_all(dir.path());
        assert_eq!(
            document("status --json")["deferred"],
            json!({ "count": 4, "files": 3, "unread": [], "gone": [] })
        );
        assert_eq!(document("sync --json")["deferred"], put_off);
        let listed = document("status --deferred --json");
        assert_eq!(listed["deferred"]["count"], 4);
        assert_eq!(listed["deferred"]["kinds"].as_array().unwrap().len(), 3);
        // A project that is set up anew goes on with what it put off.
        for (option, put_off) in [
            (" --no-register", json!(null)),
            ("", json!({ "count": 4, "files": 3, "removed": [] })),
        ] {
            std::fs::remove_file(dir.path().join("intlify.config.json")).unwrap();
            std::fs::remove_dir_all(dir.path().join(STATE_DIR)).unwrap();
            let init = format!("init --project mail --target-locale ja --no-agents{option} --json");
            assert_eq!(document(&init)["deferred"], put_off, "{init}");
        }
    }

    #[test]
    fn a_command_names_the_record_where_it_put_a_place_off() {
        let dir = unsettled();
        let record = format!("{RECORD}\n");
        // One place, none that is not put off yet, and three.
        for (line, path) in [
            ("defer --path index.html", record.as_str()),
            ("defer --path index.html", ""),
            ("defer --path src", &record),
            ("defer --all", ""),
        ] {
            assert_eq!(exits(dir.path(), line, 0).0, path, "{line}");
        }
    }

    #[test]
    fn a_part_has_what_is_put_off_of_it_where_another_file_stops_the_command_too() {
        let dir = unsettled();
        exits(dir.path(), "defer --all", 0);
        exits(dir.path(), "registry update", 0);
        let line = args("status --path src/labels.ts --json");
        let told = json_of(&run(&line, dir.path()).unwrap());
        let (here, all) = (json!(2), json!(4));
        assert_eq!(told["deferred"]["count"], here);
        assert_eq!(told["totals"]["deferred"], all);
        std::fs::write(dir.path().join("src/broken.ts"), "const broken = (;\n").unwrap();
        let told = error_of(&run(&line, dir.path()).unwrap());
        assert_eq!(told["data"]["deferred"]["count"], here, "{told}");
        assert_eq!(told["data"]["totals"]["deferred"], all, "{told}");
    }

    #[test]
    fn a_source_that_is_gone_is_no_part_of_a_project_though_a_place_of_it_is_put_off() {
        let dir = unsettled();
        exits(dir.path(), "defer --all", 0);
        for path in ["src/labels.ts", "index.html"] {
            std::fs::remove_file(dir.path().join(path)).unwrap();
        }
        let (_, told) = exits(dir.path(), "status --deferred --path src/labels.ts", 2);
        assert!(
            told.starts_with(
                "Error: Can't use --path src/labels.ts: there is no such file or directory.\n"
            ),
            "{told}"
        );
    }

    #[test]
    fn what_was_put_off_and_is_settled_is_taken_out_by_the_next_update() {
        let dir = unsettled();
        exits(dir.path(), "defer --all", 0);
        let (wrote, _) = exits(dir.path(), "registry update", 0);
        assert_eq!(wrote, ".intlify/registry\n");
        translate_all(dir.path());
        // One is a message now, and the file of another is no more.
        std::fs::write(
            dir.path().join("src/labels.ts"),
            "import { intent } from 'intlify'\nexport const save = (): string => intent('Save all')\n",
        )
        .unwrap();
        let (wrote, told) = exits(dir.path(), "registry update", 0);
        // A script commits each file it names.
        assert_eq!(wrote, ".intlify/registry\n.intlify/deferred/places.jsonl\n");
        assert!(
            told.contains(concat!(
                "\nDeferred: 2 places in 2 files are not settled yet; `intlify status --deferred` lists them\n",
                "Removed 2 deferred places from .intlify/deferred/places.jsonl, as they are gone from the sources\n",
            )),
            "{told}"
        );
        let record = std::fs::read_to_string(dir.path().join(RECORD)).unwrap();
        assert!(!record.contains("src/labels.ts"), "{record}");
        // The last of them is said to be gone by a check, until an update.
        std::fs::write(dir.path().join("index.html"), "").unwrap();
        let (_, told) = exits(dir.path(), "status --check", 1);
        assert!(
            told.contains(concat!(
                "1 deferred place is gone from the sources; `intlify registry update` takes it out of the record:\n",
                "  index.html  Welcome\n",
            )),
            "{told}"
        );
        assert!(
            told.ends_with(" and 1 deferred place is gone from the sources.\n"),
            "{told}"
        );
        // An update that changes the record alone says what it wrote.
        let updated = json_of(&run(&args("registry update --json"), dir.path()).unwrap());
        assert_eq!(updated["outcome"], "updated");
        assert_eq!(updated["registry"]["changes"], json!([]));
        assert_eq!(
            updated["deferred"]["removed"],
            json!([{ "reason": "page-text", "path": "index.html", "text": "Welcome", "count": 1 }])
        );
        let updated = json_of(&run(&args("registry update --json"), dir.path()).unwrap());
        assert_eq!(updated["outcome"], "unchanged");
        assert_eq!(updated["deferred"]["removed"], json!([]));
    }

    #[test]
    fn what_is_put_off_in_a_file_that_only_another_profile_reads_is_kept() {
        let dir = unsettled();
        // A file system may tell the two spellings of a letter apart.
        let apart = dir.path().join("src/labels-e\u{301}.ts");
        std::fs::write(apart, "export const LATER = 'Save it later'\n").unwrap();
        exits(dir.path(), "defer --all", 0);
        exits(dir.path(), "registry update", 0);
        translate_all(dir.path());
        let path = dir.path().join("intlify.config.json");
        let written = std::fs::read_to_string(&path).unwrap();
        let record = || std::fs::read_to_string(dir.path().join(RECORD)).unwrap();
        let before = record();
        // The project as it is, and as a smaller one that shares what is kept.
        let mut config: serde_json::Value = serde_json::from_str(&written).unwrap();
        let profiles = config["profiles"].as_object().unwrap();
        let whole = profiles.values().next().unwrap().clone();
        let mut small = whole.clone();
        small["sources"] = json!({ "exclude": ["src/labels*.ts"] });
        config["profiles"] = json!({ "small": small, "whole": whole });
        std::fs::write(&path, config.to_string()).unwrap();
        for profile in ["whole", "small"] {
            let ran = |line: &str| exits(dir.path(), &format!("{line} --profile {profile}"), 0);
            ran("status --check");
            let listed = json_of(
                &run(
                    &args(&format!("status --deferred --json --profile {profile}")),
                    dir.path(),
                )
                .unwrap(),
            );
            assert_eq!(listed["deferred"]["count"], 5, "{profile}");
            assert_eq!(listed["deferred"]["gone"], json!([]));
            let unread = match profile {
                "small" => json!([
                    { "path": "src/labels-\u{e9}.ts", "count": 1 },
                    { "path": "src/labels.ts", "count": 2 },
                ]),
                _ => json!([]),
            };
            assert_eq!(listed["deferred"]["unread"], unread);
            // What the other reads is no part of what is left to put off.
            ran("defer --all");
            ran("registry update");
            assert_eq!(record(), before, "{profile}");
        }
        // Where none reads the file, its places are gone from the sources.
        std::fs::remove_file(dir.path().join("src/labels.ts")).unwrap();
        let (_, told) = exits(dir.path(), "status --check --profile small", 1);
        assert!(told.contains("2 deferred places are gone"), "{told}");
        std::fs::write(dir.path().join("src/labels.ts"), "").unwrap();
        config["profiles"] = json!({ "small": small });
        std::fs::write(&path, config.to_string()).unwrap();
        let (_, told) = exits(dir.path(), "status --check", 1);
        assert!(told.contains("3 deferred places are gone"), "{told}");
        exits(dir.path(), "registry update", 0);
        assert!(!record().contains("src/labels"), "{}", record());
    }

    #[test]
    fn one_more_place_of_a_text_than_is_put_off_has_each_named() {
        let line = |name: &str| format!("export const {name} = 'Save all'\n");
        let dir = unsettled();
        let labels = dir.path().join("src/labels.ts");
        for (names, said) in [
            (
                "A B",
                "src/labels.ts:1:18  (2 places hold the same text, and 1 of them was deferred: settle any 1)  'Save all'",
            ),
            (
                "A B C D",
                "src/labels.ts:1:18  (4 places hold the same text, and 2 of them were deferred: settle any 2)  'Save all'",
            ),
        ] {
            let names: Vec<&str> = names.split(' ').collect();
            let (held, all) = (&names[..names.len() / 2], &names);
            std::fs::write(&labels, held.iter().map(|name| line(name)).collect::<String>())
                .unwrap();
            exits(dir.path(), "defer --all", 0);
            std::fs::write(&labels, all.iter().map(|name| line(name)).collect::<String>())
                .unwrap();
            let (_, told) = exits(dir.path(), "registry update", 0);
            assert!(told.contains(&format!("\n    {said}\n")), "{told}");
            // Nothing tells which of them is new.
            assert_eq!(told.matches("\n    src/labels.ts:").count(), all.len());
        }
    }

    #[test]
    fn what_is_left_of_another_page_with_something_put_off_is_listed() {
        let dir = unsettled();
        exits(dir.path(), "defer --all", 0);
        exits(dir.path(), "defer --path about.html", 0);
        exits(dir.path(), "registry update", 0);
        std::fs::write(
            dir.path().join("about.html"),
            "<p>About us</p>\n<p>Jobs</p>\n",
        )
        .unwrap();
        for line in ["status", "status --path about.html"] {
            let (_, told) = exits(dir.path(), line, 0);
            assert!(told.contains("\n    about.html:2:4  'Jobs'\n"), "{told}");
        }
    }

    #[test]
    fn a_message_is_the_same_whether_another_place_is_put_off_or_settled() {
        /// The revision and the text of each message by its ID.
        fn messages(dir: &Path) -> BTreeMap<String, (String, String)> {
            let listed = json_of(&run(&args("status --json"), dir).unwrap());
            let messages = listed["messages"].as_array().unwrap().iter();
            let of = |message: &serde_json::Value, name: &str| {
                message[name].as_str().unwrap().to_owned()
            };
            let messages = messages.map(|message| {
                let place = message["place"]["text"].as_str().unwrap().to_owned();
                (of(message, "id"), (of(message, "revision"), place))
            });
            messages.collect()
        }
        let settle = |dir: &Path| {
            let unit = std::fs::read_to_string(dir.join("src/app.ts")).unwrap();
            let unit = unit.replace("name()\n", "intent('By {$name}', { name: name() })\n");
            for (path, text) in [
                ("index.html", String::new()),
                ("src/labels.ts", "import { intent } from 'intlify'\nexport const save = (): string => intent('Save all')\n".to_owned()),
                ("src/app.ts", format!("import {{ intent }} from 'intlify'\n{unit}")),
            ] {
                std::fs::write(dir.join(path), text).unwrap();
            }
            exits(dir, "registry update", 0);
        };
        let dir = unsettled();
        exits(dir.path(), "defer --all", 0);
        exits(dir.path(), "registry update", 0);
        let before = messages(dir.path());
        assert_eq!(before.len(), 1);
        settle(dir.path());
        let after = messages(dir.path());
        assert_eq!(after.len(), 3);
        for (id, message) in &before {
            assert_eq!(after.get(id), Some(message));
        }
        // So are those of a project that never put anything off.
        let other = unsettled();
        settle(other.path());
        let of = |messages: BTreeMap<String, (String, String)>| -> BTreeSet<(String, String)> {
            messages.into_values().collect()
        };
        assert_eq!(of(messages(other.path())), of(after));
    }

    #[test]
    fn a_command_that_stops_counts_what_is_put_off_besides() {
        let dir = unsettled();
        exits(dir.path(), "defer --path src/labels.ts", 0);
        let (_, told) = exits(dir.path(), "registry update", 1);
        assert!(
            told.contains(
                "\nAlready deferred, and not this one: 2 places in 1 file; `intlify status --deferred` lists them\n"
            ),
            "{told}"
        );
        let stopped = error_of(&run(&args("registry update --json"), dir.path()).unwrap());
        assert_eq!(
            stopped["data"]["deferred"],
            json!({ "count": 2, "files": 1, "unread": [], "gone": [] })
        );
        // What is put off is listed all the same.
        let (listed, told) = exits(dir.path(), "status --deferred", 0);
        assert!(listed.is_empty());
        assert!(
            told.starts_with("Deferred: 2 places in 1 file are not settled yet\n"),
            "{told}"
        );
        assert!(
            told.contains(
                "\n1 diagnostic that is not deferred stops a command; `intlify status` lists it\n"
            ),
            "{told}"
        );
    }

    #[test]
    fn another_page_is_put_off_and_listed_by_its_name() {
        let dir = unsettled();
        let (_, said) = exits(dir.path(), "defer --path about.html", 0);
        assert!(
            said.starts_with(
                "Deferred 1 place in 1 file, in .intlify/deferred/places.jsonl\n  page-text  1\n"
            ),
            "{said}"
        );
        let (_, told) = exits(dir.path(), "status --deferred --path about.html", 0);
        assert!(
            told.starts_with("The project's one deferred place is in about.html\n"),
            "{told}"
        );
        assert!(
            told.contains("\n    about.html:1:4  'About us'\n"),
            "{told}"
        );
        // It is no part of a project that has put nothing off there.
        let dir = unsettled();
        let (_, told) = exits(dir.path(), "status --deferred --path about.html", 2);
        assert!(
            told.starts_with("Error: Can't use --path about.html: "),
            "{told}"
        );
    }

    #[test]
    fn what_to_put_off_is_said_in_one_way() {
        let dir = unsettled();
        for (line, why) in [
            (
                "defer",
                "Can't defer without a choice: give --all, a --path, or a --kind. Which text to ship as it is written is for a person to decide.",
            ),
            (
                "defer --all --path src",
                "Can't use --all with --path: --all puts off every place.",
            ),
            (
                "defer --all --kind text-undecided",
                "Can't use --all with --kind: --all puts off every place.",
            ),
            (
                "defer --kind text-undecide",
                "Can't use --kind text-undecide: it is not the code of a diagnostic. Did you mean text-undecided?",
            ),
            (
                "defer --path src/label.ts",
                "Can't use --path src/label.ts: there is no such file or directory. Did you mean src/labels.ts?",
            ),
            (
                "status --deferred --check",
                "Can't use --check with --deferred: run each by itself.",
            ),
            (
                "status --deferred --kept",
                "Can't use --kept with --deferred: each is listed in place of the messages.",
            ),
            (
                "status --deferred --unasked",
                "Can't use --unasked with --deferred: each is listed in place of the messages.",
            ),
            (
                "status --deferred --next src/app.ts:1:1",
                "Can't use --next with --deferred without a --kind: only the places of one kind go on from a place.",
            ),
        ] {
            let (_, told) = exits(dir.path(), line, 2);
            let said = told.lines().next().unwrap_or_default();
            assert_eq!(said, format!("Error: {why}"), "{line}");
        }
        for (kind, why) in [
            (
                "top-level-statement",
                "it has to be fixed, and cannot be put off",
            ),
            (
                "message-repeated",
                "it stops nothing, so there is nothing to put off",
            ),
            (
                "text-undecided-rest",
                "each string it stands for is put off as text-undecided, or as markup-text-undecided where it is markup",
            ),
        ] {
            let (_, told) = exits(dir.path(), &format!("defer --kind {kind}"), 2);
            let said = format!("Error: Can't use --kind {kind}: {why}. These can be put off: ");
            assert!(told.starts_with(&said), "{told}");
        }
        assert!(!dir.path().join(RECORD).exists());
        // A kind of what is put off goes on from a place.
        exits(dir.path(), "defer --all", 0);
        let (_, told) = exits(
            dir.path(),
            "status --deferred --kind text-undecided --next src/labels.ts:2:1",
            0,
        );
        assert!(
            told.contains("'Open file'") && !told.contains("'Save all'"),
            "{told}"
        );
    }

    #[test]
    fn a_record_that_cannot_be_read_stops_each_command() {
        let dir = unsettled();
        exits(dir.path(), "defer --all", 0);
        std::fs::write(dir.path().join(RECORD), "[]\n").unwrap();
        for line in [
            "registry update",
            "status",
            "status --deferred",
            "sync",
            "defer --all",
        ] {
            let stopped = run(&args(&format!("{line} --json")), dir.path()).unwrap();
            assert_eq!(stopped.exit_code, 1, "{line}");
            let stopped = error_of(&stopped);
            assert_eq!(stopped["reason"], "deferred_unreadable", "{line}");
            // What to do is said, and then the command is run again.
            let again = format!("intlify {line}");
            let argv: Vec<&str> = again.split(' ').collect();
            assert_eq!(
                stopped["next"],
                json!([{ "command": again, "argv": argv, "when": "Once that is done" }])
            );
        }
        // Nothing is said to do about a file that is none, so no command follows.
        std::fs::remove_file(dir.path().join(RECORD)).unwrap();
        std::fs::create_dir(dir.path().join(RECORD)).unwrap();
        let (_, told) = exits(dir.path(), "registry update", 1);
        assert_eq!(
            told,
            "Error: Couldn't read which places are deferred: .intlify/deferred/places.jsonl is not a regular file.\n"
        );
    }

    /// A project whose one unit shows `count` values no one can translate.
    fn values_of(count: usize) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("src")).unwrap();
        let lines = (0..count).map(|n| format!("  heading.textContent = value{n}()\n"));
        let unit = format!(
            "export function render(): void {{\n  const heading = document.querySelector('h1')!\n{}}}\n",
            lines.collect::<String>()
        );
        std::fs::write(dir.path().join("src/app.ts"), unit).unwrap();
        let init = run(&args("init --project mail --no-agents"), dir.path()).unwrap();
        assert_eq!(init.exit_code, 1, "{}", init.stderr);
        assert!(size(&init) <= FAILED);
        dir
    }

    #[test]
    fn a_stopped_command_that_is_to_run_again_starts_its_list_at_the_first() {
        let dir = values_of(3);
        let line = "status --kind sink-value-dynamic --next src/app.ts:4:1";
        let stopped = run(&args(line), dir.path()).unwrap();
        assert!(
            stopped.stderr.contains(concat!(
                "\n    src/app.ts:4:25  value1()\n    src/app.ts:5:25  value2()\n",
                "  and 1 before src/app.ts:4:1\n",
            )),
            "{}",
            stopped.stderr
        );
        assert!(
            stopped.stderr.contains(
                "\nAfter fixing each issue, run:\n    intlify status --kind sink-value-dynamic\n"
            ),
            "{}",
            stopped.stderr
        );
    }

    #[test]
    fn what_stops_a_command_is_listed_to_the_end_by_the_commands_it_names() {
        let dir = values_of(1_500);
        let next = |output: &CommandOutput, when: &str| -> Option<String> {
            let (_, after) = output
                .stderr
                .split_once(&format!("{when}, run:\n    intlify "))?;
            Some(after.lines().next().unwrap().to_owned())
        };
        let places = |output: &CommandOutput| -> Vec<String> {
            let lines = output.stderr.lines();
            let places = lines.filter_map(|line| line.strip_prefix("    src/app.ts:"));
            places
                .map(|place| place.split(':').next().unwrap().to_owned())
                .collect()
        };
        let output = |line: &str| {
            let output = run(&args(line), dir.path()).unwrap();
            assert_eq!(output.exit_code, 1);
            assert!(size(&output) <= FAILED);
            output
        };
        for command in ["registry update", "status", "sync", "status --kept"] {
            let stopped = output(command);
            assert!(
                stopped
                    .stderr
                    .contains("  1500 places in src/app.ts; the first 5:\n"),
                "{}",
                stopped.stderr
            );
            let first = next(&stopped, "To list each sink-value-dynamic there").unwrap();
            assert_eq!(first, "status --path src/app.ts --kind sink-value-dynamic");
        }
        let mut listed = Vec::new();
        let mut line = "status --path src/app.ts --kind sink-value-dynamic".to_owned();
        loop {
            let page = output(&line);
            listed.extend(places(&page));
            match next(&page, "To go on from there") {
                Some(on) => line = on,
                None => break,
            }
        }
        let each: Vec<String> = (3..1_503).map(|line| line.to_string()).collect();
        assert_eq!(listed, each);
    }

    /// What an update writes that stopped at `count` declarations, each with
    /// eight IDs it may have had, in files whose paths take `length` bytes.
    fn unresolved(count: usize, length: usize) -> CommandOutput {
        // As much of a text as a place quotes.
        let text = crate::place::excerpt(&"\u{8a33}".repeat(200));
        let path = |n: usize| format!("src/{n:0width$}.ts", width = length - "src/.ts".len());
        let candidate = |n: usize, at: usize| identity::Candidate {
            id: format!("{:032x}", n * 8 + at),
            text: text.clone(),
            same: false,
            removed: Some(crate::test_support::former(&format!("{}:{at}:20", path(n)))),
        };
        let declaration = |n: usize| {
            let at = Place {
                path: path(n),
                line: 3,
                column: 20,
                text: text.clone(),
            };
            let candidates = (0..8).map(|at| candidate(n, at));
            identity::Unestablished::Declaration(at, "why".to_owned(), candidates.collect())
        };
        let items = (0..count).map(declaration).collect();
        let failure = IdentityFailure::Unresolved(items, Vec::new());
        in_context(|context| {
            failed_text(&report::identity_failure(&failure, context, &[]), context)
        })
    }

    #[test]
    fn a_stopped_update_fits_however_long_its_paths_and_its_texts_are() {
        for (length, shown, named) in [
            (16, 5, 3),
            (160, 5, 3),
            (200, 4, 3),
            (400, 2, 3),
            (700, 1, 3),
            (1_200, 0, 0),
        ] {
            let stopped = unresolved(6, length);
            let said = &stopped.stderr;
            assert!(size(&stopped) <= FAILED, "{length}: {}", size(&stopped));
            assert!(said.starts_with(
                "Error: Couldn't update the identity registry. 6 declarations need an ID chosen.\n"
            ));
            assert_eq!(said.matches("\n  src/").count(), shown, "{length}");
            assert_eq!(
                said.matches("\n    the update removed ").count(),
                shown * named,
                "{length}"
            );
            let all = if shown == 0 {
                "\n  To see them all".to_owned()
            } else {
                format!("\n  and {} more; to see them all", 6 - shown)
            };
            assert!(
                said.contains(&format!(
                    "{all}, run:\n    intlify registry update --json\n"
                )),
                "{length}: {said}"
            );
            // The command to run names each of the six.
            assert_eq!(said.matches(" --continue src/").count(), 6, "{length}");
        }
    }

    /// What `intlify status --profile web`, asked for `scope`, writes of what
    /// stops it at the first line of each file at `paths`.
    fn stopped_at(paths: &[&str], scope: &Scope) -> CommandOutput {
        let stopping = paths
            .iter()
            .map(|path| crate::test_support::blocking("sink-value-dynamic", path, 1));
        let failure = IdentityFailure::Blocked(stopping.collect(), Vec::new(), Box::default());
        in_context(|context| {
            let context = Context {
                words: "status",
                options: &["--profile", "web"].map(str::to_owned),
                scope,
                ..*context
            };
            failed_text(&report::identity_failure(&failure, &context, &[]), &context)
        })
    }

    #[test]
    fn a_stopped_command_names_what_lists_more_with_the_options_it_was_given() {
        let stopped = stopped_at(&["src/app.ts"; 900], &WHOLE);
        assert!(size(&stopped) <= FAILED);
        assert!(
            stopped.stderr.contains(
                "\nTo list each sink-value-dynamic there, run:\n    intlify status --path src/app.ts --kind sink-value-dynamic --profile web\n"
            ),
            "{}",
            stopped.stderr
        );
    }

    #[test]
    fn what_stops_a_command_is_listed_to_the_end_where_the_command_after_it_takes_all_the_room() {
        // The command names each of the paths again.
        let dir = format!("src/{}/", "a".repeat(200));
        let paths: Vec<String> = (10..90).map(|n| format!("{dir}{n}.ts")).collect();
        let paths: Vec<&str> = paths.iter().map(String::as_str).collect();
        let part = Scope::of(&paths, Some("sink-value-dynamic"));
        // The files a page has a place in, and whether another comes after it.
        let page = |scope: &Scope| {
            let stopped = stopped_at(&paths, scope).stderr;
            let place = format!("\n    {dir}");
            let places = stopped.split(&place).skip(1);
            let files: Vec<String> = places.map(|rest| rest[..2].to_owned()).collect();
            (files, stopped.contains("To go on from there, run:"))
        };
        let from = |file: &str| part.from(&format!("{dir}{file}.ts:1:1"));
        assert_eq!(page(&part), (vec!["10".to_owned()], true));
        assert_eq!(page(&from("11")), (vec!["11".to_owned()], true));
        assert_eq!(page(&from("89")), (vec!["89".to_owned()], false));
    }

    #[test]
    fn init_that_warns_of_more_than_fits_says_first_how_to_list_the_rest() {
        let texts: Vec<String> = (0..900).map(|n| format!("  'Text {n}',\n")).collect();
        let source = format!("export const TEXTS = [\n{}]\n", texts.concat());
        let (_dir, init) = initialized_with(&source, "--no-agents");
        assert_eq!(init.exit_code, 0, "{}", init.stderr);
        assert!(size(&init) <= MOST);
        assert!(
            init.stderr.contains(concat!(
                "  900 places in src/app.ts; the first 5:\n",
                "    src/app.ts:2:3  'Text 0'\n",
                "    src/app.ts:3:3  'Text 1'\n",
                "    src/app.ts:4:3  'Text 2'\n",
                "    src/app.ts:5:3  'Text 3'\n",
                "    src/app.ts:6:3  'Text 4'\n",
                "\n",
                "Next steps:\n",
                "  To list each text-undecided there:\n",
                "    intlify status --path src/app.ts --kind text-undecided\n",
                "  Settle each warning as its fix says; this file helps decide about each string:\n",
            )),
            "{}",
            init.stderr
        );
    }

    #[test]
    fn init_that_stops_at_more_than_fits_says_once_how_to_list_the_rest() {
        let values = (0..900).map(|n| format!("  heading.textContent = value{n}()\n"));
        let source = format!(
            "export function render(): void {{\n  const heading = document.querySelector('h1')!\n{}}}\n",
            values.collect::<String>()
        );
        let (_dir, init) = initialized_with(&source, "--no-agents");
        assert_eq!(init.exit_code, 1, "{}", init.stderr);
        assert!(size(&init) <= FAILED);
        // Nothing warns, so what comes first of what is left to do is not to
        // settle a warning.
        assert!(
            init.stderr.contains(concat!(
                "\nTo list each sink-value-dynamic there, run:\n",
                "    intlify status --path src/app.ts --kind sink-value-dynamic\n",
                "After fixing each issue, run:\n",
                "    intlify registry update\n",
                "\n",
                "Next steps:\n",
                "  Add the plugin in ",
            )),
            "{}",
            init.stderr
        );
    }

    #[test]
    fn an_update_that_warns_of_more_than_fits_ends_with_how_to_list_the_rest() {
        let texts: Vec<String> = (0..900).map(|n| format!("  'Text {n}',\n")).collect();
        let source = format!("export const TEXTS = [\n{}]\n", texts.concat());
        let (dir, _) = initialized_with(&source, "--no-agents");
        let update = run(&args("registry update"), dir.path()).unwrap();
        assert_eq!(update.exit_code, 0, "{}", update.stderr);
        assert!(size(&update) <= MOST);
        assert!(
            update.stderr.starts_with(
                "The identity registry is up to date\n\nWarning: The project has 900 warnings that stop a production build\n"
            ),
            "{}",
            update.stderr
        );
        assert!(
            update.stderr.ends_with(
                "\n\nTo list each text-undecided there, run:\n    intlify status --path src/app.ts --kind text-undecided\n"
            ),
            "{}",
            update.stderr
        );
    }

    #[test]
    fn what_is_left_out_is_counted_by_file_with_the_command_that_lists_more() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("app/src");
        std::fs::create_dir_all(&src).unwrap();
        for (name, count) in [("a", 300), ("b", 400)] {
            let texts: Vec<String> = (0..count).map(|n| format!("  'Text {n}',\n")).collect();
            let unit = format!("export const TEXTS = [\n{}]\n", texts.concat());
            std::fs::write(src.join(format!("{name}.ts")), unit).unwrap();
        }
        let output = |line: &str| {
            let output = run(&args(line), dir.path()).unwrap();
            assert_eq!(output.exit_code, 0, "{}", output.stderr);
            output.stderr
        };
        let listed = concat!(
            "    src/a.ts:6:3  'Text 4'\n",
            "\n",
            "Files to settle first, by their warnings:\n",
            "  src/b.ts  400 warnings\n",
            "  src/a.ts  300 warnings\n",
            "\n",
        );
        let init = output("init --project mail --no-agents --cwd app");
        assert!(
            init.contains(&format!(
                "{listed}Next steps:\n  To list what is left in the first file to settle:\n    intlify status --path src/b.ts --cwd app\n"
            )),
            "{init}"
        );
        // That of settling only a part is said once, last here, and before the command
        // that goes on in a report without steps.
        let shows = "\"Putting off what is not settled\" in";
        assert!(
            init.ends_with(&format!(
                "\n  Whether to settle only a part of the text now is for a person to decide; {shows} this file shows how:\n    node_modules/intlify/README.md\n"
            )),
            "{init}"
        );
        assert_eq!(init.matches(shows).count(), 1, "{init}");
        let update = output("registry update --cwd app");
        assert!(
            update.contains(&format!(
                "{listed}Whether to settle only a part of this now is for a person to decide: {shows} node_modules/intlify/README.md shows how\n\nTo list what is left in the first file to settle, run:\n    intlify status --path src/b.ts --cwd app\n"
            )),
            "{update}"
        );
        assert_eq!(update.matches(shows).count(), 1, "{update}");
        // One who is shown all there is in a part has no such choice to make.
        let part = output("status --cwd app --path src/b.ts");
        assert!(!part.contains(shows), "{part}");
    }

    #[test]
    fn a_stopped_confirmation_names_all_with_its_choices_or_says_so_in_words() {
        let dir = project_of(240);
        let init = run(&args("init --project mail --no-agents"), dir.path()).unwrap();
        assert_eq!(init.exit_code, 0, "{}", init.stderr);
        // Each message moves to another file, so each needs a choice.
        let unit = dir.path().join("src/app.ts");
        std::fs::rename(&unit, dir.path().join("src/view.ts")).unwrap();
        std::fs::write(&unit, "export const none = 1\n").unwrap();
        let confirm = |count: usize| {
            let choices = (0..count).map(|n| {
                // The columns of a number of one, two, and three digits.
                let column = 19 + n.to_string().len();
                format!(" --allocate src/view.ts:{}:{column}", 3 + n * 2)
            });
            let line = format!("registry confirm{}", choices.collect::<String>());
            let output = run(&args(&line), dir.path()).unwrap();
            assert_eq!(output.exit_code, 2, "{}", output.stderr);
            (output, line)
        };
        let (few, line) = confirm(2);
        assert!(
            few.stderr.contains(&format!(
                " more; to see them all, run:\n    intlify {line} --json\n"
            )),
            "{}",
            few.stderr
        );
        let (many, line) = confirm(200);
        assert!(!many.stderr.contains(&format!("{line} --json")));
        assert!(
            many.stderr
                .contains(" more; to see them all, run the same command with --json\n"),
            "{}",
            many.stderr
        );
    }
}
