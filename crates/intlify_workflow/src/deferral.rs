// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! What a command says of the places whose author put them off: how many there
//! are, and the command that lists them.
//!
//! Nothing stops at such a place, so nothing but this keeps a reader from
//! taking a command that ends well for one that found nothing to settle.

use serde_json::{json, Value};

use crate::deferred::{Deferral, Deferred};
use crate::findings::{Findings, Onward};
use crate::fit::{fitted_in, MOST};
use crate::identity::intlify_line;
use crate::report::{self, next_json, Context, Next};
use crate::scope::Scope;
use crate::table;
use crate::text::{self, count};

/// How many places are put off, and in how many files.
pub(crate) fn places(deferred: Deferred) -> String {
    format!(
        "{} in {}",
        count(deferred.places, "place", "places"),
        count(deferred.files, "file", "files")
    )
}

/// That so many places are put off and not settled, as a clause.
pub(crate) fn not_settled(deferred: Deferred) -> String {
    let are = if deferred.places == 1 { "is" } else { "are" };
    format!("Deferred: {} {are} not settled yet", places(deferred))
}

/// The command that lists `many` places that are put off, given `options`, as
/// a clause that says so.
fn listed_by(many: usize, options: &[String]) -> String {
    let command = intlify_line("status --deferred", options);
    let them = if many == 1 { "it" } else { "them" };
    format!("`{command}` lists {them}")
}

/// How much is put off after a command that read the project, as a line for a
/// reader; empty where nothing is. The command it names is given `options`.
pub(crate) fn after(deferred: Deferred, options: &[String]) -> String {
    if deferred.places == 0 {
        return String::new();
    }
    let listed = listed_by(deferred.places, options);
    format!("{}; {listed}\n", not_settled(deferred))
}

/// How much is put off besides the diagnostics that stop a command, which are
/// so many, as a line for a reader; empty where nothing is. The command it
/// names is given `options`.
pub(crate) fn besides(stopping: usize, deferral: &Deferral, options: &[String]) -> String {
    let deferred = deferral.count();
    if deferred.places == 0 {
        return String::new();
    }
    let these = if stopping == 1 {
        "this one"
    } else {
        "among these"
    };
    format!(
        "Already deferred, and not {these}: {}; {}\n",
        places(deferred),
        listed_by(deferred.places, options)
    )
}

/// How much is put off in the part `scope` of the project, with the verb that
/// follows, as in `3 places in 2 files are`. In a part of one kind of
/// diagnostic, the code of that kind stands for the word "places". In a part
/// that names the one file they are in, the number of files is left out.
pub(crate) fn amount(deferred: Deferred, scope: &Scope) -> String {
    let Deferred { places, files } = deferred;
    let are = if places == 1 { "is" } else { "are" };
    let what = match scope.kind() {
        Some(kind) => format!("{places} {kind}"),
        None => count(places, "place", "places"),
    };
    // The part may be the one file they are in.
    if files == 1 && !scope.within().is_empty() {
        format!("{what} {are}")
    } else {
        format!("{what} in {} {are}", count(files, "file", "files"))
    }
}

/// How much is put off in the part `scope` of the project, as a line of a
/// report of that part, which names the option that lists it. Empty where
/// nothing is.
pub(crate) fn counted(deferred: Deferred, scope: &Scope) -> String {
    if deferred.places == 0 {
        return String::new();
    }
    let them = if deferred.places == 1 { "it" } else { "them" };
    format!(
        "Deferred{}: {} not settled yet; --{} lists {them}\n",
        scope.within(),
        amount(deferred, scope),
        table::DEFERRED.name,
    )
}

/// The command that gives each place that is put off in the part `scope` of
/// the project, given `options`, with `when` to run it.
fn every(scope: &Scope, options: &[String], when: &str) -> Next {
    let mut words = vec![format!("--{}", table::DEFERRED.name)];
    words.extend(scope.words());
    words.push(format!("--{}", table::JSON.name));
    words.extend_from_slice(options);
    Next::of("status", &words, when)
}

/// Each place that is put off in the part of the project `context` says, for a
/// reader, as a report lists warnings: by kind, with the files to settle first
/// and the command that lists more where there is no room for each. `stopping`
/// is how many diagnostics stop a command besides.
pub(crate) fn listed_text(deferral: &Deferral, stopping: usize, context: &Context<'_>) -> String {
    let (scope, options) = (context.scope, context.options);
    let found = Findings::deferred(deferral, scope);
    let onward = Onward::from(&found, options);
    let part = deferral.within(scope);
    let nothing = if part.count().places == 0 {
        let nothing = found.nothing_left();
        nothing.unwrap_or_else(|| "No place is deferred.".to_owned()) + "\n"
    } else {
        String::new()
    };
    let stop = stopping_besides(stopping, options);
    let settled = (!part.places.is_empty())
        .then(|| Next::of("registry update", options, "After settling any of these"));
    // A list of one kind has to come to an end.
    let least = usize::from(scope.kind().is_some());
    fitted_in(MOST, found.places_on(), least, |form| {
        let mut next: Vec<Next> = onward.more(form).into_iter().collect();
        // That command leads to those to settle next, and not to each. One of a
        // single kind goes on to the last.
        if !next.is_empty() && scope.kind().is_none() {
            next.push(every(scope, options, "To list each of them"));
        }
        next.extend(settled.clone());
        let parts = [
            found.deferred_text(form),
            onward.files_text(form),
            format!("{nothing}{stop}"),
            text::steps(&next, next.len(), form),
        ];
        let parts = parts.into_iter().filter(|part| !part.is_empty());
        parts.collect::<Vec<_>>().join("\n")
    })
}

/// That so many diagnostics stop a command besides what is put off, as a line
/// for a reader; empty where none does. The command it names is given
/// `options`.
fn stopping_besides(stopping: usize, options: &[String]) -> String {
    let command = intlify_line("status", options);
    match stopping {
        0 => String::new(),
        1 => format!("1 diagnostic that is not deferred stops a command; `{command}` lists it\n"),
        many => format!(
            "{many} diagnostics that are not deferred stop a command; `{command}` lists them\n"
        ),
    }
}

/// The same places as one JSON document, each kind of them with all of its
/// places, and what to run once some are settled.
pub(crate) fn listed_json(deferral: &Deferral, context: &Context<'_>) -> Value {
    let part = deferral.within(context.scope);
    let mut deferred = json(part.count());
    deferred["kinds"] = report::places_by_kind(&part.places).into();
    let next = (!part.places.is_empty()).then(|| {
        Next::of(
            "registry update",
            context.options,
            "After settling any of these",
        )
    });
    let totals = json!({ "deferred": deferral.count().places });
    let mut document: serde_json::Map<String, Value> =
        report::part(context.scope, totals).into_iter().collect();
    for (name, value) in [
        ("deferred", deferred),
        ("warnings", json!([])),
        ("next", next_json(next.as_slice()).into()),
    ] {
        document.insert(name.to_owned(), value);
    }
    document.into()
}

/// How much is put off, as JSON.
pub(crate) fn json(deferred: Deferred) -> Value {
    json!({ "count": deferred.places, "files": deferred.files })
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;
    use crate::command::DEFAULT_CONFIG;
    use crate::identity::Warning;
    use crate::scope::WHOLE;
    use crate::test_support::{put_off, warning};

    fn options() -> Vec<String> {
        vec!["--cwd".to_owned(), "my app".to_owned()]
    }

    /// So many places, in so many files.
    const fn deferred(places: usize, files: usize) -> Deferred {
        Deferred { places, files }
    }

    #[test]
    fn a_command_that_read_the_project_says_how_much_is_put_off() {
        let list = "`intlify status --deferred --cwd \"my app\"` lists";
        for (deferred, said) in [
            (deferred(0, 0), String::new()),
            (
                deferred(1, 1),
                format!("Deferred: 1 place in 1 file is not settled yet; {list} it\n"),
            ),
            (
                deferred(12, 3),
                format!("Deferred: 12 places in 3 files are not settled yet; {list} them\n"),
            ),
        ] {
            assert_eq!(after(deferred, &options()), said);
        }
    }

    #[test]
    fn a_command_that_stops_says_how_much_is_put_off_besides() {
        let list = "`intlify status --deferred --cwd \"my app\"` lists";
        let one = || vec![warning("page-text", "src/a.ts", 4)];
        for (stopping, deferral, said) in [
            (2, put_off(Vec::new()), String::new()),
            (
                2,
                put_off(one()),
                format!("Already deferred, and not among these: 1 place in 1 file; {list} it\n"),
            ),
            (
                1,
                put_off(three()),
                format!("Already deferred, and not this one: 3 places in 2 files; {list} them\n"),
            ),
        ] {
            assert_eq!(besides(stopping, &deferral, &options()), said);
        }
    }

    #[test]
    fn a_part_is_counted_in_its_own_words() {
        let (file, directory) = (Scope::of(&["src/a.ts"], None), Scope::of(&["src"], None));
        let kind = Scope::of(&[], Some("page-text"));
        for (deferred, scope, said) in [
            (deferred(0, 0), &WHOLE, ""),
            (
                deferred(1, 1),
                &WHOLE,
                "Deferred: 1 place in 1 file is not settled yet; --deferred lists it\n",
            ),
            (
                deferred(3, 2),
                &WHOLE,
                "Deferred: 3 places in 2 files are not settled yet; --deferred lists them\n",
            ),
            // The file is named already.
            (
                deferred(3, 1),
                &file,
                "Deferred in src/a.ts: 3 places are not settled yet; --deferred lists them\n",
            ),
            (
                deferred(3, 2),
                &directory,
                "Deferred in src: 3 places in 2 files are not settled yet; --deferred lists them\n",
            ),
            (
                deferred(1, 1),
                &kind,
                "Deferred: 1 page-text in 1 file is not settled yet; --deferred lists it\n",
            ),
            (
                deferred(4, 1),
                &Scope::of(&["src/a.ts"], Some("page-text")),
                "Deferred in src/a.ts: 4 page-text are not settled yet; --deferred lists them\n",
            ),
        ] {
            assert_eq!(counted(deferred, scope), said);
        }
    }

    /// What `intlify status --deferred --cwd "my app"` writes of the part
    /// `scope` of a project whose author put off `deferral`, where so many
    /// diagnostics stop a command: for a reader, and as a document.
    fn listed(deferral: &Deferral, stopping: usize, scope: &Scope) -> (String, Value) {
        let context = Context {
            words: "status",
            root: Path::new("."),
            config: Path::new(DEFAULT_CONFIG),
            options: &options(),
            located: &[],
            own: &[],
            scope,
        };
        (
            listed_text(deferral, stopping, &context),
            listed_json(deferral, &context),
        )
    }

    /// Two places in one file, and one in another.
    fn three() -> Vec<Warning> {
        vec![
            warning("text-undecided", "src/a.ts", 3),
            warning("page-text", "src/a.ts", 4),
            warning("text-undecided", "src/b.ts", 5),
        ]
    }

    #[test]
    fn a_list_has_each_place_by_its_kind_as_a_report_does() {
        let (text, document) = listed(&put_off(three()), 0, &WHOLE);
        assert_eq!(
            text,
            concat!(
                "Deferred: 3 places in 2 files are not settled yet\n",
                "  text-undecided: It is text-undecided.\n",
                "  fix: Fix it.\n",
                "    src/a.ts:3:1  'a'\n",
                "    src/b.ts:5:1  'a'\n",
                "  page-text: It is page-text.\n",
                "  fix: Fix it.\n",
                "    src/a.ts:4:1  'a'\n",
                "\n",
                "After settling any of these, run:\n",
                "    intlify registry update --cwd \"my app\"\n",
            )
        );
        let place = |path: &str, line: usize| json!({ "path": path, "line": line, "column": 1, "text": "'a'", "about": null });
        assert_eq!(
            document,
            json!({
                "deferred": {
                    "count": 3,
                    "files": 2,
                    "kinds": [
                        {
                            "reason": "text-undecided",
                            "message": "It is text-undecided.",
                            "fix": "Fix it.",
                            "count": 2,
                            "places": [place("src/a.ts", 3), place("src/b.ts", 5)],
                        },
                        {
                            "reason": "page-text",
                            "message": "It is page-text.",
                            "fix": "Fix it.",
                            "count": 1,
                            "places": [place("src/a.ts", 4)],
                        },
                    ],
                },
                "warnings": [],
                "next": [{
                    "command": "intlify registry update --cwd \"my app\"",
                    "argv": ["intlify", "registry", "update", "--cwd", "my app"],
                    "when": "After settling any of these",
                }],
            })
        );
    }

    #[test]
    fn a_list_of_a_part_has_what_is_there_and_how_much_the_project_has() {
        let deferral = put_off(three());
        let part = Scope::of(&["src/a.ts"], Some("page-text"));
        let (text, document) = listed(&deferral, 0, &part);
        assert_eq!(
            text.lines().next(),
            Some("1 of the project's 3 deferred places is page-text in src/a.ts")
        );
        assert_eq!(text.matches("  'a'\n").count(), 1, "{text}");
        assert_eq!(
            document["filter"],
            json!({ "path": ["src/a.ts"], "kind": "page-text" })
        );
        assert_eq!(document["totals"], json!({ "deferred": 3 }));
        assert_eq!(document["deferred"]["count"], 1);
        assert_eq!(document["deferred"]["kinds"][0]["reason"], "page-text");
    }

    #[test]
    fn a_list_without_a_place_says_so_and_names_no_command_to_settle_with() {
        for (deferral, scope, said) in [
            (put_off(Vec::new()), WHOLE.clone(), "No place is deferred."),
            (
                put_off(three()),
                Scope::of(&["src/c.ts"], None),
                "No place is deferred in src/c.ts.",
            ),
            (
                put_off(three()),
                Scope::of(&["src/b.ts"], Some("page-text")),
                "No page-text is deferred in src/b.ts.",
            ),
        ] {
            let (text, document) = listed(&deferral, 0, &scope);
            assert_eq!(text, format!("{said}\n"));
            assert_eq!(document["deferred"]["kinds"], json!([]));
            assert_eq!(document["next"], json!([]));
        }
    }

    #[test]
    fn a_list_says_that_a_command_stops_besides() {
        for (stopping, said) in [
            (1, "\n1 diagnostic that is not deferred stops a command; `intlify status --cwd \"my app\"` lists it\n"),
            (4, "\n4 diagnostics that are not deferred stop a command; `intlify status --cwd \"my app\"` lists them\n"),
        ] {
            let (text, _) = listed(&put_off(three()), stopping, &WHOLE);
            assert!(text.contains(said), "{text}");
        }
    }

    #[test]
    fn a_long_list_is_short_and_names_the_command_that_lists_more() {
        let many = |file: &str| {
            let path = format!("src/{file}.ts");
            (1..=600).map(move |line| warning("text-undecided", &path, line))
        };
        let deferral = put_off(many("a").chain(many("b")).collect());
        let (text, document) = listed(&deferral, 0, &WHOLE);
        assert!(text.len() <= MOST);
        assert!(
            text.contains("\n  1200 places in 2 files; the first 5:\n"),
            "{text}"
        );
        assert!(
            text.contains("\nFiles to settle first, by how much is deferred:\n  src/a.ts  600 places\n  src/b.ts  600 places\n"),
            "{text}"
        );
        assert!(
            text.ends_with(concat!(
                "\nTo list what is deferred in the first file to settle, run:\n",
                "    intlify status --deferred --path src/a.ts --cwd \"my app\"\n",
                "To list each of them, run:\n",
                "    intlify status --deferred --json --cwd \"my app\"\n",
                "After settling any of these, run:\n",
                "    intlify registry update --cwd \"my app\"\n",
            )),
            "{text}"
        );
        let places = document["deferred"]["kinds"][0]["places"].as_array();
        assert_eq!(places.unwrap().len(), 1_200);
    }

    #[test]
    fn a_list_of_one_kind_goes_on_page_by_page_to_its_end() {
        let many = (1..=900).map(|line| warning("text-undecided", "src/a.ts", line));
        let deferral = put_off(many.collect());
        let mut scope = Scope::of(&["src/a.ts"], Some("text-undecided"));
        let mut lines = Vec::new();
        loop {
            let (text, _) = listed(&deferral, 0, &scope);
            assert!(text.len() <= MOST);
            assert!(!text.contains("--json"), "{text}");
            let places = text.lines().filter_map(|line| {
                let place = line.strip_prefix("    src/a.ts:")?;
                place.split(':').next()?.parse::<usize>().ok()
            });
            lines.extend(places);
            let on = "    intlify status --deferred --path src/a.ts --kind text-undecided --next ";
            let Some(next) = text.lines().find_map(|line| line.strip_prefix(on)) else {
                break;
            };
            scope = scope.from(next.split(' ').next().unwrap());
        }
        assert_eq!(lines, (1..=900).collect::<Vec<_>>());
    }
}
