// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! The experimental commands and their options, as one table.
//!
//! The argument parser, the help and the help as JSON, and the suggestion
//! for a mistyped name all read this table, so a command takes exactly the
//! options its help shows.

/// What an option takes after its name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Takes {
    /// Nothing; the option is its own meaning.
    Nothing,
    /// A switch: `--name` turns it on and `--no-name` off, and
    /// `--name=true` or `--name=false` says which.
    Switch,
    /// One value, as `--name VALUE` or `--name=VALUE`.
    Value,
    /// Values separated by commas, in one occurrence or more.
    List,
    /// One value each time it is given, read in order with the other
    /// options of its command that are given each time.
    Each,
}

/// One option.
#[derive(Debug)]
pub(crate) struct Opt {
    /// The long name, without its `--`.
    pub(crate) name: &'static str,
    /// The short name, without its `-`.
    pub(crate) short: Option<char>,
    /// What it takes.
    pub(crate) takes: Takes,
    /// What its value is, shown as `<HINT>`; empty when it takes none.
    pub(crate) hint: &'static str,
    /// What it is when it is not given. A switch that is on unless it is
    /// turned off says `true`, and its help shows its `--no-` form.
    pub(crate) default: Option<&'static str>,
    /// What it does, in one line, as its help shows it.
    pub(crate) summary: &'static str,
    /// Whether the command line's other commands take it too.
    pub(crate) shared: bool,
}

impl Opt {
    /// Whether help shows the option as its `--no-` form.
    pub(crate) fn shown_negated(&self) -> bool {
        self.takes == Takes::Switch && self.default == Some("true")
    }

    /// The long name help shows, without its `--`.
    pub(crate) fn shown_name(&self) -> String {
        if self.shown_negated() {
            format!("no-{}", self.name)
        } else {
            self.name.to_owned()
        }
    }
}

/// A word a command takes after its own words, such as a directory.
#[derive(Debug)]
pub(crate) struct Operand {
    /// Its name, as the usage line and help show it.
    pub(crate) name: &'static str,
    /// What it is when it is not given.
    pub(crate) default: &'static str,
    /// What it is, in one line, as its help shows it.
    pub(crate) summary: &'static str,
}

/// One command.
#[derive(Debug)]
pub(crate) struct Command {
    /// The words after `intlify` that name it.
    pub(crate) path: &'static [&'static str],
    /// What it does, in one imperative line.
    pub(crate) summary: &'static str,
    /// What follows its words in its usage line.
    pub(crate) usage: &'static str,
    /// The word it takes after its own words, if any.
    pub(crate) operand: Option<&'static Operand>,
    /// Its own options; every command also takes the global ones.
    pub(crate) options: &'static [&'static Opt],
    /// The global options it does not take, by name.
    pub(crate) without: &'static [&'static str],
    /// Commands its help shows, as they are typed.
    pub(crate) examples: &'static [&'static str],
    /// What else its help says, one paragraph each.
    pub(crate) notes: &'static [&'static str],
}

/// Two commands are the same when their words are.
impl PartialEq for Command {
    fn eq(&self, other: &Self) -> bool {
        self.path == other.path
    }
}

impl Eq for Command {}

impl Command {
    /// The command as it is typed: `intlify registry update`.
    pub(crate) fn name(&self) -> String {
        format!("intlify {}", self.path.join(" "))
    }

    /// The global options it takes.
    pub(crate) fn globals(&self) -> impl Iterator<Item = &'static Opt> + '_ {
        GLOBALS
            .iter()
            .copied()
            .filter(|opt| !self.without.contains(&opt.name))
    }

    /// The option it takes by this long name, its own or a global one.
    pub(crate) fn option(&self, name: &str) -> Option<&'static Opt> {
        self.options
            .iter()
            .copied()
            .chain(self.globals())
            .find(|opt| opt.name == name)
    }

    /// The option it takes by this short name.
    pub(crate) fn short(&self, short: char) -> Option<&'static Opt> {
        self.options
            .iter()
            .copied()
            .chain(self.globals())
            .find(|opt| opt.short == Some(short))
    }

    /// The commands one word below it.
    pub(crate) fn children(&self) -> impl Iterator<Item = &'static Command> + '_ {
        COMMANDS.iter().filter(|command| {
            command.path.len() == self.path.len() + 1 && command.path.starts_with(self.path)
        })
    }

    /// Whether its help carries the experimental label: only a command on
    /// the top level does, and the commands below it do not repeat it.
    pub(crate) fn labeled(&self) -> bool {
        self.path.len() == 1
    }
}

/// The command these words name.
pub(crate) fn find(path: &[&str]) -> Option<&'static Command> {
    COMMANDS.iter().find(|command| command.path == path)
}

/// The commands on the top level, in the order of the table.
pub(crate) fn top() -> impl Iterator<Item = &'static Command> {
    COMMANDS.iter().filter(|command| command.path.len() == 1)
}

/// Whether some command takes an option by this long name and reads a
/// value after it, so that the word after it is its value and not a
/// command's.
pub(crate) fn takes_a_value(name: &str) -> bool {
    REPLACED.iter().any(|(old, _)| *old == name)
        || GLOBALS
            .iter()
            .copied()
            .chain(
                COMMANDS
                    .iter()
                    .flat_map(|command| command.options.iter().copied()),
            )
            .any(|opt| {
                opt.name == name && matches!(opt.takes, Takes::Value | Takes::List | Takes::Each)
            })
}

/// The commands that take an option by this long name as their own.
pub(crate) fn owners(name: &str) -> impl Iterator<Item = &'static Command> + '_ {
    COMMANDS
        .iter()
        .filter(move |command| command.options.iter().any(|opt| opt.name == name))
}

/// Options of other commands of the command line that these commands
/// replace, by long name, with the option to use instead.
pub(crate) const REPLACED: [(&str, &str); 1] = [("reporter", "json")];

pub(crate) const CONFIG: Opt = Opt {
    name: "config",
    short: None,
    takes: Takes::Value,
    hint: "FILE",
    default: Some("intlify.config.json"),
    summary: "The configuration file",
    shared: true,
};

pub(crate) const CWD: Opt = Opt {
    name: "cwd",
    short: None,
    takes: Takes::Value,
    hint: "DIR",
    default: None,
    summary: "Run as if started in this directory",
    shared: false,
};

pub(crate) const HELP: Opt = Opt {
    name: "help",
    short: Some('h'),
    takes: Takes::Nothing,
    hint: "",
    default: None,
    summary: "Show help",
    shared: true,
};

pub(crate) const JSON: Opt = Opt {
    name: "json",
    short: None,
    takes: Takes::Switch,
    hint: "",
    default: None,
    summary: "Print the result as one JSON document",
    shared: false,
};

pub(crate) const PROFILE: Opt = Opt {
    name: "profile",
    short: None,
    takes: Takes::Value,
    hint: "PROFILE",
    default: None,
    summary: "The profile to use when the configuration declares several",
    shared: false,
};

pub(crate) const VERSION: Opt = Opt {
    name: "version",
    short: Some('V'),
    takes: Takes::Nothing,
    hint: "",
    default: None,
    summary: "Show the version",
    shared: true,
};

/// The options every command takes, but those it names as `without`.
pub(crate) const GLOBALS: [&Opt; 6] = [&CONFIG, &CWD, &HELP, &JSON, &PROFILE, &VERSION];

pub(crate) const AGENTS: Opt = Opt {
    name: "agents",
    short: None,
    takes: Takes::Switch,
    hint: "",
    default: Some("true"),
    summary: "Leave AGENTS.md and CLAUDE.md alone",
    shared: false,
};

pub(crate) const REGISTER: Opt = Opt {
    name: "register",
    short: None,
    takes: Takes::Switch,
    hint: "",
    default: Some("true"),
    summary: "Read no source, and turn off the check of every string",
    shared: false,
};

pub(crate) const PROJECT: Opt = Opt {
    name: "project",
    short: None,
    takes: Takes::Value,
    hint: "PROJECT",
    default: None,
    summary: "The project's ID (default: the package.json name, else the directory's name)",
    shared: false,
};

pub(crate) const SOURCE_LOCALE: Opt = Opt {
    name: "source-locale",
    short: None,
    takes: Takes::Value,
    hint: "LOCALE",
    default: Some("en"),
    summary: "The locale UI text is written in",
    shared: false,
};

pub(crate) const TARGET_LOCALE: Opt = Opt {
    name: "target-locale",
    short: None,
    takes: Takes::List,
    hint: "LOCALE",
    default: None,
    summary: "Locales to translate UI text into, separated by commas",
    shared: false,
};

pub(crate) const ALLOCATE: Opt = Opt {
    name: "allocate",
    short: None,
    takes: Takes::Each,
    hint: "PLACE",
    default: None,
    summary: "Give the declaration at this place a new ID",
    shared: false,
};

pub(crate) const CONTINUE: Opt = Opt {
    name: "continue",
    short: None,
    takes: Takes::Each,
    hint: "PLACE",
    default: None,
    summary: "Keep an ID through the edit to the declaration at this place",
    shared: false,
};

pub(crate) const FROM: Opt = Opt {
    name: "from",
    short: None,
    takes: Takes::Each,
    hint: "ID",
    default: None,
    summary: "The ID to keep or give back, after its --continue or --restore",
    shared: false,
};

pub(crate) const REASON: Opt = Opt {
    name: "reason",
    short: None,
    takes: Takes::Each,
    hint: "TEXT",
    default: None,
    summary: "Why, kept in the registry, after its choice",
    shared: false,
};

pub(crate) const RESTORE: Opt = Opt {
    name: "restore",
    short: None,
    takes: Takes::Each,
    hint: "PLACE",
    default: None,
    summary: "Give a retired ID back to the declaration at this place",
    shared: false,
};

pub(crate) const REVISE: Opt = Opt {
    name: "revise",
    short: None,
    takes: Takes::Each,
    hint: "PLACE",
    default: None,
    summary: "Also write an item to revise each translation of the message at this place",
    shared: false,
};

pub(crate) const CHECK: Opt = Opt {
    name: "check",
    short: None,
    takes: Takes::Switch,
    hint: "",
    default: None,
    summary: "Exit 1 when a build would stop, or a deferred place is gone",
    shared: false,
};

pub(crate) const DEFERRED: Opt = Opt {
    name: "deferred",
    short: None,
    takes: Takes::Switch,
    hint: "",
    default: None,
    summary: "List the places put off, in place of the messages",
    shared: false,
};

pub(crate) const KEPT: Opt = Opt {
    name: "kept",
    short: None,
    takes: Takes::Switch,
    hint: "",
    default: None,
    summary: "List the text kept as written, and why, in place of the messages",
    shared: false,
};

pub(crate) const UNASKED: Opt = Opt {
    name: "unasked",
    short: None,
    takes: Takes::Switch,
    hint: "",
    default: None,
    summary: "List the strings no warning asks about, in place of the messages",
    shared: false,
};

pub(crate) const PATH: Opt = Opt {
    name: "path",
    short: None,
    takes: Takes::Each,
    hint: "PATH",
    default: None,
    summary: "List only what this file or directory holds",
    shared: false,
};

pub(crate) const KIND: Opt = Opt {
    name: "kind",
    short: None,
    takes: Takes::Value,
    hint: "KIND",
    default: None,
    summary: "List the diagnostics with this code, in place of the messages",
    shared: false,
};

pub(crate) const ALL: Opt = Opt {
    name: "all",
    short: None,
    takes: Takes::Switch,
    hint: "",
    default: None,
    summary: "Put off every place that is not settled",
    shared: false,
};

/// [`PATH`], of `intlify defer`.
const DEFERRED_PATH: Opt = Opt {
    summary: "Put off only what this file or directory holds",
    ..PATH
};

/// [`KIND`], of `intlify defer`.
const DEFERRED_KIND: Opt = Opt {
    summary: "Put off only the diagnostics with this code",
    ..KIND
};

pub(crate) const NEXT: Opt = Opt {
    name: "next",
    short: None,
    takes: Takes::Value,
    hint: "PLACE",
    default: None,
    summary: "Go on with a list from this place, as path:line:column",
    shared: false,
};

/// The directory of a build's output.
pub(crate) const DIR: Operand = Operand {
    name: "dir",
    default: "dist",
    summary: "The directory the build wrote its output to",
};

/// Every command, each group before the commands below it.
pub(crate) const COMMANDS: [Command; 11] = [
    Command {
        path: &["init"],
        summary: "Create the configuration file, and give each message an ID",
        usage: "[options]",
        operand: None,
        options: &[&AGENTS, &REGISTER, &PROJECT, &SOURCE_LOCALE, &TARGET_LOCALE],
        without: &["profile"],
        examples: &[
            "intlify init --target-locale ja",
            "intlify init --source-locale en --target-locale \"ja,fr\" --no-agents",
        ],
        notes: &[
            "Writes the configuration file, and beside it an identity registry in \
             .intlify/registry and a section for coding agents in AGENTS.md, which is made \
             when there is none; a CLAUDE.md that is there and is no link gets the line \
             @AGENTS.md. Nothing is written over an existing configuration file or registry. \
             --config names the file to create.",
            "Then it reads the sources, as intlify registry update does: it gives each message \
             an ID, and names the strings to decide about. Where it finds UI text it cannot \
             localize, it names the places, gives no ID, and exits 1; what it wrote stays, so \
             fix each and run intlify registry update. With --no-register it reads no source, \
             and the configuration it writes turns off the check of every string.",
            "After editing UI text, run intlify registry update. To translate, run intlify \
             sync, fill each candidate in .intlify/work-set.json, and run intlify import; \
             intlify status shows what is left to translate. Then build.",
        ],
    },
    Command {
        path: &["registry"],
        summary: "Keep the project's identity registry",
        usage: "<command> [options]",
        operand: None,
        options: &[],
        without: &[],
        examples: &["intlify registry update"],
        notes: &[],
    },
    Command {
        path: &["registry", "init"],
        summary: "Create an empty identity registry",
        usage: "[options]",
        operand: None,
        options: &[],
        without: &[],
        examples: &["intlify registry init"],
        notes: &["intlify init does this too, after it writes the configuration file."],
    },
    Command {
        path: &["registry", "update"],
        summary: "Update the identity registry from the sources",
        usage: "[options]",
        operand: None,
        options: &[],
        without: &[],
        examples: &["intlify registry update", "intlify registry update --json"],
        notes: &[
            "Reads the sources under src, gives each new message an ID, and retires the ID \
             of each that is gone. It stops, writing nothing, on blocking diagnostics, on a \
             message that is declared no more while its text is still there, and where an \
             edit may have moved a message, for which it prints the intlify registry confirm \
             commands to choose with. Warnings go to standard error.",
            "Of the places that intlify defer put off, it takes those out of their record \
             that are settled, or gone from the sources.",
        ],
    },
    Command {
        path: &["registry", "confirm"],
        summary: "Choose IDs for the declarations an update stopped at, and update",
        usage: "<choice>... [options]",
        operand: None,
        options: &[&ALLOCATE, &CONTINUE, &FROM, &REASON, &RESTORE],
        without: &[],
        examples: &[
            "intlify registry confirm --continue <PLACE> --from <ID>",
            "intlify registry confirm --allocate <PLACE> --reason <TEXT>",
        ],
        notes: &[
            "A choice is --continue <PLACE> --from <ID>, --allocate <PLACE>, or --restore \
             <PLACE> --from <ID>, and its --reason, if any, comes right after it. A place is \
             path:line:column, as the update printed it. The choices and the update are one \
             run: nothing is kept when it stops.",
        ],
    },
    Command {
        path: &["sync"],
        summary: "Write the untranslated messages to a work set",
        usage: "[options]",
        operand: None,
        options: &[&REVISE],
        without: &[],
        examples: &["intlify sync", "intlify sync --revise <PLACE>"],
        notes: &[
            "Writes .intlify/work-set.json, one item for each message and locale without a \
             translation, and removes it when there is none. An item is optional where the \
             configuration lets the locale fall back. Running it again keeps each candidate \
             already filled for a message that has not changed.",
            "A place is path:line:column, as intlify status --path <FILE> shows it for each \
             message of a file, and --revise may name several, each after its own. Such an \
             item shows the translation there is, which its candidate replaces once it is \
             filled and imported.",
        ],
    },
    Command {
        path: &["import"],
        summary: "Import the filled work set into the Store",
        usage: "[options]",
        operand: None,
        options: &[],
        without: &[],
        examples: &["intlify import"],
        notes: &[
            "Every item of .intlify/work-set.json needs a valid candidate, but for an optional \
             one, which may be left empty; otherwise nothing is imported, and the problems \
             are listed, the first few of many, or each with --json. The work set is removed \
             once a translation is imported from it; with nothing filled, and nothing that has \
             to be, it is kept.",
        ],
    },
    Command {
        path: &["status"],
        summary: "Show each message and the state of its translations",
        usage: "[options]",
        operand: None,
        options: &[&CHECK, &DEFERRED, &KEPT, &KIND, &NEXT, &PATH, &UNASKED],
        without: &[],
        examples: &[
            "intlify status",
            "intlify status --json",
            "intlify status --check",
            "intlify status --path src/app.ts",
            "intlify status --kind text-undecided",
            "intlify status --kept",
            "intlify status --unasked",
            "intlify status --deferred",
        ],
        notes: &[
            "A translation is source, translated, fallback (another locale's is shown in \
             its place, as the configuration allows), missing, stale (only an earlier \
             revision is translated), or invalid. Nothing is written.",
            "With --check, it exits 1 when a translation is missing, stale, or invalid, or \
             a warning that stops a build remains, such as of text in index.html, and says so \
             last; with --json, it then writes the error, with each translation as an issue. \
             A fallback does not fail it, nor do the warnings fallback_unused, \
             text-kept-elsewhere, and message-repeated.",
            "With --path, given once or more, it lists only what those files and directories \
             hold; with --kind, only the diagnostics with that code, each with its place. It \
             reads the whole project all the same, and stops where it would without them. \
             --check is about the whole project, and takes neither.",
            "Of a project with more than a reader takes in at once, it lists a part, such as \
             the first few of each kind and the messages that lack a translation, says how \
             much there is, and names the command that lists more, which may go on from a \
             place with --next. With --path, and --kind where there is more than one long \
             kind, it lists all that is there, part by part, and with --json all there is.",
            "It counts the text kept as written on purpose, by noIntent(), by an annotation \
             with noIntent, or by translate=\"no\" on an element; --kept lists them with \
             their places and the reasons given for them, and --json always does.",
            "It counts the strings nothing decides about that no warning asks about, as each \
             reads as a name, such as done: it is in ASCII, with no space, and no capital \
             begins it. --unasked lists them with their places, and with --json too.",
            "It counts the places that intlify defer put off, which stop nothing and are not \
             settled yet; --deferred lists them as it does diagnostics, and takes --path, \
             --kind, and --next. With --check, one that is gone from the sources fails it, \
             until intlify registry update takes it out of the record.",
        ],
    },
    Command {
        path: &["defer"],
        summary: "Put off what is not settled, and ship it as written until it is",
        usage: "[options]",
        operand: None,
        options: &[&ALL, &DEFERRED_KIND, &DEFERRED_PATH],
        without: &[],
        examples: &[
            "intlify defer --all",
            "intlify defer --path src/legacy --kind text-undecided",
        ],
        notes: &[
            "Whether to ship text that is not translated is for a person to decide. A coding \
             agent runs this only when that person said that some of it may stay as it is for \
             now, not to make a command, a check, or a build pass.",
            "It records each place in .intlify/deferred/places.jsonl, a file to commit, by its \
             file, the code of its diagnostic, and its text, and changes no source. From then \
             on the place stops no command, no dev server, and no build. It is not settled \
             yet, so its text may be shown as written in every locale.",
            "A place written later stops as before. So does one whose text changes, but for \
             blanks, commas, and parentheses, or whose file is moved or renamed, as it is \
             another place then.",
            "Give --all, or narrow it down with --path, once or more, and --kind. The pages a \
             build serves besides index.html are left out, as the commands do not know them: \
             name each once, as in --path about.html.",
            "These cannot be put off: a mistake in an intent() or an annotation, a file that \
             cannot be read, a statement that runs before there is a Localizer, and a missing \
             translation.",
            "intlify status --deferred lists the places. intlify registry update takes those \
             out of the record that are settled, or gone from the sources. To undo what was \
             put off, put the record back as it was, such as from version control.",
        ],
    },
    Command {
        path: &["release"],
        summary: "Check the Release a production build writes",
        usage: "<command> [options]",
        operand: None,
        options: &[],
        without: &["config", "profile"],
        examples: &["intlify release verify"],
        notes: &[],
    },
    Command {
        path: &["release", "verify"],
        summary: "Check a build's output against its Release manifest",
        usage: "[dir] [options]",
        operand: Some(&DIR),
        options: &[],
        without: &["config", "profile"],
        examples: &[
            "intlify release verify",
            "intlify release verify build --json",
        ],
        notes: &[
            "Reads intlify-release.json, which a production build writes at the top of \
             its output, recomputes the manifest's identity, and compares each file it \
             names with the digest of the file's bytes. It names the files that are \
             missing or differ, the first few of many, or each with --json, and an \
             identity that is not the digest of the manifest's content. It reads no \
             configuration file, and writes nothing.",
        ],
    },
];

#[cfg(test)]
mod tests {
    use super::*;

    fn every_option() -> impl Iterator<Item = &'static Opt> {
        GLOBALS.iter().copied().chain(
            COMMANDS
                .iter()
                .flat_map(|command| command.options.iter().copied()),
        )
    }

    #[test]
    fn names_are_lowercase_kebab_case() {
        let kebab = |name: &str| {
            !name.is_empty()
                && !name.starts_with('-')
                && !name.ends_with('-')
                && !name.contains("--")
                && name.chars().all(|c| c.is_ascii_lowercase() || c == '-')
        };
        for opt in every_option() {
            assert!(kebab(opt.name), "{}", opt.name);
            assert!(!opt.name.starts_with("no-"), "{}", opt.name);
        }
        for command in &COMMANDS {
            for word in command.path {
                assert!(kebab(word), "{word}");
            }
        }
    }

    #[test]
    fn no_command_takes_two_options_by_one_name() {
        for command in &COMMANDS {
            let mut names: Vec<&str> = command
                .options
                .iter()
                .copied()
                .chain(command.globals())
                .map(|opt| opt.name)
                .collect();
            let count = names.len();
            names.sort_unstable();
            names.dedup();
            assert_eq!(names.len(), count, "{}", command.name());
            let mut shorts: Vec<char> = command
                .options
                .iter()
                .copied()
                .chain(command.globals())
                .filter_map(|opt| opt.short)
                .collect();
            let count = shorts.len();
            shorts.dedup();
            assert_eq!(shorts.len(), count, "{}", command.name());
        }
    }

    #[test]
    fn a_hint_names_what_a_value_is_and_only_a_value() {
        for opt in every_option() {
            let takes_value = matches!(opt.takes, Takes::Value | Takes::List | Takes::Each);
            assert_eq!(!opt.hint.is_empty(), takes_value, "{}", opt.name);
            assert!(
                opt.hint.chars().all(|c| c.is_ascii_uppercase() || c == '_'),
                "{}",
                opt.hint
            );
        }
    }

    #[test]
    fn a_summary_is_one_line_without_a_period() {
        for summary in every_option()
            .map(|opt| opt.summary)
            .chain(COMMANDS.iter().map(|command| command.summary))
        {
            assert!(!summary.is_empty() && !summary.contains('\n'), "{summary}");
            assert!(!summary.ends_with('.'), "{summary}");
            assert!(
                summary.starts_with(|c: char| c.is_ascii_uppercase()),
                "{summary}"
            );
        }
    }

    #[test]
    fn each_command_below_the_top_has_its_group() {
        for command in &COMMANDS {
            if let Some((_, group)) = command.path.split_last() {
                if !group.is_empty() {
                    let group = find(group).unwrap();
                    assert!(group.children().any(|child| child.path == command.path));
                }
            }
        }
        assert_eq!(
            top().map(|command| command.path[0]).collect::<Vec<_>>(),
            ["init", "registry", "sync", "import", "status", "defer", "release"]
        );
        assert_eq!(
            find(&["registry"])
                .unwrap()
                .children()
                .map(|child| child.path[1])
                .collect::<Vec<_>>(),
            ["init", "update", "confirm"]
        );
        assert_eq!(
            find(&["release"])
                .unwrap()
                .children()
                .map(|child| child.path[1])
                .collect::<Vec<_>>(),
            ["verify"]
        );
        assert!(find(&["registry", "init"])
            .unwrap()
            .children()
            .next()
            .is_none());
        assert!(find(&["fmt"]).is_none());
    }

    #[test]
    fn only_a_command_without_commands_below_it_takes_an_operand() {
        for command in &COMMANDS {
            if command.operand.is_some() {
                assert!(command.children().next().is_none(), "{}", command.name());
                assert!(command.usage.starts_with('['), "{}", command.name());
            }
        }
        let verify = find(&["release", "verify"]).unwrap();
        assert_eq!(verify.operand.map(|operand| operand.default), Some("dist"));
        // It reads a build's output, not the project's configuration.
        assert!(verify.option("config").is_none() && verify.option("profile").is_none());
        assert!(verify.option("cwd").is_some() && verify.option("json").is_some());
    }

    #[test]
    fn a_command_takes_its_own_options_and_the_global_ones_it_does_not_leave_out() {
        let init = find(&["init"]).unwrap();
        assert_eq!(init.option("target-locale").unwrap().name, "target-locale");
        assert_eq!(init.option("json").unwrap().name, "json");
        assert!(init.option("profile").is_none());
        assert!(init.option("continue").is_none());
        assert_eq!(init.short('h').unwrap().name, "help");
        assert!(init.short('x').is_none());
        let confirm = find(&["registry", "confirm"]).unwrap();
        assert_eq!(confirm.option("profile").unwrap().name, "profile");
        assert!(confirm.option("target-locale").is_none());
    }

    #[test]
    fn the_options_that_read_a_value_are_known_to_every_command() {
        for name in [
            "config",
            "cwd",
            "profile",
            "target-locale",
            "from",
            "reporter",
        ] {
            assert!(takes_a_value(name), "{name}");
        }
        for name in ["json", "agents", "help", "bogus"] {
            assert!(!takes_a_value(name), "{name}");
        }
        assert_eq!(
            owners("from").map(Command::name).collect::<Vec<_>>(),
            ["intlify registry confirm"]
        );
        assert_eq!(owners("config").count(), 0);
    }

    #[test]
    fn the_configuration_read_by_default_is_the_one_help_names() {
        assert_eq!(CONFIG.default, Some(crate::command::DEFAULT_CONFIG));
    }

    #[test]
    fn a_switch_on_unless_turned_off_is_shown_as_its_negation() {
        assert!(AGENTS.shown_negated());
        assert_eq!(AGENTS.shown_name(), "no-agents");
        assert!(!JSON.shown_negated());
        assert_eq!(JSON.shown_name(), "json");
        assert!(!CONFIG.shown_negated());
    }

    #[test]
    fn only_a_top_level_command_carries_the_label() {
        assert!(find(&["registry"]).unwrap().labeled());
        assert!(!find(&["registry", "update"]).unwrap().labeled());
        assert_eq!(
            find(&["registry", "update"]).unwrap().name(),
            "intlify registry update"
        );
    }
}
