// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! What a command, a build, and a dev server say of the places whose author
//! put them off: how many there are, which of them the sources hold no more,
//! and the command that lists them.
//!
//! Nothing stops at such a place, so nothing but this keeps a reader from
//! taking a command that ends well for one that found nothing to settle.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use serde_json::{json, Value};

use crate::build::Mode;
use crate::deferred::{places_of, Deferral, Deferred, Unfound, RECORD};
use crate::findings::{Findings, Onward};
use crate::fit::{fitted_in, Form, MOST};
use crate::identity::{intlify_line, UpdateOutcome};
use crate::place::on_one_line;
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

/// That `many` places that are put off are in the sources no more, `within` a
/// part of the project, as a clause.
pub(crate) fn no_more(many: usize, within: &str) -> String {
    let are = if many == 1 { "is" } else { "are" };
    let places = count(many, "deferred place", "deferred places");
    format!("{places}{within} {are} gone from the sources")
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

/// The same after an update, and how much that took out of the record.
pub(crate) fn after_update(outcome: &UpdateOutcome, options: &[String]) -> String {
    let removed = places_of(outcome.removed.as_deref().unwrap_or_default());
    let mut out = after(outcome.deferred, options);
    if removed > 0 {
        if out.is_empty() {
            out.push_str("No place is deferred any more\n");
        }
        let they = if removed == 1 { "it is" } else { "they are" };
        let places = count(removed, "deferred place", "deferred places");
        let _ = writeln!(
            out,
            "Removed {places} from {RECORD}, as {they} gone from the sources"
        );
    }
    out
}

/// What is put off besides the diagnostics that stop a command, which are so
/// many, as a line for a reader: how much there is, and how much of it is gone
/// from the sources, as it is where a file was renamed. Empty where nothing is.
/// The command it names is given `options`.
pub(crate) fn besides(stopping: usize, deferral: &Deferral, options: &[String]) -> String {
    let (deferred, gone) = (deferral.count(), places_of(&deferral.gone));
    let are = if gone == 1 { "is" } else { "are" };
    let what = match (deferred.places, gone) {
        (0, 0) => return String::new(),
        (_, 0) => places(deferred),
        (0, _) => format!(
            "{} that {are} gone from the sources",
            count(gone, "place", "places")
        ),
        _ => format!(
            "{}, and {gone} that {are} gone from the sources",
            places(deferred)
        ),
    };
    let these = if stopping == 1 {
        "this one"
    } else {
        "among these"
    };
    format!(
        "Already deferred, and not {these}: {what}; {}\n",
        listed_by(deferred.places + gone, options)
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

/// What a build of `mode` says of what is put off, for one log entry, every
/// line indented under the first: how much there is, which a production build
/// ships as it is written, and how much of it is gone from the sources, which a
/// check stops at. Empty where there is neither. Each command it names is given
/// `options`.
pub(crate) fn in_a_build(deferral: &Deferral, mode: Mode, options: &[String]) -> String {
    let deferred = deferral.count();
    let mut lines = Vec::new();
    if deferred.places > 0 {
        let shown = match (mode, deferred.places) {
            (Mode::Production, 1) => ", so its text may be shown as written in every locale",
            (Mode::Production, _) => ", so their text may be shown as written in every locale",
            (Mode::Development, _) => "",
        };
        lines.push(format!(
            "{}{shown}; {}",
            not_settled(deferred),
            listed_by(deferred.places, options)
        ));
    }
    let gone = places_of(&deferral.gone);
    if gone > 0 {
        let them = if gone == 1 { "it" } else { "them" };
        lines.push(format!(
            "{}; run `{}` to take {them} out of the record, as `{}` fails until then",
            no_more(gone, ""),
            intlify_line("registry update", options),
            intlify_line("status --check", options),
        ));
    }
    lines.join("\n  ")
}

/// How many of `left`, the places that are put off and that the sources in the
/// part `scope` of the project hold no more, there are, as a sentence for a
/// reader, with the command that takes them out of the record, given `options`.
/// `None` without one.
pub(crate) fn gone_counted(left: &[Unfound], scope: &Scope, options: &[String]) -> Option<String> {
    let many = places_of(left);
    let them = if many == 1 { "it" } else { "them" };
    let update = intlify_line("registry update", options);
    (many > 0).then(|| {
        let gone = no_more(many, &scope.within());
        format!("{gone}; `{update}` takes {them} out of the record")
    })
}

/// The same, for a reader, in `form`, with each of them below, or the first
/// few and how many places the others are. Empty without one.
pub(crate) fn gone(left: &[Unfound], scope: &Scope, options: &[String], form: Form) -> String {
    let Some(headline) = gone_counted(left, scope, options) else {
        return String::new();
    };
    let (first, others) = left.split_at(left.len().min(form.items));
    let first = first.iter().map(|left| {
        // As the record has it, which is a file that others write too.
        let what = format!("{}  {}", left.path, on_one_line(&left.text));
        match left.count {
            1 => what,
            many => format!("{what}  ({many} places)"),
        }
    });
    let all = every(scope, options, "to see them all");
    let list = text::first_of(
        &first.collect::<Vec<_>>(),
        places_of(others),
        Some(&all),
        form,
    );
    text::headed(&headline, &list)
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

/// The places that are put off in files that were not read, which no list has,
/// as a line for a reader, in `form`, below a list of so many others. Empty
/// without one.
fn unread(left: &[Unfound], others: usize, form: Form) -> String {
    let many = places_of(left);
    if many == 0 {
        return String::new();
    }
    let more = if others > 0 { " more" } else { "" };
    let places = if many == 1 { "place is" } else { "places are" };
    let paths = left.iter().map(|left| (left.path.as_str(), left.count));
    format!(
        "{many}{more} {places} deferred{}, which this command did not read\n",
        text::files_of(paths, form.items)
    )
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
        let others = part.places.len();
        let parts = [
            found.deferred_text(form),
            onward.files_text(form),
            format!(
                "{nothing}{}{}{stop}",
                unread(&part.unread, others, form),
                gone(&part.gone, scope, options, form)
            ),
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
    let mut deferred = json_of_each(&part);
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

/// How much is put off, as JSON: with the files it is in that were not read, and
/// each of the places that is gone from the sources.
pub(crate) fn json_of_each(deferral: &Deferral) -> Value {
    let mut unread: BTreeMap<&str, usize> = BTreeMap::new();
    for left in &deferral.unread {
        *unread.entry(&left.path).or_default() += left.count;
    }
    let unread = unread.into_iter();
    let unread = unread.map(|(path, count)| json!({ "path": path, "count": count }));
    let mut said = json(deferral.count());
    said["unread"] = unread.collect();
    said["gone"] = left_json(&deferral.gone);
    said
}

/// Places of a record as JSON, each of a text with at how many places that was.
fn left_json(left: &[Unfound]) -> Value {
    let left = left.iter().map(|left| {
        json!({
            "reason": left.kind,
            "path": left.path,
            "text": left.text,
            "count": left.count,
        })
    });
    left.collect()
}

/// How much is put off, as JSON.
pub(crate) fn json(deferred: Deferred) -> Value {
    json!({ "count": deferred.places, "files": deferred.files })
}

/// The same after an update, with what that took out of the record.
pub(crate) fn updated_json(outcome: &UpdateOutcome) -> Value {
    let mut said = json(outcome.deferred);
    said["removed"] = left_json(outcome.removed.as_deref().unwrap_or_default());
    said
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;

    use super::*;
    use crate::command::DEFAULT_CONFIG;
    use crate::deferred::Record;
    use crate::identity::{UpdateReport, Warning};
    use crate::scope::WHOLE;
    use crate::test_support::{put_off, put_off_with, warning};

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

    /// An update after which so much is put off, and which took `removed` out of
    /// the record, if it wrote that.
    fn updated(deferred: Deferred, removed: Option<Vec<Unfound>>) -> UpdateOutcome {
        UpdateOutcome {
            report: UpdateReport::Unchanged,
            warnings: Vec::new(),
            deferred,
            removed,
        }
    }

    /// So many places of one text of `src/a.ts`.
    fn unfound(text: &str, count: usize) -> Unfound {
        Unfound {
            path: "src/a.ts".to_owned(),
            kind: "text-undecided".to_owned(),
            text: text.to_owned(),
            count,
        }
    }

    #[test]
    fn an_update_says_how_much_it_took_out_of_the_record_and_which_file_that_is() {
        let left = after(deferred(2, 1), &options());
        let removed = "Removed";
        let record = "from .intlify/deferred/places.jsonl, as";
        for (deferred, of, said) in [
            (deferred(2, 1), None, left.clone()),
            // It wrote the record, and only named a place by another code.
            (deferred(2, 1), Some(Vec::new()), left.clone()),
            (deferred(0, 0), None, String::new()),
            (
                deferred(2, 1),
                Some(vec![unfound("'A'", 1)]),
                format!("{left}{removed} 1 deferred place {record} it is gone from the sources\n"),
            ),
            (
                deferred(0, 0),
                Some(vec![unfound("'A'", 2), unfound("'B'", 1)]),
                format!("No place is deferred any more\n{removed} 3 deferred places {record} they are gone from the sources\n"),
            ),
        ] {
            assert_eq!(after_update(&updated(deferred, of), &options()), said);
        }
    }

    #[test]
    fn an_update_gives_each_place_it_took_out_as_json() {
        let of = |removed| updated_json(&updated(deferred(2, 1), removed));
        let none = json!({ "count": 2, "files": 1, "removed": [] });
        assert_eq!(of(None), none);
        assert_eq!(of(Some(Vec::new())), none);
        let place = |text: &str, count: usize| json!({ "reason": "text-undecided", "path": "src/a.ts", "text": text, "count": count });
        assert_eq!(
            of(Some(vec![unfound("'A'", 2), unfound("'B'", 1)])),
            json!({ "count": 2, "files": 1, "removed": [place("'A'", 2), place("'B'", 1)] })
        );
    }

    #[test]
    fn a_command_that_stops_says_how_much_is_put_off_besides() {
        let list = "`intlify status --deferred --cwd \"my app\"` lists";
        let one = || vec![warning("page-text", "src/a.ts", 4)];
        for (stopping, deferral, said) in [
            (2, put_off(Vec::new(), &[]), String::new()),
            (
                2,
                put_off(one(), &[]),
                format!("Already deferred, and not among these: 1 place in 1 file; {list} it\n"),
            ),
            (
                1,
                put_off(three(), &[]),
                format!("Already deferred, and not this one: 3 places in 2 files; {list} them\n"),
            ),
            // A file that was renamed has what was put off there stop a command.
            (
                2,
                put_off(three(), &[("src/c.ts", 1)]),
                format!("Already deferred, and not among these: 3 places in 2 files, and 1 that is gone from the sources; {list} them\n"),
            ),
            (
                2,
                put_off(three(), &[("src/c.ts", 4)]),
                format!("Already deferred, and not among these: 3 places in 2 files, and 4 that are gone from the sources; {list} them\n"),
            ),
            (
                2,
                put_off(Vec::new(), &[("src/c.ts", 4)]),
                format!("Already deferred, and not among these: 4 places that are gone from the sources; {list} them\n"),
            ),
            (
                2,
                put_off(Vec::new(), &[("src/c.ts", 1)]),
                format!("Already deferred, and not among these: 1 place that is gone from the sources; {list} it\n"),
            ),
            (
                2,
                put_off_with(one(), &[], &[("src/c.ts", 4)]),
                format!("Already deferred, and not among these: 5 places in 2 files; {list} them\n"),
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

    #[test]
    fn a_build_says_how_much_is_put_off_and_the_dev_server_as_much() {
        let list = "`intlify status --deferred --cwd \"my app\"` lists";
        let shown = "text may be shown as written in every locale";
        let none = put_off(Vec::new(), &[]);
        let one = put_off(vec![warning("page-text", "src/a.ts", 4)], &[]);
        let three = put_off(three(), &[]);
        for (deferral, mode, said) in [
            (&none, Mode::Production, String::new()),
            (&none, Mode::Development, String::new()),
            (
                &one,
                Mode::Production,
                format!("Deferred: 1 place in 1 file is not settled yet, so its {shown}; {list} it"),
            ),
            (
                &three,
                Mode::Production,
                format!("Deferred: 3 places in 2 files are not settled yet, so their {shown}; {list} them"),
            ),
            (
                &three,
                Mode::Development,
                format!("Deferred: 3 places in 2 files are not settled yet; {list} them"),
            ),
        ] {
            assert_eq!(in_a_build(deferral, mode, &options()), said);
        }
    }

    #[test]
    fn a_build_says_that_a_place_is_gone_which_a_check_stops_at() {
        let update = "run `intlify registry update --cwd \"my app\"` to take";
        let check =
            "out of the record, as `intlify status --check --cwd \"my app\"` fails until then";
        for mode in [Mode::Production, Mode::Development] {
            assert_eq!(
                in_a_build(&put_off(Vec::new(), &[("src/a.ts", 1)]), mode, &options()),
                format!("1 deferred place is gone from the sources; {update} it {check}")
            );
            let both = in_a_build(&put_off(three(), &[("src/a.ts", 2)]), mode, &options());
            let lines: Vec<_> = both.split('\n').collect();
            assert_eq!(lines.len(), 2, "{both}");
            assert!(
                lines[0].starts_with("Deferred: 3 places in 2 files "),
                "{both}"
            );
            assert_eq!(
                lines[1],
                format!("  2 deferred places are gone from the sources; {update} them {check}")
            );
        }
    }

    #[test]
    fn what_is_gone_is_listed_with_the_command_that_takes_it_out() {
        let update = "`intlify registry update --cwd \"my app\"` takes";
        let whole = |left: &[Unfound], scope: &Scope| gone(left, scope, &options(), Form::WHOLE);
        assert_eq!(whole(&[], &WHOLE), "");
        let part = Scope::of(&["src/a.ts"], None);
        assert_eq!(
            whole(&[unfound("'A'", 1)], &part),
            format!("1 deferred place in src/a.ts is gone from the sources; {update} it out of the record:\n  src/a.ts  'A'\n")
        );
        assert_eq!(
            whole(&[unfound("'A'", 1), unfound("'B'", 2)], &WHOLE),
            format!("3 deferred places are gone from the sources; {update} them out of the record:\n  src/a.ts  'A'\n  src/a.ts  'B'  (2 places)\n")
        );
    }

    #[test]
    fn a_long_list_of_what_is_gone_names_the_command_that_gives_each() {
        let left: Vec<Unfound> = (1..=7).map(|at| unfound(&format!("'{at}'"), 1)).collect();
        let part = Scope::of(&["src/a.ts"], Some("text-undecided"));
        let said = |items: usize| {
            let form = Form {
                items,
                ..Form::WHOLE
            };
            gone(&left, &part, &options(), form)
        };
        let all = "run:\n    intlify status --deferred --path src/a.ts --kind text-undecided --json --cwd \"my app\"\n";
        let (headline, list) = said(5)
            .split_once(":\n")
            .map(|(a, b)| (a.to_owned(), b.to_owned()))
            .unwrap();
        assert!(headline.starts_with("7 deferred places in src/a.ts are gone from the sources; "));
        assert_eq!(
            list,
            format!("  src/a.ts  '1'\n  src/a.ts  '2'\n  src/a.ts  '3'\n  src/a.ts  '4'\n  src/a.ts  '5'\n  and 2 more; to see them all, {all}")
        );
        // Where a report has no room for one, it names the command alone.
        assert_eq!(said(0), format!("{headline}:\n  To see them all, {all}"));
    }

    #[test]
    fn what_a_list_of_what_is_gone_leaves_out_is_counted_as_its_headline_is() {
        let left = [("'A'", 2), ("'B'", 1), ("'C'", 10), ("'D'", 1)];
        let left = left.map(|(text, count)| unfound(text, count));
        let form = Form {
            items: 2,
            ..Form::WHOLE
        };
        let said = gone(&left, &WHOLE, &[], form);
        assert!(said.starts_with("14 deferred places are gone "), "{said}");
        let list = "\n  src/a.ts  'A'  (2 places)\n  src/a.ts  'B'\n  and 11 more; to see";
        assert!(said.contains(list), "{said}");
    }

    #[test]
    fn what_a_record_holds_writes_no_control_character_to_a_terminal() {
        let left = unfound("'A\u{1b}[31m\nB'", 1);
        let said = gone(&[left], &WHOLE, &[], Form::WHOLE);
        assert!(said.ends_with("\n  src/a.ts  'A\\x1b[31m\\nB'\n"), "{said}");
    }

    #[test]
    fn what_a_file_that_cannot_be_read_has_put_off_is_counted_by_its_name() {
        let (text, document) = listed(
            &put_off_with(three(), &[], &[("src/c.ts", 4), ("src/d.ts", 1)]),
            0,
            &WHOLE,
        );
        assert!(
            text.contains("\n5 more places are deferred, in src/c.ts and src/d.ts, which this command did not read\n"),
            "{text}"
        );
        assert_eq!(document["deferred"]["count"], 8);
        assert_eq!(document["deferred"]["files"], 4);
        assert_eq!(
            document["deferred"]["unread"],
            json!([{ "path": "src/c.ts", "count": 4 }, { "path": "src/d.ts", "count": 1 }])
        );
        let (text, _) = listed(
            &put_off_with(vec![three().remove(0)], &[], &[("src/c.ts", 1)]),
            0,
            &WHOLE,
        );
        assert!(
            text.contains(
                "\n1 more place is deferred, in src/c.ts, which this command did not read\n"
            ),
            "{text}"
        );
        // Where those are all there is, no list is above.
        let (text, document) = listed(
            &put_off_with(Vec::new(), &[], &[("src/c.ts", 1)]),
            0,
            &WHOLE,
        );
        assert_eq!(
            text,
            "1 place is deferred, in src/c.ts, which this command did not read\n"
        );
        assert_eq!(document["deferred"]["kinds"], json!([]));
        assert_eq!(document["next"], json!([]));
        // Of a part, those that are in it, and of how many in the project.
        let deferral = put_off_with(three(), &[], &[("src/c.ts", 4), ("src/d.ts", 1)]);
        for (scope, said) in [
            (
                Scope::of(&["src/a.ts"], None),
                "2 of the project's 8 deferred places are in src/a.ts\n",
            ),
            (
                Scope::of(&["src"], None),
                "3 of the project's 8 deferred places are in src\n",
            ),
        ] {
            let (text, document) = listed(&deferral, 0, &scope);
            assert!(text.starts_with(said), "{text}");
            assert_eq!(document["totals"]["deferred"], 8);
        }
        let (text, _) = listed(&deferral, 0, &Scope::of(&["src/c.ts"], None));
        assert_eq!(
            text,
            "4 places are deferred, in src/c.ts, which this command did not read\n"
        );
    }

    #[test]
    fn a_file_that_was_not_read_is_named_by_how_many_places_it_has() {
        let line = |path: &str, count: u32| json!({ "path": path, "kind": "page-text", "text": "A", "count": count });
        let head = r#"{"format":"intlify-deferred","revision":"0"}"#;
        let (few, many) = (line("src/b.ts", 2), line("src/c.ts", u32::MAX));
        let root = tempfile::tempdir().unwrap();
        let place = root.path().join(RECORD);
        fs::create_dir_all(place.parent().unwrap()).unwrap();
        fs::write(place, format!("{head}\n{few}\n{many}\n")).unwrap();
        let record = Record::read(root.path()).unwrap();
        let unread = ["src/b.ts", "src/c.ts"].map(|path| (path.to_owned(), None));
        let deferral = Deferral::new(record, Vec::new(), unread.into());
        let (text, document) = listed(&deferral, 0, &WHOLE);
        assert_eq!(
            text,
            "4294967297 places are deferred, in src/c.ts and src/b.ts, which this command did not read\n"
        );
        assert_eq!(
            document["deferred"]["unread"],
            json!([{ "path": "src/b.ts", "count": 2 }, { "path": "src/c.ts", "count": u32::MAX }])
        );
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
        let (text, document) = listed(&put_off(three(), &[("src/b.ts", 1)]), 0, &WHOLE);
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
                "1 deferred place is gone from the sources; `intlify registry update --cwd \"my app\"` takes it out of the record:\n",
                "  src/b.ts  Gone\n",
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
                    "unread": [],
                    "gone": [{ "reason": "page-text", "path": "src/b.ts", "text": "Gone", "count": 1 }],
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
        let deferral = put_off(three(), &[("src/a.ts", 1), ("src/b.ts", 2)]);
        let part = Scope::of(&["src/a.ts"], Some("page-text"));
        let (text, document) = listed(&deferral, 0, &part);
        assert_eq!(
            text.lines().next(),
            Some("1 of the project's 3 deferred places is page-text in src/a.ts")
        );
        assert_eq!(text.matches("  'a'\n").count(), 1, "{text}");
        assert!(
            text.contains("\n1 deferred place in src/a.ts is gone "),
            "{text}"
        );
        assert_eq!(
            document["filter"],
            json!({ "path": ["src/a.ts"], "kind": "page-text" })
        );
        assert_eq!(document["totals"], json!({ "deferred": 3 }));
        assert_eq!(document["deferred"]["count"], 1);
        let gone = document["deferred"]["gone"].as_array().unwrap();
        assert_eq!(gone.len(), 1);
        assert_eq!(gone[0]["path"], "src/a.ts");
        assert_eq!(document["deferred"]["kinds"][0]["reason"], "page-text");
    }

    #[test]
    fn a_list_without_a_place_says_so_and_names_no_command_to_settle_with() {
        for (deferral, scope, said) in [
            (
                put_off(Vec::new(), &[]),
                WHOLE.clone(),
                "No place is deferred.",
            ),
            (
                put_off(three(), &[]),
                Scope::of(&["src/c.ts"], None),
                "No place is deferred in src/c.ts.",
            ),
            (
                put_off(three(), &[]),
                Scope::of(&["src/b.ts"], Some("page-text")),
                "No page-text is deferred in src/b.ts.",
            ),
        ] {
            let (text, document) = listed(&deferral, 0, &scope);
            assert_eq!(text, format!("{said}\n"));
            assert_eq!(document["deferred"]["kinds"], json!([]));
            assert_eq!(document["next"], json!([]));
        }
        // What is gone is said of it all the same.
        let (text, _) = listed(&put_off(Vec::new(), &[("src/a.ts", 2)]), 0, &WHOLE);
        assert_eq!(
            text,
            "No place is deferred.\n2 deferred places are gone from the sources; `intlify registry update --cwd \"my app\"` takes them out of the record:\n  src/a.ts  Gone  (2 places)\n"
        );
    }

    #[test]
    fn a_list_says_that_a_command_stops_besides() {
        for (stopping, said) in [
            (1, "\n1 diagnostic that is not deferred stops a command; `intlify status --cwd \"my app\"` lists it\n"),
            (4, "\n4 diagnostics that are not deferred stop a command; `intlify status --cwd \"my app\"` lists them\n"),
        ] {
            let (text, _) = listed(&put_off(three(), &[]), stopping, &WHOLE);
            assert!(text.contains(said), "{text}");
        }
    }

    #[test]
    fn a_long_list_is_short_and_names_the_command_that_lists_more() {
        let many = |file: &str| {
            let path = format!("src/{file}.ts");
            (1..=600).map(move |line| warning("text-undecided", &path, line))
        };
        let deferral = put_off(many("a").chain(many("b")).collect(), &[]);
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
        // How to put off the rest is no news to its reader.
        assert!(!text.contains("Putting off"), "{text}");
        let places = document["deferred"]["kinds"][0]["places"].as_array();
        assert_eq!(places.unwrap().len(), 1_200);
    }

    #[test]
    fn a_list_of_one_kind_goes_on_page_by_page_to_its_end() {
        let many = (1..=900).map(|line| warning("text-undecided", "src/a.ts", line));
        let deferral = put_off(many.collect(), &[]);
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
