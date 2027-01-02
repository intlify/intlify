// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! The experimental commands' JSON documents.
//!
//! With `--json`, a command that succeeds writes one document on standard
//! output, keyed by what it is about, with its `outcome` when it changes
//! something, the `warnings` it gave, and the `next` commands to run. A
//! command that fails writes nothing on standard output and one error
//! document, on one line, on standard error: its `status` and `reason`, its
//! headline as `message`, the `next` commands that recover, the `data` it
//! found, the `issues` that stopped it, and `retryable`, whether it may
//! succeed when it is run again as it is, which only one that another
//! command came in between may. A path is relative to the directory of the
//! configuration file.

use std::io;
use std::path::Path;

use intlify_authoring_identity::{IdentityAdmissionFailure, IdentityLimitKind};
use intlify_local_host::host::{HostFailure, StateFailure};
use intlify_store::StoreFailure;
use intlify_sync::place_key;
use serde_json::{json, Map, Value};

use crate::analysis::AnalysisFailure;
use crate::args::Misuse;
use crate::build::{BuildFailure, Uncovered};
use crate::config::ConfigFailure;
use crate::deferral;
use crate::deferred::RECORD;
use crate::describe;
use crate::findings::Findings;
use crate::fit::{Form, REPEATED};
use crate::identity::{
    intlify_line, option_words, put_back, settlement, shell_line, shell_line_but, stops_a_check,
    too_many_choices, uncomment_first, About, Choice, ChoiceFailure, IdentityFailure, Settle,
    Undeclared, Unestablished, Warning, BEFORE_IT_BROKE, CANDIDATES_IN_BRIEF, CANDIDATES_SHOWN,
    IMPORTED_SINCE, MADE_SINCE, NAMED_PLACES, NO_COPY, OF_SEVERAL,
};
use crate::kinds::{kinds, Kind};
use crate::limits::Bytes;
use crate::place::{is_same, Place};
use crate::project::STATE_DIR;
use crate::reason::{self, Reason};
use crate::release::{Problem, Unverifiable, Verification, MANIFEST_FILE, MAX_MANIFEST_BYTES};
use crate::scaffold::{ScaffoldFailure, SectionChange, AGENTS_FILE};
use crate::scope::Scope;
use crate::sync::SyncError;
use crate::sync::STORE_DIR;
use crate::text::{self, count, echoed, sentence};
use crate::translations::{tried_clause, TranslationProblem};

/// Where a command ran, for the documents it writes: the words that name
/// it, the directory its paths are relative to, and the options each
/// command it suggests is given.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Context<'a> {
    /// The words after `intlify`, as `registry update`.
    pub(crate) words: &'a str,
    /// The directory of the configuration file.
    pub(crate) root: &'a Path,
    /// The configuration file.
    pub(crate) config: &'a Path,
    /// `--cwd`, `--config` and `--profile` as they were given.
    pub(crate) options: &'a [String],
    /// `--cwd` and `--config` as they were given, without `--profile`.
    pub(crate) located: &'a [String],
    /// The options only the command takes, as they were given, such as the
    /// choices of `registry confirm`, which running it again repeats.
    pub(crate) own: &'a [String],
    /// The part of the project the command was asked for.
    pub(crate) scope: &'a Scope,
}

impl Context<'_> {
    /// `path` relative to the directory of the configuration file, with `/`
    /// between its parts.
    pub(crate) fn path(&self, path: &Path) -> String {
        slashed(path.strip_prefix(self.root).unwrap_or(path))
    }

    /// The command again, with its own options and then `options`, run
    /// `when`.
    fn again(&self, options: &[String], when: &str) -> Next {
        self.repeated(options, when, "run the same command again")
    }

    /// The command again with `--json`, which shows every item of what its
    /// text cuts short.
    pub(crate) fn as_json(&self) -> Next {
        let options = [self.options, &["--json".to_owned()]].concat();
        self.repeated(
            &options,
            "to see them all",
            "run the same command with --json",
        )
    }

    /// The command with its own options and then `options`, run `when`. Its own
    /// may be so many that a report names it in `words`; one without any may
    /// not be what the reader ran, as the update that `intlify init` ends with.
    fn repeated(&self, options: &[String], when: &str, words: &str) -> Next {
        let next = Next::of(self.words, &[self.own, options].concat(), when);
        if self.own.is_empty() {
            next
        } else {
            next.or_say(words)
        }
    }
}

/// `path` with `/` between its parts. Only Windows separates them with
/// `\`; elsewhere a `\` belongs to the name.
pub(crate) fn slashed(path: &Path) -> String {
    let shown = path.display().to_string();
    if cfg!(windows) {
        shown.replace('\\', "/")
    } else {
        shown
    }
}

/// `intlify init` as it was run, for running it again.
#[derive(Debug)]
pub(crate) struct InitAgain {
    /// Its words, without the project's ID.
    pub(crate) words: Vec<String>,
    /// The option that names the project's ID, when it was given.
    pub(crate) project: Vec<String>,
}

/// A command to run next: its words, and when to run it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Next {
    /// The words, `intlify` first.
    pub(crate) argv: Vec<String>,
    /// The index in `argv` of each word to be replaced, such as `<PLACE>`.
    pub(crate) placeholders: Vec<usize>,
    /// When to run it, or what it does.
    pub(crate) when: String,
    /// What names it to a reader who has it at hand, or can make it of what
    /// is, where it is too long for the room there is.
    instead: Option<String>,
}

impl Next {
    /// `intlify` and `words`, then `options`, run `when`.
    pub(crate) fn of(words: &str, options: &[String], when: &str) -> Self {
        let mut argv = vec!["intlify".to_owned()];
        argv.extend(words.split(' ').map(str::to_owned));
        argv.extend(options.iter().cloned());
        Self::words(argv, when)
    }

    /// The command `argv`, run `when`.
    pub(crate) fn words(argv: Vec<String>, when: &str) -> Self {
        Self {
            argv,
            placeholders: Vec::new(),
            when: when.to_owned(),
            instead: None,
        }
    }

    /// The command, which `words` name as well, such as `run the same command
    /// again`.
    pub(crate) fn or_say(mut self, words: &str) -> Self {
        self.instead = Some(words.to_owned());
        self
    }

    /// The command, to be run once `settled` is true.
    pub(crate) fn once(self, settled: &str) -> Self {
        let mut when = self.when.chars();
        let first = when.next().into_iter().flat_map(char::to_lowercase);
        let when = first.chain(when).collect::<String>();
        Self {
            when: format!("Once {settled}, {when}"),
            ..self
        }
    }

    /// The words that name it in a report in `form`; `None` where that has room
    /// for the command, or nothing but the command names it.
    pub(crate) fn in_words(&self, form: Form) -> Option<&str> {
        let words = self.instead.as_deref()?;
        (!form.is_whole() && self.line().len() > REPEATED).then_some(words)
    }

    /// The command with `word` after its words.
    pub(crate) fn word(mut self, word: &str) -> Self {
        self.argv.push(word.to_owned());
        self
    }

    /// The command with `word`, a word to be replaced such as `<PLACE>`,
    /// after its words.
    pub(crate) fn placeholder(mut self, word: &str) -> Self {
        self.placeholders.push(self.argv.len());
        self.argv.push(word.to_owned());
        self
    }

    /// The command with `options` after its words.
    pub(crate) fn options(mut self, options: &[String]) -> Self {
        self.argv.extend(options.iter().cloned());
        self
    }

    /// The command as one line for a shell: each word quoted when the
    /// shell would split it, and each placeholder as it is, to be replaced.
    /// A word given as a value is quoted even when it reads as one.
    pub(crate) fn line(&self) -> String {
        shell_line_but(&self.argv, &self.placeholders)
    }

    /// The command as an entry of `next`: as one line for a shell, as its
    /// words, and when to run it.
    pub(crate) fn json(&self) -> Value {
        json!({ "command": self.line(), "argv": self.argv, "when": self.when })
    }
}

/// The entries of `next`.
pub(crate) fn next_json(next: &[Next]) -> Vec<Value> {
    next.iter().map(Next::json).collect()
}

/// Why a command stopped, as its error document says it.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Failure {
    /// The reason, which says the status and the exit code.
    pub(crate) reason: &'static Reason,
    /// The headline, but for what it says of `commented`.
    pub(crate) message: String,
    /// The messages that are commented out, which the headline ends with.
    pub(crate) commented: Vec<(Place, String)>,
    /// The commands that recover.
    pub(crate) next: Vec<Next>,
    /// What the command found.
    pub(crate) data: Map<String, Value>,
    /// Each problem that stopped it.
    pub(crate) issues: Vec<Value>,
    /// The warnings it gave before it stopped.
    pub(crate) warnings: Vec<Value>,
    /// What the error says under its headline, for a reader: one item for
    /// each problem, which may take several lines.
    pub(crate) details: Vec<String>,
    /// What it says in their place where there is no room for them all; empty
    /// where that is the first of them.
    pub(crate) brief: Vec<String>,
    /// The diagnostics that stopped it and the warnings, for a reader.
    pub(crate) found: Findings,
    /// A sentence the error ends with, for a reader.
    pub(crate) note: Option<String>,
    /// How much its author put off besides what stopped it, as a line for a
    /// reader; empty where nothing is.
    pub(crate) aside: String,
}

impl Failure {
    /// A failure of `reason`, headed by `message`.
    pub(crate) fn new(reason: &'static Reason, message: &str) -> Self {
        Self {
            reason,
            message: message.to_owned(),
            commented: Vec::new(),
            next: Vec::new(),
            data: Map::new(),
            issues: Vec::new(),
            warnings: Vec::new(),
            details: Vec::new(),
            brief: Vec::new(),
            found: Findings::default(),
            note: None,
            aside: String::new(),
        }
    }

    /// The failure that ends with `note`.
    fn noting(mut self, note: &str) -> Self {
        self.note = Some(note.to_owned());
        self
    }

    /// The failure with `key` in its data.
    pub(crate) fn with(mut self, key: &str, value: impl Into<Value>) -> Self {
        self.data.insert(key.to_owned(), value.into());
        self
    }

    /// The failure with `next` among the commands that recover.
    fn then(mut self, next: Next) -> Self {
        self.next.push(next);
        self
    }

    /// The headline, with at most `most` of the places of the messages that are
    /// commented out.
    pub(crate) fn headline(&self, most: usize) -> String {
        let first = uncomment_first(&self.commented, most);
        let first = first.map_or_else(String::new, |first| format!(" {first}"));
        format!("{}{first}", self.message)
    }

    /// The exit code the failure ends the command with.
    pub(crate) fn exit_code(&self) -> i32 {
        self.reason.class.exit_code()
    }

    /// The error document.
    pub(crate) fn document(&self) -> Value {
        let mut document = json!({
            "status": self.reason.class.status(),
            "reason": self.reason.name,
            "message": self.headline(NAMED_PLACES),
            "next": next_json(&self.next),
            "data": self.data,
            "issues": self.issues,
            "retryable": self.reason.class.is_retryable(),
        });
        if !self.warnings.is_empty() {
            document["warnings"] = json!(self.warnings);
        }
        document
    }

    /// The error document on one line, with its line break.
    pub(crate) fn line(&self) -> String {
        format!("{}\n", self.document())
    }
}

/// A place: the file below the project root, the line and the column from
/// 1, and the shortened source text there.
pub(crate) fn place(place: &Place) -> Value {
    json!({
        "path": place.path,
        "line": place.line,
        "column": place.column,
        "text": place.text,
    })
}

/// A place written as `path:line:column`, with the source text there, in
/// the shape [`place`] gives; an empty one is no place.
pub(crate) fn place_of(location: &str, text: &str) -> Value {
    if location.is_empty() {
        return Value::Null;
    }
    let mut parts = location.rsplitn(3, ':');
    let (column, line, path) = (parts.next(), parts.next(), parts.next());
    let number = |part: Option<&str>| part.and_then(|part| part.parse::<usize>().ok());
    json!({
        "path": path,
        "line": number(line),
        "column": number(column),
        "text": text,
    })
}

/// One kind of what a command found at `places`: what it is called, what it
/// means, and how to fix it, each once however many places there are, and
/// before them.
fn kind(reason: &str, message: &str, fix: Option<&str>, places: &[Value]) -> Value {
    json!({
        "reason": reason,
        "message": message,
        "fix": fix,
        "count": places.len(),
        "places": places,
    })
}

/// `kind`, one of warnings, that says before its places whether it
/// `stops_a_build`.
fn warning_kind(kind: Value, stops_a_build: bool) -> Value {
    let Value::Object(members) = kind else {
        return kind;
    };
    let mut out = Map::new();
    for (name, value) in members {
        if name == "count" {
            out.insert("stopsBuild".to_owned(), json!(stops_a_build));
        }
        out.insert(name, value);
    }
    Value::Object(out)
}

/// Each of `kinds`, with its places and what it is about at each; one that is
/// a sentence rather than a code is given `unexplained` as its reason.
fn by_kind(kinds: &[Kind], unexplained: &str) -> Vec<Value> {
    kinds
        .iter()
        .map(|found| {
            let places: Vec<Value> = found
                .places
                .iter()
                .map(|told| {
                    let mut at = place(&told.place);
                    at["about"] = json!(told.about.as_ref().map(About::whole));
                    at
                })
                .collect();
            match &found.means {
                Some(means) => kind(&found.reason, &means.meaning, Some(&means.fix), &places),
                None => kind(unexplained, &found.reason, None, &places),
            }
        })
        .collect()
}

/// Each kind of `warnings`, which the analysis or the build gave.
pub(crate) fn warnings(warnings: &[Warning]) -> Vec<Value> {
    warned(&kinds(warnings))
}

/// Each kind of what is told of at `places`, which stop nothing as they are
/// put off.
pub(crate) fn places_by_kind(places: &[Warning]) -> Vec<Value> {
    by_kind(&kinds(places), reason::BUILD_WARNING)
}

/// Each of `kinds`, which are of warnings, and whether it stops a production
/// build.
pub(crate) fn warned(kinds: &[Kind]) -> Vec<Value> {
    let found = by_kind(kinds, reason::BUILD_WARNING);
    let stops = kinds.iter().map(|kind| stops_a_check(&kind.reason));
    let found = found.into_iter().zip(stops);
    found
        .map(|(kind, stops)| warning_kind(kind, stops))
        .collect()
}

/// What a document says of the part of the project it is about, before what
/// it holds of that: the part, and how many the whole project has, `totals`.
pub(crate) fn part(scope: &Scope, totals: Value) -> Vec<(String, Value)> {
    if scope.is_whole() {
        return Vec::new();
    }
    vec![
        ("filter".to_owned(), scope.json()),
        ("totals".to_owned(), totals),
    ]
}

/// Why `intlify status --check` failed, `headline`: each translation that
/// is missing, stale, or invalid as an issue, the warnings, `summary`, and
/// the sync to run, given `options`.
pub(crate) fn check_failure(
    messages: &[crate::sync::Listed],
    warnings: &[Warning],
    summary: Value,
    headline: &str,
    options: &[String],
) -> Failure {
    use crate::sync::LocaleState;
    let mut failure = Failure::new(&reason::CHECK_FAILED, headline).with("summary", summary);
    let mut translatable = false;
    for listed in messages {
        let message = &listed.message;
        for (locale, state) in &listed.locales {
            let LocaleState::Lacking { problem, tried } = state else {
                continue;
            };
            let mut issue = json!({
                "field": format!("{}/{}", message.intent_id, locale),
                "reason": translation_reason(problem),
                "message": format!(
                    "{}{}",
                    translation_message(&message.text, locale, problem),
                    tried_clause(tried)
                ),
                "intentId": message.intent_id,
                "revision": message.revision,
                "locale": locale,
                "place": place_of(&message.place, &message.text),
            });
            if state.wants_another_locale() {
                issue["fix"] = json!(refused_locales_fix(&[locale.as_str()]));
            }
            translatable |= state.wants_translation();
            failure.issues.push(issue);
        }
    }
    // Only a translation can mend what sync lists; a locale `Intl` does
    // not accept needs another locale.
    if translatable {
        failure = failure.then(Next::of(
            "sync",
            options,
            "To translate each message that lacks a current translation",
        ));
    }
    let refused = refused_locales(messages);
    if !refused.is_empty() {
        failure = failure.noting(&refused_locales_fix(&refused));
    }
    failure.warnings = self::warnings(warnings);
    failure
}

/// The reason a report gives `problem`.
pub(crate) fn translation_reason(problem: &TranslationProblem) -> &'static str {
    match problem {
        TranslationProblem::Missing => reason::TRANSLATION_MISSING,
        TranslationProblem::Stale => reason::TRANSLATION_STALE,
        TranslationProblem::Invalid(_) | TranslationProblem::LocaleRefused => {
            reason::TRANSLATION_INVALID
        }
    }
}

/// What is wrong with the translation of the message `text` into `locale`,
/// as a sentence without its period.
pub(crate) fn translation_message(
    text: &str,
    locale: &str,
    problem: &TranslationProblem,
) -> String {
    match problem {
        TranslationProblem::Missing => format!("{text} has no translation in {locale}"),
        TranslationProblem::Stale => {
            format!("{text} has only a translation of an earlier revision in {locale}")
        }
        TranslationProblem::Invalid(why) => {
            format!("{text} has a translation a build refuses in {locale}, as {why}")
        }
        TranslationProblem::LocaleRefused => {
            format!("{text} has a translation in {locale}, which `Intl` does not accept")
        }
    }
}

/// Each requested locale, in the order `messages` first give it, that a
/// translation formats for while `Intl` does not accept it.
pub(crate) fn refused_locales(messages: &[crate::sync::Listed]) -> Vec<&str> {
    let mut refused: Vec<&str> = Vec::new();
    for (locale, state) in messages.iter().flat_map(|listed| listed.locales.iter()) {
        if state.wants_another_locale() && !refused.contains(&locale.as_str()) {
            refused.push(locale);
        }
    }
    refused
}

/// What mends a translation into each of `locales`, which `Intl` does not
/// accept, as a sentence.
pub(crate) fn refused_locales_fix(locales: &[&str]) -> String {
    let named = locales
        .iter()
        .map(|locale| format!("`{locale}`"))
        .collect::<Vec<_>>()
        .join(", ");
    let them = if locales.len() == 1 { "it" } else { "them" };
    format!(
        "`Intl` does not accept {named}, so a translation into {them} cannot format a number or choose a plural form; request a locale it accepts instead, such as `en-x-demo` rather than `x-demo`."
    )
}

/// The manifest of the output in `directory`, as the command line named
/// the directory.
fn manifest_path(directory: &str) -> String {
    format!("{}/{MANIFEST_FILE}", directory.trim_end_matches('/'))
}

/// Why `intlify release verify` cannot check the output in `directory`, as
/// the command line named it. A command it suggests is given `options`.
pub(crate) fn release_unverifiable(
    directory: &str,
    unverifiable: &Unverifiable,
    options: &[String],
) -> Failure {
    let shown = echoed(directory);
    let manifest = manifest_path(&shown);
    let unusable = |why: &str| {
        Failure::new(
            &reason::RELEASE_INVALID,
            &format!("Can't use the Release manifest {manifest}. {why}"),
        )
    };
    match unverifiable {
        Unverifiable::Missing => Failure::new(
            &reason::RELEASE_MISSING,
            &format!("Couldn't find the Release manifest {manifest}."),
        )
        .then(
            Next::of(
                "release verify",
                &[],
                "To check the output in another directory",
            )
            .placeholder("<DIR>")
            .options(options),
        )
        .noting(
            "A production build writes intlify-release.json at the top of its output, \
             so build first.",
        ),
        Unverifiable::Unreadable(kind) => Failure::new(
            &reason::IO_FAILED,
            &format!(
                "Couldn't read the Release manifest {manifest}: {}.",
                refusal(*kind)
            ),
        ),
        Unverifiable::NotAFile => unusable("It is not a regular file."),
        Unverifiable::Outside => unusable(&format!("It leads outside {shown} through a link.")),
        Unverifiable::TooLarge => {
            unusable(&format!("It is larger than {}.", Bytes(MAX_MANIFEST_BYTES)))
        }
        Unverifiable::Invalid(why) => unusable(&format!("{}.", sentence(why))),
    }
    .with("directory", directory)
}

/// What `intlify release verify` found wrong with the output in
/// `directory`, as the command line named it: each problem as an issue,
/// and as a line for a reader.
pub(crate) fn release_mismatch(directory: &str, verification: &Verification) -> Failure {
    let problems = &verification.problems;
    let shown = echoed(directory);
    let mut failure = Failure::new(
        &reason::RELEASE_MISMATCH,
        &format!(
            "The output in {shown} doesn't match its Release manifest. It has {}.",
            count(problems.len(), "problem", "problems")
        ),
    )
    .with("directory", directory)
    .with("identity", verification.manifest.identity.as_str())
    .noting("Build again, and keep every file the build writes together.");
    for problem in problems {
        // A name the manifest gives is shown with its control characters
        // escaped, so that it cannot change how the report looks.
        let (field, code, message) = match problem {
            Problem::Identity { .. } => (
                "identity",
                reason::IDENTITY_CHANGED,
                format!(
                    "{MANIFEST_FILE} was changed after the build: its identity is not the \
                     digest of its content"
                ),
            ),
            Problem::Outside(file) => (
                file.as_str(),
                reason::FILE_OUTSIDE,
                format!("{} is outside {shown}", printable(file)),
            ),
            Problem::Missing(file) => (
                file.as_str(),
                reason::FILE_MISSING,
                format!("{} is missing", printable(file)),
            ),
            Problem::NotAFile(file) => (
                file.as_str(),
                reason::FILE_UNREADABLE,
                format!(
                    "{} can't be read: it is not a regular file",
                    printable(file)
                ),
            ),
            Problem::Unreadable(file, kind) => (
                file.as_str(),
                reason::FILE_UNREADABLE,
                format!("{} can't be read: {}", printable(file), refusal(*kind)),
            ),
            Problem::Changed(file) => (
                file.as_str(),
                reason::FILE_CHANGED,
                format!("{} differs from its digest", printable(file)),
            ),
        };
        let mut issue = json!({ "field": field, "reason": code, "message": message });
        if let Problem::Identity { written, computed } = problem {
            issue["written"] = json!(written);
            issue["computed"] = json!(computed);
        }
        failure.issues.push(issue);
        // Each starts with a file's name, which keeps its case.
        failure.details.push(message);
    }
    failure
}

/// `text` with each character that changes how a terminal shows what
/// follows it, a control character or a bidirectional format character,
/// written as its escape, such as `\u{1b}`.
fn printable(text: &str) -> String {
    text.chars()
        .map(|ch| {
            // The marks, embeddings, overrides, and isolates of bidirectional
            // text.
            let format = matches!(
                ch,
                '\u{61c}'
                    | '\u{200e}'
                    | '\u{200f}'
                    | '\u{202a}'..='\u{202e}'
                    | '\u{2066}'..='\u{2069}'
            );
            if ch.is_control() || format {
                ch.escape_unicode().to_string()
            } else {
                ch.to_string()
            }
        })
        .collect()
}

/// What the file system refusing an operation means, in words.
fn refusal(kind: io::ErrorKind) -> &'static str {
    match kind {
        io::ErrorKind::NotFound => "it is not there",
        io::ErrorKind::PermissionDenied => "permission was denied",
        _ => "the file system refused it",
    }
}

/// `text` without the period that ends it, to go inside a sentence.
fn clause(text: &str) -> &str {
    text.strip_suffix('.').unwrap_or(text)
}

/// A usage error: its reason and sentence, the option it is about and the
/// name it suggests, and the help to read.
pub(crate) fn usage_failure(misuse: &Misuse) -> Failure {
    let mut argv = vec!["intlify".to_owned()];
    argv.extend(misuse.command.path.iter().map(|word| (*word).to_owned()));
    argv.push("--help".to_owned());
    let mut failure = Failure::new(misuse.reason, &misuse.message)
        .then(Next::words(argv, "To see what the command takes"));
    if let Some(option) = &misuse.option {
        failure = failure.with("option", option.as_str());
    }
    if let Some(suggestion) = &misuse.suggestion {
        failure = failure.with("suggestion", suggestion.as_str());
    }
    failure
}

/// Why the configuration cannot be used. When a profile has to be named,
/// a command for each declared profile reads it.
pub(crate) fn config_failure(failure: &ConfigFailure, context: &Context<'_>) -> Failure {
    let file = context.path(context.config);
    let per_profile = |mut failure: Failure, ids: &[String]| {
        for id in ids {
            let named = option_words("--profile", id);
            failure = failure.then(context.repeated(
                &[context.located, &named].concat(),
                &format!("To use the profile {id}"),
                &format!("run the same command with {}", shell_line(&named)),
            ));
        }
        failure.with("profiles", ids)
    };
    let unusable = |path: &Path, why: &str| {
        Failure::new(
            &reason::INVALID_CONFIG,
            &format!(
                "Can't use the configuration file {}. {why}",
                context.path(path)
            ),
        )
        .with("path", context.path(path))
    };
    match failure {
        ConfigFailure::Read(path, io::ErrorKind::NotFound) => Failure::new(
            &reason::CONFIG_MISSING,
            &format!(
                "Couldn't find the configuration file {}. Run the command in the directory that holds it, or name it with --cwd or --config.",
                echoed(&context.path(path))
            ),
        )
        .with("path", context.path(path))
        .then(
            Next::of(
                "init",
                context.located,
                "For a project without one, to create it and the identity registry",
            )
            .word("--target-locale")
            .placeholder("<LOCALE>"),
        ),
        ConfigFailure::Read(path, kind) => Failure::new(
            &reason::IO_FAILED,
            &format!(
                "Couldn't read the configuration file {}: {}.",
                echoed(&context.path(path)),
                refusal(*kind)
            ),
        )
        .with("path", context.path(path)),
        ConfigFailure::NotAFile(path) => unusable(path, "It is not a regular file."),
        ConfigFailure::TooLarge(path) => unusable(path, "It is larger than 1 MiB."),
        ConfigFailure::NotJson(path) => unusable(path, "It is not JSON."),
        ConfigFailure::Shape(problems) => {
            let mut failure = Failure::new(
                &reason::INVALID_CONFIG,
                &format!(
                    "Can't use the configuration file {file}. It has {}.",
                    count(problems.len(), "problem", "problems")
                ),
            )
            .with("path", file.as_str());
            failure.issues = problems
                .iter()
                .map(|problem| {
                    json!({
                        "field": problem.field,
                        "reason": reason::INVALID_VALUE,
                        "message": problem.message,
                    })
                })
                .collect();
            failure.details = problems
                .iter()
                .map(|problem| sentence(&problem.message))
                .collect();
            failure
        }
        ConfigFailure::ProfileRequired(ids) => per_profile(
            Failure::new(
                &reason::PROFILE_REQUIRED,
                &format!(
                    "Can't tell which profile of {file} to read. It declares {}: {}.",
                    count(ids.len(), "profile", "profiles"),
                    text::names(ids)
                ),
            ),
            ids,
        ),
        ConfigFailure::UnknownProfile(id, ids) => per_profile(
            Failure::new(
                &reason::UNKNOWN_PROFILE,
                &format!(
                    "Can't find the profile {} in {file}. It declares {}.",
                    echoed(id),
                    text::names(ids)
                ),
            ),
            ids,
        )
        .with("profile", id.as_str()),
    }
}

/// Why an identity operation stopped. A stopped update names what it did
/// not establish, and each command that settles it, with the context's
/// options and the `choices` it took.
pub(crate) fn identity_failure(
    failure: &IdentityFailure,
    context: &Context<'_>,
    choices: &[Choice],
) -> Failure {
    let remade = |failure: Failure, members: &str| {
        let back = format!("After giving each profile the {members} the registry was made with");
        made_anew(
            failure.then(Next::of("registry update", context.options, &back)),
            Some(&format!("{members} did not change")),
            context,
        )
    };
    let said = match failure {
        IdentityFailure::Uninitialized(dir) => Failure::new(
            &reason::REGISTRY_MISSING,
            &format!("Couldn't find the identity registry in {}.", context.path(dir)),
        )
        .with("path", context.path(dir))
        .then(Next::of(
            "registry update",
            context.options,
            "If the project had one, after putting .intlify back, such as from version control, so that each message keeps its ID and its translations",
        ))
        .then(Next::of(
            "registry init",
            context.options,
            "Only if it never had one, as every message then gets a new ID",
        )),
        IdentityFailure::AlreadyInitialized(dir) => Failure::new(
            &reason::REGISTRY_EXISTS,
            &format!(
                "Can't create the identity registry in {}. It is already there.",
                context.path(dir)
            ),
        )
        .with("path", context.path(dir))
        .then(Next::of(
            "registry update",
            context.options,
            "To update the registry that is there",
        )),
        IdentityFailure::State(StateFailure::Outdated(path)) => {
            let failure = Failure::new(
                &reason::REGISTRY_OUTDATED,
                &format!(
                    "Can't use the identity registry. {} has the form an earlier version of Intlify wrote, which is read no more.",
                    context.path(path)
                ),
            )
            .with("path", context.path(path));
            made_anew(failure, None, context)
        }
        IdentityFailure::State(StateFailure::Overtaken) => Failure::new(
            &reason::REGISTRY_CHANGED,
            "Couldn't read the identity registry. Another command updated it meanwhile.",
        )
        .then(context.again(context.options, "To read it as it is now")),
        IdentityFailure::Unsaved(StateFailure::Overtaken) => Failure::new(
            &reason::REGISTRY_CHANGED,
            "Couldn't update the identity registry. Another command updated it meanwhile, so this one wrote nothing.",
        )
        .then(context.again(context.options, "To update it as it is now")),
        IdentityFailure::State(state) => Failure::new(
            &reason::REGISTRY_UNREADABLE,
            &format!(
                "Couldn't read the identity registry: {}.",
                clause(&describe::state(state))
            ),
        ),
        IdentityFailure::Unsaved(state) => Failure::new(
            &reason::IO_FAILED,
            &format!(
                "Couldn't write the identity registry, so it is as it was: {}.",
                clause(&describe::state(state))
            ),
        ),
        IdentityFailure::Registry(admission) => Failure::new(
            &reason::REGISTRY_NOT_ADMITTED,
            &format!(
                "Failed to admit the identity registry: {}.",
                clause(&describe::identity_admission(admission))
            ),
        ),
        IdentityFailure::Update(admission) => Failure::new(
            &reason::UPDATE_NOT_ADMITTED,
            &format!(
                "Failed to admit the update of the identity registry: {}.",
                clause(&describe::identity_admission(admission))
            ),
        ),
        IdentityFailure::Inventory(admission) => {
            let failure = Failure::new(
                &reason::INVENTORY_NOT_ADMITTED,
                &format!(
                    "Failed to admit what the identity registry keeps of the sources: {}.",
                    clause(&describe::admission(admission))
                ),
            );
            if matches!(admission, intlify_authoring::AdmissionFailure::BasisMismatch) {
                remade(failure, "`projectId` and `defaultSourceLocale`")
            } else {
                failure
            }
        }
        IdentityFailure::RetainedSources(retained) => Failure::new(
            &reason::SOURCES_NOT_RETAINED,
            &format!(
                "Failed to match the kept sources to the identity registry: {}.",
                clause(describe::retained(*retained))
            ),
        ),
        IdentityFailure::Restore(restore) => {
            let failure = Failure::new(
                &reason::REGISTRY_DOES_NOT_FIT,
                &format!(
                    "Can't use the identity registry for this project: {}.",
                    clause(describe::restore(restore))
                ),
            );
            if matches!(
                restore,
                intlify_local_host::host::RestoreFailure::OtherBinding
            ) {
                remade(failure, "`projectId` and `selectionScope`")
            } else {
                failure
            }
        }
        IdentityFailure::Capture(capture) => {
            let mut failure = Failure::new(
                &reason::SOURCES_NOT_CAPTURED,
                &format!("Couldn't read the sources: {}.", clause(&capture.headline())),
            );
            failure.details = capture.listed();
            match capture.paths() {
                paths if paths.is_empty() => failure,
                paths => failure.with("paths", paths),
            }
        }
        IdentityFailure::Analysis(analysis) => {
            let why = match analysis {
                // Without the words that say what failed, as these do.
                AnalysisFailure::Producer(failure) => describe::producer(failure),
                _ => analysis.to_string(),
            };
            Failure::new(
                &reason::ANALYSIS_FAILED,
                &format!("Failed to analyze the sources: {}.", clause(&why)),
            )
        }
        IdentityFailure::Deferral(record) => {
            let (path, line) = record.place();
            let fix = record.fix().map_or_else(String::new, |fix| {
                format!(" {}.", sentence(&fix))
            });
            let failure = Failure::new(
                &reason::DEFERRED_UNREADABLE,
                &format!(
                    "Couldn't read which places are deferred: {}.{fix}",
                    clause(&record.said(|path| context.path(path)))
                ),
            )
            .with("path", context.path(path))
            .with("line", line);
            if fix.is_empty() {
                failure
            } else {
                failure.then(context.again(context.options, "Once that is done"))
            }
        }
        IdentityFailure::Undeferred(record) => Failure::new(
            &reason::IO_FAILED,
            &format!(
                "Couldn't defer anything: {}.",
                clause(&record.said(|path| context.path(path)))
            ),
        )
        .with("path", context.path(record.place().0))
        .then(context.again(context.options, "Once that file can be written")),
        IdentityFailure::Unsettled(record) => Failure::new(
            &reason::IO_FAILED,
            &format!(
                "Updated the identity registry, but couldn't take the deferred places that are gone out of their record: {}.",
                clause(&record.said(|path| context.path(path)))
            ),
        )
        .with("path", context.path(record.place().0))
        .then(Next::of(
            "registry update",
            context.options,
            "Once that file can be written",
        )),
        IdentityFailure::Blocked(items, warnings, deferral) => {
            let found = Findings::new(items, warnings, context.scope);
            let mut failure = Failure::new(
                &reason::BLOCKING_DIAGNOSTICS,
                &format!("Couldn't read the sources. {}", found.stops()),
            )
            // Where nothing it lists stops it, a reader is told where that is.
            .then(if found.here().stopping.is_empty() {
                found.elsewhere(context.options)
            } else {
                context.again(context.options, "After fixing each issue")
            });
            let (issues, warnings) = found.totals();
            failure.data.extend(part(
                context.scope,
                json!({
                    "issues": issues,
                    "warnings": warnings,
                    "deferred": deferral.count().places,
                }),
            ));
            failure.issues = by_kind(&found.here().stopping, reason::BUILD_ERROR);
            failure.warnings = warned(&found.here().warned);
            failure.found = found;
            failure.aside = deferral::besides(items.len(), deferral, context.options);
            let part = deferral.within(context.scope);
            failure.with("deferred", deferral::json_of_each(&part))
        }
        IdentityFailure::TooMuchChanged(most) => {
            let part = most
                .as_ref()
                .map_or_else(String::new, |most| format!(", {most}"));
            let failure = Failure::new(
                &reason::HOST_REFUSED,
                &format!("Couldn't update the identity registry. Too much changed since the last update for one update to record{part}: update after each part of the change."),
            )
            // Putting it back may move the places a choice named.
            .then(Next::of("registry update", context.options, PART_BACK));
            match most {
                Some(most) => failure.with("path", most.unit.as_str()),
                None => failure,
            }
        }
        IdentityFailure::Undeclared(messages) => {
            let one = messages.len() == 1;
            let mut failure = Failure::new(
                &reason::DECLARATION_MISSING,
                &format!(
                    "Couldn't update the identity registry. {} declared no more, but {} text is still there.",
                    if one {
                        "1 message is".to_owned()
                    } else {
                        format!("{} messages are", messages.len())
                    },
                    if one { "its" } else { "their" }
                ),
            )
            .with("messages", undeclared(messages))
            // Mending it may move the places a choice named.
            .then(Next::of("registry update", context.options, "After mending what broke each, such as a misspelt import or property, so that it is declared as it was and keeps its ID and translations, or after keeping its text as written wherever it is named here, with noIntent() or an annotation whose reason is new to the file, or removing it"));
            failure.details = messages
                .iter()
                .map(Undeclared::told)
                .collect();
            failure
        }
        IdentityFailure::Host(HostFailure::Unadmissible(IdentityAdmissionFailure::Limit(
            IdentityLimitKind::Entries,
        ))) => made_anew(
            Failure::new(
                &reason::HOST_REFUSED,
                &format!(
                    "Couldn't update the identity registry. It would hold {}.",
                    describe::identity_limit(IdentityLimitKind::Entries)
                ),
            ),
            None,
            context,
        ),
        // Only a session of a dev server leaves messages to a command.
        IdentityFailure::Derive(..)
        | IdentityFailure::CommentedOut(_)
        | IdentityFailure::Host(_) => Failure::new(
            if matches!(failure, IdentityFailure::Derive(..)) {
                &reason::EDIT_NOT_DERIVED
            } else {
                &reason::HOST_REFUSED
            },
            &format!(
                "Failed to update the identity registry: {}.",
                clause(&failure.to_string())
            ),
        ),
        IdentityFailure::Choice(ChoiceFailure::TooMany(_)) => Failure::new(
            &reason::CHOICE_NOT_TAKEN,
            &format!("Can't take the choices: {}.", clause(&failure.to_string())),
        )
        .then(Next::of("registry update", context.options, PART_BACK)),
        IdentityFailure::Choice(_) => Failure::new(
            &reason::CHOICE_NOT_TAKEN,
            &format!("Can't take the choice: {}.", clause(&failure.to_string())),
        ),
        IdentityFailure::Unresolved(items, commented) => {
            unresolved(items, commented, context.options, choices)
        }
    };
    if failure.is_damaged() {
        let all = put_back(context.root.join(RECORD).exists());
        let when = format!("After putting {all} {BEFORE_IT_BROKE}, which loses {MADE_SINCE}");
        made_anew(
            said.then(Next::of("registry update", context.options, &when)),
            Some(NO_COPY),
            context,
        )
    } else {
        said
    }
}

/// `failure`, with the commands that make the registry anew, for `only`
/// when that is so, where that is not the one way there is.
fn made_anew(failure: Failure, only: Option<&str>, context: &Context<'_>) -> Failure {
    let after = only.map_or_else(
        || "After".to_owned(),
        |only| format!("Only when {only}, after"),
    );
    let when = format!(
        "{after} removing {STATE_DIR}: every message gets a new ID, which no translation applies to"
    );
    failure
        .then(Next::of("registry init", context.options, &when))
        .then(Next::of("registry update", context.options, &when))
}

/// Why the update that `intlify init` runs last stopped, in the context of
/// `intlify registry update`. What it wrote before that stays, so the update
/// is the command to run again, whatever stopped it.
pub(crate) fn unregistered(failure: &IdentityFailure, update: &Context<'_>) -> Failure {
    let failure = identity_failure(failure, update, &[]);
    if failure.next.is_empty() {
        failure.then(update.again(update.options, "After fixing that"))
    } else {
        failure
    }
}

/// When to run an update again that stopped because too much changed.
const PART_BACK: &str =
    "After putting part of the change back as it was, to bring in again after the update";

/// Each of `messages`, an ID with the place of its text, and with the others
/// that may be that instead.
fn undeclared(messages: &[Undeclared]) -> Vec<Value> {
    let others = |message: &Undeclared| message.others.iter().map(place).collect::<Vec<_>>();
    messages
        .iter()
        .map(|message| {
            json!({ "id": message.id, "place": place(&message.place), "others": others(message) })
        })
        .collect()
}

/// Each of `messages`, an ID with the place of its text.
fn placed(messages: &[(Place, String)]) -> Vec<Value> {
    messages
        .iter()
        .map(|(at, id)| json!({ "id": id, "place": place(at) }))
        .collect()
}

/// What a stopped update did not establish, first what a choice was refused
/// for, the messages that are `commented` out, and the commands that settle
/// it, each run when what it says applies.
fn unresolved(
    items: &[Unestablished],
    commented: &[(Place, String)],
    options: &[String],
    choices: &[Choice],
) -> Failure {
    let declarations: Vec<Value> = items
        .iter()
        .filter_map(|item| match item {
            Unestablished::Declaration(at, reason, candidates) => Some(json!({
                "place": place(at),
                "reason": reason,
                "candidates": candidates
                    .iter()
                    .map(|candidate| json!({
                        "id": candidate.id,
                        "text": candidate.text,
                        "removedFrom": candidate.removed.as_ref().map(|was| was.location.as_str()),
                    }))
                    .collect::<Vec<_>>(),
            })),
            Unestablished::Entry(..) => None,
        })
        .collect();
    let ids: Vec<Value> = items
        .iter()
        .filter_map(|item| match item {
            Unestablished::Entry(id, reason) => Some(json!({ "id": id, "reason": reason })),
            Unestablished::Declaration(..) => None,
        })
        .collect();
    let steps = settlement(items, options, choices);
    let mut message = match declarations.len() {
        0 => format!(
            "Couldn't update the identity registry. {} lost {} in a way the update cannot settle.",
            count(ids.len(), "ID", "IDs"),
            if ids.len() == 1 {
                "its declaration"
            } else {
                "their declarations"
            }
        ),
        1 => "Couldn't update the identity registry. 1 declaration needs an ID chosen.".to_owned(),
        many => {
            format!("Couldn't update the identity registry. {many} declarations need an ID chosen.")
        }
    };
    for step in steps.iter().flatten() {
        if let Settle::TooMany { count, .. } = step {
            message.push(' ');
            message.push_str(&too_many_choices(*count));
        }
    }
    let refused: Vec<String> = steps
        .iter()
        .flatten()
        .filter_map(|step| match step {
            Settle::Refused(place) => Some(place.clone()),
            _ => None,
        })
        .collect();
    let is_among = |item: &&Unestablished, places: &[String]| match item {
        Unestablished::Declaration(at, ..) => {
            let location = at.location();
            places.iter().any(|place| is_same(&location, place))
        }
        Unestablished::Entry(..) => false,
    };
    let (chosen, others): (Vec<&Unestablished>, Vec<&Unestablished>) =
        items.iter().partition(|item| is_among(item, &refused));
    // The refused choices come first, with at most `most` candidates of each.
    let listed = |others: &[&Unestablished], most: usize| -> Vec<String> {
        let not_taken = chosen.iter().map(|item| {
            format!(
                "{}\n  the choice for it was not taken, so the commands below leave it out",
                item.told(options, most)
            )
        });
        let others = others.iter().map(|item| item.told(options, most));
        not_taken.chain(others).collect()
    };
    let mut failure = Failure::new(&reason::IDENTITY_CHOICE_REQUIRED, &message)
        .with("commentedOut", placed(commented))
        .with("declarations", declarations)
        .with("ids", ids)
        .with("refused", refused);
    failure.commented = commented.to_vec();
    failure.details = listed(&others, CANDIDATES_SHOWN);
    failure.brief = listed(&others, CANDIDATES_IN_BRIEF);
    let Some(steps) = steps else {
        return failure.noting("Undo the edit, or remove the declaration and update.");
    };
    for step in steps {
        let next = match step {
            Settle::Refused(_) => continue,
            Settle::TooMany { count, update } => {
                failure = failure.with("tooManyChoices", count);
                Next::words(update, PART_BACK)
            }
            Settle::Update(command) => {
                Next::words(command, "To update without the choices that were not taken")
            }
            Settle::ConfirmOthers(command) => {
                Next::words(command, "To confirm the choices that were taken")
            }
            Settle::Keep {
                command,
                allocates,
                of_several,
            } => {
                let which = if of_several { OF_SEVERAL } else { "" };
                let rest = if allocates {
                    ", and give the other declarations new IDs"
                } else {
                    ""
                };
                Next::words(
                    command,
                    &format!(
                        "To keep each candidate ID{which}, which keeps its translations{rest}"
                    ),
                )
            }
            Settle::Choose {
                command,
                ids,
                places,
            } => {
                let mut open = others.clone();
                open.retain(|item| is_among(item, &places));
                failure.brief = listed(&open, CANDIDATES_IN_BRIEF);
                Next {
                    placeholders: ids,
                    ..Next::words(
                        command,
                        "To keep candidate IDs, which keeps their translations, with one in place of each <ID>, or with --allocate <PLACE> for a declaration that keeps none",
                    )
                }
            }
            Settle::Allocate { command, instead } => {
                let allocate = Next::words(
                    command,
                    "To give each declaration a new ID, which starts without translations",
                );
                if instead {
                    allocate.or_say("run that command with --allocate <PLACE> in place of each --continue <PLACE> and its --from")
                } else {
                    allocate
                }
            }
        };
        failure = failure.then(next);
    }
    failure.noting("Otherwise, undo the edit.")
}

/// What happened to `file`, which has a section of `intlify init`.
pub(crate) fn section_json(file: &str, change: SectionChange) -> serde_json::Value {
    json!({
        "path": file,
        "outcome": match change {
            SectionChange::Created => "created",
            SectionChange::Added => "added",
            SectionChange::Updated => "updated",
            SectionChange::Unchanged => "unchanged",
            SectionChange::Left | SectionChange::LeftPath => "left",
        },
    })
}

/// Why `intlify init` wrote nothing. `retry` is the command that runs it
/// again as it was given, to which the project's ID is added when it
/// needs one.
pub(crate) fn scaffold_failure(
    failure: &ScaffoldFailure,
    context: &Context<'_>,
    retry: &InitAgain,
) -> Failure {
    let with_project = || {
        Next::words(retry.words.clone(), "To name the project's ID")
            .word("--project")
            .placeholder("<PROJECT>")
    };
    let without_agents = || {
        Next::words(
            retry.words.clone(),
            "To leave AGENTS.md and CLAUDE.md as they are",
        )
        .options(&retry.project)
        .word("--no-agents")
    };
    match failure {
        ScaffoldFailure::Config(config) => config_failure(config, context),
        ScaffoldFailure::Identity(identity) => identity_failure(identity, context, &[]),
        ScaffoldFailure::ConfigExists { config, registry } => {
            let exists = Failure::new(
                &reason::CONFIG_EXISTS,
                &format!(
                    "Can't create the configuration file {}. It is already there.",
                    context.path(config)
                ),
            )
            .with("path", context.path(config));
            if *registry {
                exists
                    .then(Next::of(
                        "registry update",
                        context.located,
                        "To give each message in the sources an ID",
                    ))
                    .noting(&format!(
                        "To start over, remove it and the {STATE_DIR} directory beside it."
                    ))
            } else {
                exists
                    .then(Next::of(
                        "registry init",
                        context.located,
                        "To create the identity registry it goes with",
                    ))
                    .noting("To start over, remove it.")
            }
        }
        ScaffoldFailure::RegistryExists { registry, config } => Failure::new(
            &reason::REGISTRY_EXISTS,
            &format!(
                "Can't create the identity registry in {}. It is already there, without its configuration file {}.",
                context.path(registry),
                echoed(&context.path(config))
            ),
        )
        .with("path", context.path(registry))
        .noting(&format!(
            "Put the configuration file back, such as from version control, or name it with --config. To start over, remove the {STATE_DIR} directory."
        )),
        ScaffoldFailure::Project(value) => Failure::new(
            &reason::INVALID_PROJECT,
            &format!(
                "Can't use {} as the project's ID. Write lowercase letters, digits, ., _ and -, starting and ending with a letter or a digit.",
                echoed(value)
            ),
        )
        .with("value", value.as_str())
        .then(with_project()),
        ScaffoldFailure::NoProject(dir) => Failure::new(
            &reason::MISSING_PROJECT,
            &format!(
                "Can't make the project's ID from the package.json name or the name of {}.",
                echoed(&dir.display().to_string())
            ),
        )
        .with("path", context.path(dir))
        .then(with_project()),
        ScaffoldFailure::Locale(value) => Failure::new(
            &reason::INVALID_LOCALE,
            &format!(
                "Can't use {} as a locale. Write subtags of ASCII letters and digits joined by -, such as en or pt-BR.",
                echoed(value)
            ),
        )
        .with("value", value.as_str()),
        ScaffoldFailure::Markers(path) => Failure::new(
            &reason::AGENTS_MARKERS_BROKEN,
            &format!(
                "Can't add the Intlify section to {}. It holds a marker without its pair, or more than one section.",
                context.path(path)
            ),
        )
        .with("path", context.path(path))
        .then(without_agents())
        .noting(&format!(
            "Or fix the markers in {}, so that it holds one section.",
            context.path(path)
        )),
        ScaffoldFailure::NotAFile(path) | ScaffoldFailure::HoldsPath(path) => Failure::new(
            &reason::AGENTS_NOT_A_FILE,
            &format!(
                "Can't add the Intlify section to {}. It {}.",
                context.path(path),
                if matches!(failure, ScaffoldFailure::HoldsPath(_)) {
                    "holds nothing but a path, as Git writes a link where links are off"
                } else {
                    "is not a regular file"
                }
            ),
        )
        .with("path", context.path(path))
        .then(without_agents())
        .noting("Then point coding agents at node_modules/intlify/AGENTS.md yourself."),
        ScaffoldFailure::Unread(path, kind) => {
            let file = context.path(path);
            let (why, mended) = if *kind == io::ErrorKind::InvalidData {
                (
                    "it is not UTF-8 text",
                    format!("Or save {file} as UTF-8 text."),
                )
            } else {
                (
                    refusal(*kind),
                    format!("Or let this command read {file}."),
                )
            };
            Failure::new(
                &reason::IO_FAILED,
                &format!("Couldn't read {file}: {why}."),
            )
            .with("path", file)
            .then(without_agents())
            .noting(&mended)
        }
        ScaffoldFailure::Unwritten(path, kind) => Failure::new(
            &reason::IO_FAILED,
            &format!("Couldn't write {}: {}.", context.path(path), refusal(*kind)),
        )
        .with("path", context.path(path))
        .then(without_agents())
        .noting(&format!("Or let this command write {}.", context.path(path))),
        ScaffoldFailure::SectionLeft { why, agents } => {
            let stopped = scaffold_failure(why, context, retry);
            let message = format!(
                "{} The Intlify section may still be in {AGENTS_FILE}, which couldn't be put back as it was.",
                stopped.message
            );
            Failure { message, ..stopped }.with("agents", section_json(AGENTS_FILE, *agents))
        }
        ScaffoldFailure::SameFile(path) => Failure::new(
            &reason::CONFIG_IS_AGENTS_FILE,
            &format!(
                "Can't write the configuration to {}, which coding agents read their instructions from.",
                context.path(path)
            ),
        )
        .with("path", context.path(path))
        .noting("Name another file with --config, or pass --no-agents."),
        ScaffoldFailure::Io(path, kind) => Failure::new(
            &reason::IO_FAILED,
            &format!(
                "Couldn't write {}: {}.",
                echoed(&context.path(path)),
                refusal(*kind)
            ),
        )
        .with("path", context.path(path)),
    }
}

/// Why `intlify sync`, `intlify import` or `intlify status` stopped. A
/// failure of the registry is reported as the identity operations report
/// it, and a refused import lists each item and why.
pub(crate) fn sync_failure(failure: &SyncError, context: &Context<'_>) -> Failure {
    match failure {
        SyncError::Build(BuildFailure::Identity(identity)) => {
            identity_failure(identity, context, &[])
        }
        SyncError::Build(BuildFailure::Unresolved(items)) => {
            let mut failure = Failure::new(
                &reason::IDENTITY_UPDATE_REQUIRED,
                &format!(
                    "Can't run intlify {} before each message in the sources has an ID.",
                    context.words
                ),
            )
            .then(Next::of(
                "registry update",
                context.options,
                "To give each new message an ID",
            ));
            failure.details = items
                .iter()
                .map(|item| format!("{}\n  {}", item.place, item.reason))
                .collect();
            failure.issues = uncovered(items);
            failure
        }
        SyncError::Build(build) => Failure::new(
            &reason::BUILD_FAILED,
            &format!("Failed to build the project: {}.", clause(&build.to_string())),
        ),
        SyncError::Store(store) => {
            let failure = Failure::new(
                &reason::STORE_UNUSABLE,
                &format!(
                    "Couldn't use the Store in {STORE_DIR}: {}.",
                    clause(&store.to_string())
                ),
            );
            if let StoreFailure::Unreadable(path, _) = store {
                failure
                    .then(context.again(
                        context.options,
                        &format!(
                            "After putting {} {BEFORE_IT_BROKE}, which loses {IMPORTED_SINCE}",
                            context.path(path)
                        ),
                    ))
                    .then(Next::of(
                        "sync",
                        context.options,
                        &format!("Only when {NO_COPY}, after removing it, to translate into its locale anew"),
                    ))
            } else {
                failure
            }
        }
        SyncError::NoMessage(place, beside) => {
            let (words, when) = if *beside {
                let path = option_words("--path", place_key(place).0);
                (path, "To see each message of that file with its place")
            } else {
                (Vec::new(), "To see each message with its place")
            };
            Failure::new(
                &reason::UNKNOWN_PLACE,
                &format!(
                    "Can't revise a translation: no message is declared at {}, so nothing was written.",
                    echoed(place)
                ),
            )
            .with("place", place.clone())
            .then(Next::of(
                "status",
                &[&words, context.options].concat(),
                when,
            ))
        }
        SyncError::Sync(intlify_sync::SyncFailure::Io(path, io::ErrorKind::NotFound)) => {
            Failure::new(
                &reason::WORK_SET_MISSING,
                &format!("Couldn't find the work set {}.", context.path(path)),
            )
            .with("path", context.path(path))
            .then(Next::of(
                "sync",
                context.options,
                "To write the work set to fill",
            ))
        }
        SyncError::Sync(intlify_sync::SyncFailure::Io(path, kind)) => Failure::new(
            &reason::IO_FAILED,
            &format!(
                "Couldn't read or write {}: {}.",
                context.path(path),
                refusal(*kind)
            ),
        )
        .with("path", context.path(path)),
        SyncError::Sync(intlify_sync::SyncFailure::Unreadable(path, why)) => Failure::new(
            &reason::WORK_SET_UNREADABLE,
            &format!(
                "Couldn't read the work set {}: {}.",
                context.path(path),
                clause(why)
            ),
        )
        .with("path", context.path(path))
        .then(context.again(
            context.options,
            "After fixing it to read as the work set the sync wrote",
        ))
        .then(Next::of(
            "sync",
            context.options,
            "After removing it, to write it anew without what was filled in",
        )),
        SyncError::Sync(intlify_sync::SyncFailure::TooLarge(path)) => Failure::new(
            &reason::WORK_SET_TOO_LARGE,
            &format!(
                "Can't write the work set {}. With room for its translations, it would be larger than the {} one may take.",
                context.path(path),
                Bytes(intlify_sync::MAX_FILE_BYTES)
            ),
        )
        .with("path", context.path(path))
        .then(Next::of(
            "sync",
            context.options,
            "After leaving some locales out of `requestedLocales`, first those with nothing filled in, and out of `messageFallback` and `coverage` where those name them, to put back once the others are imported",
        )),
        SyncError::Sync(intlify_sync::SyncFailure::Rejected(rejections)) => {
            let mut failure = Failure::new(
                &reason::CANDIDATES_REJECTED,
                &format!(
                    "Couldn't import the work set. {} not ready, so nothing was imported.",
                    if rejections.len() == 1 {
                        "1 item is".to_owned()
                    } else {
                        format!("{} items are", rejections.len())
                    }
                ),
            );
            // But for a candidate to correct, the work set was written for
            // other messages or translations than there are now.
            if !rejections
                .iter()
                .all(|rejection| matches!(rejection, intlify_sync::Rejection::Invalid(..)))
            {
                failure = failure.then(Next::of(
                    "sync",
                    context.options,
                    "To write the work set again, keeping each candidate an item still takes",
                ));
            }
            // What an entry was written from is not what is there now, which
            // a new item shows.
            let revise: Vec<String> = to_revise(rejections)
                .into_iter()
                .flat_map(|place| option_words("--revise", place))
                .collect();
            if !revise.is_empty() {
                failure = failure.then(
                    Next::of(
                        "sync",
                        context.options,
                        "To revise a translation there is now, in a new, empty item",
                    )
                    .options(&revise),
                );
            }
            failure = failure.then(Next::of(
                "import",
                context.options,
                "After fixing each issue in .intlify/work-set.json",
            ));
            failure.issues = rejections.iter().map(rejected).collect();
            failure.details = rejections.iter().map(rejection_text).collect();
            failure
        }
    }
}

/// Each reason the registry does not establish some of `items`, with their
/// places.
fn uncovered(items: &[Uncovered]) -> Vec<Value> {
    let mut found: Vec<(&str, Vec<Value>)> = Vec::new();
    for item in items {
        let at = place(&item.place);
        match found.iter_mut().find(|(why, _)| *why == item.reason) {
            Some((_, places)) => places.push(at),
            None => found.push((&item.reason, vec![at])),
        }
    }
    let kinds = found.iter();
    kinds
        .map(|(why, places)| kind(reason::IDENTITY_NOT_ESTABLISHED, why, None, places))
        .collect()
}

/// The places of the messages whose translations `rejections` would have
/// replaced, each once, in their order.
fn to_revise(rejections: &[intlify_sync::Rejection]) -> Vec<&str> {
    let mut places: Vec<&str> = Vec::new();
    for rejection in rejections {
        if let intlify_sync::Rejection::Translated(subject)
        | intlify_sync::Rejection::Changed(subject) = rejection
        {
            if !places.contains(&subject.place.as_str()) {
                places.push(&subject.place);
            }
        }
    }
    places
}

/// One refused item or entry, for a reader: where its message is, and why.
fn rejection_text(rejection: &intlify_sync::Rejection) -> String {
    match rejection {
        intlify_sync::Rejection::Missing(subject) => {
            format!("{subject}: no filled entry answers it")
        }
        intlify_sync::Rejection::Unsolicited(subject) => {
            format!("{subject}: the entry answers nothing that needs a translation now")
        }
        intlify_sync::Rejection::Translated(subject) => {
            format!("{subject}: it has a translation already")
        }
        intlify_sync::Rejection::Changed(subject) => {
            format!("{subject}: its translation changed since the entry was written")
        }
        intlify_sync::Rejection::Invalid(subject, failure) => format!("{subject}: {failure}"),
    }
}

/// A work set item or a filled entry, by its key, with `reason` and
/// `message`, and the place of its message.
fn item(subject: &intlify_sync::Subject, reason: &str, message: &str) -> Value {
    let requirement = &subject.requirement;
    json!({
        "field": format!("{}/{}", requirement.intent_id, requirement.locale),
        "reason": reason,
        "message": message,
        "intentId": requirement.intent_id,
        "revision": requirement.revision,
        "locale": requirement.locale,
        "place": place_of(&subject.place, &subject.text),
    })
}

/// One work set item or filled entry an import refused, and why.
fn rejected(rejection: &intlify_sync::Rejection) -> Value {
    match rejection {
        intlify_sync::Rejection::Missing(subject) => item(
            subject,
            reason::CANDIDATE_MISSING,
            "no filled entry answers it",
        ),
        intlify_sync::Rejection::Unsolicited(subject) => item(
            subject,
            reason::ENTRY_UNSOLICITED,
            "the entry answers nothing that needs a translation now",
        ),
        intlify_sync::Rejection::Translated(subject) => item(
            subject,
            reason::ENTRY_TRANSLATED,
            "it has a translation already",
        ),
        intlify_sync::Rejection::Changed(subject) => item(
            subject,
            reason::TRANSLATION_CHANGED,
            "its translation changed since the entry was written",
        ),
        intlify_sync::Rejection::Invalid(subject, failure) => {
            item(subject, reason::CANDIDATE_INVALID, &failure.to_string())
        }
    }
}

/// What to do about a translation that formats as a number what its source
/// leaves as text; the command it names is given `options`.
pub(crate) fn number_fix(options: &[String]) -> String {
    format!(
        "If the value is always a number, annotate it with `:number` or `:integer` in the source, such as `{{$count :number}}`; otherwise run `{} --revise` with its place, and write the translation without a numeric function on it.",
        intlify_line("sync", options)
    )
}

/// What to do about a translation that is the same as its source; the
/// command it names is given `options`.
pub(crate) fn unchanged_fix(options: &[String]) -> String {
    format!(
        "If the language writes it as the source does, such as `Name` in German, leave it. To translate it, run `{} --revise` with its place. If it must read the same in every locale, such as a brand name, and has no placeholders, write it with `noIntent(text, reason)` in the source instead.",
        intlify_line("sync", options)
    )
}

/// Each kind of `warnings`, which an import gave about the translations it
/// took: that one asks of a call what its source does not, or is the same as
/// its source. Each place is that of the message, with the item the
/// translation answers; the command a fix names is given `options`.
pub(crate) fn import_warnings(
    warnings: &[(intlify_sync::Subject, intlify_store::CandidateWarning)],
    options: &[String],
) -> Vec<Value> {
    let mut found: Vec<(&intlify_store::CandidateWarning, Vec<Value>)> = Vec::new();
    for (subject, warning) in warnings {
        let mut at = place_of(&subject.place, &subject.text);
        at["about"] = match warning {
            intlify_store::CandidateWarning::NumberFunction(name) => json!(format!("${name}")),
            intlify_store::CandidateWarning::Unchanged => Value::Null,
        };
        let requirement = &subject.requirement;
        at["intentId"] = json!(requirement.intent_id);
        at["revision"] = json!(requirement.revision);
        at["locale"] = json!(requirement.locale);
        match found.iter_mut().find(|(like, _)| *like == warning) {
            Some((_, places)) => places.push(at),
            None => found.push((warning, vec![at])),
        }
    }
    found
        .into_iter()
        .map(|(warning, places)| {
            let (reason, fix) = match warning {
                intlify_store::CandidateWarning::NumberFunction(_) => {
                    (reason::NUMBER_FUNCTION_ON_TEXT, number_fix(options))
                }
                intlify_store::CandidateWarning::Unchanged => {
                    (reason::CANDIDATE_UNCHANGED, unchanged_fix(options))
                }
            };
            let kind = kind(reason, &warning.to_string(), Some(&fix), &places);
            warning_kind(kind, false)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use intlify_authoring::AuthoringLimitKind;
    use intlify_authoring_js::ProducerFailure;

    use super::*;
    use crate::config::Problem;
    use crate::findings::Onward;
    use crate::fit::{Lists, LINE};
    use crate::identity::{Blocking, Candidate, ChoiceKind, Explained};
    use crate::release;
    use crate::scope::WHOLE;
    use crate::sources::CaptureFailure;
    use crate::text::SHOWN;

    fn at() -> Place {
        Place {
            path: "src/app.ts".to_owned(),
            line: 3,
            column: 25,
            text: "'Team inbox'".to_owned(),
        }
    }

    fn root() -> PathBuf {
        std::env::temp_dir().join("project")
    }

    fn options() -> Vec<String> {
        ["--cwd", "app", "--config", "web.json", "--profile", "web"]
            .map(str::to_owned)
            .to_vec()
    }

    fn located() -> Vec<String> {
        ["--cwd", "app", "--config", "web.json"]
            .map(str::to_owned)
            .to_vec()
    }

    /// What `test` finds of the failure a context of `words` gives.
    fn within<T>(words: &str, test: impl FnOnce(&Context<'_>) -> T) -> T {
        let (root, options, located) = (root(), options(), located());
        test(&Context {
            words,
            root: &root,
            config: &root.join("web.json"),
            options: &options,
            located: &located,
            own: &[],
            scope: &WHOLE,
        })
    }

    fn commands(failure: &Failure) -> Vec<String> {
        failure.next.iter().map(Next::line).collect()
    }

    #[test]
    fn a_failed_check_names_each_translation_that_is_not_current_as_an_issue() {
        use crate::sync::{Listed, LocaleState};
        let lacking = |problem| LocaleState::Lacking {
            problem,
            tried: Vec::new(),
        };
        let listed = |id: &str, line: usize, locales: Vec<(&str, LocaleState)>| Listed {
            message: intlify_sync::SourceMessage {
                intent_id: id.to_owned(),
                revision: "r1".to_owned(),
                definition: serde_json::from_value(json!({
                    "declarations": [],
                    "body": { "kind": "pattern", "parts": [] },
                }))
                .unwrap(),
                mf2_source: "Hi".to_owned(),
                parameters: Vec::new(),
                kinds: Vec::new(),
                description: None,
                usage: None,
                place: format!("src/a.ts:{line}:7"),
                text: "'Hi'".to_owned(),
                assembled: false,
            },
            locales: locales
                .into_iter()
                .map(|(locale, state)| (locale.to_owned(), state))
                .collect(),
        };
        let messages = [
            listed(
                "0a",
                1,
                vec![
                    ("en", LocaleState::Source),
                    ("ja", lacking(TranslationProblem::Missing)),
                    ("fr", lacking(TranslationProblem::Stale)),
                ],
            ),
            listed(
                "1b",
                2,
                vec![
                    ("en", LocaleState::Source),
                    (
                        "ja",
                        lacking(TranslationProblem::Invalid("it is empty".to_owned())),
                    ),
                    ("fr", LocaleState::Translated),
                ],
            ),
        ];
        let failure = check_failure(
            &messages,
            &[],
            json!({ "missing": 1, "stale": 1, "invalid": 1 }),
            "The check failed: 2 messages lack a current translation.",
            &["--profile".to_owned(), "web".to_owned()],
        );
        assert_eq!(failure.reason.name, "check_failed");
        let issues: Vec<(&str, &str, &str)> = failure
            .issues
            .iter()
            .map(|issue| {
                (
                    issue["field"].as_str().unwrap(),
                    issue["reason"].as_str().unwrap(),
                    issue["message"].as_str().unwrap(),
                )
            })
            .collect();
        assert_eq!(
            issues,
            [
                (
                    "0a/ja",
                    "translation_missing",
                    "'Hi' has no translation in ja"
                ),
                (
                    "0a/fr",
                    "translation_stale",
                    "'Hi' has only a translation of an earlier revision in fr"
                ),
                (
                    "1b/ja",
                    "translation_invalid",
                    "'Hi' has a translation a build refuses in ja, as it is empty"
                ),
            ]
        );
        assert_eq!(failure.issues[2]["intentId"], "1b");
        assert_eq!(failure.issues[2]["revision"], "r1");
        assert_eq!(failure.issues[2]["locale"], "ja");
        assert_eq!(failure.issues[2]["place"]["path"], "src/a.ts");
        assert_eq!(failure.issues[2]["place"]["line"], 2);
        assert_eq!(commands(&failure), ["intlify sync --profile web"]);
        // A translation mends each, so none asks for another locale.
        assert!(failure
            .issues
            .iter()
            .all(|issue| issue.get("fix").is_none()));
        // A translation into a locale `Intl` does not accept asks for
        // another locale, which sync does not give.
        let refused = check_failure(
            &[
                listed(
                    "2c",
                    3,
                    vec![
                        ("en", LocaleState::Source),
                        ("x-demo", lacking(TranslationProblem::LocaleRefused)),
                    ],
                ),
                listed(
                    "3d",
                    4,
                    vec![
                        ("en", LocaleState::Source),
                        ("x-demo", lacking(TranslationProblem::LocaleRefused)),
                    ],
                ),
            ],
            &[],
            json!({}),
            "The check failed: 2 messages lack a current translation.",
            &[],
        );
        assert!(refused.next.is_empty());
        assert_eq!(refused.issues.len(), 2);
        assert_eq!(refused.issues[0]["reason"], "translation_invalid");
        assert_eq!(
            refused.issues[0]["message"],
            "'Hi' has a translation in x-demo, which `Intl` does not accept"
        );
        assert_eq!(
            refused.issues[0]["fix"],
            json!(refused_locales_fix(&["x-demo"]))
        );
        assert_eq!(refused.note, Some(refused_locales_fix(&["x-demo"])));
        assert_eq!(
            refused_locales_fix(&["x-demo", "x-test"]),
            "`Intl` does not accept `x-demo`, `x-test`, so a translation into them cannot format a number or choose a plural form; request a locale it accepts instead, such as `en-x-demo` rather than `x-demo`."
        );
        // Beside one that a translation mends, both are offered, whichever
        // comes last.
        let both = check_failure(
            &[listed(
                "6a",
                7,
                vec![
                    ("ja", lacking(TranslationProblem::Missing)),
                    ("x-demo", lacking(TranslationProblem::LocaleRefused)),
                ],
            )],
            &[],
            json!({}),
            "The check failed: 1 message lacks a current translation.",
            &[],
        );
        assert_eq!(commands(&both), ["intlify sync"]);
        assert_eq!(both.note, Some(refused_locales_fix(&["x-demo"])));
        // Where another locale might have stood in, a translation into that
        // one mends it, and each locale tried is named.
        let exhausted = check_failure(
            &[listed(
                "4e",
                5,
                vec![(
                    "x-demo",
                    LocaleState::Lacking {
                        problem: TranslationProblem::LocaleRefused,
                        tried: vec![("fr".to_owned(), TranslationProblem::Missing)],
                    },
                )],
            )],
            &[],
            json!({}),
            "The check failed: 1 message lacks a current translation.",
            &[],
        );
        assert_eq!(
            exhausted.issues[0]["message"],
            "'Hi' has a translation in x-demo, which `Intl` does not accept; no fallback can be used (fr: missing)"
        );
        assert_eq!(commands(&exhausted), ["intlify sync"]);
        // A message shown in another locale fails nothing.
        let shown = check_failure(
            &[listed(
                "5f",
                6,
                vec![(
                    "fr-CA",
                    LocaleState::Fallback {
                        definition_locale: "fr".to_owned(),
                        problem: TranslationProblem::Missing,
                    },
                )],
            )],
            &[],
            json!({}),
            "The check failed: 1 warning remains.",
            &[],
        );
        assert!(shown.issues.is_empty());
        assert!(shown.next.is_empty());
        // Only warnings leave nothing to translate, so no sync to run.
        let warned = check_failure(
            &[],
            &[],
            json!({}),
            "The check failed: 1 warning remains.",
            &[],
        );
        assert!(warned.issues.is_empty());
        assert!(warned.next.is_empty());
    }

    #[test]
    fn a_failure_is_one_line_with_its_status_and_reason() {
        let failure = Failure::new(&reason::CONFIG_MISSING, "Couldn't find a.json.")
            .with("path", "a.json")
            .then(Next::of("init", &[], "To create it"));
        let line = failure.line();
        assert!(
            line.ends_with("}\n") && line.matches('\n').count() == 1,
            "{line}"
        );
        assert_eq!(
            serde_json::from_str::<Value>(&line).unwrap(),
            json!({
                "status": "action_required",
                "reason": "config_missing",
                "message": "Couldn't find a.json.",
                "next": [{ "command": "intlify init", "argv": ["intlify", "init"], "when": "To create it" }],
                "data": { "path": "a.json" },
                "issues": [],
                "retryable": false,
            })
        );
        assert_eq!(failure.exit_code(), 2);
        let failed = Failure::new(&reason::INVALID_CONFIG, "x");
        assert_eq!(
            (failed.exit_code(), failed.document()["status"].clone()),
            (1, json!("error"))
        );
        // Warnings are there only when there are some.
        assert!(failed.document().get("warnings").is_none());
        let mut warned = failed;
        warned.warnings.push(json!({ "reason": "a" }));
        assert_eq!(warned.document()["warnings"], json!([{ "reason": "a" }]));
    }

    #[test]
    fn a_next_command_is_a_line_and_its_words() {
        let next = Next::of(
            "sync",
            &["--config".to_owned(), "web config.json".to_owned()],
            "Now",
        );
        assert_eq!(
            next.json(),
            json!({
                "command": "intlify sync --config \"web config.json\"",
                "argv": ["intlify", "sync", "--config", "web config.json"],
                "when": "Now",
            })
        );
        assert_eq!(next_json(&[next.clone(), next]).len(), 2);
        // A placeholder stays as it is, to be replaced; any other word is
        // quoted when the shell would split it, one that reads as a
        // placeholder too.
        let next = Next::of("init", &[], "Now")
            .word("--target-locale")
            .placeholder("<TARGET_LOCALE>")
            .options(&["--cwd", "<APP>", "<a>", "<>"].map(str::to_owned));
        assert_eq!(
            next.line(),
            "intlify init --target-locale <TARGET_LOCALE> --cwd \"<APP>\" \"<a>\" \"<>\""
        );
        assert_eq!(next.json()["command"], next.line());
        assert_eq!(next.placeholders, [3]);
    }

    #[test]
    fn a_command_to_run_again_has_its_own_options_before_the_shared_ones() {
        let own = ["--continue", "src/app.ts:3:25", "--from", "0a1b"].map(str::to_owned);
        let line = "intlify registry confirm --continue src/app.ts:3:25 --from 0a1b --cwd app --config web.json --profile web";
        within("registry confirm", |context| {
            let context = Context {
                own: &own,
                ..*context
            };
            assert_eq!(context.again(context.options, "Now").line(), line);
            assert_eq!(context.as_json().line(), format!("{line} --json"));
        });
    }

    #[test]
    fn a_long_command_that_has_words_is_named_by_them_in_a_short_report() {
        let short = Form {
            lists: Lists::First(1),
            ..Form::WHOLE
        };
        // A command as long as `length`.
        let confirm = |length: usize| {
            let next = Next::of("registry confirm", &[], "Now");
            let rest = "a".repeat(length - next.line().len() - 1);
            next.word(&rest)
        };
        let named = confirm(REPEATED + 1).or_say("again");
        assert_eq!(named.line().len(), REPEATED + 1);
        assert_eq!(named.in_words(short), Some("again"));
        assert_eq!(named.in_words(Form::WHOLE), None);
        assert_eq!(confirm(REPEATED).or_say("again").in_words(short), None);
        assert_eq!(confirm(REPEATED + 1).in_words(short), None);
        // The command that was run is named so, as a reader has it at hand.
        let own = ["a".repeat(REPEATED)];
        within("registry confirm", |context| {
            let context = Context {
                own: &own,
                ..*context
            };
            let again = context.again(&[], "Now");
            assert_eq!(again.in_words(short), Some("run the same command again"));
            assert_eq!(
                context.as_json().in_words(short),
                Some("run the same command with --json")
            );
        });
        // One without options of its own may not be what the reader ran.
        let far = ["--cwd".to_owned(), "a".repeat(REPEATED)];
        within("registry update", |context| {
            let context = Context {
                options: &far,
                ..*context
            };
            assert_eq!(context.again(&far, "Now").in_words(short), None);
            assert_eq!(context.as_json().in_words(short), None);
        });
    }

    #[test]
    fn a_long_command_that_needs_a_profile_is_named_with_the_one_to_add() {
        let own: Vec<String> = (1..=100)
            .flat_map(|line| ["--allocate".to_owned(), format!("src/a.ts:{line}:7")])
            .collect();
        let short = Form {
            lists: Lists::First(1),
            ..Form::WHOLE
        };
        let ids = ["app", "-web", "my app"].map(str::to_owned).to_vec();
        within("registry confirm", |context| {
            let context = Context {
                own: &own,
                ..*context
            };
            for failure in [
                ConfigFailure::ProfileRequired(ids.clone()),
                ConfigFailure::UnknownProfile("x".to_owned(), ids.clone()),
            ] {
                let failure = config_failure(&failure, &context);
                let words = failure.next.iter().map(|next| next.in_words(short));
                assert_eq!(
                    words.collect::<Vec<_>>(),
                    [
                        Some("run the same command with --profile app"),
                        Some("run the same command with --profile=-web"),
                        Some("run the same command with --profile \"my app\""),
                    ]
                );
            }
        });
    }

    /// A manifest that names no output.
    fn empty_manifest() -> release::Manifest {
        use crate::release::{Basis, Manifest, Specification};
        let digest = release::digest(b"");
        Manifest {
            format: release::FORMAT.to_owned(),
            revision: release::REVISION.to_owned(),
            identity: digest.clone(),
            link: digest.clone(),
            basis: Basis {
                configuration: digest.clone(),
                registry: digest.clone(),
                store: digest.clone(),
                sources: digest,
            },
            specification: Specification::current(),
            source_locale: "en".to_owned(),
            locales: vec!["en".to_owned()],
            selections: Vec::new(),
            outputs: Vec::new(),
        }
    }

    #[test]
    fn what_a_command_was_given_is_said_back_by_its_two_ends() {
        let ends = ["a".repeat(LINE / 4), "b".repeat(LINE / 4)];
        let given = ends.join(&"-".repeat(LINE));
        let shown = ends.join("…");
        let manifest = empty_manifest();
        let problems = vec![release::Problem::Outside("index.js".to_owned())];
        let output = release_mismatch(&given, &Verification { manifest, problems });
        assert_eq!(output.details, [format!("index.js is outside {shown}")]);
        let retry = InitAgain {
            words: vec!["intlify".to_owned(), "init".to_owned()],
            project: Vec::new(),
        };
        within("init", |context| {
            let path = root().join(&given);
            let missing = ConfigFailure::Read(path.clone(), io::ErrorKind::NotFound);
            let config = config_failure(&missing, context);
            let lost = ScaffoldFailure::RegistryExists {
                registry: root().join(STATE_DIR),
                config: path,
            };
            let registry = scaffold_failure(&lost, context, &retry);
            let unnamed = ScaffoldFailure::NoProject(PathBuf::from(&given));
            let project = scaffold_failure(&unnamed, context, &retry);
            for failure in [&output, &config, &registry, &project] {
                assert!(failure.message.contains(&shown), "{}", failure.message);
            }
            // A program reads the whole of it.
            assert_eq!(output.data["directory"], given);
            assert_eq!(config.data["path"], given);
            assert_eq!(project.data["path"], given);
        });
    }

    #[test]
    fn each_problem_shows_a_name_from_a_manifest_escaped_and_keeps_it_as_its_field() {
        let manifest = empty_manifest();
        let name = "a\u{1b}[2J.js".to_owned();
        let problems = vec![
            release::Problem::Outside(name.clone()),
            release::Problem::Missing(name.clone()),
            release::Problem::NotAFile(name.clone()),
            release::Problem::Unreadable(name.clone(), io::ErrorKind::PermissionDenied),
            release::Problem::Changed(name.clone()),
        ];
        let failure = release_mismatch("dist", &Verification { manifest, problems });
        assert_eq!(failure.details.len(), 5);
        for (detail, issue) in failure.details.iter().zip(&failure.issues) {
            assert!(detail.starts_with(r"a\u{1b}[2J.js "), "{detail}");
            assert_eq!(issue["message"], detail.as_str());
            assert_eq!(issue["field"], name.as_str());
        }
    }

    #[test]
    fn a_name_a_manifest_gives_is_shown_without_its_control_characters() {
        assert_eq!(
            printable("\u{7}a\u{1b}[2Jb\u{202e}c\nd e/日本.js"),
            r"\u{7}a\u{1b}[2Jb\u{202e}c\u{a}d e/日本.js"
        );
        for format in [
            '\u{61c}', '\u{200e}', '\u{200f}', '\u{202a}', '\u{2066}', '\u{2069}',
        ] {
            assert!(
                printable(&format.to_string()).starts_with(r"\u{"),
                "{format:?}"
            );
        }
        assert_eq!(
            printable("\u{2070}\u{2065}\u{202f}"),
            "\u{2070}\u{2065}\u{202f}"
        );
    }

    #[test]
    fn a_path_is_relative_to_the_configuration_file() {
        within("sync", |context| {
            assert_eq!(
                context.path(&root().join(".intlify").join("registry")),
                ".intlify/registry"
            );
            assert_eq!(context.path(Path::new("elsewhere")), "elsewhere");
        });
    }

    #[test]
    fn a_place_written_as_text_reads_as_the_others_do() {
        assert_eq!(place_of("src/app.ts:3:25", "'Team inbox'"), place(&at()));
        assert_eq!(place_of("", ""), Value::Null);
        assert_eq!(
            place_of("a:b", "t"),
            json!({ "path": null, "line": null, "column": null, "text": "t" })
        );
    }

    /// A warning at `line` of the unit, with what `code` means, `about` it.
    fn warning(code: &str, line: usize, about: Option<About>) -> Warning {
        Warning {
            place: Place { line, ..at() },
            reason: code.to_owned(),
            explained: Some(Explained {
                about,
                meaning: "It is missing.".to_owned(),
                fix: "Pass it.".to_owned(),
            }),
        }
    }

    #[test]
    fn a_kind_of_warning_says_its_meaning_and_fix_once_before_its_places() {
        let about = Some(About::Name("$name".to_owned()));
        let written = warnings(&[
            warning("parameter-missing", 3, about),
            warning("page-text", 4, None),
            warning("parameter-missing", 9, None),
        ]);
        // The members come in this order, which a reader of its start relies on.
        assert_eq!(
            written[0].to_string(),
            concat!(
                r#"{"reason":"parameter-missing","message":"It is missing.","fix":"Pass it.","stopsBuild":true,"count":2,"places":["#,
                r#"{"path":"src/app.ts","line":3,"column":25,"text":"'Team inbox'","about":"$name"},"#,
                r#"{"path":"src/app.ts","line":9,"column":25,"text":"'Team inbox'","about":null}]}"#,
            )
        );
        assert_eq!(written.len(), 2);
        assert_eq!(
            (&written[1]["reason"], &written[1]["count"]),
            (&json!("page-text"), &json!(1))
        );
        assert!(warnings(&[]).is_empty());
    }

    #[test]
    fn a_document_says_of_each_kind_of_warning_whether_it_stops_a_build() {
        let kinds = ["message-repeated", "page-text", "fallback_unused"];
        let written = warnings(&kinds.map(|kind| warning(kind, 3, None)));
        let stops: Vec<_> = written.iter().map(|kind| &kind["stopsBuild"]).collect();
        assert_eq!(stops, [&json!(false), &json!(true), &json!(false)]);
    }

    #[test]
    fn a_document_names_each_of_the_places_a_warning_is_about() {
        // A line for a reader names some of them.
        let places = ["a", "b", "c", "d", "e"].map(str::to_owned);
        let about = About::Places("also at".into(), places.into());
        assert_eq!(
            warnings(&[warning("message-repeated", 3, Some(about))])[0]["places"][0]["about"],
            "also at a, b, c, d, and e"
        );
    }

    #[test]
    fn what_the_build_says_in_a_sentence_has_a_reason_of_its_own() {
        let sentence = "the ja translation formats it";
        let warned = Warning {
            place: at(),
            reason: sentence.to_owned(),
            explained: None,
        };
        let said = |written: &Value| {
            [&written["reason"], &written["message"], &written["fix"]].map(Value::clone)
        };
        assert_eq!(
            said(&warnings(&[warned])[0]),
            [json!("build_warning"), json!(sentence), Value::Null]
        );
        let blocked = Blocking {
            place: at(),
            reason: sentence.to_owned(),
            explained: None,
        };
        let failure = within("sync", |context| {
            identity_failure(
                &IdentityFailure::Blocked(vec![blocked], Vec::new(), Box::default()),
                context,
                &[],
            )
        });
        assert_eq!(
            said(&failure.issues[0]),
            [json!("build_error"), json!(sentence), Value::Null]
        );
    }

    #[test]
    fn a_usage_failure_names_its_option_and_the_help_to_read() {
        let command = crate::table::find(&["registry", "update"]).unwrap();
        let mut misuse = Misuse::new(command, "Unknown option --bogus.".to_owned());
        misuse.reason = &reason::UNKNOWN_OPTION;
        misuse.option = Some("--bogus".to_owned());
        misuse.suggestion = Some("--force".to_owned());
        let failure = usage_failure(&misuse);
        assert_eq!(
            failure.document(),
            json!({
                "status": "action_required",
                "reason": "unknown_option",
                "message": "Unknown option --bogus.",
                "next": [{
                    "command": "intlify registry update --help",
                    "argv": ["intlify", "registry", "update", "--help"],
                    "when": "To see what the command takes",
                }],
                "data": { "option": "--bogus", "suggestion": "--force" },
                "issues": [],
                "retryable": false,
            })
        );
        assert_eq!(failure.exit_code(), 2);
        let plain = usage_failure(&Misuse::new(command, "Can't use x.".to_owned()));
        assert_eq!(
            (plain.reason.name, plain.data.len()),
            ("invalid_arguments", 0)
        );
    }

    #[test]
    fn a_configuration_failure_says_what_to_run() {
        let path = root().join("web.json");
        within("registry update", |context| {
            let missing = config_failure(
                &ConfigFailure::Read(path.clone(), io::ErrorKind::NotFound),
                context,
            );
            assert_eq!(missing.reason.name, "config_missing");
            assert_eq!(missing.data["path"], "web.json");
            // The file `init` writes has one profile, so it is not named.
            assert_eq!(
                commands(&missing),
                ["intlify init --cwd app --config web.json --target-locale <LOCALE>"]
            );
            for (failure, name) in [
                (
                    ConfigFailure::Read(path.clone(), io::ErrorKind::PermissionDenied),
                    "io_failed",
                ),
                (ConfigFailure::NotAFile(path.clone()), "invalid_config"),
                (ConfigFailure::TooLarge(path.clone()), "invalid_config"),
                (ConfigFailure::NotJson(path.clone()), "invalid_config"),
            ] {
                let failure = config_failure(&failure, context);
                assert_eq!(
                    (
                        failure.reason.name,
                        failure.data["path"].clone(),
                        failure.next.len()
                    ),
                    (name, json!("web.json"), 0)
                );
            }
            let shape = config_failure(
                &ConfigFailure::Shape(vec![
                    Problem {
                        field: "schemaVersion".to_owned(),
                        message: "a".to_owned(),
                    },
                    Problem {
                        field: String::new(),
                        message: "b".to_owned(),
                    },
                ]),
                context,
            );
            assert_eq!(shape.reason.name, "invalid_config");
            assert_eq!(
                shape.message,
                "Can't use the configuration file web.json. It has 2 problems."
            );
            assert_eq!(shape.details, ["A", "B"]);
            let one = config_failure(
                &ConfigFailure::Shape(vec![Problem {
                    field: String::new(),
                    message: "b".to_owned(),
                }]),
                context,
            );
            assert_eq!(
                one.message,
                "Can't use the configuration file web.json. It has 1 problem."
            );
            assert_eq!(
                shape.issues,
                [
                    json!({ "field": "schemaVersion", "reason": "invalid_value", "message": "a" }),
                    json!({ "field": "", "reason": "invalid_value", "message": "b" }),
                ]
            );
            let ids = vec!["app".to_owned(), "-web".to_owned()];
            let required = config_failure(&ConfigFailure::ProfileRequired(ids.clone()), context);
            assert_eq!(required.reason.name, "profile_required");
            assert_eq!(required.data["profiles"], json!(["app", "-web"]));
            assert_eq!(
                commands(&required),
                [
                    "intlify registry update --cwd app --config web.json --profile app",
                    "intlify registry update --cwd app --config web.json --profile=-web",
                ]
            );
            assert_eq!(required.next[0].when, "To use the profile app");
            let unknown =
                config_failure(&ConfigFailure::UnknownProfile("x".to_owned(), ids), context);
            assert_eq!(
                (
                    unknown.reason.name,
                    unknown.data["profile"].clone(),
                    unknown.next.len()
                ),
                ("unknown_profile", json!("x"), 2)
            );
        });
    }

    #[test]
    fn an_identity_failure_names_its_reason_and_how_to_recover() {
        let dir = root().join(".intlify").join("registry");
        within("registry update", |context| {
            let missing =
                identity_failure(&IdentityFailure::Uninitialized(dir.clone()), context, &[]);
            assert_eq!(
                (missing.reason.name, missing.data["path"].clone()),
                ("registry_missing", json!(".intlify/registry"))
            );
            // The one there was comes first: a new one gives every message a
            // new ID, which no translation applies to.
            assert_eq!(
                commands(&missing),
                [
                    "intlify registry update --cwd app --config web.json --profile web",
                    "intlify registry init --cwd app --config web.json --profile web",
                ]
            );
            assert!(missing.next[0].when.starts_with(
                "If the project had one, after putting .intlify back, such as from version control"
            ));
            assert!(missing.next[1].when.starts_with("Only if it never had one"));
            let exists = identity_failure(
                &IdentityFailure::AlreadyInitialized(dir.clone()),
                context,
                &[],
            );
            assert_eq!(exists.reason.name, "registry_exists");
            assert_eq!(
                commands(&exists),
                ["intlify registry update --cwd app --config web.json --profile web"]
            );
            for (failure, name) in [
                (
                    IdentityFailure::Choice(ChoiceFailure::NoEntry("0a1b".to_owned())),
                    "choice_not_taken",
                ),
                (
                    IdentityFailure::Inventory(intlify_authoring::AdmissionFailure::OwnerMismatch),
                    "inventory_not_admitted",
                ),
            ] {
                let failure = identity_failure(&failure, context, &[]);
                assert_eq!((failure.reason.name, failure.next.len()), (name, 0));
            }
            let mismatch = identity_failure(
                &IdentityFailure::Inventory(intlify_authoring::AdmissionFailure::BasisMismatch),
                context,
                &[],
            );
            // The one that loses nothing comes first.
            assert_eq!(
                commands(&mismatch),
                [
                    "intlify registry update --cwd app --config web.json --profile web",
                    "intlify registry init --cwd app --config web.json --profile web",
                    "intlify registry update --cwd app --config web.json --profile web",
                ]
            );
            assert_eq!(
                mismatch.next[0].when,
                "After giving each profile the `projectId` and `defaultSourceLocale` the registry was made with"
            );
            assert!(mismatch.next[1]
                .when
                .starts_with("Only when `projectId` and `defaultSourceLocale` did not change"));
            assert_eq!(mismatch.next[2].when, mismatch.next[1].when);
            assert_eq!(mismatch.note, None);
            let other = identity_failure(
                &IdentityFailure::Restore(intlify_local_host::host::RestoreFailure::OtherBinding),
                context,
                &[],
            );
            assert_eq!(other.reason.name, "registry_does_not_fit");
            assert_eq!(
                other.next[0].when,
                "After giving each profile the `projectId` and `selectionScope` the registry was made with"
            );
            assert!(other.next[1]
                .when
                .starts_with("Only when `projectId` and `selectionScope` did not change"));
        });
    }

    #[test]
    fn each_failure_of_the_registry_has_its_reason() {
        within("registry update", |context| {
            for (failure, name) in [
                (
                    IdentityFailure::State(StateFailure::Exists),
                    "registry_unreadable",
                ),
                (
                    IdentityFailure::Unsaved(StateFailure::Io(
                        root().join(STATE_DIR),
                        std::io::ErrorKind::PermissionDenied,
                    )),
                    "io_failed",
                ),
                (
                    IdentityFailure::Capture(CaptureFailure::TooMany {
                        found: 4097,
                        most: 4096,
                        within: vec![("src".to_owned(), 4097)],
                    }),
                    "sources_not_captured",
                ),
                (
                    IdentityFailure::Analysis(AnalysisFailure::Context),
                    "analysis_failed",
                ),
                (
                    IdentityFailure::Derive(
                        "src/app.ts".to_owned(),
                        intlify_local_host::host::DeriveFailure::NotText,
                    ),
                    "edit_not_derived",
                ),
            ] {
                let failure = identity_failure(&failure, context, &[]);
                assert_eq!(
                    (failure.reason.name, failure.exit_code(), failure.next.len()),
                    (name, 1, 0)
                );
            }
        });
    }

    #[test]
    fn a_project_past_a_bound_of_the_analysis_is_told_so_once() {
        within("registry update", |context| {
            let limit = AnalysisFailure::Producer(ProducerFailure::ScopeLimit {
                kind: AuthoringLimitKind::Declarations,
                found: 17_000,
            });
            let failure = identity_failure(&IdentityFailure::Analysis(limit), context, &[]);
            assert!(
                failure.message.starts_with(
                    "Failed to analyze the sources: there are 17000 messages, and a project may have 16384; "
                ),
                "{}",
                failure.message
            );
        });
    }

    #[test]
    fn every_file_whose_name_stops_a_command_is_told() {
        within("registry update", |context| {
            let capture = CaptureFailure::UnitNames(vec![
                "src/a\\b.ts".to_owned(),
                "src/tab\t.ts".to_owned(),
            ]);
            let failure = identity_failure(&IdentityFailure::Capture(capture), context, &[]);
            assert_eq!(
                failure.message,
                "Couldn't read the sources: the names of source files hold a control character, a `\\`, or bytes that are not UTF-8, which the registry cannot keep; rename them."
            );
            assert_eq!(failure.details, ["src/a\\b.ts", "src/tab\\t.ts"]);
            assert_eq!(
                failure.document()["data"]["paths"],
                json!(["src/a\\b.ts", "src/tab\t.ts"])
            );
            let capture = CaptureFailure::SameUnits(vec![(
                "src/caf\u{e9}.ts".to_owned(),
                "src/cafe\u{301}.ts".to_owned(),
            )]);
            let failure = identity_failure(&IdentityFailure::Capture(capture), context, &[]);
            assert_eq!(
                failure.details,
                ["src/caf\\u{e9}.ts and src/cafe\\u{301}.ts"]
            );
            assert_eq!(
                failure.document()["data"]["paths"],
                json!(["src/caf\u{e9}.ts", "src/cafe\u{301}.ts"])
            );
        });
    }

    #[test]
    fn a_registry_another_command_updated_meanwhile_is_no_reason_to_give_up() {
        within("registry confirm", |context| {
            for (failure, message, when) in [
                (
                    IdentityFailure::Unsaved(StateFailure::Overtaken),
                    "Couldn't update the identity registry. Another command updated it meanwhile, so this one wrote nothing.",
                    "To update it as it is now",
                ),
                (
                    IdentityFailure::State(StateFailure::Overtaken),
                    "Couldn't read the identity registry. Another command updated it meanwhile.",
                    "To read it as it is now",
                ),
            ] {
                let failure = identity_failure(&failure, context, &[]);
                let document = failure.document();
                assert_eq!(document["reason"], "registry_changed");
                assert_eq!(document["retryable"], true);
                assert_eq!(document["message"], message);
                assert_eq!(
                    commands(&failure),
                    ["intlify registry confirm --cwd app --config web.json --profile web"]
                );
                assert_eq!(failure.next[0].when, when);
            }
        });
    }

    #[test]
    fn a_registry_an_earlier_version_wrote_is_made_anew() {
        let path = root().join(STATE_DIR).join("current.json");
        within("registry update", |context| {
            let failure = IdentityFailure::State(StateFailure::Outdated(path.clone()));
            let failure = identity_failure(&failure, context, &[]);
            assert_eq!(failure.reason.name, "registry_outdated");
            assert_eq!(
                failure.message,
                "Can't use the identity registry. .intlify/registry/current.json has the form an earlier version of Intlify wrote, which is read no more."
            );
            assert_eq!(
                commands(&failure),
                [
                    "intlify registry init --cwd app --config web.json --profile web",
                    "intlify registry update --cwd app --config web.json --profile web",
                ]
            );
            assert_eq!(
                failure.next[0].when,
                "After removing .intlify/registry: every message gets a new ID, which no translation applies to"
            );
        });
    }

    #[test]
    fn a_registry_that_would_hold_more_ids_than_it_may_is_made_anew() {
        within("registry update", |context| {
            let full = HostFailure::Unadmissible(IdentityAdmissionFailure::Limit(
                IdentityLimitKind::Entries,
            ));
            let full = identity_failure(&IdentityFailure::Host(full), context, &[]);
            assert_eq!(full.reason.name, "host_refused");
            assert_eq!(
                full.message,
                "Couldn't update the identity registry. It would hold more IDs than the 65536 the registry may keep, those of messages that are gone included."
            );
            assert_eq!(
                commands(&full),
                [
                    "intlify registry init --cwd app --config web.json --profile web",
                    "intlify registry update --cwd app --config web.json --profile web",
                ]
            );
            assert_eq!(
                full.next[0].when,
                "After removing .intlify/registry: every message gets a new ID, which no translation applies to"
            );
        });
    }

    #[test]
    fn a_registry_that_is_not_as_intlify_wrote_it_is_put_back() {
        use intlify_authoring::AdmissionFailure;
        use intlify_authoring_identity::RetainedSourceFailure;
        use intlify_local_host::host::RestoreFailure;

        let at = root().join(STATE_DIR);
        within("status", |context| {
            for (failure, name) in [
                (
                    IdentityFailure::State(StateFailure::Unreadable(at.clone(), "a merge")),
                    "registry_unreadable",
                ),
                (
                    IdentityFailure::Inventory(AdmissionFailure::Integrity),
                    "inventory_not_admitted",
                ),
                (
                    IdentityFailure::RetainedSources(RetainedSourceFailure::Duplicate),
                    "sources_not_retained",
                ),
                (
                    IdentityFailure::Restore(RestoreFailure::Step),
                    "registry_does_not_fit",
                ),
            ] {
                let failure = identity_failure(&failure, context, &[]);
                assert_eq!((failure.reason.name, failure.exit_code()), (name, 1));
                assert_eq!(
                    commands(&failure),
                    [
                        "intlify registry update --cwd app --config web.json --profile web",
                        "intlify registry init --cwd app --config web.json --profile web",
                        "intlify registry update --cwd app --config web.json --profile web"
                    ],
                    "{name}"
                );
                assert_eq!(
                    failure.next[0].when,
                    "After putting .intlify back as it was before a merge, an editor, or a formatter broke it, such as from version control, which loses the IDs and translations made since, and those of the other side of a merge"
                );
                let anew = "Only when no copy from before is left, after removing .intlify/registry: every message gets a new ID, which no translation applies to";
                assert_eq!(
                    (&*failure.next[1].when, &*failure.next[2].when),
                    (anew, anew)
                );
            }
        });
    }

    #[test]
    fn the_record_of_what_is_put_off_stays_where_the_rest_is_put_back() {
        let root = tempfile::tempdir().unwrap();
        let record = root.path().join(RECORD);
        std::fs::create_dir_all(record.parent().unwrap()).unwrap();
        std::fs::write(&record, "").unwrap();
        within("status", |context| {
            let context = Context {
                root: root.path(),
                ..*context
            };
            let damaged = IdentityFailure::State(StateFailure::Unreadable(record, "a merge"));
            let failure = identity_failure(&damaged, &context, &[]);
            assert!(
                failure.next[0].when.starts_with(
                    "After putting all of .intlify but .intlify/deferred back as it was "
                ),
                "{}",
                failure.next[0].when
            );
        });
    }

    #[test]
    fn a_record_that_cannot_be_written_says_which_and_what_to_run_then() {
        within("defer", |context| {
            let record = || root().join(RECORD);
            let denied = crate::deferred::RecordFailure::Unwritten(
                record(),
                io::ErrorKind::PermissionDenied,
            );
            let failure = identity_failure(&IdentityFailure::Undeferred(denied), context, &[]);
            assert_eq!((failure.reason.name, failure.exit_code()), ("io_failed", 1));
            assert_eq!(
                failure.message,
                "Couldn't defer anything: cannot write .intlify/deferred/places.jsonl: permission denied."
            );
            assert_eq!(failure.data["path"], RECORD);
            assert_eq!(
                commands(&failure),
                ["intlify defer --cwd app --config web.json --profile web"]
            );
            assert_eq!(failure.next[0].when, "Once that file can be written");
            let busy = IdentityFailure::Undeferred(crate::deferred::RecordFailure::InUse(record()));
            assert_eq!(
                identity_failure(&busy, context, &[]).message,
                "Couldn't defer anything: another command goes on writing .intlify/deferred/places.jsonl."
            );
        });
    }

    #[test]
    fn more_choices_than_one_update_confirms_are_made_after_a_part_of_the_change() {
        within("registry confirm", |context| {
            let failure = identity_failure(
                &IdentityFailure::Choice(ChoiceFailure::TooMany(300)),
                context,
                &[],
            );
            assert_eq!(
                (failure.reason.name, &*failure.message),
                (
                    "choice_not_taken",
                    "Can't take the choices: 300 choices are named, more than the 256 one update confirms, so nothing was updated."
                )
            );
            assert_eq!(
                commands(&failure),
                ["intlify registry update --cwd app --config web.json --profile web"]
            );
            assert_eq!(failure.next[0].when, PART_BACK);
        });
    }

    #[test]
    fn an_update_of_too_much_is_run_again_after_a_part_of_it() {
        within("registry update", |context| {
            let failure = identity_failure(&IdentityFailure::TooMuchChanged(None), context, &[]);
            assert_eq!(
                (failure.reason.name, failure.exit_code()),
                ("host_refused", 1)
            );
            assert!(failure.message.ends_with(
                "Too much changed since the last update for one update to record: update after each part of the change."
            ));
            assert!(failure.data.is_empty());
            let most = crate::identity::MostChanged {
                unit: "src/app.ts".to_owned(),
                places: 400,
                recorded: Some(327),
            };
            let named =
                identity_failure(&IdentityFailure::TooMuchChanged(Some(most)), context, &[]);
            assert!(named.message.ends_with(
                "Too much changed since the last update for one update to record, the most of it in src/app.ts, where 400 places changed, of which one update records 327 at most: update after each part of the change."
            ));
            assert_eq!(named.data["path"], "src/app.ts");
            assert_eq!(commands(&named), commands(&failure));
            assert_eq!(
                commands(&failure),
                ["intlify registry update --cwd app --config web.json --profile web"]
            );
            assert!(failure.next[0]
                .when
                .starts_with("After putting part of the change back"));
        });
    }

    #[test]
    fn a_choice_is_not_named_again_after_a_part_of_too_much_is_put_back() {
        // The part may be above the place it names.
        let own = ["--allocate", "src/app.ts:4:14"].map(str::to_owned);
        within("registry confirm", |context| {
            let context = Context {
                own: &own,
                scope: &WHOLE,
                ..*context
            };
            let failure = identity_failure(&IdentityFailure::TooMuchChanged(None), &context, &[]);
            assert_eq!(
                commands(&failure),
                ["intlify registry update --cwd app --config web.json --profile web"]
            );
        });
    }

    #[test]
    fn a_blocked_command_shows_every_kind_of_its_diagnostics_whole() {
        // More kinds than a list shows before it counts the rest.
        let items: Vec<Blocking> = (1..=7)
            .map(|kind| Blocking {
                place: Place { line: kind, ..at() },
                reason: format!("code-{kind}"),
                explained: Some(Explained {
                    about: None,
                    meaning: "It is wrong.".to_owned(),
                    fix: "Fix it.".to_owned(),
                }),
            })
            .collect();
        let blocked = IdentityFailure::Blocked(items, Vec::new(), Box::default());
        let failure = within("registry update", |context| {
            identity_failure(&blocked, context, &[])
        });
        let onward = Onward::from(&failure.found, &[]);
        let shown = crate::text::error(&failure, Form::WHOLE, None, &onward);
        for kind in 1..=7 {
            assert!(
                shown.contains(&format!("\n  code-{kind}: It is wrong.\n  fix: Fix it.\n")),
                "{shown}"
            );
        }
        assert!(!shown.contains("more; to see them all"), "{shown}");
        assert_eq!(failure.issues.len(), 7);
    }

    #[test]
    fn a_blocked_command_lists_each_diagnostic_as_an_issue() {
        let explained = || {
            Some(Explained {
                about: None,
                meaning: "It is computed.".to_owned(),
                fix: "Write a message.".to_owned(),
            })
        };
        let failure = within("sync", |context| {
            identity_failure(
                &IdentityFailure::Blocked(
                    vec![Blocking {
                        place: at(),
                        reason: "sink-value-dynamic".to_owned(),
                        explained: explained(),
                    }],
                    vec![Warning {
                        place: at(),
                        reason: "intent-value-unfollowed".to_owned(),
                        explained: explained(),
                    }],
                    Box::default(),
                ),
                context,
                &[],
            )
        });
        assert_eq!(failure.reason.name, "blocking_diagnostics");
        assert_eq!(failure.issues.len(), 1);
        assert_eq!(failure.issues[0]["reason"], "sink-value-dynamic");
        assert_eq!(failure.warnings[0]["reason"], "intent-value-unfollowed");
        // The command that stopped runs again after the fix.
        assert_eq!(
            commands(&failure),
            ["intlify sync --cwd app --config web.json --profile web"]
        );
        assert_eq!(failure.next[0].when, "After fixing each issue");
        assert_eq!(failure.exit_code(), 1);
        // A confirmation runs again with its choices.
        let (root, options) = (root(), options());
        let own = ["--allocate".to_owned(), "src/app.ts:3:25".to_owned()];
        let stopping = vec![crate::test_support::blocking(
            "sink-value-dynamic",
            "src/app.ts",
            1,
        )];
        let confirm = identity_failure(
            &IdentityFailure::Blocked(stopping, Vec::new(), Box::default()),
            &Context {
                words: "registry confirm",
                root: &root,
                config: &root.join("web.json"),
                options: &options,
                located: &[],
                own: &own,
                scope: &WHOLE,
            },
            &[],
        );
        assert_eq!(
            commands(&confirm),
            ["intlify registry confirm --allocate src/app.ts:3:25 --cwd app --config web.json --profile web"]
        );
    }

    #[test]
    fn a_part_that_nothing_in_it_stops_names_the_files_that_do_with_the_options() {
        let blocked = Blocking {
            place: at(),
            reason: "text-assembled".to_owned(),
            explained: None,
        };
        let stopped = |path: &str| {
            let scope = Scope::of(&[path], None);
            let failure =
                IdentityFailure::Blocked(vec![blocked.clone()], Vec::new(), Box::default());
            within("status", |context| {
                let context = Context {
                    scope: &scope,
                    ..*context
                };
                identity_failure(&failure, &context, &[])
            })
        };
        let options = "--cwd app --config web.json --profile web";
        assert_eq!(
            commands(&stopped("src/other.ts")),
            [format!("intlify status --path src/app.ts {options}")]
        );
        assert_eq!(
            commands(&stopped("src/app.ts")),
            [format!("intlify status {options}")]
        );
    }

    #[test]
    fn a_profile_to_choose_keeps_the_choices_of_a_confirmation() {
        let (root, located) = (root(), located());
        let own = ["--allocate".to_owned(), "src/app.ts:3:25".to_owned()];
        let failure = config_failure(
            &ConfigFailure::ProfileRequired(vec!["app".to_owned(), "web".to_owned()]),
            &Context {
                words: "registry confirm",
                root: &root,
                config: &root.join("web.json"),
                options: &[],
                located: &located,
                own: &own,
                scope: &WHOLE,
            },
        );
        assert_eq!(
            commands(&failure),
            [
                "intlify registry confirm --allocate src/app.ts:3:25 --cwd app --config web.json --profile app",
                "intlify registry confirm --allocate src/app.ts:3:25 --cwd app --config web.json --profile web",
            ]
        );
    }

    #[test]
    fn a_path_has_slashes_between_its_parts() {
        let root = root();
        let context = Context {
            words: "sync",
            root: &root,
            config: &root.join("web.json"),
            options: &[],
            located: &[],
            own: &[],
            scope: &WHOLE,
        };
        assert_eq!(
            context.path(&root.join(".intlify").join("work-set.json")),
            ".intlify/work-set.json"
        );
        // Elsewhere than on Windows, a backslash belongs to the name.
        #[cfg(not(windows))]
        assert_eq!(
            context.path(&root.join("web\\config.json")),
            "web\\config.json"
        );
        #[cfg(windows)]
        assert_eq!(
            context.path(&root.join("web\\config.json")),
            "web/config.json"
        );
    }

    #[test]
    fn messages_declared_no_more_are_named_with_what_to_mend() {
        let context = Context {
            words: "registry update",
            root: &root(),
            config: &root().join("web.json"),
            options: &["--profile".to_owned(), "web".to_owned()],
            located: &[],
            own: &[],
            scope: &WHOLE,
        };
        let message = |id: &str| Undeclared {
            id: id.to_owned(),
            place: at(),
            others: Vec::new(),
        };
        let failed = |messages: Vec<Undeclared>| {
            identity_failure(&IdentityFailure::Undeclared(messages), &context, &[])
        };
        let undeclared = |ids: &[&str]| failed(ids.iter().map(|id| message(id)).collect());
        let one = undeclared(&["0a1b"]);
        assert_eq!(one.reason.name, "declaration_missing");
        assert_eq!(one.exit_code(), 2);
        assert_eq!(
            one.message,
            "Couldn't update the identity registry. 1 message is declared no more, but its text is still there."
        );
        assert_eq!(one.details, ["src/app.ts:3:25  'Team inbox'\n  0a1b"]);
        assert_eq!(
            one.data["messages"],
            json!([{ "id": "0a1b", "place": place(&at()), "others": [] }])
        );
        // Its text may be what another string holds.
        let several = failed(vec![Undeclared {
            others: vec![at(), at()],
            ..message("0a1b")
        }]);
        assert_eq!(several.message, one.message);
        assert_eq!(
            several.details,
            ["src/app.ts:3:25  'Team inbox'\n  0a1b\n  or at src/app.ts:3:25 and src/app.ts:3:25"]
        );
        assert_eq!(
            several.data["messages"][0]["others"],
            json!([place(&at()), place(&at())])
        );
        assert_eq!(commands(&one), ["intlify registry update --profile web"]);
        assert!(one.next[0]
            .when
            .starts_with("After mending what broke each, "));
        // No choice is named again, whose place mending may move.
        let choices = ["--allocate".to_owned(), "src/app.ts:9:3".to_owned()];
        let confirmed = identity_failure(
            &IdentityFailure::Undeclared(vec![message("0a1b")]),
            &Context {
                words: "registry confirm",
                own: &choices,
                ..context
            },
            &[],
        );
        assert_eq!(commands(&confirmed), commands(&one));
        assert_eq!(
            undeclared(&["0a1b", "2c3d"]).message,
            "Couldn't update the identity registry. 2 messages are declared no more, but their text is still there."
        );
        // A reader is shown the first of many, and a script all of them.
        let many = undeclared(&["a", "b", "c", "d", "e", "f", "g"]);
        let all = Next::of("status", &["--json".to_owned()], "to see them all");
        let onward = Onward::from(&many.found, &[]);
        let shown = crate::text::error(&many, Form::WHOLE, Some(&all), &onward);
        assert_eq!(
            shown.matches("  src/app.ts:3:25  'Team inbox'\n").count(),
            SHOWN
        );
        assert!(
            shown.contains(
                "\n    e\n  and 2 more; to see them all, run:\n    intlify status --json\n"
            ),
            "{shown}"
        );
        assert_eq!(many.data["messages"].as_array().map(Vec::len), Some(7));
    }

    #[test]
    fn an_update_stopped_at_a_choice_says_what_is_commented_out() {
        let context = Context {
            words: "registry update",
            root: &root(),
            config: &root().join("web.json"),
            options: &[],
            located: &[],
            own: &[],
            scope: &WHOLE,
        };
        let stopped = |commented: Vec<(Place, String)>| {
            let item = Unestablished::Declaration(at(), "why".to_owned(), vec![]);
            identity_failure(
                &IdentityFailure::Unresolved(vec![item], commented),
                &context,
                &[],
            )
        };
        let failure = stopped(vec![(at(), "0a1b".to_owned())]);
        assert_eq!(
            failure.document()["message"],
            "Couldn't update the identity registry. 1 declaration needs an ID chosen. 1 message is commented out, at src/app.ts:3:25: if it is to come back, uncomment it first, which keeps its ID and its translations."
        );
        assert_eq!(
            failure.data["commentedOut"],
            json!([{ "id": "0a1b", "place": place(&at()) }])
        );
        assert_eq!(stopped(Vec::new()).data["commentedOut"], json!([]));
        // Three of the places are named, and each is in the document.
        let many = stopped(vec![(at(), "0a1b".to_owned()); 4]);
        let message = many.document()["message"].to_string();
        assert!(
            message.contains(
                " 4 messages are commented out, at src/app.ts:3:25, src/app.ts:3:25, src/app.ts:3:25, and 1 more place: "
            ),
            "{message}"
        );
        assert_eq!(many.data["commentedOut"].as_array().map(Vec::len), Some(4));
    }

    #[test]
    fn the_command_that_takes_one_of_several_candidates_says_which() {
        let candidate = |id: &str, text: &str| Candidate {
            id: id.to_owned(),
            text: text.to_owned(),
            same: text == at().text,
            removed: None,
        };
        let several = vec![
            candidate("0a1b", "'Team inbox'"),
            candidate("2c3d", "'Archive'"),
        ];
        let items = vec![
            Unestablished::Declaration(at(), "why".to_owned(), several),
            Unestablished::Declaration(Place { line: 9, ..at() }, "why".to_owned(), vec![]),
        ];
        let failure = identity_failure(
            &IdentityFailure::Unresolved(items, Vec::new()),
            &Context {
                words: "registry update",
                root: &root(),
                config: &root().join("web.json"),
                options: &[],
                located: &[],
                own: &[],
                scope: &WHOLE,
            },
            &[],
        );
        assert_eq!(
            commands(&failure)[0],
            "intlify registry confirm --continue src/app.ts:3:25 --from 0a1b --allocate src/app.ts:9:25"
        );
        assert_eq!(
            failure.next[0].when,
            "To keep each candidate ID (where there are several, the one with the same text, or else the only one left), which keeps its translations, and give the other declarations new IDs"
        );
    }

    #[test]
    fn a_stopped_update_lists_each_command_that_settles_it() {
        let candidate = |id: &str, removed: Option<&str>| Candidate {
            id: id.to_owned(),
            text: "'Team inbox'".to_owned(),
            same: true,
            removed: removed.map(crate::test_support::former),
        };
        let items = vec![
            Unestablished::Declaration(
                at(),
                "moved".to_owned(),
                vec![candidate("0a1b", Some("src/app.ts:1:1"))],
            ),
            Unestablished::Entry("0a1b".to_owned(), "moved".to_owned()),
        ];
        let failure = identity_failure(
            &IdentityFailure::Unresolved(items, Vec::new()),
            &Context {
                words: "registry update",
                root: &root(),
                config: &root().join("web.json"),
                options: &[],
                located: &[],
                own: &[],
                scope: &WHOLE,
            },
            &[],
        );
        assert_eq!(failure.reason.name, "identity_choice_required");
        assert_eq!(failure.exit_code(), 2);
        assert_eq!(
            failure.message,
            "Couldn't update the identity registry. 1 declaration needs an ID chosen."
        );
        assert_eq!(failure.note.as_deref(), Some("Otherwise, undo the edit."));
        // Each item's later lines are indented as a detail's are.
        assert!(
            failure.details[0].starts_with("src/app.ts:3:25  'Team inbox'\n  moved\n  "),
            "{:?}",
            failure.details
        );
        assert!(!failure.details.iter().any(|item| item.contains("\n    ")));
        assert_eq!(
            failure.data["declarations"][0]["candidates"][0],
            json!({ "id": "0a1b", "text": "'Team inbox'", "removedFrom": "src/app.ts:1:1" })
        );
        assert_eq!(
            failure.data["ids"],
            json!([{ "id": "0a1b", "reason": "moved" }])
        );
        assert_eq!(failure.data["refused"], json!([]));
        assert_eq!(
            commands(&failure),
            [
                "intlify registry confirm --continue src/app.ts:3:25 --from 0a1b",
                "intlify registry confirm --allocate src/app.ts:3:25",
            ]
        );
        assert_eq!(
            failure.next[0].when,
            "To keep each candidate ID, which keeps its translations"
        );
        assert_eq!(
            failure.next[1].when,
            "To give each declaration a new ID, which starts without translations"
        );
        // It is the first command, but for what each is given.
        assert_eq!(
            failure.next[1].instead.as_deref(),
            Some("run that command with --allocate <PLACE> in place of each --continue <PLACE> and its --from")
        );
        // Several candidates: the command has the place of each declaration,
        // and the ID to keep is chosen for each.
        let several = vec![Unestablished::Declaration(
            at(),
            "replaced".to_owned(),
            vec![candidate("0a1b", None), candidate("2c3d", None)],
        )];
        let options = ["--profile".to_owned(), "web".to_owned()];
        let choose = |choices: &[Choice]| {
            identity_failure(
                &IdentityFailure::Unresolved(several.clone(), Vec::new()),
                &Context {
                    words: "registry update",
                    root: &root(),
                    config: &root().join("web.json"),
                    options: &options,
                    located: &[],
                    own: &[],
                    scope: &WHOLE,
                },
                choices,
            )
        };
        let chosen = choose(&[]);
        assert_eq!(
            chosen.next[0].argv,
            [
                "intlify",
                "registry",
                "confirm",
                "--profile",
                "web",
                "--continue",
                "src/app.ts:3:25",
                "--from",
                "<ID>"
            ]
        );
        // Each placeholder is written as it is, to be replaced.
        assert_eq!(
            commands(&chosen)[0],
            "intlify registry confirm --profile web --continue src/app.ts:3:25 --from <ID>"
        );
        assert_eq!(
            chosen.next[0].when,
            "To keep candidate IDs, which keeps their translations, with one in place of each <ID>, or with --allocate <PLACE> for a declaration that keeps none"
        );
        // A refused choice is named, and the update runs without it.
        let refused = choose(&[Choice {
            place: "src/app.ts:3:25".to_owned(),
            kind: ChoiceKind::Allocate,
            reason: None,
        }]);
        assert_eq!(refused.data["refused"], json!(["src/app.ts:3:25"]));
        assert_eq!(refused.details.len(), 1);
        assert!(refused.details[0].ends_with(
            "'Team inbox'\n  the choice for it was not taken, so the commands below leave it out"
        ));
        assert_eq!(
            commands(&refused),
            ["intlify registry update --profile web"]
        );
        assert_eq!(
            refused.next[0].when,
            "To update without the choices that were not taken"
        );
        // More choices than one confirmation takes are counted, not offered.
        let many: Vec<Unestablished> = (1..=crate::limits::CONFIRMATIONS + 1)
            .map(|line| {
                Unestablished::Declaration(
                    Place { line, ..at() },
                    "moved".to_owned(),
                    vec![candidate(&format!("{line:032x}"), None)],
                )
            })
            .collect();
        let crowded = identity_failure(
            &IdentityFailure::Unresolved(many, Vec::new()),
            &Context {
                words: "registry update",
                root: &root(),
                config: &root().join("web.json"),
                options: &[],
                located: &[],
                own: &[],
                scope: &WHOLE,
            },
            &[],
        );
        assert_eq!(
            crowded.data["tooManyChoices"],
            json!(crate::limits::CONFIRMATIONS + 1)
        );
        assert_eq!(
            crowded.message,
            "Couldn't update the identity registry. 257 declarations need an ID chosen. Choosing for each takes 257 choices, more than the 256 one update confirms."
        );
        assert_eq!(commands(&crowded), ["intlify registry update"]);
        assert_eq!(
            crowded.next[0].when,
            "After putting part of the change back as it was, to bring in again after the update"
        );
    }

    /// An update that stopped at a declaration in each file of `each`, with
    /// the IDs it may have had, each by whether its text is the same.
    fn stopped_at(each: &[(&str, &[(&str, bool)])]) -> Failure {
        let candidate = |(id, same): &(&str, bool)| Candidate {
            id: (*id).to_owned(),
            text: "'Team inbox'".to_owned(),
            same: *same,
            removed: None,
        };
        let items = each.iter().map(|(path, ids)| {
            let path = (*path).to_owned();
            let candidates = ids.iter().map(candidate).collect();
            Unestablished::Declaration(Place { path, ..at() }, "why".to_owned(), candidates)
        });
        let failure = IdentityFailure::Unresolved(items.collect(), Vec::new());
        within("registry update", |context| {
            identity_failure(&failure, context, &[])
        })
    }

    #[test]
    fn what_is_left_to_choose_is_each_declaration_with_several_ids_to_keep() {
        let failure = stopped_at(&[
            ("src/a.ts", &[("0a1b", true)]),
            ("src/b.ts", &[("2c3d", false), ("4e5f", false)]),
        ]);
        assert_eq!(failure.details.len(), 2);
        assert!(
            failure.next[0].line().ends_with(
                " --continue src/a.ts:3:25 --from 0a1b --continue src/b.ts:3:25 --from <ID>"
            ),
            "{:?}",
            commands(&failure)
        );
        let [open] = failure.brief.as_slice() else {
            panic!("{:?}", failure.brief);
        };
        assert!(open.starts_with("src/b.ts:3:25  "), "{open}");
    }

    #[test]
    fn what_needs_an_id_is_told_in_brief_with_the_first_of_its_candidates() {
        let ids = ["0a", "1b", "2c", "3d", "4e"].map(|id| (id, true));
        let named = |told: &[String]| -> Vec<usize> {
            let each = told.iter();
            each.map(|told| told.matches("the edit replaced ").count())
                .collect()
        };
        let failure = stopped_at(&[("src/a.ts", &ids), ("src/b.ts", &ids[..2])]);
        assert_eq!(named(&failure.details), [5, 2]);
        assert_eq!(named(&failure.brief), [3, 2]);
        let all = "intlify registry update --cwd app --config web.json --profile web --json";
        assert!(failure.brief[0].ends_with(&format!("\n  and 2 more, which `{all}` names")));
        assert_eq!(failure.brief[1], failure.details[1]);
        // So is each where no command names those that are left to choose.
        let many = vec![("src/a.ts", &ids[..]); crate::limits::CONFIRMATIONS + 1];
        let failure = stopped_at(&many);
        assert_eq!(commands(&failure).len(), 1);
        assert_eq!(named(&failure.details), vec![5; many.len()]);
        assert_eq!(named(&failure.brief), vec![3; many.len()]);
    }

    #[test]
    fn a_new_id_for_each_is_named_by_its_command_where_none_is_kept() {
        let failure = stopped_at(&[("src/a.ts", &[]), ("src/b.ts", &[])]);
        let [allocate] = failure.next.as_slice() else {
            panic!("{:?}", commands(&failure));
        };
        assert!(
            allocate
                .line()
                .ends_with(" --allocate src/a.ts:3:25 --allocate src/b.ts:3:25"),
            "{}",
            allocate.line()
        );
        assert_eq!(allocate.instead, None);
    }

    #[test]
    fn a_refused_choice_comes_before_what_is_left_to_choose() {
        let candidate = |id: &str| Candidate {
            id: id.to_owned(),
            text: "'Archive'".to_owned(),
            same: false,
            removed: None,
        };
        let stopped = |path: &str, ids: &[&str]| {
            let candidates = ids.iter().map(|id| candidate(id)).collect();
            let path = path.to_owned();
            Unestablished::Declaration(Place { path, ..at() }, "why".to_owned(), candidates)
        };
        let items = vec![
            stopped("src/a.ts", &[]),
            stopped("src/b.ts", &["0a1b", "2c3d"]),
            stopped("src/caf\u{e9}.ts", &["0a1b", "2c3d"]),
        ];
        let refused = [Choice {
            // As some file systems spell it.
            place: "src/cafe\u{301}.ts:3:25".to_owned(),
            kind: ChoiceKind::Allocate,
            reason: None,
        }];
        let failure = identity_failure(
            &IdentityFailure::Unresolved(items, Vec::new()),
            &Context {
                words: "registry confirm",
                root: &root(),
                config: &root().join("web.json"),
                options: &[],
                located: &[],
                own: &[],
                scope: &WHOLE,
            },
            &refused,
        );
        let places = |items: &[String]| -> Vec<String> {
            let places = items.iter().map(|item| item.split("  ").next().unwrap());
            places.map(str::to_owned).collect()
        };
        // The first takes a new ID, and the second one of several.
        assert_eq!(
            places(&failure.details),
            ["src/caf\u{e9}.ts:3:25", "src/a.ts:3:25", "src/b.ts:3:25"]
        );
        assert_eq!(
            places(&failure.brief),
            ["src/caf\u{e9}.ts:3:25", "src/b.ts:3:25"]
        );
        assert_eq!(failure.details[0], failure.brief[0]);
        let not_taken = "\n  the choice for it was not taken, so the commands below leave it out";
        assert!(failure.brief[0].ends_with(not_taken), "{:?}", failure.brief);
        assert!(!failure.brief[1].contains(not_taken), "{:?}", failure.brief);
    }

    #[test]
    fn what_a_choice_was_not_taken_for_is_told_in_brief_too() {
        let candidate = |id: u32| Candidate {
            id: format!("{id:032x}"),
            text: "'Team inbox'".to_owned(),
            same: false,
            removed: None,
        };
        let candidates = (0..5).map(candidate).collect();
        let item = Unestablished::Declaration(at(), "why".to_owned(), candidates);
        let refused = Choice {
            place: at().location(),
            kind: ChoiceKind::Allocate,
            reason: None,
        };
        let failure = within("registry confirm", |context| {
            let failure = IdentityFailure::Unresolved(vec![item], Vec::new());
            identity_failure(&failure, context, &[refused])
        });
        assert_eq!(failure.data["refused"], json!([at().location()]));
        let named = |told: &[String]| {
            assert_eq!(told.len(), 1);
            told[0].matches("the edit replaced ").count()
        };
        assert_eq!(named(&failure.details), 5);
        assert_eq!(named(&failure.brief), 3);
    }

    #[test]
    fn an_update_whose_ids_lost_their_declarations_says_to_undo_the_edit() {
        let lost = |ids: &[&str]| {
            identity_failure(
                &IdentityFailure::Unresolved(
                    ids.iter()
                        .map(|id| Unestablished::Entry((*id).to_owned(), "why".to_owned()))
                        .collect(),
                    Vec::new(),
                ),
                &Context {
                    words: "registry update",
                    root: &root(),
                    config: &root().join("web.json"),
                    options: &[],
                    located: &[],
                    own: &[],
                    scope: &WHOLE,
                },
                &[],
            )
        };
        let one = lost(&["0a1b"]);
        assert_eq!(
            one.message,
            "Couldn't update the identity registry. 1 ID lost its declaration in a way the update cannot settle."
        );
        assert_eq!(
            one.note.as_deref(),
            Some("Undo the edit, or remove the declaration and update.")
        );
        assert!(one.next.is_empty());
        assert_eq!(
            lost(&["0a1b", "2c3d"]).message,
            "Couldn't update the identity registry. 2 IDs lost their declarations in a way the update cannot settle."
        );
    }

    #[test]
    fn the_words_of_a_failure_read_as_parts_of_a_sentence() {
        assert_eq!(refusal(io::ErrorKind::NotFound), "it is not there");
        assert_eq!(
            refusal(io::ErrorKind::PermissionDenied),
            "permission was denied"
        );
        assert_eq!(refusal(io::ErrorKind::Other), "the file system refused it");
        assert_eq!(clause("it is stale."), "it is stale");
        assert_eq!(clause("it is stale"), "it is stale");
    }

    #[test]
    fn a_scaffold_failure_names_its_reason_and_how_to_recover() {
        let path = root().join("intlify.config.json");
        let retry = InitAgain {
            words: ["intlify", "init", "--target-locale", "ja"]
                .map(str::to_owned)
                .to_vec(),
            project: vec!["--project".to_owned(), "mail".to_owned()],
        };
        within("init", |context| {
            // What is left to do beside a configuration that is there is
            // what a registry beside it says.
            for (registry, command, note) in [
                (
                    true,
                    "intlify registry update --cwd app --config web.json",
                    "To start over, remove it and the .intlify/registry directory beside it.",
                ),
                (
                    false,
                    "intlify registry init --cwd app --config web.json",
                    "To start over, remove it.",
                ),
            ] {
                let failure = ScaffoldFailure::ConfigExists {
                    config: path.clone(),
                    registry,
                };
                let exists = scaffold_failure(&failure, context, &retry);
                assert_eq!(exists.reason.name, "config_exists");
                assert_eq!(commands(&exists), [command]);
                assert_eq!(exists.note.as_deref(), Some(note));
            }
            for (failure, name) in [
                (ScaffoldFailure::Locale("x_y".to_owned()), "invalid_locale"),
                (
                    ScaffoldFailure::SameFile(path.clone()),
                    "config_is_agents_file",
                ),
                (
                    ScaffoldFailure::Io(path.clone(), io::ErrorKind::Other),
                    "io_failed",
                ),
            ] {
                let failure = scaffold_failure(&failure, context, &retry);
                assert_eq!((failure.reason.name, failure.next.len()), (name, 0));
            }
            // No command mends a configuration that is lost.
            let registry = scaffold_failure(
                &ScaffoldFailure::RegistryExists {
                    registry: root().join(STATE_DIR),
                    config: path.clone(),
                },
                context,
                &retry,
            );
            assert_eq!(
                (registry.reason.name, registry.next.len()),
                ("registry_exists", 0)
            );
            assert_eq!(
                registry.message,
                "Can't create the identity registry in .intlify/registry. It is already there, without its configuration file intlify.config.json."
            );
            for (failure, name) in [
                (
                    ScaffoldFailure::Project("Acme Web!".to_owned()),
                    "invalid_project",
                ),
                (ScaffoldFailure::NoProject(root()), "missing_project"),
            ] {
                let failure = scaffold_failure(&failure, context, &retry);
                assert_eq!(failure.reason.name, name);
                assert_eq!(failure.exit_code(), 2);
                assert_eq!(
                    commands(&failure),
                    ["intlify init --target-locale ja --project <PROJECT>"]
                );
            }
            // Each names the file it is about, whichever of the two it is.
            for file in ["AGENTS.md", "CLAUDE.md"] {
                let path = || root().join(file);
                let point = "Then point coding agents at node_modules/intlify/AGENTS.md yourself.";
                for (failure, name, message, note) in [
                    (
                        ScaffoldFailure::Markers(path()),
                        "agents_markers_broken",
                        format!("Can't add the Intlify section to {file}. It holds a marker without its pair, or more than one section."),
                        format!("Or fix the markers in {file}, so that it holds one section."),
                    ),
                    (
                        ScaffoldFailure::NotAFile(path()),
                        "agents_not_a_file",
                        format!("Can't add the Intlify section to {file}. It is not a regular file."),
                        point.to_owned(),
                    ),
                    (
                        ScaffoldFailure::HoldsPath(path()),
                        "agents_not_a_file",
                        format!("Can't add the Intlify section to {file}. It holds nothing but a path, as Git writes a link where links are off."),
                        point.to_owned(),
                    ),
                    (
                        ScaffoldFailure::Unread(path(), io::ErrorKind::InvalidData),
                        "io_failed",
                        format!("Couldn't read {file}: it is not UTF-8 text."),
                        format!("Or save {file} as UTF-8 text."),
                    ),
                    (
                        ScaffoldFailure::Unread(path(), io::ErrorKind::PermissionDenied),
                        "io_failed",
                        format!("Couldn't read {file}: permission was denied."),
                        format!("Or let this command read {file}."),
                    ),
                    (
                        ScaffoldFailure::Unwritten(path(), io::ErrorKind::PermissionDenied),
                        "io_failed",
                        format!("Couldn't write {file}: permission was denied."),
                        format!("Or let this command write {file}."),
                    ),
                ] {
                    let failure = scaffold_failure(&failure, context, &retry);
                    // Run again without the guides, the project keeps the ID
                    // it was given.
                    assert_eq!(
                        commands(&failure),
                        ["intlify init --target-locale ja --project mail --no-agents"]
                    );
                    assert_eq!(
                        (failure.reason.name, failure.message, failure.note),
                        (name, message, Some(note))
                    );
                }
            }
            let config = scaffold_failure(
                &ScaffoldFailure::Config(ConfigFailure::NotJson(path.clone())),
                context,
                &retry,
            );
            assert_eq!(config.reason.name, "invalid_config");
            let identity = scaffold_failure(
                &ScaffoldFailure::Identity(IdentityFailure::AlreadyInitialized(path.clone())),
                context,
                &retry,
            );
            assert_eq!(identity.reason.name, "registry_exists");
        });
    }

    #[test]
    fn a_section_that_init_could_not_undo_is_named_after_why_it_stopped() {
        let retry = InitAgain {
            words: vec!["intlify".to_owned(), "init".to_owned()],
            project: Vec::new(),
        };
        let path = || root().join("CLAUDE.md");
        within("init", |context| {
            for (why, change, outcome) in [
                (
                    ScaffoldFailure::Markers(path()),
                    SectionChange::Created,
                    "created",
                ),
                (
                    ScaffoldFailure::NotAFile(path()),
                    SectionChange::Added,
                    "added",
                ),
                (
                    ScaffoldFailure::Unread(path(), io::ErrorKind::InvalidData),
                    SectionChange::Updated,
                    "updated",
                ),
                (
                    ScaffoldFailure::Unwritten(path(), io::ErrorKind::PermissionDenied),
                    SectionChange::Added,
                    "added",
                ),
            ] {
                let undone = scaffold_failure(&why, context, &retry);
                assert_eq!(json!(undone.data), json!({ "path": "CLAUDE.md" }));
                let left = ScaffoldFailure::SectionLeft {
                    why: Box::new(why),
                    agents: change,
                };
                let left = scaffold_failure(&left, context, &retry);
                assert_eq!(
                    left.message,
                    format!(
                        "{} The Intlify section may still be in AGENTS.md, which couldn't be put back as it was.",
                        undone.message
                    )
                );
                assert_eq!(
                    json!(left.data),
                    json!({
                        "path": "CLAUDE.md",
                        "agents": { "path": "AGENTS.md", "outcome": outcome },
                    })
                );
                // The rest is told as it is without that.
                assert_eq!(left.reason.name, undone.reason.name);
                assert_eq!(commands(&left), commands(&undone));
                assert_eq!(left.note, undone.note);
            }
        });
    }

    #[test]
    fn a_sync_failure_names_its_reason_and_how_to_recover() {
        let path = root().join(".intlify").join("work-set.json");
        within("import", |context| {
            let missing = sync_failure(
                &SyncError::Sync(intlify_sync::SyncFailure::Io(
                    path.clone(),
                    io::ErrorKind::NotFound,
                )),
                context,
            );
            assert_eq!(
                (
                    missing.reason.name,
                    missing.data["path"].clone(),
                    missing.exit_code()
                ),
                ("work_set_missing", json!(".intlify/work-set.json"), 2)
            );
            assert_eq!(
                commands(&missing),
                ["intlify sync --cwd app --config web.json --profile web"]
            );
            for (failure, name) in [
                (
                    intlify_sync::SyncFailure::Io(path.clone(), io::ErrorKind::PermissionDenied),
                    "io_failed",
                ),
                (
                    intlify_sync::SyncFailure::Unreadable(path.clone(), "not JSON".to_owned()),
                    "work_set_unreadable",
                ),
                (
                    intlify_sync::SyncFailure::TooLarge(path.clone()),
                    "work_set_too_large",
                ),
            ] {
                let failure = sync_failure(&SyncError::Sync(failure), context);
                assert_eq!(
                    (failure.reason.name, failure.data["path"].clone()),
                    (name, json!(".intlify/work-set.json"))
                );
            }
            let without = |line: usize, reason: &str| Uncovered {
                place: Place { line, ..at() },
                reason: reason.to_owned(),
            };
            let update = sync_failure(
                &SyncError::Build(BuildFailure::Unresolved(vec![
                    without(3, "none yet"),
                    without(4, "another"),
                    without(5, "none yet"),
                ])),
                context,
            );
            assert_eq!(update.reason.name, "identity_update_required");
            assert_eq!(update.details.len(), 3);
            // The document has each reason once, with the places it is why of.
            let kind = |message: &str, lines: &[usize]| {
                let places: Vec<_> = lines
                    .iter()
                    .map(|line| {
                        place(&Place {
                            line: *line,
                            ..at()
                        })
                    })
                    .collect();
                json!({
                    "reason": "identity_not_established",
                    "message": message,
                    "fix": null,
                    "count": places.len(),
                    "places": places,
                })
            };
            assert_eq!(
                update.issues,
                [kind("none yet", &[3, 5]), kind("another", &[4])]
            );
            assert_eq!(
                commands(&update),
                ["intlify registry update --cwd app --config web.json --profile web"]
            );
            let unknown = |beside| {
                let place = "src/a.ts:1:1".to_owned();
                sync_failure(&SyncError::NoMessage(place, beside), context)
            };
            assert_eq!(
                commands(&unknown(true)),
                ["intlify status --path src/a.ts --cwd app --config web.json --profile web"]
            );
            let unknown = unknown(false);
            assert_eq!(
                (unknown.reason.name, unknown.exit_code()),
                ("unknown_place", 2)
            );
            assert_eq!(
                unknown.message,
                "Can't revise a translation: no message is declared at src/a.ts:1:1, so nothing was written."
            );
            assert_eq!(
                commands(&unknown),
                ["intlify status --cwd app --config web.json --profile web"]
            );
            assert_eq!(unknown.data["place"], "src/a.ts:1:1");
            let store = sync_failure(
                &SyncError::Store(intlify_store::StoreFailure::Io(
                    path.clone(),
                    io::ErrorKind::Other,
                )),
                context,
            );
            assert_eq!((store.reason.name, store.next.len()), ("store_unusable", 0));
            let build = sync_failure(
                &SyncError::Build(BuildFailure::Stale("src/app.ts".to_owned())),
                context,
            );
            assert_eq!((build.reason.name, build.exit_code()), ("build_failed", 1));
            let registry = sync_failure(
                &SyncError::Build(BuildFailure::Identity(IdentityFailure::Uninitialized(
                    path.clone(),
                ))),
                context,
            );
            assert_eq!(registry.reason.name, "registry_missing");
        });
    }

    #[test]
    fn a_work_set_that_cannot_be_read_is_mended_or_written_anew() {
        let path = root().join(".intlify").join("work-set.json");
        within("import", |context| {
            let failure = sync_failure(
                &SyncError::Sync(intlify_sync::SyncFailure::Unreadable(
                    path.clone(),
                    "not JSON".to_owned(),
                )),
                context,
            );
            assert_eq!(
                commands(&failure),
                [
                    "intlify import --cwd app --config web.json --profile web",
                    "intlify sync --cwd app --config web.json --profile web",
                ]
            );
            assert_eq!(
                failure.next[1].when,
                "After removing it, to write it anew without what was filled in"
            );
        });
    }

    #[test]
    fn a_work_set_that_is_too_large_is_written_for_fewer_locales() {
        let path = root().join(".intlify").join("work-set.json");
        within("sync", |context| {
            let failure = sync_failure(
                &SyncError::Sync(intlify_sync::SyncFailure::TooLarge(path.clone())),
                context,
            );
            assert_eq!(
                failure.message,
                "Can't write the work set .intlify/work-set.json. With room for its translations, it would be larger than the 256 MiB one may take."
            );
            assert_eq!(
                commands(&failure),
                ["intlify sync --cwd app --config web.json --profile web"]
            );
            assert_eq!(
                failure.next[0].when,
                "After leaving some locales out of `requestedLocales`, first those with nothing filled in, and out of `messageFallback` and `coverage` where those name them, to put back once the others are imported"
            );
        });
    }

    #[test]
    fn a_store_that_is_not_as_intlify_wrote_it_is_put_back() {
        within("status", |context| {
            let failure = sync_failure(
                &SyncError::Store(StoreFailure::Unreadable(
                    root().join(STORE_DIR).join("ja.json"),
                    "expected value at line 1 column 1".to_owned(),
                )),
                context,
            );
            assert_eq!(failure.reason.name, "store_unusable");
            assert_eq!(
                commands(&failure),
                [
                    "intlify status --cwd app --config web.json --profile web",
                    "intlify sync --cwd app --config web.json --profile web"
                ]
            );
            assert_eq!(
                failure.next.iter().map(|next| &*next.when).collect::<Vec<_>>(),
                [
                    "After putting .intlify/store/ja.json back as it was before a merge, an editor, or a formatter broke it, such as from version control, which loses the translations imported since, and those of the other side of a merge",
                    "Only when no copy from before is left, after removing it, to translate into its locale anew"
                ]
            );
        });
    }

    #[test]
    fn a_refused_import_lists_each_item_and_why() {
        let subject = |place: &str| intlify_sync::Subject {
            requirement: intlify_planning::Requirement {
                intent_id: "0a1b".to_owned(),
                revision: "r1".to_owned(),
                locale: "ja".to_owned(),
            },
            place: place.to_owned(),
            text: "'Save'".to_owned(),
        };
        let failure = within("import", |context| {
            sync_failure(
                &SyncError::Sync(intlify_sync::SyncFailure::Rejected(vec![
                    intlify_sync::Rejection::Missing(subject("src/app.ts:2:9")),
                    intlify_sync::Rejection::Unsolicited(subject("")),
                ])),
                context,
            )
        });
        assert_eq!(failure.reason.name, "candidates_rejected");
        assert_eq!(
            failure.message,
            "Couldn't import the work set. 2 items are not ready, so nothing was imported."
        );
        let one = within("import", |context| {
            sync_failure(
                &SyncError::Sync(intlify_sync::SyncFailure::Rejected(vec![
                    intlify_sync::Rejection::Missing(subject("src/app.ts:2:9")),
                ])),
                context,
            )
        });
        assert_eq!(
            one.message,
            "Couldn't import the work set. 1 item is not ready, so nothing was imported."
        );
        assert_eq!(
            failure.issues[0],
            json!({
                "field": "0a1b/ja",
                "reason": "candidate_missing",
                "message": "no filled entry answers it",
                "intentId": "0a1b",
                "revision": "r1",
                "locale": "ja",
                "place": { "path": "src/app.ts", "line": 2, "column": 9, "text": "'Save'" },
            })
        );
        assert_eq!(
            (
                failure.issues[1]["reason"].clone(),
                failure.issues[1]["place"].clone()
            ),
            (json!("entry_unsolicited"), Value::Null)
        );
        // The work set lacks an item there is now, or has one there is none
        // for, so a new one comes first.
        let written_again = [
            "intlify sync --cwd app --config web.json --profile web",
            "intlify import --cwd app --config web.json --profile web",
        ];
        assert_eq!(commands(&failure), written_again);
        assert_eq!(commands(&one), written_again);
        let refused = |rejections| {
            within("import", |context| {
                sync_failure(
                    &SyncError::Sync(intlify_sync::SyncFailure::Rejected(rejections)),
                    context,
                )
            })
        };
        let unsolicited = || intlify_sync::Rejection::Unsolicited(subject(""));
        let invalid = || {
            intlify_sync::Rejection::Invalid(
                subject("src/app.ts:2:9"),
                intlify_store::CandidateFailure::Empty,
            )
        };
        assert_eq!(commands(&refused(vec![unsolicited()])), written_again);
        assert_eq!(
            commands(&refused(vec![invalid(), unsolicited()])),
            written_again
        );
        // A candidate alone is corrected where it is.
        assert_eq!(commands(&refused(vec![invalid()])), written_again[1..]);
        // An entry for a message that has a translation, or that revises
        // another than there is, is sent back to a sync that shows it.
        let replaced = within("import", |context| {
            sync_failure(
                &SyncError::Sync(intlify_sync::SyncFailure::Rejected(vec![
                    intlify_sync::Rejection::Changed(subject("src/app.ts:2:9")),
                    intlify_sync::Rejection::Translated(subject("src/app.ts:4:9")),
                    intlify_sync::Rejection::Translated(subject("src/app.ts:2:9")),
                ])),
                context,
            )
        });
        assert_eq!(
            replaced.issues[..2]
                .iter()
                .map(|issue| (issue["reason"].clone(), issue["message"].clone()))
                .collect::<Vec<_>>(),
            [
                (
                    json!("translation_changed"),
                    json!("its translation changed since the entry was written")
                ),
                (
                    json!("entry_translated"),
                    json!("it has a translation already")
                ),
            ]
        );
        assert_eq!(
            commands(&replaced),
            [
                "intlify sync --cwd app --config web.json --profile web",
                "intlify sync --cwd app --config web.json --profile web --revise src/app.ts:2:9 --revise src/app.ts:4:9",
                "intlify import --cwd app --config web.json --profile web",
            ]
        );
        assert!(replaced.details[0]
            .ends_with("in ja: its translation changed since the entry was written"));
        assert!(replaced.details[1].ends_with("in ja: it has a translation already"));
        let options = ["--profile".to_owned(), "web".to_owned()];
        let number = |name: &str| intlify_store::CandidateWarning::NumberFunction(name.to_owned());
        let warned = import_warnings(
            &[
                (subject("src/app.ts:2:9"), number("count")),
                (
                    subject("src/app.ts:2:9"),
                    intlify_store::CandidateWarning::Unchanged,
                ),
                (subject("src/app.ts:4:9"), number("count")),
                (subject("src/app.ts:4:9"), number("size")),
            ],
            &options,
        );
        let [counts, unchanged, sizes] = warned.as_slice() else {
            panic!("{warned:?}");
        };
        // What an import says of a translation is no warning of a build.
        assert!(warned.iter().all(|kind| kind["stopsBuild"] == false));
        assert_eq!(
            counts["places"],
            json!([2, 4].map(|line| json!({
                "path": "src/app.ts",
                "line": line,
                "column": 9,
                "text": "'Save'",
                "about": "$count",
                "intentId": "0a1b",
                "revision": "r1",
                "locale": "ja",
            })))
        );
        assert_eq!(
            [counts, sizes].map(|kind| (kind["reason"].clone(), kind["count"].clone())),
            [2, 1].map(|count| (json!("number_function_on_text"), json!(count)))
        );
        assert!(sizes["message"].as_str().unwrap().contains(" $size "));
        assert_eq!(
            counts["fix"],
            "If the value is always a number, annotate it with `:number` or `:integer` in the source, such as `{$count :number}`; otherwise run `intlify sync --profile web --revise` with its place, and write the translation without a numeric function on it."
        );
        assert_eq!(unchanged["reason"], "candidate_unchanged");
        assert_eq!(unchanged["places"][0]["about"], Value::Null);
        assert_eq!(
            unchanged["message"],
            "the candidate is the same as its source, so the message shows untranslated in this locale"
        );
        assert_eq!(
            unchanged["fix"],
            "If the language writes it as the source does, such as `Name` in German, leave it. To translate it, run `intlify sync --profile web --revise` with its place. If it must read the same in every locale, such as a brand name, and has no placeholders, write it with `noIntent(text, reason)` in the source instead."
        );
    }
}
