// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! The experimental commands' help, as text and as JSON, from the table of
//! commands and options.
//!
//! A command's help has its usage and summary, then its commands, its
//! options in the order of their names, a line pointing to the global
//! options, its examples, and its notes, each section left out when it is
//! empty. Every line fits in 80 columns.

use std::fmt::Write as _;

use serde_json::{json, Value};

use crate::table::{self, Command, Opt, Takes, GLOBALS};

/// The columns every line of help fits in.
pub(crate) const WIDTH: usize = 80;

/// The column a description starts at, at most; a longer name puts its
/// description on the lines below it.
const MAX_COLUMN: usize = 30;

/// What the command line's other commands are and take, for the help of the
/// command line itself.
#[derive(Debug, Clone, Copy)]
pub struct Others<'a> {
    /// Each other command: its name and what it does.
    pub commands: &'a [(&'a str, &'a str)],
    /// Each option only they take: its name as help shows it, with its
    /// value, and what it does.
    pub options: &'a [(&'a str, &'a str)],
}

/// The help of `command`, as text.
pub(crate) fn text(command: &Command) -> String {
    let mut out = format!(
        "Usage: {} {}\n\n{}\n",
        command.name(),
        command.usage,
        summary(command)
    );
    let children: Vec<(String, String)> = command
        .children()
        .map(|child| {
            (
                (*child.path.last().unwrap()).to_owned(),
                child.summary.to_owned(),
            )
        })
        .collect();
    section(&mut out, "Commands", &rows(&children));
    let operands: Vec<(String, String)> = command
        .operand
        .iter()
        .map(|operand| {
            (
                operand.name.to_owned(),
                format!("{} (default: {})", operand.summary, operand.default),
            )
        })
        .collect();
    section(&mut out, "Arguments", &rows(&operands));
    let options: Vec<(String, String)> = sorted(command.options)
        .into_iter()
        .map(|opt| (shown(opt), described(opt)))
        .collect();
    section(&mut out, "Options", &rows(&options));
    let globals: Vec<String> = command
        .globals()
        .map(|opt| format!("--{}", opt.name))
        .collect();
    section(
        &mut out,
        "Global Options",
        &wrapped(&format!("{} (see intlify --help)", globals.join(", ")), 2),
    );
    let examples = command
        .examples
        .iter()
        .fold(String::new(), |mut out, example| {
            let _ = writeln!(out, "    {example}");
            out
        });
    section(&mut out, "Examples", &examples);
    let notes: Vec<String> = command.notes.iter().map(|note| wrapped(note, 2)).collect();
    section(&mut out, "Notes", &notes.join("\n"));
    out
}

/// The help of the command line itself, as text: its other commands, the
/// experimental ones, and the options of each.
pub fn root(others: Others<'_>) -> String {
    let mut out = "Usage: intlify [options] <command>\n".to_owned();
    let other: Vec<(String, String)> = others
        .commands
        .iter()
        .map(|(name, summary)| ((*name).to_owned(), (*summary).to_owned()))
        .collect();
    section(&mut out, "Commands", &rows(&other));
    let top: Vec<(String, String)> = table::top()
        .map(|command| (command.path[0].to_owned(), command.summary.to_owned()))
        .collect();
    section(&mut out, "Translate (experimental)", &rows(&top));
    let globals = |shared: bool| -> Vec<(String, String)> {
        sorted(&GLOBALS)
            .into_iter()
            .filter(|opt| opt.shared == shared)
            .map(|opt| (shown(opt), described(opt)))
            .collect()
    };
    section(&mut out, "Global Options", &rows(&globals(true)));
    section(
        &mut out,
        "Options of the translate commands",
        &rows(&globals(false)),
    );
    let other_options: Vec<(String, String)> = others
        .options
        .iter()
        .map(|(name, summary)| ((*name).to_owned(), (*summary).to_owned()))
        .collect();
    section(
        &mut out,
        "Options of the other commands",
        &rows(&other_options),
    );
    out
}

/// The help of `command` as one JSON document: its path, summary, label,
/// usage, the commands below it, the word it takes after its own words, if
/// any, its options and the global ones, and its examples.
pub(crate) fn json(command: &Command) -> Value {
    json!({
        "path": command.name(),
        "summary": command.summary,
        "lifecycle": "experimental",
        "usage": format!("{} {}", command.name(), command.usage),
        "commands": command
            .children()
            .map(|child| json!({ "path": child.name(), "summary": child.summary }))
            .collect::<Vec<_>>(),
        "arguments": command
            .operand
            .iter()
            .map(|operand| {
                json!({
                    "name": operand.name,
                    "required": false,
                    "default": operand.default,
                    "summary": operand.summary,
                })
            })
            .collect::<Vec<_>>(),
        "options": sorted(command.options).into_iter().map(option_json).collect::<Vec<_>>(),
        "globalOptions": sorted(&command.globals().collect::<Vec<_>>())
            .into_iter()
            .map(option_json)
            .collect::<Vec<_>>(),
        "examples": command.examples,
    })
}

/// The help of the command line itself as one JSON document. Its
/// `otherOptions` are the options only the other commands take, each with
/// its name, its value, and what it does.
pub fn root_json(others: Others<'_>) -> Value {
    let other = others.commands.iter().map(|(name, summary)| {
        json!({ "path": format!("intlify {name}"), "summary": summary, "lifecycle": null })
    });
    let top = table::top().map(|command| {
        json!({ "path": command.name(), "summary": command.summary, "lifecycle": "experimental" })
    });
    json!({
        "path": "intlify",
        "summary": null,
        "lifecycle": null,
        "usage": "intlify [options] <command>",
        "commands": other.chain(top).collect::<Vec<_>>(),
        "options": [],
        "globalOptions": sorted(&GLOBALS).into_iter().map(option_json).collect::<Vec<_>>(),
        "otherOptions": others
            .options
            .iter()
            .map(|(shown, summary)| {
                let (name, hint) = shown
                    .split_once(' ')
                    .map_or((*shown, None), |(name, hint)| (name, Some(hint)));
                json!({ "name": name, "hint": hint, "summary": summary })
            })
            .collect::<Vec<_>>(),
        "examples": [],
    })
}

/// One option in the help as JSON, as its text help shows it.
fn option_json(opt: &Opt) -> Value {
    let kind = match opt.takes {
        Takes::Nothing | Takes::Switch => "boolean",
        Takes::Value | Takes::Each => "string",
        Takes::List => "list",
    };
    let default = match opt.takes {
        Takes::Value | Takes::List | Takes::Each => opt.default,
        Takes::Nothing | Takes::Switch => None,
    };
    json!({
        "name": format!("--{}", opt.shown_name()),
        "short": opt.short.map(|short| format!("-{short}")),
        "type": kind,
        "hint": (!opt.hint.is_empty()).then(|| format!("<{}>", opt.hint)),
        "default": default,
        "repeatable": matches!(opt.takes, Takes::List | Takes::Each),
        "summary": opt.summary,
    })
}

/// The summary line of `command`, with its label.
fn summary(command: &Command) -> String {
    if command.labeled() {
        format!("{} (experimental)", command.summary)
    } else {
        command.summary.to_owned()
    }
}

/// `options` in the order of the names help shows.
fn sorted<'a>(options: &[&'a Opt]) -> Vec<&'a Opt> {
    let mut sorted = options.to_vec();
    sorted.sort_by_key(|opt| opt.shown_name());
    sorted
}

/// An option as help shows it: its short name, its long name, and its value.
fn shown(opt: &Opt) -> String {
    let mut shown = String::new();
    if let Some(short) = opt.short {
        let _ = write!(shown, "-{short}, ");
    }
    let _ = write!(shown, "--{}", opt.shown_name());
    if !opt.hint.is_empty() {
        let _ = write!(shown, " <{}>", opt.hint);
    }
    shown
}

/// What an option does, with its default when it reads a value.
fn described(opt: &Opt) -> String {
    match (opt.takes, opt.default) {
        (Takes::Value | Takes::List | Takes::Each, Some(default)) => {
            format!("{} (default: {default})", opt.summary)
        }
        _ => opt.summary.to_owned(),
    }
}

/// Add a section to `out`: a blank line, its heading, and its body, which
/// ends its last line, unless the body is empty.
fn section(out: &mut String, heading: &str, body: &str) {
    if !body.is_empty() {
        let _ = write!(out, "\n{heading}:\n{body}");
    }
}

/// Rows of names and descriptions, indented by two spaces, each description
/// starting at one column.
fn rows(entries: &[(String, String)]) -> String {
    let widest = entries
        .iter()
        .map(|(name, _)| name.chars().count())
        .max()
        .unwrap_or(0);
    let column = (2 + widest + 2).min(MAX_COLUMN);
    let mut out = String::new();
    for (name, text) in entries {
        let width = 2 + name.chars().count();
        let lines = wrapped(text, column);
        if width + 2 <= column {
            let _ = write!(out, "  {name}{}", &lines[width..]);
        } else {
            let _ = write!(out, "  {name}\n{lines}");
        }
    }
    out
}

/// `text` in lines of at most [`WIDTH`] columns, each indented by `indent`
/// spaces. A word longer than a line has a line of its own.
fn wrapped(text: &str, indent: usize) -> String {
    let pad = " ".repeat(indent);
    let mut out = String::new();
    let mut line = String::new();
    for word in text.split(' ').filter(|word| !word.is_empty()) {
        if !line.is_empty() && indent + line.chars().count() + 1 + word.chars().count() > WIDTH {
            let _ = writeln!(out, "{pad}{line}");
            line.clear();
        }
        if !line.is_empty() {
            line.push(' ');
        }
        line.push_str(word);
    }
    if !line.is_empty() {
        let _ = writeln!(out, "{pad}{line}");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::args::{read, Asked};
    use crate::table::{find, COMMANDS};

    const OTHERS: Others<'static> = Others {
        commands: &[("fmt", "Format MF2 files")],
        options: &[(
            "--reporter <text|json>",
            "Report as text, or as one JSON document",
        )],
    };

    fn help_of(path: &[&str]) -> String {
        text(find(path).unwrap())
    }

    #[test]
    fn every_line_of_help_fits_in_eighty_columns() {
        for command in &COMMANDS {
            for line in text(command).lines() {
                assert!(line.chars().count() <= WIDTH, "{}: {line}", command.name());
                assert_eq!(line, line.trim_end(), "{}: {line}", command.name());
            }
        }
        for line in root(OTHERS).lines() {
            assert!(line.chars().count() <= WIDTH, "{line}");
        }
    }

    #[test]
    fn every_example_reads_as_its_command_or_one_below_it() {
        for command in &COMMANDS {
            for example in command.examples {
                let words: Vec<String> = example.split(' ').skip(1).map(str::to_owned).collect();
                assert_eq!(example.split(' ').next(), Some("intlify"), "{example}");
                match read(&words) {
                    Some(Ok(Asked::Run(given))) => {
                        assert!(given.command.path.starts_with(command.path), "{example}");
                        assert!(given.command.children().next().is_none(), "{example}");
                    }
                    other => panic!("{example}: {other:?}"),
                }
            }
        }
    }

    #[test]
    fn the_help_of_a_command_with_options_has_each_section() {
        assert_eq!(
            help_of(&["init"]),
            concat!(
                "Usage: intlify init [options]\n",
                "\n",
                "Create the configuration file, and give each message an ID (experimental)\n",
                "\n",
                "Options:\n",
                "  --no-agents               Leave AGENTS.md and CLAUDE.md alone\n",
                "  --no-register             Read no source, and turn off the check of every\n",
                "                            string\n",
                "  --project <PROJECT>       The project's ID (default: the package.json name,\n",
                "                            else the directory's name)\n",
                "  --source-locale <LOCALE>  The locale UI text is written in (default: en)\n",
                "  --target-locale <LOCALE>  Locales to translate UI text into, separated by\n",
                "                            commas\n",
                "\n",
                "Global Options:\n",
                "  --config, --cwd, --help, --json, --version (see intlify --help)\n",
                "\n",
                "Examples:\n",
                "    intlify init --target-locale ja\n",
                "    intlify init --source-locale en --target-locale \"ja,fr\" --no-agents\n",
                "\n",
                "Notes:\n",
                "  Writes the configuration file, and beside it an identity registry in\n",
                "  .intlify/registry and a section for coding agents in AGENTS.md, which is made\n",
                "  when there is none; a CLAUDE.md that is there and is no link gets the line\n",
                "  @AGENTS.md. Nothing is written over an existing configuration file or\n",
                "  registry. --config names the file to create.\n",
                "\n",
                "  Then it reads the sources, as intlify registry update does: it gives each\n",
                "  message an ID, and names the strings to decide about. Where it finds UI text\n",
                "  it cannot localize, it names the places, gives no ID, and exits 1; what it\n",
                "  wrote stays, so fix each and run intlify registry update. With --no-register\n",
                "  it reads no source, and the configuration it writes turns off the check of\n",
                "  every string.\n",
                "\n",
                "  After editing UI text, run intlify registry update. To translate, run intlify\n",
                "  sync, fill each candidate in .intlify/work-set.json, and run intlify import;\n",
                "  intlify status shows what is left to translate. Then build.\n",
            )
        );
    }

    #[test]
    fn the_help_of_a_group_lists_its_commands_without_its_label_below_it() {
        assert_eq!(
            help_of(&["registry"]),
            concat!(
                "Usage: intlify registry <command> [options]\n",
                "\n",
                "Keep the project's identity registry (experimental)\n",
                "\n",
                "Commands:\n",
                "  init     Create an empty identity registry\n",
                "  update   Update the identity registry from the sources\n",
                "  confirm  Choose IDs for the declarations an update stopped at, and update\n",
                "\n",
                "Global Options:\n",
                "  --config, --cwd, --help, --json, --profile, --version (see intlify --help)\n",
                "\n",
                "Examples:\n",
                "    intlify registry update\n",
            )
        );
        assert!(help_of(&["registry", "update"])
            .contains("\n\nUpdate the identity registry from the sources\n\nGlobal Options:\n"));
    }

    #[test]
    fn the_help_of_confirm_shows_each_choice_and_how_they_are_read() {
        assert_eq!(
            help_of(&["registry", "confirm"]),
            concat!(
                "Usage: intlify registry confirm <choice>... [options]\n",
                "\n",
                "Choose IDs for the declarations an update stopped at, and update\n",
                "\n",
                "Options:\n",
                "  --allocate <PLACE>  Give the declaration at this place a new ID\n",
                "  --continue <PLACE>  Keep an ID through the edit to the declaration at this\n",
                "                      place\n",
                "  --from <ID>         The ID to keep or give back, after its --continue or\n",
                "                      --restore\n",
                "  --reason <TEXT>     Why, kept in the registry, after its choice\n",
                "  --restore <PLACE>   Give a retired ID back to the declaration at this place\n",
                "\n",
                "Global Options:\n",
                "  --config, --cwd, --help, --json, --profile, --version (see intlify --help)\n",
                "\n",
                "Examples:\n",
                "    intlify registry confirm --continue <PLACE> --from <ID>\n",
                "    intlify registry confirm --allocate <PLACE> --reason <TEXT>\n",
                "\n",
                "Notes:\n",
                "  A choice is --continue <PLACE> --from <ID>, --allocate <PLACE>, or --restore\n",
                "  <PLACE> --from <ID>, and its --reason, if any, comes right after it. A place\n",
                "  is path:line:column, as the update printed it. The choices and the update are\n",
                "  one run: nothing is kept when it stops.\n",
            )
        );
    }

    #[test]
    fn the_help_of_the_command_line_has_both_kinds_of_commands_and_options() {
        assert_eq!(
            root(OTHERS),
            concat!(
                "Usage: intlify [options] <command>\n",
                "\n",
                "Commands:\n",
                "  fmt  Format MF2 files\n",
                "\n",
                "Translate (experimental):\n",
                "  init      Create the configuration file, and give each message an ID\n",
                "  registry  Keep the project's identity registry\n",
                "  sync      Write the untranslated messages to a work set\n",
                "  import    Import the filled work set into the Store\n",
                "  status    Show each message and the state of its translations\n",
                "  defer     Put off what is not settled, and ship it as written until it is\n",
                "  release   Check the Release a production build writes\n",
                "\n",
                "Global Options:\n",
                "  --config <FILE>  The configuration file (default: intlify.config.json)\n",
                "  -h, --help       Show help\n",
                "  -V, --version    Show the version\n",
                "\n",
                "Options of the translate commands:\n",
                "  --cwd <DIR>          Run as if started in this directory\n",
                "  --json               Print the result as one JSON document\n",
                "  --profile <PROFILE>  The profile to use when the configuration declares\n",
                "                       several\n",
                "\n",
                "Options of the other commands:\n",
                "  --reporter <text|json>  Report as text, or as one JSON document\n",
            )
        );
    }

    #[test]
    fn the_help_of_a_command_that_takes_an_operand_shows_it() {
        assert_eq!(
            text(find(&["release", "verify"]).unwrap()),
            concat!(
                "Usage: intlify release verify [dir] [options]\n",
                "\n",
                "Check a build's output against its Release manifest\n",
                "\n",
                "Arguments:\n",
                "  dir  The directory the build wrote its output to (default: dist)\n",
                "\n",
                "Global Options:\n",
                "  --cwd, --help, --json, --version (see intlify --help)\n",
                "\n",
                "Examples:\n",
                "    intlify release verify\n",
                "    intlify release verify build --json\n",
                "\n",
                "Notes:\n",
                "  Reads intlify-release.json, which a production build writes at the top of its\n",
                "  output, recomputes the manifest's identity, and compares each file it names\n",
                "  with the digest of the file's bytes. It names the files that are missing or\n",
                "  differ, the first few of many, or each with --json, and an identity that is\n",
                "  not the digest of the manifest's content. It reads no configuration file, and\n",
                "  writes nothing.\n",
            )
        );
        let verify = json(find(&["release", "verify"]).unwrap());
        assert_eq!(verify["usage"], "intlify release verify [dir] [options]");
        assert_eq!(
            verify["arguments"],
            json!([{
                "name": "dir",
                "required": false,
                "default": "dist",
                "summary": "The directory the build wrote its output to",
            }])
        );
        assert_eq!(json(find(&["init"]).unwrap())["arguments"], json!([]));
    }

    #[test]
    fn the_help_as_json_has_the_same_options() {
        let init = json(find(&["init"]).unwrap());
        assert_eq!(init["path"], "intlify init");
        assert_eq!(init["lifecycle"], "experimental");
        assert_eq!(init["usage"], "intlify init [options]");
        assert_eq!(init["commands"], json!([]));
        assert_eq!(
            init["options"],
            json!([
                { "name": "--no-agents", "short": null, "type": "boolean", "hint": null, "default": null, "repeatable": false, "summary": "Leave AGENTS.md and CLAUDE.md alone" },
                { "name": "--no-register", "short": null, "type": "boolean", "hint": null, "default": null, "repeatable": false, "summary": "Read no source, and turn off the check of every string" },
                { "name": "--project", "short": null, "type": "string", "hint": "<PROJECT>", "default": null, "repeatable": false, "summary": "The project's ID (default: the package.json name, else the directory's name)" },
                { "name": "--source-locale", "short": null, "type": "string", "hint": "<LOCALE>", "default": "en", "repeatable": false, "summary": "The locale UI text is written in" },
                { "name": "--target-locale", "short": null, "type": "list", "hint": "<LOCALE>", "default": null, "repeatable": true, "summary": "Locales to translate UI text into, separated by commas" },
            ])
        );
        let names = |value: &Value| -> Vec<String> {
            value
                .as_array()
                .unwrap()
                .iter()
                .map(|opt| opt["name"].as_str().unwrap().to_owned())
                .collect()
        };
        assert_eq!(
            names(&init["globalOptions"]),
            ["--config", "--cwd", "--help", "--json", "--version"]
        );
        assert_eq!(init["globalOptions"][2]["short"], "-h");
        let identity = json(find(&["registry"]).unwrap());
        assert_eq!(
            identity["commands"],
            json!([
                { "path": "intlify registry init", "summary": "Create an empty identity registry" },
                { "path": "intlify registry update", "summary": "Update the identity registry from the sources" },
                { "path": "intlify registry confirm", "summary": "Choose IDs for the declarations an update stopped at, and update" },
            ])
        );
        let confirm = json(find(&["registry", "confirm"]).unwrap());
        assert_eq!(
            names(&confirm["options"]),
            [
                "--allocate",
                "--continue",
                "--from",
                "--reason",
                "--restore"
            ]
        );
        // A choice is given again for each declaration.
        for opt in confirm["options"].as_array().unwrap() {
            assert_eq!(
                (opt["type"].clone(), opt["repeatable"].clone()),
                (json!("string"), json!(true))
            );
        }
        let root = root_json(OTHERS);
        assert_eq!(
            root["commands"][0],
            json!({ "path": "intlify fmt", "summary": "Format MF2 files", "lifecycle": null })
        );
        assert_eq!(root["commands"][1]["path"], "intlify init");
        assert_eq!(root["commands"][1]["lifecycle"], "experimental");
        assert_eq!(
            names(&root["globalOptions"]),
            [
                "--config",
                "--cwd",
                "--help",
                "--json",
                "--profile",
                "--version"
            ]
        );
        // The options only the other commands take are there too.
        assert_eq!(
            root["otherOptions"],
            json!([{ "name": "--reporter", "hint": "<text|json>", "summary": "Report as text, or as one JSON document" }])
        );
    }

    #[test]
    fn a_long_name_puts_its_description_below_it() {
        let entries = [
            ("--a".to_owned(), "Short".to_owned()),
            (format!("--{}", "x".repeat(40)), "Below its name".to_owned()),
        ];
        assert_eq!(
            rows(&entries),
            format!(
                "  --a                         Short\n  --{}\n{}Below its name\n",
                "x".repeat(40),
                " ".repeat(MAX_COLUMN)
            )
        );
        assert_eq!(rows(&[]), "");
    }

    #[test]
    fn text_wraps_at_the_width_with_its_indent() {
        let text = "word ".repeat(30);
        let lines = wrapped(&text, 4);
        assert!(lines
            .lines()
            .all(|line| line.len() <= WIDTH && line.starts_with("    word")));
        assert_eq!(lines.lines().count(), 2);
        assert_eq!(
            wrapped(&"x".repeat(90), 2),
            format!("  {}\n", "x".repeat(90))
        );
        assert_eq!(wrapped("", 2), "");
        // A line of exactly the width stays one line.
        let full = format!("{} {}", "a".repeat(37), "b".repeat(40));
        assert_eq!(wrapped(&full, 2), format!("  {full}\n"));
        // Spaces between words count once.
        assert_eq!(wrapped("a  b ", 0), "a b\n");
    }
}
