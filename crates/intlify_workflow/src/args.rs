// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! Reading the experimental commands' arguments, from the table of
//! commands and options.
//!
//! The words name a command; options go before or after them. An option is
//! `--name VALUE` or `--name=VALUE`, and a value that starts with `-` is
//! written after `=`, so that a missing value is never taken from the
//! option after it. A switch is `--name`, `--no-name`, `--name=true` or
//! `--name=false`. `--` ends the options. Help, asked for anywhere before
//! `--`, wins over anything else on the line, a mistake included.

use std::fmt::Write as _;
use std::iter::Peekable;
use std::slice;

use crate::identity::shell_word;
use crate::reason::{self, Reason};
use crate::table::{self, Command, Opt, Takes, REPLACED};
use crate::text::echoed;

/// What the arguments ask for.
#[derive(Debug)]
pub(crate) enum Asked {
    /// The help of this command.
    Help(&'static Command),
    /// Running this command with these options.
    Run(Given),
}

/// The options given to a command, as the table reads them.
#[derive(Debug)]
pub(crate) struct Given {
    /// The command.
    pub(crate) command: &'static Command,
    /// Each option given and its value, in the order given: `true` or
    /// `false` for a switch, and one entry for each item of a list.
    pub(crate) options: Vec<(&'static Opt, String)>,
    /// The word given after the command's own words, for a command that
    /// takes one.
    pub(crate) operand: Option<String>,
}

impl Given {
    /// The value given to `opt`, an option that takes one value.
    pub(crate) fn value(&self, opt: &Opt) -> Option<&str> {
        self.options
            .iter()
            .find(|(given, _)| given.name == opt.name)
            .map(|(_, value)| value.as_str())
    }

    /// The value given to `opt`, or else its default.
    pub(crate) fn value_or_default(&self, opt: &Opt) -> Option<&str> {
        self.value(opt).or(opt.default)
    }

    /// Whether `opt`, a switch, is on: as given, or else its default.
    pub(crate) fn switch(&self, opt: &Opt) -> bool {
        self.value(opt)
            .map_or(opt.default == Some("true"), |value| value == "true")
    }

    /// The items given to `opt`, a list, in order.
    pub(crate) fn list(&self, opt: &Opt) -> Vec<String> {
        self.options
            .iter()
            .filter(|(given, _)| given.name == opt.name)
            .map(|(_, value)| value.clone())
            .collect()
    }
}

/// A usage error: what is wrong, said of the command whose help can
/// correct it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Misuse {
    /// The command; its help is the one to read.
    pub(crate) command: &'static Command,
    /// The reason: an unknown option or command, or else invalid
    /// arguments.
    pub(crate) reason: &'static Reason,
    /// What is wrong, as sentences.
    pub(crate) message: String,
    /// The option it is about, as it was written.
    pub(crate) option: Option<String>,
    /// The name it suggests in its place.
    pub(crate) suggestion: Option<String>,
}

impl Misuse {
    /// Invalid arguments of `command`, as `message` says.
    pub(crate) fn new(command: &'static Command, message: String) -> Self {
        Self {
            command,
            reason: &reason::INVALID_ARGUMENTS,
            message,
            option: None,
            suggestion: None,
        }
    }
}

/// Read `args`, the arguments after `intlify`. `None` when their words name
/// no command of the table.
pub(crate) fn read(args: &[String]) -> Option<Result<Asked, Misuse>> {
    let end = args
        .iter()
        .position(|arg| arg == "--")
        .unwrap_or(args.len());
    let (before, after) = (&args[..end], args.get(end + 1..).unwrap_or(&[]));
    let (command, depth) = route(before)?;
    if before.iter().any(|arg| arg == "-h" || arg == "--help") {
        return Some(Ok(Asked::Help(command)));
    }
    Some(given(command, depth, before, after).map(Asked::Run))
}

/// Whether `args` ask for JSON: the last `--json`, `--json=true`,
/// `--json=false` or `--no-json` before `--` says. A usage error is
/// reported as JSON when they do, however wrong the rest of the line is.
pub(crate) fn wants_json(args: &[String]) -> bool {
    let mut json = false;
    for arg in args.iter().take_while(|arg| *arg != "--") {
        match arg.as_str() {
            "--json" | "--json=true" => json = true,
            "--json=false" | "--no-json" => json = false,
            _ => {}
        }
    }
    json
}

/// The deepest command the words of `args` name, and how many words name
/// it. The word after an option that reads a value is that value.
fn route(args: &[String]) -> Option<(&'static Command, usize)> {
    let mut path: Vec<&str> = Vec::new();
    let mut command = None;
    let mut iter = args.iter().peekable();
    while let Some(arg) = iter.next() {
        if is_option(arg) {
            let separate = arg
                .strip_prefix("--")
                .is_some_and(|name| !name.contains('=') && table::takes_a_value(name));
            if separate {
                iter.next_if(|next| !next.starts_with('-'));
            }
            continue;
        }
        path.push(arg);
        match table::find(&path) {
            Some(found) => command = Some(found),
            None => break,
        }
    }
    command.map(|command| (command, command.path.len()))
}

/// Whether `arg` is an option rather than a word.
fn is_option(arg: &str) -> bool {
    arg.starts_with('-') && arg != "-"
}

/// The options of `args` given to `command`, which its first `depth` words
/// name, and its operand; `after` is what follows `--`, where a word is
/// never an option.
fn given(
    command: &'static Command,
    depth: usize,
    args: &[String],
    after: &[String],
) -> Result<Given, Misuse> {
    let mut given = Given {
        command,
        options: Vec::new(),
        operand: None,
    };
    let mut words = 0;
    let mut iter = args.iter().peekable();
    while let Some(arg) = iter.next() {
        if is_option(arg) {
            option(&mut given, arg, &mut iter)?;
        } else {
            words += 1;
            if words > depth {
                operand(&mut given, arg)?;
            }
        }
    }
    for arg in after {
        operand(&mut given, arg)?;
    }
    Ok(given)
}

/// Take `arg`, a word after the words of `given.command`, as its operand,
/// when it takes one and has none yet.
fn operand(given: &mut Given, arg: &str) -> Result<(), Misuse> {
    match given.command.operand {
        Some(operand) if given.operand.is_none() => {
            if arg.is_empty() {
                return Err(Misuse::new(
                    given.command,
                    format!("Can't use an empty {}.", operand.name),
                ));
            }
            given.operand = Some(arg.to_owned());
            Ok(())
        }
        _ => Err(unexpected(given.command, arg)),
    }
}

/// Read the option `arg` of `given.command`, and its value from `iter` when
/// it is not written after `=`.
fn option(
    given: &mut Given,
    arg: &str,
    iter: &mut Peekable<slice::Iter<'_, String>>,
) -> Result<(), Misuse> {
    let command = given.command;
    let Some(long) = arg.strip_prefix("--") else {
        return match arg.chars().nth(1).and_then(|short| command.short(short)) {
            Some(opt) if arg.chars().count() == 2 && opt.takes == Takes::Nothing => Ok(()),
            _ => Err(unknown(command, arg)),
        };
    };
    let (name, inline) = match long.split_once('=') {
        Some((name, value)) => (name, Some(value)),
        None => (long, None),
    };
    if let Some(opt) = command.option(name) {
        return take(given, opt, inline, iter);
    }
    if let Some(opt) = name
        .strip_prefix("no-")
        .and_then(|base| command.option(base))
        .filter(|opt| opt.takes == Takes::Switch)
    {
        if let Some(value) = inline {
            return Err(Misuse::new(
                command,
                format!(
                    "Can't use --{name}={}. --{name} takes no value.",
                    echoed(value)
                ),
            ));
        }
        return set(given, opt, "false");
    }
    Err(unknown(command, &format!("--{name}")))
}

/// Read the value of `opt`, given to `given.command`.
fn take(
    given: &mut Given,
    opt: &'static Opt,
    inline: Option<&str>,
    iter: &mut Peekable<slice::Iter<'_, String>>,
) -> Result<(), Misuse> {
    let command = given.command;
    let name = opt.name;
    match opt.takes {
        Takes::Nothing => match inline {
            Some(value) => Err(Misuse::new(
                command,
                format!(
                    "Can't use --{name}={}. --{name} takes no value.",
                    echoed(value)
                ),
            )),
            None => Ok(()),
        },
        Takes::Switch => match inline {
            None | Some("true") => set(given, opt, "true"),
            Some("false") => set(given, opt, "false"),
            Some(value) => Err(Misuse::new(
                command,
                format!(
                    "Can't use --{name}={}. Use --{name} or --no-{name}.",
                    echoed(value)
                ),
            )),
        },
        Takes::Value | Takes::List | Takes::Each => {
            let value = inline
                .map(str::to_owned)
                .or_else(|| iter.next_if(|next| !next.starts_with('-')).cloned())
                .unwrap_or_default();
            if value.is_empty() {
                return Err(Misuse::new(
                    command,
                    format!("Can't use --{name} without a value."),
                ));
            }
            match opt.takes {
                Takes::Value if given.value(opt).is_some() => {
                    Err(Misuse::new(command, format!("Can't use --{name} twice.")))
                }
                Takes::List => items(given, opt, &value),
                _ => {
                    given.options.push((opt, value));
                    Ok(())
                }
            }
        }
    }
}

/// Set the switch `opt` to `value`, given once.
fn set(given: &mut Given, opt: &'static Opt, value: &str) -> Result<(), Misuse> {
    let name = opt.name;
    match given.value(opt) {
        Some(before) if before == value => {
            let spelled = if value == "true" {
                format!("--{name}")
            } else {
                format!("--no-{name}")
            };
            Err(Misuse::new(
                given.command,
                format!("Can't use {spelled} twice."),
            ))
        }
        Some(_) => Err(Misuse::new(
            given.command,
            format!("Can't use --{name} with --no-{name}."),
        )),
        None => {
            given.options.push((opt, value.to_owned()));
            Ok(())
        }
    }
}

/// Add the items of `value`, separated by commas and trimmed of the white
/// space around them, to the list `opt`. No item is empty or given twice.
fn items(given: &mut Given, opt: &'static Opt, value: &str) -> Result<(), Misuse> {
    let name = opt.name;
    for item in value.split(',').map(str::trim) {
        if item.is_empty() {
            return Err(Misuse::new(
                given.command,
                format!("Can't use --{name} with an empty item."),
            ));
        }
        if given.list(opt).iter().any(|known| known == item) {
            return Err(Misuse::new(
                given.command,
                format!("Can't use --{name} {} twice.", shell_word(&echoed(item))),
            ));
        }
        given.options.push((opt, item.to_owned()));
    }
    Ok(())
}

/// A word that names nothing to `command`: a command below it, if it has
/// any, or else an argument it does not take.
fn unexpected(command: &'static Command, word: &str) -> Misuse {
    let shown = echoed(word);
    let quoted = shell_word(&shown);
    if command.children().next().is_none() {
        return Misuse::new(
            command,
            format!("Unexpected argument {quoted} for {}.", command.name()),
        );
    }
    let mut misuse = Misuse::new(
        command,
        format!("Unknown command {quoted} for {}.", command.name()),
    );
    misuse.reason = &reason::UNKNOWN_COMMAND;
    let names = command.children().map(|child| *child.path.last().unwrap());
    if let Some(close) = closest(word, names) {
        let _ = write!(misuse.message, " Did you mean {close}?");
        misuse.suggestion = Some(close);
    }
    misuse
}

/// An option `command` does not take, with one suggestion when there is
/// one to make: the option that replaces it, the command that takes it,
/// or the option whose name is closest to it. `intlify defer` is no command to
/// suggest: whether to put a text off is for a person to decide, and one who
/// asked for all of a list would put off all of it.
fn unknown(command: &'static Command, option: &str) -> Misuse {
    let mut misuse = Misuse::new(
        command,
        format!("Unknown option {} for {}.", echoed(option), command.name()),
    );
    misuse.reason = &reason::UNKNOWN_OPTION;
    misuse.option = Some(option.to_owned());
    if let Some(name) = option.strip_prefix("--") {
        if let Some((_, new)) = REPLACED.iter().find(|(old, _)| *old == name) {
            let _ = write!(misuse.message, " Did you mean --{new}?");
            misuse.suggestion = Some(format!("--{new}"));
        } else if let Some(owner) = table::owners(name).find(|owner| owner.path != ["defer"]) {
            let _ = write!(misuse.message, " It is an option of {}.", owner.name());
            misuse.suggestion = Some(format!("{} {option}", owner.name()));
        } else {
            let names = command
                .options
                .iter()
                .copied()
                .chain(command.globals())
                .flat_map(|opt| {
                    let negated = (opt.takes == Takes::Switch).then(|| format!("no-{}", opt.name));
                    std::iter::once(opt.name.to_owned()).chain(negated)
                });
            if let Some(close) = closest(name, names) {
                let _ = write!(misuse.message, " Did you mean --{close}?");
                misuse.suggestion = Some(format!("--{close}"));
            }
        }
    }
    misuse
}

/// The name among `names` closest to `typed`, when it is close enough to
/// be what was meant: a few edits away, or the one name that starts with
/// it. The first of the nearest wins.
pub(crate) fn closest<S: AsRef<str>>(
    typed: &str,
    names: impl Iterator<Item = S>,
) -> Option<String> {
    let names: Vec<String> = names.map(|name| name.as_ref().to_owned()).collect();
    // In characters, as the edits are.
    let length = typed.chars().count();
    let near = names
        .iter()
        .map(|name| (distance(typed, name), name))
        .filter(|(edits, name)| *edits <= (length.max(name.chars().count()) / 3).max(1))
        .min_by_key(|(edits, _)| *edits)
        .map(|(_, name)| name.clone());
    near.or_else(|| {
        let mut starting = names
            .iter()
            .filter(|name| length >= 2 && name.starts_with(typed));
        match (starting.next(), starting.next()) {
            (Some(name), None) => Some(name.clone()),
            _ => None,
        }
    })
}

/// How many characters to insert, remove or replace to make `a` into `b`.
fn distance(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.chars().enumerate() {
        let mut diagonal = row[0];
        row[0] = i + 1;
        for (j, cb) in b.iter().enumerate() {
            let above = row[j + 1];
            row[j + 1] = if ca == *cb {
                diagonal
            } else {
                1 + diagonal.min(above).min(row[j])
            };
            diagonal = above;
        }
    }
    row[b.len()]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::table::{AGENTS, CONFIG, JSON, PATH, PROFILE, TARGET_LOCALE};

    fn args(text: &str) -> Vec<String> {
        text.split_whitespace().map(str::to_owned).collect()
    }

    fn run(text: &str) -> Given {
        match read(&args(text)) {
            Some(Ok(Asked::Run(given))) => given,
            other => panic!("{text}: {other:?}"),
        }
    }

    fn misuse(text: &str) -> String {
        match read(&args(text)) {
            Some(Err(misuse)) => misuse.message,
            other => panic!("{text}: {other:?}"),
        }
    }

    fn help(text: &str) -> String {
        match read(&args(text)) {
            Some(Ok(Asked::Help(command))) => command.name(),
            other => panic!("{text}: {other:?}"),
        }
    }

    fn pairs(given: &Given) -> Vec<(&str, &str)> {
        given
            .options
            .iter()
            .map(|(opt, value)| (opt.name, value.as_str()))
            .collect()
    }

    #[test]
    fn a_command_that_takes_an_operand_takes_one_word_after_its_own() {
        assert_eq!(run("release verify").operand, None);
        assert_eq!(
            run("release verify build").operand.as_deref(),
            Some("build")
        );
        assert_eq!(
            run("release verify --json build").operand.as_deref(),
            Some("build")
        );
        assert_eq!(
            run("--cwd app release verify build").operand.as_deref(),
            Some("build")
        );
        // After `--`, a word that starts with `-` is the operand too.
        assert_eq!(
            run("release verify -- -out").operand.as_deref(),
            Some("-out")
        );
        // An empty word, such as an unset variable gives, names nothing.
        for words in [
            &["release", "verify", ""][..],
            &["release", "verify", "--", ""],
        ] {
            let words: Vec<String> = words.iter().map(|word| (*word).to_owned()).collect();
            match read(&words) {
                Some(Err(misuse)) => assert_eq!(misuse.message, "Can't use an empty dir."),
                other => panic!("{words:?}: {other:?}"),
            }
        }
        for text in [
            "release verify build other",
            "release verify build -- other",
        ] {
            assert_eq!(
                misuse(text),
                "Unexpected argument other for intlify release verify.",
                "{text}"
            );
        }
    }

    #[test]
    fn a_command_that_takes_no_operand_refuses_a_word_after_its_own() {
        for text in ["sync dist", "sync -- dist"] {
            assert_eq!(
                misuse(text),
                "Unexpected argument dist for intlify sync.",
                "{text}"
            );
        }
        assert_eq!(
            misuse("release vreify"),
            "Unknown command vreify for intlify release. Did you mean verify?"
        );
    }

    #[test]
    fn words_that_name_no_command_of_the_table_are_not_read() {
        for line in [
            "",
            "fmt src",
            "messages emit",
            "--json",
            "--config a.json",
            "-",
        ] {
            assert!(read(&args(line)).is_none(), "{line}");
        }
    }

    #[test]
    fn the_words_name_the_deepest_command() {
        assert_eq!(run("sync").command.name(), "intlify sync");
        assert_eq!(
            run("registry update").command.name(),
            "intlify registry update"
        );
        assert_eq!(run("registry").command.name(), "intlify registry");
        // The value of an option is not a command's word, though it may be
        // spelled like one.
        assert_eq!(
            run("registry --profile update init").command.name(),
            "intlify registry init"
        );
        assert_eq!(run("--config sync status").command.name(), "intlify status");
    }

    #[test]
    fn options_are_read_in_both_spellings_before_or_after_the_words() {
        for line in [
            "--config a.json --profile web sync",
            "sync --config=a.json --profile web",
            "--profile=web sync --config a.json",
        ] {
            let given = run(line);
            assert_eq!(given.value(&CONFIG), Some("a.json"), "{line}");
            assert_eq!(given.value(&PROFILE), Some("web"), "{line}");
        }
        assert_eq!(
            pairs(&run("registry --json update --cwd app")),
            [("json", "true"), ("cwd", "app")]
        );
    }

    #[test]
    fn a_value_that_starts_with_a_dash_is_written_after_the_equals_sign() {
        assert_eq!(
            run("sync --config=-web.json").value(&CONFIG),
            Some("-web.json")
        );
        assert_eq!(
            misuse("sync --config -web.json"),
            "Can't use --config without a value."
        );
        assert_eq!(
            misuse("sync --config --profile web"),
            "Can't use --config without a value."
        );
        assert_eq!(
            misuse("sync --config"),
            "Can't use --config without a value."
        );
        assert_eq!(
            misuse("sync --config="),
            "Can't use --config without a value."
        );
    }

    #[test]
    fn a_switch_is_on_off_or_said_with_true_or_false() {
        assert!(run("sync --json").switch(&JSON));
        assert!(run("sync --json=true").switch(&JSON));
        assert!(!run("sync --json=false").switch(&JSON));
        assert!(!run("sync --no-json").switch(&JSON));
        assert!(!run("sync").switch(&JSON));
        assert!(run("init").switch(&AGENTS));
        assert!(run("init --agents").switch(&AGENTS));
        assert!(!run("init --no-agents").switch(&AGENTS));
        assert!(!run("init --agents=false").switch(&AGENTS));
        for (line, message) in [
            (
                "sync --json=yes",
                "Can't use --json=yes. Use --json or --no-json.",
            ),
            (
                "init --no-agents=false",
                "Can't use --no-agents=false. --no-agents takes no value.",
            ),
            ("sync --json --json", "Can't use --json twice."),
            (
                "init --no-agents --no-agents",
                "Can't use --no-agents twice.",
            ),
            (
                "init --agents --no-agents",
                "Can't use --agents with --no-agents.",
            ),
            (
                "init --no-agents --agents=true",
                "Can't use --agents with --no-agents.",
            ),
            (
                "sync --help=yes --bogus",
                "Can't use --help=yes. --help takes no value.",
            ),
        ] {
            assert_eq!(misuse(line), message, "{line}");
        }
    }

    #[test]
    fn a_list_takes_items_separated_by_commas_in_one_occurrence_or_more() {
        assert_eq!(
            run("init --target-locale ja,fr --target-locale=de").list(&TARGET_LOCALE),
            ["ja", "fr", "de"]
        );
        assert_eq!(
            read(&[
                "init".to_owned(),
                "--target-locale".to_owned(),
                " ja , fr ".to_owned()
            ])
            .and_then(Result::ok)
            .map(|asked| match asked {
                Asked::Run(given) => given.list(&TARGET_LOCALE),
                Asked::Help(_) => Vec::new(),
            }),
            Some(vec!["ja".to_owned(), "fr".to_owned()])
        );
        for (line, message) in [
            (
                "init --target-locale ja,",
                "Can't use --target-locale with an empty item.",
            ),
            (
                "init --target-locale ,ja",
                "Can't use --target-locale with an empty item.",
            ),
            (
                "init --target-locale ja,,fr",
                "Can't use --target-locale with an empty item.",
            ),
            (
                "init --target-locale ja,ja",
                "Can't use --target-locale ja twice.",
            ),
            (
                "init --target-locale ja --target-locale fr,ja",
                "Can't use --target-locale ja twice.",
            ),
        ] {
            assert_eq!(misuse(line), message, "{line}");
        }
    }

    #[test]
    fn a_path_is_one_value_each_time_with_the_commas_in_its_name() {
        let given = run("status --path src/a,b.ts --path src --path=src/c.ts");
        assert_eq!(given.list(&PATH), ["src/a,b.ts", "src", "src/c.ts"]);
    }

    #[test]
    fn a_single_value_is_given_once() {
        assert_eq!(
            misuse("sync --profile a --profile b"),
            "Can't use --profile twice."
        );
        assert_eq!(
            misuse("status --kind a --kind b"),
            "Can't use --kind twice."
        );
        assert_eq!(
            misuse("status --kept --next a:1:2 --next b:1:2"),
            "Can't use --next twice."
        );
        assert_eq!(
            misuse("--config a.json sync --config=a.json"),
            "Can't use --config twice."
        );
        assert_eq!(
            misuse("init --source-locale en --source-locale ja"),
            "Can't use --source-locale twice."
        );
    }

    #[test]
    fn options_given_each_time_are_kept_in_order() {
        assert_eq!(
            pairs(&run(
                "registry confirm --continue a:1:2 --from x --allocate b:3:4 --reason why"
            )),
            [
                ("continue", "a:1:2"),
                ("from", "x"),
                ("allocate", "b:3:4"),
                ("reason", "why")
            ]
        );
    }

    #[test]
    fn help_anywhere_before_the_end_of_options_wins() {
        assert_eq!(help("sync --help"), "intlify sync");
        assert_eq!(help("-h registry update"), "intlify registry update");
        assert_eq!(
            help("registry update --bogus -h"),
            "intlify registry update"
        );
        assert_eq!(help("registry --help"), "intlify registry");
        // The command named before a word that names nothing.
        assert_eq!(help("registry bogus --help"), "intlify registry");
        assert_eq!(help("init --target-locale --help"), "intlify init");
        assert_eq!(
            misuse("sync -- --help"),
            "Unexpected argument --help for intlify sync."
        );
    }

    #[test]
    fn the_version_is_a_global_option_the_command_line_answers_first() {
        assert!(run("sync -V").options.is_empty());
        assert!(run("sync --version").options.is_empty());
        assert_eq!(
            misuse("sync --version=1"),
            "Can't use --version=1. --version takes no value."
        );
    }

    #[test]
    fn the_end_of_options_leaves_only_arguments() {
        assert_eq!(
            misuse("sync -- now"),
            "Unexpected argument now for intlify sync."
        );
        assert_eq!(run("sync --").command.name(), "intlify sync");
    }

    #[test]
    fn a_word_that_names_nothing_is_a_usage_error() {
        for (line, message) in [
            ("init now", "Unexpected argument now for intlify init."),
            (
                "registry update init",
                "Unexpected argument init for intlify registry update.",
            ),
            ("sync 'a", "Unexpected argument \"'a\" for intlify sync."),
            (
                "registry bogus",
                "Unknown command bogus for intlify registry.",
            ),
            (
                "registry uptade",
                "Unknown command uptade for intlify registry. Did you mean update?",
            ),
            (
                "registry conf",
                "Unknown command conf for intlify registry. Did you mean confirm?",
            ),
            (
                "registry init,",
                "Unknown command \"init,\" for intlify registry. Did you mean init?",
            ),
            (
                "registry 更新する",
                "Unknown command \"更新する\" for intlify registry.",
            ),
            ("sync -", "Unexpected argument - for intlify sync."),
        ] {
            assert_eq!(misuse(line), message, "{line}");
        }
    }

    #[test]
    fn an_unknown_option_suggests_at_most_one_name() {
        for (line, message) in [
            ("sync --bogus", "Unknown option --bogus for intlify sync."),
            ("sync -x", "Unknown option -x for intlify sync."),
            ("sync -hx", "Unknown option -hx for intlify sync."),
            ("sync -v", "Unknown option -v for intlify sync."),
            (
                "init --target-locales ja",
                "Unknown option --target-locales for intlify init. Did you mean --target-locale?",
            ),
            ("sync --jsn", "Unknown option --jsn for intlify sync. Did you mean --json?"),
            ("sync --conf a", "Unknown option --conf for intlify sync. Did you mean --config?"),
            ("init --agent", "Unknown option --agent for intlify init. Did you mean --agents?"),
            ("init --no-agent", "Unknown option --no-agent for intlify init. Did you mean --no-agents?"),
            ("sync --vers", "Unknown option --vers for intlify sync. Did you mean --version?"),
            (
                "sync --no-config",
                "Unknown option --no-config for intlify sync. Did you mean --config?",
            ),
            ("init --locale ja", "Unknown option --locale for intlify init."),
            (
                "sync --reporter json",
                "Unknown option --reporter for intlify sync. Did you mean --json?",
            ),
            (
                "registry update --continue a:1:2",
                "Unknown option --continue for intlify registry update. It is an option of intlify registry confirm.",
            ),
            (
                "init --profile web",
                "Unknown option --profile for intlify init.",
            ),
            (
                "release verify --config intlify.config.json",
                "Unknown option --config for intlify release verify.",
            ),
            (
                "release verify --profile web",
                "Unknown option --profile for intlify release verify.",
            ),
            (
                "sync --project mail",
                "Unknown option --project for intlify sync. It is an option of intlify init.",
            ),
            // To put texts off is no answer to a list that is not whole.
            ("status --all", "Unknown option --all for intlify status."),
            (
                "registry update --all",
                "Unknown option --all for intlify registry update.",
            ),
            (
                "registry update --path src",
                "Unknown option --path for intlify registry update. It is an option of intlify status.",
            ),
            (
                "defer --unasked",
                "Unknown option --unasked for intlify defer. It is an option of intlify status.",
            ),
        ] {
            assert_eq!(misuse(line), message, "{line}");
        }
    }

    #[test]
    fn the_first_mistake_on_the_line_is_the_one_reported() {
        assert_eq!(
            misuse("sync --bogus now --profile"),
            "Unknown option --bogus for intlify sync."
        );
        assert_eq!(
            misuse("sync now --bogus"),
            "Unexpected argument now for intlify sync."
        );
    }

    #[test]
    fn json_is_wanted_by_the_last_switch_before_the_end_of_options() {
        assert!(wants_json(&args("sync --bogus --json")));
        assert!(wants_json(&args("--json=true sync")));
        assert!(!wants_json(&args("sync --json --no-json")));
        assert!(!wants_json(&args("sync --json=false")));
        assert!(!wants_json(&args("sync -- --json")));
        assert!(!wants_json(&args("sync --json=yes")));
    }

    #[test]
    fn the_distance_counts_each_edit() {
        assert_eq!(distance("", ""), 0);
        assert_eq!(distance("json", "json"), 0);
        assert_eq!(distance("jsn", "json"), 1);
        assert_eq!(distance("json", "jsno"), 2);
        assert_eq!(distance("kitten", "sitting"), 3);
        assert_eq!(distance("", "cwd"), 3);
        assert_eq!(distance("cwd", ""), 3);
    }

    #[test]
    fn the_closest_name_is_near_enough_or_the_only_one_it_starts() {
        let names = ["source-locale", "target-locale", "project"];
        assert_eq!(
            closest("target-locales", names.iter()),
            Some("target-locale".to_owned())
        );
        assert_eq!(
            closest("projectt", names.iter()),
            Some("project".to_owned())
        );
        assert_eq!(
            closest("targ", names.iter()),
            Some("target-locale".to_owned())
        );
        assert_eq!(closest("locale", names.iter()), None);
        assert_eq!(closest("t", names.iter()), None);
        assert_eq!(closest("xyz", names.iter()), None);
        // Within a third of the longer of the two.
        assert_eq!(closest("projc", names.iter()), Some("project".to_owned()));
        assert_eq!(closest("prxyzct", names.iter()), None);
        // How near is told in characters, not in their bytes.
        assert_eq!(closest("初期設定", ["cwd"].iter()), None);
        assert_eq!(closest("cwd", ["初期設定"].iter()), None);
        assert_eq!(
            closest("初期設置", ["初期設定"].iter()),
            Some("初期設定".to_owned())
        );
        // The first of the nearest wins.
        assert_eq!(closest("ab", ["ac", "ad"].iter()), Some("ac".to_owned()));
        // A start two names share suggests neither.
        assert_eq!(closest("pro", ["project", "profile"].iter()), None);
    }

    #[test]
    fn two_letters_are_enough_of_the_only_name_that_starts_with_them() {
        let names = ["components", "pages"];
        for (typed, close) in [
            ("co", Some("components")),
            ("pa", Some("pages")),
            ("c", None),
        ] {
            assert_eq!(closest(typed, names.iter()).as_deref(), close, "{typed}");
        }
    }
}
