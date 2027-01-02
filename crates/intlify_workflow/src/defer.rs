// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! `intlify defer`: put off the places whose author has not settled them.
//!
//! It adds each to the record that [`crate::deferred`] keeps, and changes no
//! source, so what a command, a dev server, and a build asked about there they
//! ask about no more. What can only be a mistake is not put off, so a reader is
//! told of that, once the record is read as the next command will.

use std::cmp::Reverse;
use std::collections::BTreeMap;
use std::fmt::Write as _;

use serde_json::{json, Value};

use crate::analysis;
use crate::config::ProjectConfig;
use crate::deferral::{self, amount, places};
use crate::deferred::{
    asks_about_a_string, is_deferrable, Deferrable, Deferral, Deferred, Record, RecordFailure,
    RECORD,
};
use crate::html::{told_of, told_of_others, told_of_page, PAGE};
use crate::identity::{option_words, stops_a_check, IdentityFailure};
use crate::project::{capture, surveyed, warned_and_noted};
use crate::report::{next_json, Context, Next};
use crate::scope::Scope;
use crate::text::{count, next_steps};

/// Another page than `index.html` that a build serves.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Page {
    /// Its path below the project root.
    pub(crate) path: String,
    pub(crate) source: String,
}

/// How many places of each code, by the path of their file.
type Added = BTreeMap<String, BTreeMap<String, usize>>;

/// What `intlify defer` put off.
#[derive(Debug)]
pub(crate) struct PutOff {
    added: Added,
    /// All that is put off now.
    deferral: Deferral,
    /// How many places are left in the project that may be put off, and that
    /// stop a command or a build.
    others: usize,
    /// How many there are of each code that nobody can put off: of what stops a
    /// command, and then of what stops a build.
    remaining: Vec<(String, usize)>,
}

/// How many times what to put off is worked out anew, as another command wrote
/// the record meanwhile. Each time, that one is done.
const TRIES: usize = 16;

/// Put off each place in the part `scope` of the project of `config`, and of
/// `pages`, that is not settled and that its author may put off. Nothing is
/// written where there is none, or where the sources cannot be read again with
/// it put off.
pub(crate) fn defer(
    config: &ProjectConfig,
    scope: &Scope,
    pages: &[Page],
) -> Result<PutOff, IdentityFailure> {
    let context = analysis::context_for(config).map_err(IdentityFailure::Analysis)?;
    let units = capture(config)?;
    let nothing = Record::default();
    let mut places =
        analysis::places_to_put_off(config, &context, &units).map_err(IdentityFailure::Analysis)?;
    let own = told_of_page(&config.root, &nothing).map(|page| (PAGE.to_owned(), page));
    let named = pages.iter();
    let named = named.map(|Page { path, source }| (path.clone(), told_of(path, source, &nothing)));
    for (path, page) in own.into_iter().chain(named) {
        places.extend(page.found.map(|found| (path, found)));
    }
    // What the configuration has nothing ask about is not put off, but for what
    // is behind another place, which is told of once that one is put off.
    let is_named = |place: &Deferrable, before: Option<&Deferrable>| {
        let has_kind = |place: &Deferrable| scope.has_kind(&place.kind);
        if config.text_check || !asks_about_a_string(&place.kind) {
            return has_kind(place);
        }
        before.is_some_and(|before| has_kind(place) || has_kind(before))
    };
    for _ in 0..TRIES {
        let before = Record::read(&config.root).map_err(IdentityFailure::Deferral)?;
        // Each page that was named once is one of the project's since.
        for (path, page) in told_of_others(&config.root, &before) {
            places.extend(page.found.map(|found| (path, found)));
        }
        let named = places.iter().filter(|(path, _)| scope.holds(path));
        let (record, added) = with_more(&before, named, is_named);
        let (stopping, warned, deferral) = match surveyed(config, &context, units.clone(), record) {
            Ok(survey) => (
                Vec::new(),
                warned_and_noted(config, &survey),
                survey.deferral,
            ),
            Err(IdentityFailure::Blocked(stopping, warned, deferral)) => {
                (stopping, warned, *deferral)
            }
            Err(other) => return Err(other),
        };
        let is_written = added.is_empty()
            || before
                .replaced_by(deferral.record(), &config.root)
                .map_err(IdentityFailure::Undeferred)?;
        if !is_written {
            continue;
        }
        let stopping = stopping.iter().map(|item| item.reason.as_str());
        let warned = warned.iter().map(|warning| warning.reason.as_str());
        let warned = warned.filter(|code| stops_a_check(code));
        let others = stopping.clone().chain(warned.clone());
        let others = others.filter(|code| is_deferrable(code)).count();
        let mut remaining = by_code(stopping);
        remaining.extend(by_code(warned));
        return Ok(PutOff {
            added,
            deferral,
            others,
            remaining,
        });
    }
    let record = config.root.join(RECORD);
    Err(IdentityFailure::Undeferred(RecordFailure::InUse(record)))
}

/// `record` with each of `places`, those of each file, that `is_named` holds
/// for, given it and the place it is behind, and how many of them it did not
/// have.
fn with_more<'a>(
    record: &Record,
    places: impl Iterator<Item = (&'a String, &'a Vec<Deferrable>)>,
    is_named: impl Fn(&Deferrable, Option<&Deferrable>) -> bool,
) -> (Record, Added) {
    let (mut record, mut added) = (record.clone(), Added::new());
    for (path, there) in places {
        let kinds = record.add(path, there, |place| {
            is_named(place, place.behind.map(|before| &there[before]))
        });
        if !kinds.is_empty() {
            added.insert(path.clone(), kinds);
        }
    }
    (record, added)
}

/// How many of `codes` there are of each that nobody can put off, the most
/// first.
fn by_code<'a>(codes: impl Iterator<Item = &'a str>) -> Vec<(String, usize)> {
    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    for code in codes.filter(|code| !is_deferrable(code)) {
        *counts.entry(code).or_default() += 1;
    }
    most_first(counts)
}

/// `counts`, the most first, and those as many in the order of their codes.
fn most_first(counts: BTreeMap<&str, usize>) -> Vec<(String, usize)> {
    let counts = counts
        .into_iter()
        .map(|(code, many)| (code.to_owned(), many));
    let mut counts: Vec<(String, usize)> = counts.collect();
    counts.sort_by_key(|(_, many)| Reverse(*many));
    counts
}

/// `counts`, one to a line, as the lines under a sentence.
fn rows(counts: &[(String, usize)]) -> String {
    let names = counts.iter().map(|(code, _)| code.len()).max();
    let digits = counts.iter().map(|(_, many)| many.to_string().len()).max();
    let (names, digits) = (names.unwrap_or_default(), digits.unwrap_or_default());
    let mut out = String::new();
    for (code, many) in counts {
        let _ = writeln!(out, "  {code:<names$}  {many:>digits$}");
    }
    out
}

impl PutOff {
    /// How many places it put off, and in how many files.
    pub(crate) fn added(&self) -> Deferred {
        Deferred {
            places: self.added.values().flat_map(BTreeMap::values).sum(),
            files: self.added.len(),
        }
    }

    /// How many places it put off of each code, the most first.
    fn kinds(&self) -> Vec<(String, usize)> {
        let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
        for (code, many) in self.added.values().flatten() {
            *counts.entry(code).or_default() += many;
        }
        most_first(counts)
    }

    /// The options that list what is put off now of the part `scope`: of the
    /// file that has the most of it, where it is in more than one.
    fn listed(&self, scope: &Scope) -> (Vec<String>, &'static str) {
        let part = self.deferral.within(scope);
        let mut files: BTreeMap<&str, usize> = BTreeMap::new();
        for warning in &part.places {
            *files.entry(&warning.place.path).or_default() += 1;
        }
        let deferred = vec!["--deferred".to_owned()];
        let (file, when) = match most_first(files).as_slice() {
            [(most, _), _, ..] => (
                option_words("--path", most),
                "To list what is deferred in the file that has the most",
            ),
            [(only, _)] if self.deferral.count().files > 1 => (
                option_words("--path", only),
                "To list what is deferred there",
            ),
            _ => return (deferred, "To list what is deferred"),
        };
        ([deferred, file].concat(), when)
    }

    /// What it did, for a reader: how much it put off, of which kinds, and what
    /// that means, what is left that nobody can, and what to do next.
    pub(crate) fn text(&self, context: &Context<'_>) -> String {
        let added = self.added();
        let mut out = String::new();
        if added.places == 0 {
            out.push_str(&self.nothing_new(context.scope));
        } else {
            let now = self.deferral.count();
            let more = if now.places > added.places {
                " more"
            } else {
                ""
            };
            let _ = write!(
                out,
                "Deferred {}{more} {} in {}, in {RECORD}",
                added.places,
                if added.places == 1 { "place" } else { "places" },
                count(added.files, "file", "files"),
            );
            if more.is_empty() {
                out.push('\n');
            } else {
                let _ = writeln!(out, "; {} are deferred now", places(now));
            }
            out.push_str(&rows(&self.kinds()));
            out.push_str(if added.places == 1 {
                "It stops nothing from now on, but is not settled: its text may be shown as written in every locale\n"
            } else {
                "They stop nothing from now on, but are not settled: their text may be shown as written in every locale\n"
            });
            out.push_str("Whether to ship that is for a person to decide\n");
        }
        if self.others > 0 {
            let (places, are, stop) = match self.others {
                1 => ("1 other place".to_owned(), "is", "stops"),
                many => (format!("{many} other places"), "are", "stop"),
            };
            let _ = writeln!(
                out,
                "{places} {are} neither settled nor deferred, and still {stop} a command or a build"
            );
        }
        if context.scope.may_hold_a_page(context.root) {
            let _ = writeln!(
                out,
                "The pages a build serves besides {PAGE} are left out: name each once, as in --path about.html"
            );
        }
        if !self.remaining.is_empty() {
            let these = if context.scope.is_whole() {
                "These cannot be deferred"
            } else {
                "In the whole project, these cannot be deferred"
            };
            let _ = write!(
                out,
                "\n{these}, and have to be fixed:\n{}",
                rows(&self.remaining)
            );
        }
        out + &next_steps(&self.steps(context))
    }

    /// That nothing was put off, as there was nothing more to put off in the
    /// part `scope` of the project.
    fn nothing_new(&self, scope: &Scope) -> String {
        let there = self.deferral.within(scope).count();
        let within = scope.within();
        if there.places > 0 {
            let there = amount(there, scope);
            return format!("Nothing new to defer{within}: {there} deferred already\n");
        }
        let left = match scope.kind() {
            Some(kind) => &format!("no {kind} is left to settle"),
            None if self.remaining.is_empty() => "nothing is left to settle",
            None => "nothing that can be put off is left to settle",
        };
        format!("Nothing to defer{within}: {left}\n")
    }

    /// What to do next, each with its commands, which are given the options of
    /// `context`.
    fn steps(&self, context: &Context<'_>) -> Vec<(String, Vec<String>)> {
        let next = self.next(context).into_iter();
        let mut steps: Vec<(String, Vec<String>)> = next
            .map(|next| (format!("{}, run", next.when), vec![next.line()]))
            .collect();
        if !self.added.is_empty() {
            let commit = "Commit .intlify/deferred with the sources".to_owned();
            steps.push((commit, Vec::new()));
        }
        steps
    }

    /// The commands to run next, each with what for, which are given the options
    /// of `context`.
    fn next(&self, context: &Context<'_>) -> Vec<Next> {
        let mut next = Vec::new();
        let is_left = self.others > 0 || !self.remaining.is_empty();
        if is_left || !self.added.is_empty() {
            let when = if is_left {
                "To see what is left, and how to fix it"
            } else {
                "To give each message an ID"
            };
            next.push(Next::of("registry update", context.options, when));
        }
        if !self.added.is_empty() {
            let (words, when) = self.listed(context.scope);
            let options = [&words[..], context.options].concat();
            next.push(Next::of("status", &options, when));
        }
        next
    }

    /// The same as one JSON document.
    pub(crate) fn json(&self, context: &Context<'_>) -> Value {
        let counted = |counts: &[(String, usize)]| -> Vec<Value> {
            let counts = counts.iter();
            counts
                .map(|(code, many)| json!({ "reason": code, "count": many }))
                .collect()
        };
        let (added, now) = (self.added(), self.deferral.count());
        // It is there once something was put off, though all of that is
        // settled.
        let is_kept = context.root.join(RECORD).exists();
        let mut deferred = json!({ "path": is_kept.then_some(RECORD) });
        for (name, value) in deferral::json(now).as_object().into_iter().flatten() {
            deferred[name] = value.clone();
        }
        json!({
            "deferred": deferred,
            "added": {
                "count": added.places,
                "files": added.files,
                "kinds": counted(&self.kinds()),
            },
            "outcome": if added.places > 0 { "deferred" } else { "unchanged" },
            "deferrable": self.others,
            "remaining": counted(&self.remaining),
            "warnings": [],
            "next": next_json(&self.next(context)),
        })
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::{Path, PathBuf};

    use super::*;
    use crate::config::read_config;
    use crate::scope::WHOLE;
    use crate::test_support::CONFIG;

    /// A string nothing decides about.
    const LABEL: &str = "export const LABEL = 'Save all'\n";
    /// Two of them, and text an element takes that is not written there.
    const MENU: &str = "\
        export const OPEN = 'Open file'\n\
        export const CLOSE = 'Close file'\n\
        export function show(name: string) {\n\
          document.title = `Hello ${name}`\n\
        }\n";
    /// What no build can make, which nobody can put off.
    const STATEMENTS: &str = "\
        import { intent } from 'intlify'\n\
        let label = intent('Hi')\n\
        console.log(label)\n";

    /// A project with `files`, its configuration among them.
    fn project(files: &[(&str, &str)]) -> (tempfile::TempDir, ProjectConfig) {
        let dir = tempfile::tempdir().unwrap();
        for (path, text) in [("intlify.config.json", CONFIG)].iter().chain(files) {
            let path = dir.path().join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        }
        let config = read_config(&dir.path().join("intlify.config.json"), None).unwrap();
        (dir, config)
    }

    /// What `intlify defer --cwd app`, asked for `scope`, writes for a reader and
    /// as a document.
    fn said(put_off: &PutOff, root: &Path, scope: &Scope) -> (String, Value) {
        let options = ["--cwd", "app"].map(str::to_owned);
        let context = Context {
            words: "defer",
            root,
            config: &PathBuf::from("intlify.config.json"),
            options: &options,
            located: &[],
            own: &[],
            scope,
        };
        (put_off.text(&context), put_off.json(&context))
    }

    /// The record of the project at `root`, without its header, one line for
    /// each text.
    fn recorded(root: &Path) -> Vec<String> {
        let text = fs::read_to_string(root.join(RECORD)).unwrap_or_default();
        text.lines().skip(1).map(str::to_owned).collect()
    }

    #[test]
    fn each_place_is_put_off_and_counted_by_its_kind() {
        let (dir, config) = project(&[
            ("index.html", "<p>Welcome</p>"),
            ("src/app.ts", LABEL),
            ("src/menu.ts", MENU),
        ]);
        let put_off = defer(&config, &WHOLE, &[]).unwrap();
        let (text, document) = said(&put_off, dir.path(), &WHOLE);
        assert_eq!(
            text,
            concat!(
                "Deferred 5 places in 3 files, in .intlify/deferred/places.jsonl\n",
                "  text-undecided   3\n",
                "  page-text        1\n",
                "  text-unfollowed  1\n",
                "They stop nothing from now on, but are not settled: their text may be shown as written in every locale\n",
                "Whether to ship that is for a person to decide\n",
                "The pages a build serves besides index.html are left out: name each once, as in --path about.html\n",
                "\n",
                "Next steps:\n",
                "  To give each message an ID, run:\n",
                "    intlify registry update --cwd app\n",
                "  To list what is deferred in the file that has the most, run:\n",
                "    intlify status --deferred --path src/menu.ts --cwd app\n",
                "  Commit .intlify/deferred with the sources\n",
            )
        );
        let kind = |code: &str, count: usize| json!({ "reason": code, "count": count });
        assert_eq!(
            document,
            json!({
                "deferred": { "path": RECORD, "count": 5, "files": 3 },
                "added": {
                    "count": 5,
                    "files": 3,
                    "kinds": [kind("text-undecided", 3), kind("page-text", 1), kind("text-unfollowed", 1)],
                },
                "outcome": "deferred",
                "deferrable": 0,
                "remaining": [],
                "warnings": [],
                "next": [
                    {
                        "command": "intlify registry update --cwd app",
                        "argv": ["intlify", "registry", "update", "--cwd", "app"],
                        "when": "To give each message an ID",
                    },
                    {
                        "command": "intlify status --deferred --path src/menu.ts --cwd app",
                        "argv": ["intlify", "status", "--deferred", "--path", "src/menu.ts", "--cwd", "app"],
                        "when": "To list what is deferred in the file that has the most",
                    },
                ],
            })
        );
        assert_eq!(recorded(dir.path()).len(), 5);
        // The sources stay as they are.
        assert_eq!(
            fs::read_to_string(dir.path().join("src/app.ts")).unwrap(),
            LABEL
        );
    }

    #[test]
    fn one_place_is_said_as_one() {
        let (dir, config) = project(&[("src/app.ts", LABEL)]);
        let put_off = defer(&config, &WHOLE, &[]).unwrap();
        let (text, _) = said(&put_off, dir.path(), &WHOLE);
        assert_eq!(
            text,
            concat!(
                "Deferred 1 place in 1 file, in .intlify/deferred/places.jsonl\n",
                "  text-undecided  1\n",
                "It stops nothing from now on, but is not settled: its text may be shown as written in every locale\n",
                "Whether to ship that is for a person to decide\n",
                "The pages a build serves besides index.html are left out: name each once, as in --path about.html\n",
                "\n",
                "Next steps:\n",
                "  To give each message an ID, run:\n",
                "    intlify registry update --cwd app\n",
                "  To list what is deferred, run:\n",
                "    intlify status --deferred --cwd app\n",
                "  Commit .intlify/deferred with the sources\n",
            )
        );
    }

    #[test]
    fn a_part_is_put_off_and_then_more() {
        let (dir, config) = project(&[
            ("index.html", "<p>Welcome</p>"),
            ("src/app.ts", LABEL),
            ("src/menu.ts", MENU),
        ]);
        let menu = Scope::of(&["src/menu.ts"], Some("text-undecided"));
        let put_off = defer(&config, &menu, &[]).unwrap();
        let (text, document) = said(&put_off, dir.path(), &menu);
        assert!(
            text.starts_with("Deferred 2 places in 1 file, in .intlify/deferred/places.jsonl\n  text-undecided  2\n"),
            "{text}"
        );
        // What is left there and elsewhere stops what it did, and is no part of
        // what cannot be put off.
        assert!(
            text.ends_with(concat!(
                "Whether to ship that is for a person to decide\n",
                "3 other places are neither settled nor deferred, and still stop a command or a build\n",
                "\n",
                "Next steps:\n",
                "  To see what is left, and how to fix it, run:\n",
                "    intlify registry update --cwd app\n",
                "  To list what is deferred, run:\n",
                "    intlify status --deferred --cwd app\n",
                "  Commit .intlify/deferred with the sources\n",
            )),
            "{text}"
        );
        assert_eq!(
            document["deferred"],
            json!({ "path": RECORD, "count": 2, "files": 1 })
        );
        assert_eq!(document["deferrable"], 3);
        assert_eq!(document["remaining"], json!([]));
        assert_eq!(document["next"].as_array().unwrap().len(), 2);
        assert_eq!(recorded(dir.path()).len(), 2);

        let app = Scope::of(&["src/app.ts"], None);
        let put_off = defer(&config, &app, &[]).unwrap();
        let (text, document) = said(&put_off, dir.path(), &app);
        assert!(
            text.starts_with(concat!(
                "Deferred 1 more place in 1 file, in .intlify/deferred/places.jsonl; 3 places in 2 files are deferred now\n",
                "  text-undecided  1\n",
            )),
            "{text}"
        );
        assert!(
            text.contains("\n  To list what is deferred there, run:\n    intlify status --deferred --path src/app.ts --cwd app\n"),
            "{text}"
        );
        assert_eq!(document["added"]["count"], 1);
        assert_eq!(document["deferred"]["count"], 3);
        // Of a kind alone, wherever it is.
        let kind = Scope::of(&[], Some("text-unfollowed"));
        let put_off = defer(&config, &kind, &[]).unwrap();
        assert_eq!(put_off.kinds(), [("text-unfollowed".to_owned(), 1)]);
        assert_eq!(put_off.deferral.count().places, 4);
        // The one that is left is that of the page.
        let (text, _) = said(&put_off, dir.path(), &kind);
        assert!(
            text.contains(concat!(
                "\n1 other place is neither settled nor deferred, and still stops a command or a build\n",
                "\n",
                "Next steps:\n",
                "  To see what is left, and how to fix it, run:\n",
            )),
            "{text}"
        );
    }

    #[test]
    fn a_kind_of_which_nothing_is_left_is_named() {
        let (dir, config) = project(&[("src/app.ts", LABEL)]);
        let kind = Scope::of(&[], Some("page-text"));
        let put_off = defer(&config, &kind, &[]).unwrap();
        let (text, _) = said(&put_off, dir.path(), &kind);
        assert!(
            text.starts_with(concat!(
                "Nothing to defer: no page-text is left to settle\n",
                "1 other place is neither settled nor deferred, ",
            )),
            "{text}"
        );
        assert!(!dir.path().join(RECORD).exists());
    }

    #[test]
    fn what_nobody_can_put_off_is_counted_with_the_command_that_lists_it() {
        let (dir, config) = project(&[("src/app.ts", LABEL), ("src/late.ts", STATEMENTS)]);
        let put_off = defer(&config, &WHOLE, &[]).unwrap();
        let (text, document) = said(&put_off, dir.path(), &WHOLE);
        assert!(
            text.ends_with(concat!(
                "\nThese cannot be deferred, and have to be fixed:\n",
                "  top-level-declaration  1\n",
                "  top-level-statement    1\n",
                "\n",
                "Next steps:\n",
                "  To see what is left, and how to fix it, run:\n",
                "    intlify registry update --cwd app\n",
                "  To list what is deferred, run:\n",
                "    intlify status --deferred --cwd app\n",
                "  Commit .intlify/deferred with the sources\n",
            )),
            "{text}"
        );
        assert_eq!(
            document["remaining"],
            json!([
                { "reason": "top-level-declaration", "count": 1 },
                { "reason": "top-level-statement", "count": 1 },
            ])
        );
        let next: Vec<&Value> = document["next"].as_array().unwrap().iter().collect();
        assert_eq!(next.len(), 2);
        assert_eq!(next[0]["command"], "intlify registry update --cwd app");
        // What could be put off is.
        assert_eq!(document["outcome"], "deferred");
        assert_eq!(document["deferrable"], 0);
        assert_eq!(recorded(dir.path()).len(), 1);
        // They are those of the whole project, whatever part was asked for.
        let part = Scope::of(&["src/app.ts"], None);
        let (text, _) = said(&defer(&config, &part, &[]).unwrap(), dir.path(), &part);
        assert!(
            text.starts_with(concat!(
                "Nothing new to defer in src/app.ts: 1 place is deferred already\n",
                "\n",
                "In the whole project, these cannot be deferred, and have to be fixed:\n",
                "  top-level-declaration  1\n",
            )),
            "{text}"
        );
        assert!(
            text.ends_with(concat!(
                "\n",
                "Next steps:\n",
                "  To see what is left, and how to fix it, run:\n",
                "    intlify registry update --cwd app\n",
            )),
            "{text}"
        );
    }

    #[test]
    fn what_stops_nothing_is_not_left_to_settle() {
        let twice = "\
            import { intent } from 'intlify'\n\
            export const one = () => intent('Hi')\n\
            export const two = () => intent('Hi')\n";
        let (dir, config) = project(&[("src/app.ts", LABEL), ("src/twice.ts", twice)]);
        let put_off = defer(&config, &WHOLE, &[]).unwrap();
        let (text, document) = said(&put_off, dir.path(), &WHOLE);
        assert_eq!(document["remaining"], json!([]), "{text}");
        assert!(!text.contains("message-repeated"), "{text}");
        assert!(
            text.contains("\n  To give each message an ID, run:\n"),
            "{text}"
        );
    }

    #[test]
    fn nothing_new_is_written_where_all_is_put_off_already() {
        let (dir, config) = project(&[("src/app.ts", LABEL)]);
        defer(&config, &WHOLE, &[]).unwrap();
        let record = dir.path().join(RECORD);
        let before = fs::metadata(&record).unwrap().modified().unwrap();
        let put_off = defer(&config, &WHOLE, &[]).unwrap();
        let (text, document) = said(&put_off, dir.path(), &WHOLE);
        assert_eq!(
            text,
            concat!(
                "Nothing new to defer: 1 place in 1 file is deferred already\n",
                "The pages a build serves besides index.html are left out: name each once, as in --path about.html\n",
            )
        );
        assert_eq!(document["outcome"], "unchanged");
        assert_eq!(
            document["added"],
            json!({ "count": 0, "files": 0, "kinds": [] })
        );
        assert_eq!(document["next"], json!([]));
        assert_eq!(fs::metadata(&record).unwrap().modified().unwrap(), before);
        // Of the one file that has it, as the reader named it.
        let part = Scope::of(&["src/app.ts"], None);
        let (text, _) = said(&defer(&config, &part, &[]).unwrap(), dir.path(), &part);
        assert_eq!(
            text,
            "Nothing new to defer in src/app.ts: 1 place is deferred already\n"
        );
    }

    #[test]
    fn a_part_that_may_have_other_pages_says_that_they_are_left_out() {
        let (dir, config) = project(&[
            ("src/app.ts", LABEL),
            ("src/menu/open.ts", LABEL),
            ("src/menu/about.html", "<p>About</p>"),
        ]);
        let pages = "The pages a build serves besides index.html are left out: ";
        let page = Page {
            path: "src/menu/about.html".to_owned(),
            source: "<p>About</p>".to_owned(),
        };
        for (paths, kind, says) in [
            (&[][..], None, true),
            (&[], Some("page-text"), true),
            (&[], Some("text-undecided"), false),
            (&["src/app.ts", "src/menu"], None, true),
            (&["src/menu"], Some("text-undecided"), false),
            (&["src/app.ts"], None, false),
            (&["src/menu/about.html"], None, false),
        ] {
            let scope = Scope::of(paths, kind);
            let put_off = defer(&config, &scope, std::slice::from_ref(&page)).unwrap();
            let (text, _) = said(&put_off, dir.path(), &scope);
            assert_eq!(text.contains(pages), says, "{scope:?}: {text}");
        }
    }

    #[test]
    fn nothing_to_put_off_leaves_no_record() {
        let (dir, config) = project(&[("src/app.ts", "export const SIZE = 3\n")]);
        let put_off = defer(&config, &WHOLE, &[]).unwrap();
        let (text, document) = said(&put_off, dir.path(), &WHOLE);
        assert!(
            text.starts_with(
                "Nothing to defer: nothing is left to settle\nThe pages a build serves "
            ),
            "{text}"
        );
        assert_eq!(
            document["deferred"],
            json!({ "path": null, "count": 0, "files": 0 })
        );
        assert!(!dir.path().join(RECORD).exists());

        let (dir, config) = project(&[("src/late.ts", STATEMENTS)]);
        let put_off = defer(&config, &WHOLE, &[]).unwrap();
        let (text, _) = said(&put_off, dir.path(), &WHOLE);
        assert!(
            text.starts_with("Nothing to defer: nothing that can be put off is left to settle\n"),
            "{text}"
        );
        assert!(text.contains("\nThese cannot be deferred, "), "{text}");
        assert!(!dir.path().join(RECORD).exists());
    }

    #[test]
    fn another_page_is_put_off_by_its_name() {
        let (dir, config) = project(&[
            ("index.html", "<p>Welcome</p>"),
            ("about.html", "<p>About us</p><p>Contact</p>"),
        ]);
        let about = Page {
            path: "about.html".to_owned(),
            source: fs::read_to_string(dir.path().join("about.html")).unwrap(),
        };
        let part = Scope::of(&["about.html"], None);
        let put_off = defer(&config, &part, &[about]).unwrap();
        assert_eq!(put_off.kinds(), [("page-text".to_owned(), 2)]);
        let record = Record::read(dir.path()).unwrap();
        assert_eq!(record.paths().collect::<Vec<_>>(), ["about.html"]);
        assert_eq!(recorded(dir.path()).len(), 2);
    }

    #[test]
    fn a_page_that_was_named_once_is_put_off_with_the_project() {
        let (dir, config) = project(&[
            ("about.html", "<p>About us</p>"),
            ("help.html", "<p>Help</p>"),
        ]);
        let page = |text: &str| {
            fs::write(dir.path().join("about.html"), text).unwrap();
            Page {
                path: "about.html".to_owned(),
                source: text.to_owned(),
            }
        };
        let part = Scope::of(&["about.html"], None);
        defer(&config, &part, &[page("<p>About us</p>")]).unwrap();
        page("<p>About us</p><p>Contact</p>");
        // Nobody named it this time, and the other is one that nobody did.
        let put_off = defer(&config, &WHOLE, &[]).unwrap();
        assert_eq!(put_off.kinds(), [("page-text".to_owned(), 1)]);
        let record = Record::read(dir.path()).unwrap();
        assert_eq!(record.paths().collect::<Vec<_>>(), ["about.html"]);
        assert_eq!(recorded(dir.path()).len(), 2);
    }

    #[test]
    fn what_the_configuration_has_nothing_ask_about_is_not_put_off() {
        let (dir, _) = project(&[("src/app.ts", LABEL), ("src/menu.ts", MENU)]);
        let path = dir.path().join("intlify.config.json");
        let off = CONFIG.replacen(
            "\"policies\"",
            "\"sources\": { \"textCheck\": \"off\" }, \"policies\"",
            1,
        );
        fs::write(&path, off).unwrap();
        let config = read_config(&path, None).unwrap();
        let put_off = defer(&config, &WHOLE, &[]).unwrap();
        assert_eq!(put_off.kinds(), [("text-unfollowed".to_owned(), 1)]);
        let kind = Scope::of(&[], Some("text-undecided"));
        let put_off = defer(&config, &kind, &[]).unwrap();
        let (text, _) = said(&put_off, dir.path(), &kind);
        assert_eq!(
            text,
            "Nothing to defer: no text-undecided is left to settle\n"
        );
        // What was put off while it had them asked about stays so.
        fs::write(&path, CONFIG).unwrap();
        defer(&read_config(&path, None).unwrap(), &WHOLE, &[]).unwrap();
        let before = recorded(dir.path());
        assert_eq!(before.len(), 4);
        defer(&config, &WHOLE, &[]).unwrap();
        assert_eq!(recorded(dir.path()), before);
    }

    #[test]
    fn what_is_in_a_place_is_put_off_with_it_where_no_string_is_asked_about() {
        let config_text = CONFIG.replace(
            "\"policies\"",
            "\"sources\": { \"textCheck\": \"off\" }, \"policies\"",
        );
        let shown = "\
            document.querySelector('#row')!.innerHTML = row(name, 'Sent today')\n\
            document.querySelector('p')!.textContent = name()\n\
            toast('Elsewhere')\n";
        let files = [
            ("intlify.config.json", &*config_text),
            ("src/app.ts", shown),
        ];
        let value = "text-unfollowed";
        let title = "sink-value-dynamic";
        let string = "text-undecided";
        for (kind, kinds, left) in [
            (None, vec![value, string, title], vec![]),
            (Some(value), vec![value, string], vec![title]),
            (Some(title), vec![title], vec![value]),
            // By its own kind, it is put off ahead of the place.
            (Some(string), vec![string], vec![value, title]),
        ] {
            let (dir, config) = project(&files);
            let scope = Scope::of(&[], kind);
            defer(&config, &scope, &[]).unwrap();
            let lines = recorded(dir.path());
            let recorded: Vec<Value> = lines
                .iter()
                .map(|line| serde_json::from_str(line).unwrap())
                .collect();
            let recorded: Vec<&str> = recorded
                .iter()
                .map(|line| line["kind"].as_str().unwrap())
                .collect();
            assert_eq!(recorded, kinds, "{kind:?}");
            // What is left stops a command, and that is all of it.
            let (_, stopping) = crate::project::deferral(&config).unwrap();
            assert_eq!(stopping, left.len(), "{kind:?}");
        }
        // So is what is beside a place, in the value that is shown.
        let beside = [
            files[0],
            (
                "src/app.ts",
                "document.querySelector('p')!.textContent = ok ? 'Sent today' : name\n",
            ),
        ];
        let (dir, config) = project(&beside);
        let put_off = defer(&config, &WHOLE, &[]).unwrap();
        let kinds = [(title.to_owned(), 1), (string.to_owned(), 1)];
        assert_eq!(put_off.kinds(), kinds);
        assert_eq!(crate::project::deferral(&config).unwrap().1, 0);
        assert_eq!(recorded(dir.path()).len(), 2);
        // A string written there since is put off by its own kind too.
        let (dir, config) = project(&files);
        defer(&config, &WHOLE, &[]).unwrap();
        let more = shown.replace("'Sent today'", "'Sent today', 'Not sent'");
        fs::write(dir.path().join("src/app.ts"), more).unwrap();
        let put_off = defer(&config, &Scope::of(&[], Some(string)), &[]).unwrap();
        assert_eq!(put_off.kinds(), [(string.to_owned(), 1)]);
        let lines = recorded(dir.path()).into_iter();
        assert_eq!(lines.filter(|line| line.contains("'Not sent'")).count(), 1);
    }

    #[test]
    fn what_another_command_puts_off_meanwhile_stays_put_off() {
        let (dir, config) = project(&[("src/app.ts", LABEL), ("src/menu.ts", MENU)]);
        let parts = ["src/app.ts", "src/menu.ts"].map(|path| Scope::of(&[path], None));
        std::thread::scope(|threads| {
            for part in &parts {
                threads.spawn(|| defer(&config, part, &[]).unwrap());
            }
        });
        assert_eq!(recorded(dir.path()).len(), 4);
    }

    #[cfg(unix)]
    #[test]
    fn a_record_that_cannot_be_written_puts_nothing_off() {
        use std::os::unix::fs::PermissionsExt as _;
        let (dir, config) = project(&[("src/app.ts", LABEL)]);
        // Nobody can make a directory in the one that would hold it.
        let holder = dir.path().join(".intlify");
        fs::create_dir(&holder).unwrap();
        let writable = |mode| {
            fs::set_permissions(&holder, fs::Permissions::from_mode(mode)).unwrap();
        };
        writable(0o555);
        let failure = defer(&config, &WHOLE, &[]).unwrap_err();
        writable(0o755);
        assert!(
            matches!(
                failure,
                IdentityFailure::Undeferred(RecordFailure::Unwritten(..))
            ),
            "{failure:?}"
        );
        assert!(failure
            .to_string()
            .starts_with("nothing was deferred: cannot write "));
    }

    #[test]
    fn a_record_that_cannot_be_read_is_left_as_it_is() {
        let (dir, config) = project(&[("src/app.ts", LABEL)]);
        let record = dir.path().join(RECORD);
        fs::create_dir_all(record.parent().unwrap()).unwrap();
        fs::write(&record, "nothing of ours\n").unwrap();
        assert!(matches!(
            defer(&config, &WHOLE, &[]),
            Err(IdentityFailure::Deferral(_))
        ));
        assert_eq!(fs::read_to_string(&record).unwrap(), "nothing of ours\n");
    }
}
