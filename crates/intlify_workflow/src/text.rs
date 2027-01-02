// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! The experimental commands' output for a reader: a count with its noun,
//! a list cut after a few items, a failure as an error with the commands
//! that recover, and a table.
//!
//! The output is plain: each line starts at the first column as a sentence,
//! an error is headed by `Error: ` and a warning by `Warning: `, and a
//! command to run is on a line of its own, indented by four spaces.

use std::borrow::Cow;
use std::collections::HashMap;
use std::fmt::Write as _;

use crate::findings::Onward;
use crate::fit::{Form, ASIDE, LINE};
use crate::identity::{listing, places_named};
use crate::place::SHORTENED;
use crate::report::{Failure, Next};

/// How many items of a list a reader sees before the rest is counted.
pub(crate) const SHOWN: usize = 5;

/// How many ways to recover from a failure a reader sees, each with its
/// commands; the JSON error document has them all.
const OPTIONS: usize = 2;

/// `count` items of a noun, `one` when there is one and `many` otherwise:
/// `no messages`, `1 message`, `3 messages`.
pub(crate) fn count(count: usize, one: &str, many: &str) -> String {
    match count {
        0 => format!("no {many}"),
        1 => format!("1 {one}"),
        count => format!("{count} {many}"),
    }
}

/// `text` with its first letter in upper case, to start a sentence.
pub(crate) fn sentence(text: &str) -> String {
    let mut chars = text.chars();
    chars.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(chars).collect()
    })
}

/// The files at `paths`, after a comma, to go after how many items are in
/// them: at most `most` by name, those that hold the most, and how many others
/// there are.
pub(crate) fn files<'a>(paths: impl Iterator<Item = &'a str>, most: usize) -> String {
    files_of(paths.map(|path| (path, 1)), most)
}

/// The same of `paths`, each with how many of the items are there.
pub(crate) fn files_of<'a>(paths: impl Iterator<Item = (&'a str, usize)>, most: usize) -> String {
    let mut files: Vec<(&str, usize)> = Vec::new();
    let mut seen: HashMap<&str, usize> = HashMap::new();
    for (path, items) in paths {
        let index = *seen.entry(path).or_insert(files.len());
        if index == files.len() {
            files.push((path, 0));
        }
        files[index].1 += items;
    }
    files.sort_by_key(|(_, items)| std::cmp::Reverse(*items));
    let (first, others) = files.split_at(files.len().min(most));
    let mut named: Vec<String> = first.iter().map(|(path, _)| (*path).to_owned()).collect();
    if !others.is_empty() {
        let (one, many) = if first.is_empty() {
            ("file", "files")
        } else {
            ("more file", "more files")
        };
        named.push(count(others.len(), one, many));
    }
    format!(", in {}", listing(&named))
}

/// The bytes that the names in one sentence take, which leave room for what a
/// report says beside it.
const NAMES: usize = ASIDE / 2;

/// `names` in one sentence, as many as there is room for, and how many others
/// there are.
pub(crate) fn names(names: &[String]) -> String {
    let mut out = String::new();
    for (at, name) in names.iter().enumerate() {
        if at > 0 {
            if out.len() + name.len() > NAMES {
                let _ = write!(out, ", and {} more", names.len() - at);
                break;
            }
            out.push_str(", ");
        }
        out.push_str(name);
    }
    out
}

/// What a command was `given`, as a report says it back: the whole, or, of
/// one that takes more than [`LINE`] bytes, its start and its end. Whoever gave
/// it has the rest, and needs what is said of it.
pub(crate) fn echoed(given: &str) -> Cow<'_, str> {
    if given.len() <= LINE {
        return Cow::Borrowed(given);
    }
    let start = &given[..given.floor_char_boundary(LINE / 4)];
    let end = &given[given.ceil_char_boundary(given.len() - LINE / 4)..];
    Cow::Owned(format!("{start}{SHORTENED}{end}"))
}

/// Each line of each of `items`, indented by two spaces.
pub(crate) fn indented(items: &[String]) -> String {
    let mut out = String::new();
    for line in items.iter().flat_map(|item| item.lines()) {
        let _ = writeln!(out, "  {line}");
    }
    out
}

/// The first of `items`, as many as a report in `form` shows, indented; then
/// how many more there are, and `all`, the command that shows them all. Where
/// it shows none, what it is about says how many there are.
pub(crate) fn shown(items: &[String], all: Option<&Next>, form: Form) -> String {
    let (first, others) = items.split_at(items.len().min(form.items));
    first_of(first, others.len(), all, form)
}

/// The `first` items of a list, indented, with so many `others` after them, and
/// `all`, as [`shown`] has them.
pub(crate) fn first_of(first: &[String], others: usize, all: Option<&Next>, form: Form) -> String {
    let mut out = indented(first);
    if others == 0 {
        return out;
    }
    let more = (!first.is_empty()).then(|| format!("and {others} more"));
    let all = all.map(|all| match all.in_words(form) {
        Some(words) => format!("{}, {words}", all.when),
        None => format!("{}, run:\n    {}", all.when, all.line()),
    });
    let _ = match (more, all) {
        (Some(more), Some(all)) => writeln!(out, "  {more}; {all}"),
        (Some(more), None) => writeln!(out, "  {more}"),
        (None, Some(all)) => writeln!(out, "  {}", sentence(&all)),
        (None, None) => Ok(()),
    };
    out
}

/// `headline` with `items` below it, as many as a report in `form` shows, and
/// `all`, the command that shows them all, if one does.
pub(crate) fn above(headline: &str, items: &[String], all: Option<&Next>, form: Form) -> String {
    headed(headline, &shown(items, all, form))
}

/// `headline` with `list` below it; a sentence of its own where that is empty.
pub(crate) fn headed(headline: &str, list: &str) -> String {
    if list.is_empty() {
        format!("{headline}.\n")
    } else {
        format!("{headline}:\n{list}")
    }
}

/// `list` below the line `headline`, without a line break after it.
pub(crate) fn below(headline: &str, list: &str) -> String {
    format!("{headline}\n{list}").trim_end().to_owned()
}

/// Each of `items`, indented, or the first of them, as many as a report in
/// `form` lists of what stops it, and how many more there are.
pub(crate) fn listed(items: &[String], form: Form) -> String {
    let most = form.lists.of_stopping().unwrap_or(items.len());
    let (first, others) = items.split_at(items.len().min(most));
    // The last one takes hardly more room than saying that there is one.
    if others.len() < 2 {
        return indented(items);
    }
    let mut out = indented(first);
    let _ = writeln!(out, "  and {} more", others.len());
    out
}

/// What to run next, as a report in `form` says it: each command after what it
/// does, at most `limit` times. The commands that follow one another under the
/// same words are run in that order, and are shown together. A placeholder,
/// such as `<PLACE>`, is written as it is, to be replaced, as in the `command`
/// of a JSON document.
pub(crate) fn steps(next: &[Next], limit: usize, form: Form) -> String {
    let mut out = String::new();
    for together in next.chunk_by(|a, b| a.when == b.when).take(limit) {
        let when = &together[0].when;
        if let Some(words) = together[0].in_words(form) {
            let _ = writeln!(out, "{when}, {words}.");
            continue;
        }
        let _ = writeln!(out, "{when}, run:");
        for next in together {
            let _ = writeln!(out, "    {}", next.line());
        }
    }
    out
}

/// `failure` as an error for a reader, in `form`: its headline, the
/// diagnostics that stopped it, its details with the command `all` that shows
/// them all, how much is put off besides, the commands that recover, the
/// sentence it ends with, and the warnings it gave. Where that leaves some out,
/// what to run comes last, and the command that lists what is left out, which
/// `onward` names, is the first of it.
pub(crate) fn error(
    failure: &Failure,
    form: Form,
    all: Option<&Next>,
    onward: &Onward<'_>,
) -> String {
    let found = &failure.found;
    let details = if form.is_whole() || failure.brief.is_empty() {
        &failure.details
    } else {
        &failure.brief
    };
    let mut commands = String::new();
    if let Some(nothing) = found.nothing_left() {
        let _ = writeln!(commands, "{nothing}");
    }
    commands.push_str(&steps(onward.more(form).as_slice(), 1, form));
    commands.push_str(&steps(&failure.next, OPTIONS, form));
    if let Some(note) = &failure.note {
        let _ = writeln!(commands, "{note}");
    }
    let aside = failure.aside.clone();
    let warnings = found.warnings_text(form);
    let files = onward.below(form);
    let parts = if form.is_whole() {
        [aside, commands, warnings, files]
    } else {
        [warnings, files, aside, commands]
    };
    let mut out = format!("Error: {}\n", failure.headline(places_named(form)));
    out.push_str(&found.stopping_text(form));
    out.push_str(&shown(details, all, form));
    for part in parts.iter().filter(|part| !part.is_empty()) {
        let _ = write!(out, "\n{part}");
    }
    out
}

/// What to do next, for a reader: `Next steps:`, then each step, which
/// says what it does and holds its commands, indented by two spaces.
pub(crate) fn next_steps(steps: &[(String, Vec<String>)]) -> String {
    if steps.is_empty() {
        return String::new();
    }
    let mut out = "\nNext steps:\n".to_owned();
    for (what, commands) in steps {
        if commands.is_empty() {
            let _ = writeln!(out, "  {what}");
        } else {
            let _ = writeln!(out, "  {what}:");
            for command in commands {
                let _ = writeln!(out, "    {command}");
            }
        }
    }
    out
}

/// Rows under a header, as a table: on a terminal, each column as wide as
/// its widest cell and two spaces between columns; otherwise, one tab
/// between cells, which are never padded.
pub(crate) fn table(header: &[String], rows: &[Vec<String>], terminal: bool) -> String {
    let mut out = String::new();
    if !terminal {
        for row in std::iter::once(header).chain(rows.iter().map(Vec::as_slice)) {
            let _ = writeln!(out, "{}", row.join("\t"));
        }
        return out;
    }
    let widths: Vec<usize> = (0..header.len())
        .map(|column| {
            std::iter::once(header)
                .chain(rows.iter().map(Vec::as_slice))
                .map(|row| row.get(column).map_or(0, |cell| cell.chars().count()))
                .max()
                .unwrap_or(0)
        })
        .collect();
    for row in std::iter::once(header).chain(rows.iter().map(Vec::as_slice)) {
        let mut line = String::new();
        for (column, cell) in row.iter().enumerate() {
            if column + 1 == row.len() {
                line.push_str(cell);
            } else {
                let _ = write!(line, "{cell:<width$}  ", width = widths[column]);
            }
        }
        let _ = writeln!(out, "{line}");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::findings::Findings;
    use crate::fit::{Lists, REPEATED};
    use crate::reason;
    use crate::scope::{Scope, WHOLE};
    use crate::test_support::{blocking, warning};

    fn words(line: &str) -> Vec<String> {
        line.split(' ').map(str::to_owned).collect()
    }

    /// The command `line`, which shows all of a list.
    fn all(line: &str) -> Next {
        Next::words(words(line), "to see them all")
    }

    /// `failure` as a report in `form` says it, whose details `line` shows.
    fn said(failure: &Failure, form: Form, line: &str) -> String {
        let onward = Onward::from(&failure.found, &[]);
        error(failure, form, Some(&all(line)), &onward)
    }

    /// `failure` as a report with room for all of it says it.
    fn whole(failure: &Failure, line: &str) -> String {
        said(failure, Form::WHOLE, line)
    }

    #[test]
    fn a_count_says_its_noun_once_or_many_times() {
        assert_eq!(count(0, "message", "messages"), "no messages");
        assert_eq!(count(1, "message", "messages"), "1 message");
        assert_eq!(count(3, "message", "messages"), "3 messages");
        assert_eq!(
            count(2, "item to translate", "items to translate"),
            "2 items to translate"
        );
    }

    #[test]
    fn a_sentence_starts_with_a_capital() {
        assert_eq!(sentence("no messages"), "No messages");
        assert_eq!(sentence(""), "");
        assert_eq!(sentence("é"), "É");
    }

    #[test]
    fn what_was_given_is_said_back_whole_or_by_its_two_ends() {
        let whole = "a".repeat(LINE);
        assert_eq!(echoed(&whole), whole);
        let end = |letter: &str| letter.repeat(LINE / 4);
        let longer = [end("a"), "b".repeat(LINE), end("c")].concat();
        assert_eq!(echoed(&longer), format!("{}…{}", end("a"), end("c")));
        let one_more = "a".repeat(LINE + 1);
        assert_eq!(echoed(&one_more), format!("{}…{}", end("a"), end("a")));
        // Each letter that is there is whole, whatever bytes it takes.
        let words = "保存".repeat(LINE);
        let shown = echoed(&words);
        let (start, end) = shown.split_once('…').unwrap();
        assert!(words.starts_with(start) && words.ends_with(end));
        let most = LINE / 4;
        for end in [start, end] {
            assert!((most - 2..=most).contains(&end.len()), "{}", end.len());
        }
    }

    #[test]
    fn a_list_shows_five_items_and_counts_the_rest() {
        let items: Vec<String> = (1..=7).map(|n| format!("item {n}")).collect();
        assert_eq!(
            shown(
                &items,
                Some(&all("intlify status --json")),
                Form::WHOLE
            ),
            "  item 1\n  item 2\n  item 3\n  item 4\n  item 5\n  and 2 more; to see them all, run:\n    intlify status --json\n"
        );
        assert_eq!(
            shown(&items[..5], None, Form::WHOLE),
            "  item 1\n  item 2\n  item 3\n  item 4\n  item 5\n"
        );
        assert_eq!(
            shown(&["a\n  b".to_owned()], None, Form::WHOLE),
            "  a\n    b\n"
        );
        assert_eq!(shown(&[], None, Form::WHOLE), "");
    }

    #[test]
    fn a_list_of_what_stops_a_command_is_whole_or_its_first_items() {
        let items: Vec<String> = (1..=7).map(|n| format!("item {n}\n  why")).collect();
        let all = indented(&items);
        assert_eq!(listed(&items, Form::WHOLE), all);
        let in_form = |lists| Form {
            lists,
            ..Form::WHOLE
        };
        assert_eq!(listed(&items, in_form(Lists::Stopping)), all);
        let first = |most| indented(&items[..most]);
        assert_eq!(
            listed(&items, in_form(Lists::First(5))),
            first(5) + "  and 2 more\n"
        );
        assert_eq!(listed(&items, in_form(Lists::First(0))), "  and 7 more\n");
        // One more takes as much room as saying that there is one.
        assert_eq!(listed(&items[..6], in_form(Lists::First(5))), first(6));
        assert_eq!(listed(&items[..3], in_form(Lists::First(5))), first(3));
        assert_eq!(listed(&[], in_form(Lists::First(5))), "");
    }

    #[test]
    fn a_list_goes_below_its_headline() {
        assert_eq!(below("2 items:", "  a\n  b\n"), "2 items:\n  a\n  b");
        assert_eq!(below("No item", ""), "No item");
    }

    #[test]
    fn an_error_has_its_headline_details_and_two_ways_on_at_most() {
        let mut failure = Failure::new(&reason::CONFIG_MISSING, "Couldn't find the file.");
        failure.details = vec!["one".to_owned()];
        failure.next = vec![
            Next::of("init", &[], "To create it"),
            Next::of(
                "init",
                &["--config".to_owned(), "web.json".to_owned()],
                "To create another",
            ),
            Next::of("sync", &[], "Never shown"),
        ];
        assert_eq!(
            whole(&failure, "intlify"),
            "Error: Couldn't find the file.\n  one\n\nTo create it, run:\n    intlify init\nTo create another, run:\n    intlify init --config web.json\n"
        );
        let bare = Failure::new(&reason::IO_FAILED, "Couldn't read a.json.");
        assert_eq!(whole(&bare, "intlify"), "Error: Couldn't read a.json.\n");
        let mut noted = Failure::new(&reason::IO_FAILED, "Couldn't read a.json.");
        noted.note = Some("Fix it.".to_owned());
        noted.found = Findings::new(
            &[],
            &[
                warning("page-text", "src/a.ts", 1),
                warning("page-text", "src/a.ts", 2),
            ],
            &WHOLE,
        );
        assert_eq!(
            whole(&noted, "intlify sync --json"),
            "Error: Couldn't read a.json.\n\nFix it.\n\nWarning: The project has 2 warnings that stop a production build\n  page-text: It is page-text.\n  fix: Fix it.\n    src/a.ts:1:1  'a'\n    src/a.ts:2:1  'a'\n"
        );
    }

    #[test]
    fn an_error_of_diagnostics_shows_every_kind_whole() {
        let mut failure = Failure::new(&reason::BLOCKING_DIAGNOSTICS, "Couldn't read the sources.");
        let items: Vec<_> = (1..=7)
            .map(|n| blocking(&format!("code-{n}"), "src/a.ts", n))
            .collect();
        failure.found = Findings::new(&items, &[], &WHOLE);
        let shown = whole(&failure, "intlify registry update --json");
        assert!(shown.contains("  code-7: It is code-7.\n  fix: Fix it.\n    src/a.ts:7:1  'a'\n"));
        assert!(!shown.contains("more; to see them all"), "{shown}");
    }

    #[test]
    fn commands_run_one_after_another_are_shown_together() {
        let anew = "After removing it";
        let next = [
            Next::of("status", &[], "Once it is back"),
            Next::of("registry init", &[], anew),
            Next::of("registry update", &[], anew),
            Next::of("sync", &[], "Once it is back"),
        ];
        assert_eq!(
            steps(&next, 2, Form::WHOLE),
            "Once it is back, run:\n    intlify status\nAfter removing it, run:\n    intlify registry init\n    intlify registry update\n"
        );
        assert!(steps(&next, 3, Form::WHOLE).ends_with("Once it is back, run:\n    intlify sync\n"));
    }

    #[test]
    fn a_command_to_run_keeps_a_placeholder_to_replace_as_it_is() {
        let next = Next::of("init", &[], "To name it")
            .word("--project")
            .placeholder("<PROJECT>")
            .options(&["--cwd".to_owned(), "<APP>".to_owned()]);
        assert_eq!(
            steps(&[next], 2, Form::WHOLE),
            "To name it, run:\n    intlify init --project <PROJECT> --cwd \"<APP>\"\n"
        );
    }

    #[test]
    fn next_steps_say_what_each_does_and_hold_its_commands() {
        assert_eq!(next_steps(&[]), "");
        assert_eq!(
            next_steps(&[
                ("Fill each candidate, then import the work set".to_owned(), vec!["intlify import".to_owned()]),
                ("Build with Vite".to_owned(), vec![]),
            ]),
            "\nNext steps:\n  Fill each candidate, then import the work set:\n    intlify import\n  Build with Vite\n"
        );
    }

    #[test]
    fn a_table_is_aligned_on_a_terminal_and_tab_separated_otherwise() {
        let header = words("Place Text ID");
        let rows = vec![
            vec![
                "src/app.ts:3:22".to_owned(),
                "'Save'".to_owned(),
                "0a1b".to_owned(),
            ],
            vec![
                "src/a.ts:1:1".to_owned(),
                "'A longer text'".to_owned(),
                "2c".to_owned(),
            ],
        ];
        assert_eq!(
            table(&header, &rows, true),
            "Place            Text             ID\nsrc/app.ts:3:22  'Save'           0a1b\nsrc/a.ts:1:1     'A longer text'  2c\n"
        );
        assert_eq!(
            table(&header, &rows, false),
            "Place\tText\tID\nsrc/app.ts:3:22\t'Save'\t0a1b\nsrc/a.ts:1:1\t'A longer text'\t2c\n"
        );
        assert_eq!(table(&header, &[], false), "Place\tText\tID\n");
    }

    /// The form that shows five of each kind, and the files below them.
    const SHORT: Form = Form {
        lists: Lists::First(5),
        files: 20,
        rows: 0,
        ..Form::WHOLE
    };

    #[test]
    fn files_are_named_from_the_one_with_the_most_items() {
        let of = |paths: &str, most| files(paths.split(' '), most);
        let named = |paths| of(paths, SHOWN);
        assert_eq!(named("a.ts"), ", in a.ts");
        assert_eq!(named("a.ts b.ts b.ts"), ", in b.ts and a.ts");
        assert_eq!(named("a b c d e"), ", in a, b, c, d, and e");
        assert_eq!(
            named("a b c d e f f"),
            ", in f, a, b, c, d, and 1 more file"
        );
        assert_eq!(
            named("a b c d e f g h"),
            ", in a, b, c, d, e, and 3 more files"
        );
        // Fewer are named where a report has no room for that many.
        assert_eq!(of("a b c c", 1), ", in c and 2 more files");
        assert_eq!(of("a b c c", 0), ", in 3 files");
        assert_eq!(of("a a", 0), ", in 1 file");
    }

    #[test]
    fn a_file_is_named_by_how_many_items_it_has() {
        let many = [("a.ts", 2), ("b.ts", 1_000_000_000), ("a.ts", 1)];
        assert_eq!(files_of(many.into_iter(), SHOWN), ", in b.ts and a.ts");
    }

    #[test]
    fn names_are_as_many_as_a_sentence_has_room_for() {
        let of = |count: usize, length: usize| -> Vec<String> {
            (0..count).map(|n| format!("{n:0length$}")).collect()
        };
        assert_eq!(names(&of(1, 1)), "0");
        assert_eq!(names(&of(3, 1)), "0, 1, 2");
        // Each takes 100 bytes with the comma before it.
        assert_eq!(names(&of(20, 98)), of(20, 98).join(", "));
        let many = names(&of(900, 98));
        assert_eq!(
            many,
            format!("{}, and 880 more", of(20, 98).join(", ")),
            "{many}"
        );
        assert!(many.len() < NAMES + 50, "{}", many.len());
        // One is there however long it is.
        let long = of(2, 3 * NAMES);
        assert_eq!(names(&long), format!("{}, and 1 more", long[0]));
    }

    #[test]
    fn a_short_error_ends_with_what_to_run_and_lists_more_first() {
        let mut failure = Failure::new(&reason::BLOCKING_DIAGNOSTICS, "Couldn't read the sources.");
        let stopping: Vec<_> = (1..=9)
            .map(|line| blocking("text-assembled", "src/a.ts", line))
            .collect();
        let warned: Vec<_> = (1..=8)
            .map(|line| warning("page-text", "src/b.ts", line))
            .collect();
        failure.found = Findings::new(&stopping, &warned, &WHOLE);
        failure.next = vec![
            Next::of("registry update", &[], "After fixing each issue"),
            Next::of("status", &[], "To see the messages"),
            Next::of("sync", &[], "Never shown"),
        ];
        failure.note = Some("Then build.".to_owned());
        let shown = said(&failure, SHORT, "intlify status --json");
        let lines: Vec<&str> = shown
            .lines()
            .filter(|line| !line.starts_with("    src/"))
            .collect();
        assert_eq!(
            lines,
            [
                "Error: Couldn't read the sources.",
                "  text-assembled: It is text-assembled.",
                "  fix: Fix it.",
                "  9 places in src/a.ts; the first 5:",
                "",
                "Warning: The project has 8 warnings that stop a production build",
                "  page-text: It is page-text.",
                "  fix: Fix it.",
                "  8 places in src/b.ts; the first 5:",
                "",
                "Files to settle first, by their diagnostics, then their warnings:",
                "  src/a.ts  9 diagnostics",
                "  src/b.ts  8 warnings",
                "",
                "Whether to settle only a part of this now is for a person to decide: \"Putting off what is not settled\" in node_modules/intlify/README.md shows how",
                "",
                "To list what is left in the first 2 files to settle, run:",
                "    intlify status --path src/a.ts --path src/b.ts",
                "After fixing each issue, run:",
                "    intlify registry update",
                "To see the messages, run:",
                "    intlify status",
                "Then build.",
            ]
        );
        // With room for all of it, the commands stay above the warnings.
        let whole = whole(&failure, "intlify status --json");
        let at = |line: &str| whole.find(line).unwrap();
        assert!(at("After fixing each issue") < at("Warning: "), "{whole}");
        assert!(!whole.contains("Files to settle"), "{whole}");
    }

    #[test]
    fn an_error_with_a_page_of_one_kind_ends_with_what_to_run() {
        let mut failure = Failure::new(&reason::BLOCKING_DIAGNOSTICS, "Couldn't read the sources.");
        let stopping = [blocking("text-assembled", "src/a.ts", 1)];
        let warned: Vec<_> = (1..=3)
            .map(|line| warning("page-text", "src/b.ts", line))
            .collect();
        failure.found = Findings::new(&stopping, &warned, &Scope::of(&[], Some("page-text")));
        failure.next = vec![Next::of("registry update", &[], "After fixing each issue")];
        // No list is short but the one the command was run for.
        let page = Form {
            rows: 2,
            ..Form::WHOLE
        };
        assert_eq!(
            said(&failure, page, "intlify status --json"),
            concat!(
                "Error: Couldn't read the sources.\n",
                "\n",
                "Warning: All of the project's 3 warnings are page-text; they stop a production build\n",
                "  page-text: It is page-text.\n",
                "  fix: Fix it.\n",
                "    src/b.ts:1:1  'a'\n",
                "    src/b.ts:2:1  'a'\n",
                "  and 1 more from src/b.ts:3:1 on\n",
                "\n",
                "To go on from there, run:\n",
                "    intlify status --kind page-text --next src/b.ts:3:1\n",
                "After fixing each issue, run:\n",
                "    intlify registry update\n",
            )
        );
    }

    #[test]
    fn an_error_about_a_part_without_any_says_that_nothing_is_left_there() {
        let mut failure = Failure::new(&reason::BLOCKING_DIAGNOSTICS, "Couldn't read the sources.");
        let stopping = [blocking("text-assembled", "src/a.ts", 1)];
        failure.found = Findings::new(&stopping, &[], &Scope::of(&["src/b.ts"], None));
        assert_eq!(
            whole(&failure, "intlify status --json"),
            concat!(
                "Error: Couldn't read the sources.\n",
                "\n",
                "No diagnostic is left in src/b.ts. Some kinds are found only once nothing stops the command.\n",
            )
        );
    }

    #[test]
    fn an_error_names_a_command_that_repeats_much_in_words_where_it_is_short() {
        let mut failure = Failure::new(&reason::BLOCKING_DIAGNOSTICS, "Couldn't read the sources.");
        let given = vec!["--continue".to_owned(), "a".repeat(2 * REPEATED)];
        let again = Next::of("registry confirm", &given, "After fixing each issue");
        let command = format!("After fixing each issue, run:\n    {}\n", again.line());
        failure.next = vec![again.or_say("run the same command again")];
        assert!(whole(&failure, "intlify status --json").ends_with(&command));
        let short = Form {
            lists: Lists::First(1),
            ..Form::WHOLE
        };
        assert_eq!(
            said(&failure, short, "intlify status --json"),
            "Error: Couldn't read the sources.\n\nAfter fixing each issue, run the same command again.\n"
        );
    }

    #[test]
    fn a_short_error_says_its_details_in_brief_where_it_has_them_so() {
        let mut failure = Failure::new(&reason::IDENTITY_CHOICE_REQUIRED, "3 have no ID.");
        failure.details = ["one", "two", "three"].map(str::to_owned).to_vec();
        let shown = |failure: &Failure, form| said(failure, form, "intlify registry update --json");
        // The same as at length, where it has no others.
        assert_eq!(
            shown(&failure, SHORT),
            "Error: 3 have no ID.\n  one\n  two\n  three\n"
        );
        failure.brief = vec!["two".to_owned()];
        assert_eq!(shown(&failure, SHORT), "Error: 3 have no ID.\n  two\n");
        assert_eq!(
            shown(&failure, Form::WHOLE),
            "Error: 3 have no ID.\n  one\n  two\n  three\n"
        );
    }

    #[test]
    fn a_command_with_no_room_for_it_is_said_in_words() {
        let choices: Vec<String> = (1..=100)
            .flat_map(|line| ["--allocate".to_owned(), format!("src/a.ts:{line}:7")])
            .collect();
        let again = Next::of("registry confirm", &choices, "After fixing the file")
            .or_say("run the same command again");
        assert_eq!(
            steps(std::slice::from_ref(&again), 1, SHORT),
            "After fixing the file, run the same command again.\n"
        );
        let run = |next: &Next| format!("After fixing the file, run:\n    {}\n", next.line());
        assert_eq!(
            steps(std::slice::from_ref(&again), 1, Form::WHOLE),
            run(&again)
        );
        // One that nothing else names, or that is short, is written out.
        let named = Next::of("registry confirm", &choices, "After fixing the file");
        assert_eq!(steps(std::slice::from_ref(&named), 1, SHORT), run(&named));
        let short = Next::of("registry confirm", &choices[..2], "After fixing the file")
            .or_say("run the same command again");
        assert_eq!(steps(std::slice::from_ref(&short), 1, SHORT), run(&short));
        // So is the one that shows all of a list.
        let items: Vec<String> = (1..=7).map(|n| format!("item {n}")).collect();
        let all = Next::of("registry confirm", &choices, "to see them all")
            .or_say("run the same command with --json");
        assert!(shown(&items, Some(&all), SHORT).ends_with(
            "  item 5\n  and 2 more; to see them all, run the same command with --json\n"
        ));
        assert!(shown(&items, Some(&all), Form::WHOLE)
            .ends_with(&format!("to see them all, run:\n    {}\n", all.line())));
        assert!(shown(&items, None, SHORT).ends_with("  item 5\n  and 2 more\n"));
    }

    #[test]
    fn a_report_without_room_shows_fewer_of_the_items_it_is_about() {
        let items: Vec<String> = (1..=7).map(|n| format!("item {n}\n  why")).collect();
        let form = |items| Form { items, ..SHORT };
        let all = Next::of("status", &["--json".to_owned()], "to see them all");
        assert_eq!(
            shown(&items, Some(&all), form(2)),
            "  item 1\n    why\n  item 2\n    why\n  and 5 more; to see them all, run:\n    intlify status --json\n"
        );
        assert_eq!(
            shown(&items, Some(&all), form(0)),
            "  To see them all, run:\n    intlify status --json\n"
        );
        assert_eq!(shown(&items, None, form(0)), "");
        // As many as there are leave nothing to add.
        assert_eq!(
            shown(&items[..2], Some(&all), form(2)),
            "  item 1\n    why\n  item 2\n    why\n"
        );
        assert_eq!(
            above("7 are declared no more", &items, None, form(1)),
            "7 are declared no more:\n  item 1\n    why\n  and 6 more\n"
        );
        assert_eq!(
            above("7 are declared no more", &items, None, form(0)),
            "7 are declared no more.\n"
        );
        // A command that shows them is there with none of them as well.
        assert_eq!(
            above("7 are declared no more", &items, Some(&all), form(0)),
            "7 are declared no more:\n  To see them all, run:\n    intlify status --json\n"
        );
    }
}
