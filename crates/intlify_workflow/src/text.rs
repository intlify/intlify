// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! The experimental commands' output for a reader: a count with its noun,
//! a list cut after a few items, a failure as an error with the commands
//! that recover, and a table.
//!
//! The output is plain: each line starts at the first column as a sentence,
//! an error is headed by `Error: ` and a warning by `Warning: `, and a
//! command to run is on a line of its own, indented by four spaces.

use std::fmt::Write as _;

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

/// Each line of each of `items`, indented by two spaces.
pub(crate) fn indented(items: &[String]) -> String {
    let mut out = String::new();
    for line in items.iter().flat_map(|item| item.lines()) {
        let _ = writeln!(out, "  {line}");
    }
    out
}

/// The first [`SHOWN`] of `items`, indented; then how many more there are,
/// and `all`, the command that shows them all.
pub(crate) fn shown(items: &[String], all: &[String]) -> String {
    let mut out = indented(&items[..items.len().min(SHOWN)]);
    if items.len() > SHOWN {
        let _ = writeln!(
            out,
            "  and {} more; to see them all, run:\n    {}",
            items.len() - SHOWN,
            crate::identity::shell_line(all)
        );
    }
    out
}

/// What to run next: each command after what it does, at most `limit`
/// times. The commands that follow one another under the same words are run
/// in that order, and are shown together. A placeholder, such as `<PLACE>`,
/// is written as it is, to be replaced, as in the `command` of a JSON
/// document.
pub(crate) fn steps(next: &[Next], limit: usize) -> String {
    let mut out = String::new();
    for together in next.chunk_by(|a, b| a.when == b.when).take(limit) {
        let _ = writeln!(out, "{}, run:", together[0].when);
        for next in together {
            let _ = writeln!(out, "    {}", next.line());
        }
    }
    out
}

/// `failure` as an error for a reader: its headline, each diagnostic that
/// stopped it, its details with the command `all` that shows them all, the
/// commands that recover, the sentence it ends with, and the warnings it
/// gave.
pub(crate) fn error(failure: &Failure, all: &[String]) -> String {
    let mut out = format!("Error: {}\n", failure.message);
    out.push_str(&failure.found.stopping_text());
    out.push_str(&shown(&failure.details, all));
    if !failure.next.is_empty() || failure.note.is_some() {
        out.push('\n');
    }
    if let Some(nothing) = failure.found.nothing_left() {
        let _ = writeln!(out, "{nothing}");
    }
    out.push_str(&steps(&failure.next, OPTIONS));
    if let Some(note) = &failure.note {
        let _ = writeln!(out, "{note}");
    }
    let warnings = failure.found.warnings_text();
    if !warnings.is_empty() {
        out.push('\n');
        out.push_str(&warnings);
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
    use crate::reason;
    use crate::scope::WHOLE;
    use crate::test_support::{blocking, warning};

    fn words(line: &str) -> Vec<String> {
        line.split(' ').map(str::to_owned).collect()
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
    fn a_list_shows_five_items_and_counts_the_rest() {
        let items: Vec<String> = (1..=7).map(|n| format!("item {n}")).collect();
        assert_eq!(
            shown(&items, &words("intlify status --json")),
            "  item 1\n  item 2\n  item 3\n  item 4\n  item 5\n  and 2 more; to see them all, run:\n    intlify status --json\n"
        );
        assert_eq!(
            shown(&items[..5], &[]),
            "  item 1\n  item 2\n  item 3\n  item 4\n  item 5\n"
        );
        assert_eq!(shown(&["a\n  b".to_owned()], &[]), "  a\n    b\n");
        assert_eq!(shown(&[], &[]), "");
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
            error(&failure, &[]),
            "Error: Couldn't find the file.\n  one\n\nTo create it, run:\n    intlify init\nTo create another, run:\n    intlify init --config web.json\n"
        );
        let bare = Failure::new(&reason::IO_FAILED, "Couldn't read a.json.");
        assert_eq!(error(&bare, &[]), "Error: Couldn't read a.json.\n");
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
            error(&noted, &words("intlify sync --json")),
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
        let shown = error(&failure, &words("intlify registry update --json"));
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
            steps(&next, 2),
            "Once it is back, run:\n    intlify status\nAfter removing it, run:\n    intlify registry init\n    intlify registry update\n"
        );
        assert!(steps(&next, 3).ends_with("Once it is back, run:\n    intlify sync\n"));
    }

    #[test]
    fn a_command_to_run_keeps_a_placeholder_to_replace_as_it_is() {
        let next = Next::of("init", &[], "To name it")
            .word("--project")
            .placeholder("<PROJECT>")
            .options(&["--cwd".to_owned(), "<APP>".to_owned()]);
        assert_eq!(
            steps(&[next], 2),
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
}
