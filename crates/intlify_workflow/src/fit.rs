// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! How much of what a project holds a command tells a reader at once.
//!
//! A project may hold thousands of places to settle and thousands of
//! messages. No person reads such a list, and what runs a command for a coding
//! agent cuts it, often in the middle and without a word, and sooner where the
//! command failed. So a command writes at most [`MOST`] bytes for a reader, and
//! [`FAILED`] where its exit code is not 0: all there is where that fits, and
//! otherwise less of each list, with how much there is in all and the command
//! that lists the rest. Only a command to run is never cut, as it runs only
//! whole, nor is the first item of what a report is about, such as a row of a
//! table, that is longer by itself. A build writes [`STOPPED`] of what stops
//! it, which the modules that it cannot make [share](share_of), and [`ASIDE`]
//! of what stops nothing; a dev server writes [`ASIDE`] of anything. What a log
//! puts before an entry, such as who writes it, is not counted.

use crate::command::CommandOutput;
use crate::text::SHOWN;

/// The most bytes a command writes for a reader, on both streams together. A
/// document of `--json` has no bound.
pub(crate) const MOST: usize = 16_000;

/// The most bytes a command writes for a reader where its exit code is not 0.
/// Of such a one, a tool that runs it for a coding agent may show no more than
/// 10,000 characters, the first half and the last, with its own words and those
/// of a script around the command in them.
pub(crate) const FAILED: usize = 9_500;

/// The most bytes a production build says of what stops it. It fails as a
/// command does, and the build tool writes more around this than a script does:
/// it may indent each line, and say where in its own code the failure passed.
pub(crate) const STOPPED: usize = 7_000;

/// The most bytes a build writes at once of what stops nothing, which is not
/// what the reader started it for, and a dev server of anything: its log has
/// what stops it again for each module that a page asks for. What each kind of
/// diagnostic means is said in any case, so a report of very many kinds is
/// longer.
pub(crate) const ASIDE: usize = MOST / 4;

/// How many modules that a build cannot make the build tool names at once, at
/// most: Vite 8 goes on to the others, and names the first five.
const AT_ONCE: usize = 5;

/// The most bytes a build says of a module that it cannot make, one of so many
/// `modules`: a share of [`STOPPED`], as the build tool may name several at
/// once.
pub(crate) fn share_of(modules: usize) -> usize {
    STOPPED / modules.clamp(1, AT_ONCE)
}

/// The most bytes that a report without room writes of something on one line
/// where it can say how many there are instead: the only place of a kind of
/// diagnostic, or the paths that the command was given.
pub(crate) const LINE: usize = ASIDE / 10;

/// The longest command that only repeats what the reader ran, in bytes, that a
/// report without room for all of it writes out; a longer one it names in
/// words.
pub(crate) const REPEATED: usize = 1_000;

/// The most files a report names with how much is left in each.
const FILES: usize = 20;

/// Which places of each kind of diagnostic a report lists.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Lists {
    /// Each.
    Whole,
    /// Each that stops the command, and the first few of each kind it warns
    /// of.
    Stopping,
    /// The first so many of each kind.
    First(usize),
}

impl Lists {
    /// The most places it has of a kind that stops the command; none where it
    /// has each.
    pub(crate) fn of_stopping(self) -> Option<usize> {
        match self {
            Self::Whole | Self::Stopping => None,
            Self::First(most) => Some(most),
        }
    }

    /// The most places it has of a kind the command warns of; none where it
    /// has each.
    pub(crate) fn of_warned(self) -> Option<usize> {
        match self {
            Self::Whole => None,
            Self::Stopping => Some(SHOWN),
            Self::First(most) => Some(most),
        }
    }
}

/// The lists to try, each shorter than the one before it, with whether each
/// kind in them says how to fix it. Where not even one place of each kind fits
/// beside its fix, the places are what a reader needs first: the command that
/// lists them says how to fix each.
const SHORTER: [(Lists, bool); 14] = [
    (Lists::Whole, true),
    (Lists::Stopping, true),
    (Lists::First(SHOWN), true),
    (Lists::First(4), true),
    (Lists::First(3), true),
    (Lists::First(2), true),
    (Lists::First(1), true),
    (Lists::Whole, false),
    (Lists::Stopping, false),
    (Lists::First(SHOWN), false),
    (Lists::First(4), false),
    (Lists::First(3), false),
    (Lists::First(2), false),
    (Lists::First(1), false),
];

/// How much of each list a report shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Form {
    /// The places of each kind of diagnostic.
    pub(crate) lists: Lists,
    /// Whether each of those kinds says how to fix it.
    pub(crate) fixes: bool,
    /// The most items of what else the report is about, such as the
    /// declarations that an update stops at.
    pub(crate) items: usize,
    /// The most files that are named with how much is left in each, below
    /// lists that leave some places out.
    pub(crate) files: usize,
    /// The most items of the one list the command is run for: the rows of its
    /// table, or the places of the kind of diagnostic it was asked for.
    pub(crate) rows: usize,
}

impl Form {
    /// All there is.
    pub(crate) const WHOLE: Self = Self {
        lists: Lists::Whole,
        fixes: true,
        items: SHOWN,
        files: 0,
        rows: usize::MAX,
    };

    /// Whether it shows all there is.
    pub(crate) fn is_whole(self) -> bool {
        self == Self::WHOLE
    }
}

/// Something written for a reader.
pub(crate) trait Written {
    /// How many bytes it takes.
    fn bytes(&self) -> usize;
}

impl Written for String {
    fn bytes(&self) -> usize {
        self.len()
    }
}

/// What is written, with the form it is written in.
impl<T: Written> Written for (T, Form) {
    fn bytes(&self) -> usize {
        self.0.bytes()
    }
}

impl Written for CommandOutput {
    fn bytes(&self) -> usize {
        self.stdout.len() + self.stderr.len()
    }
}

/// Something a command writes for a reader, which says by itself how many bytes
/// it may take: as many in any form.
pub(crate) trait Bounded: Written {
    /// The most bytes it may take.
    fn room(&self) -> usize;
}

impl Bounded for CommandOutput {
    fn room(&self) -> usize {
        room_of(self.exit_code != 0)
    }
}

impl<T: Bounded> Bounded for (T, Form) {
    fn room(&self) -> usize {
        self.0.room()
    }
}

/// The most bytes a command writes for a reader, where it `fails` or not.
pub(crate) const fn room_of(fails: bool) -> usize {
    if fails {
        FAILED
    } else {
        MOST
    }
}

/// What `write` writes in the form that shows the most of what fits in the
/// bytes that a command has for it. The one list the command is run for has
/// `rows` items, the first `least` of which come before all else: what room
/// there is goes to the diagnostics first, then to the files, and then to the
/// rest of that list. Only a report too long with no diagnostic at all has
/// fewer of its other items, and of those first ones.
pub(crate) fn fitted<T: Bounded>(rows: usize, least: usize, write: impl Fn(Form) -> T) -> T {
    let whole = write(Form::WHOLE);
    let room = whole.room();
    or_shorter(whole, room, rows, least, write)
}

/// As [`fitted`], in `room` bytes.
pub(crate) fn fitted_in<T: Written>(
    room: usize,
    rows: usize,
    least: usize,
    write: impl Fn(Form) -> T,
) -> T {
    or_shorter(write(Form::WHOLE), room, rows, least, write)
}

/// `whole`, which `write` wrote with all there is, or, where it does not fit in
/// `room` bytes, what it writes in the form that [`fitted`] is to find.
fn or_shorter<T: Written>(
    whole: T,
    room: usize,
    rows: usize,
    least: usize,
    write: impl Fn(Form) -> T,
) -> T {
    if whole.bytes() <= room {
        return whole;
    }
    let fits = |form: Form| write(form).bytes() <= room;
    let mut form = Form {
        lists: Lists::First(0),
        fixes: false,
        items: SHOWN,
        files: 0,
        rows: least.min(rows),
    };
    let mut shorter = SHORTER.into_iter().map(|(lists, fixes)| Form {
        lists,
        fixes,
        ..form
    });
    if let Some(shorter) = shorter.find(|shorter| fits(*shorter)) {
        form = shorter;
    } else {
        let few = |items: usize| Form {
            items,
            rows: form.rows.min(items.max(1)),
            ..form
        };
        // Where leaving out each does not help either, as beside a command,
        // which is never cut, the first is there to say what this is about,
        // unless a row does.
        let least = usize::from(form.rows == 0 && !fits(few(0)));
        form = few(most(least, SHOWN, |items| fits(few(items))));
    }
    form.files = most(0, FILES, |files| fits(Form { files, ..form }));
    form.rows = most(form.rows, rows, |rows| fits(Form { rows, ..form }));
    write(form)
}

/// The most from `least` to `all` that `fits`; `least` where no more does.
fn most(least: usize, all: usize, fits: impl Fn(usize) -> bool) -> usize {
    if fits(all) {
        return all;
    }
    let (mut fitting, mut over) = (least, all);
    while fitting + 1 < over {
        let middle = fitting + (over - fitting) / 2;
        if fits(middle) {
            fitting = middle;
        } else {
            over = middle;
        }
    }
    fitting
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use super::*;

    /// A report of a project, by how many bytes each of its parts takes.
    #[derive(Default, Clone, Copy)]
    struct Sizes {
        /// The lists of diagnostics, whole; those that stop the command, with
        /// a few of the others; and one place of each kind.
        lists: [usize; 3],
        /// How to fix each kind.
        fixes: usize,
        /// A file that is named with how much is left in it.
        file: usize,
        /// An item of the list the command is run for, and how many there are.
        row: (usize, usize),
        /// An item of what else the report is about.
        item: usize,
        /// What is there in any form, as a command to run is.
        always: usize,
    }

    impl Bounded for String {
        fn room(&self) -> usize {
            MOST
        }
    }

    impl Sizes {
        /// What the report is in `form`.
        fn of(&self, form: Form) -> usize {
            let [whole, stopping, place] = self.lists;
            let lists = match form.lists {
                Lists::Whole => whole,
                Lists::Stopping => stopping,
                Lists::First(most) => place * most,
            };
            let fixes = if form.fixes { self.fixes } else { 0 };
            let rows = self.row.0 * self.row.1.min(form.rows);
            let items = self.item * form.items;
            self.always + lists + fixes + self.file * form.files + rows + items
        }

        /// The form it is written in where `least` items are always shown, and
        /// the forms that were tried before.
        fn fitted(&self, least: usize) -> (Form, Vec<Form>) {
            let tried = RefCell::new(Vec::new());
            let written = fitted(self.row.1, least, |form| {
                tried.borrow_mut().push(form);
                " ".repeat(self.of(form))
            });
            let mut tried = tried.into_inner();
            let last = tried.pop().unwrap();
            assert_eq!(written.len(), self.of(last));
            (last, tried)
        }
    }

    /// The document of the package at `path`.
    fn document(path: &str) -> String {
        let package = concat!(env!("CARGO_MANIFEST_DIR"), "/../../packages/intlify/");
        std::fs::read_to_string(format!("{package}{path}")).expect("the document is readable")
    }

    #[test]
    fn the_documents_say_how_many_bytes_there_are_for_each_thing() {
        let bytes = |bytes: usize| format!("{},{:03} bytes", bytes / 1_000, bytes % 1_000);
        for path in ["docs/commands.md", "AGENTS.md"] {
            assert!(
                document(path).contains(&format!("writes at most {}", bytes(MOST))),
                "{path}"
            );
        }
        let fails = format!("at most {} where it fails", bytes(FAILED));
        for path in ["docs/commands.md", "AGENTS.md"] {
            assert!(document(path).contains(&fails), "{path}");
        }
        let diagnostics = document("docs/diagnostics.md");
        for said in [
            format!(
                "A production build has {} for what stops it",
                bytes(STOPPED)
            ),
            format!("{} for what it only warns of", bytes(ASIDE)),
            format!("down to {}", bytes(share_of(usize::MAX))),
        ] {
            assert!(diagnostics.contains(&said), "{said}");
        }
    }

    #[test]
    fn the_modules_that_a_build_tool_names_at_once_share_the_room() {
        let shares = [0, 1, 2, 4, 5, 6, 1_000].map(share_of);
        assert_eq!(shares, [7_000, 7_000, 3_500, 1_750, 1_400, 1_400, 1_400]);
    }

    #[test]
    fn what_fits_is_written_whole_at_once() {
        let sizes = Sizes {
            lists: [MOST - 100, 0, 0],
            fixes: 0,
            file: 1,
            row: (10, 10),
            ..Sizes::default()
        };
        assert_eq!(sizes.fitted(0), (Form::WHOLE, Vec::new()));
    }

    #[test]
    fn what_stops_the_command_is_listed_whole_while_that_fits() {
        let sizes = Sizes {
            lists: [MOST + 1, MOST, 1],
            fixes: 0,
            file: 0,
            row: (0, 0),
            ..Sizes::default()
        };
        assert_eq!(sizes.fitted(0).0.lists, Lists::Stopping);
    }

    #[test]
    fn otherwise_as_many_of_each_kind_are_listed_as_fit() {
        for (place, most) in [
            (3_200, 5),
            (3_201, 4),
            (5_000, 3),
            (8_000, 2),
            (16_000, 1),
            (16_001, 0),
        ] {
            let sizes = Sizes {
                lists: [MOST * 2, MOST * 2, place],
                fixes: 0,
                file: 0,
                row: (0, 0),
                ..Sizes::default()
            };
            assert_eq!(sizes.fitted(0).0.lists, Lists::First(most), "{place}");
        }
    }

    #[test]
    fn a_place_of_each_kind_comes_before_how_to_fix_it() {
        for (lists, place, fixes, expected) in [
            // One place of each fits beside the fixes, though all do without.
            (MOST, 2_000, 14_000, (Lists::First(1), true)),
            // None does, and all of them do without.
            (MOST, 2_000, 14_001, (Lists::Whole, false)),
            // None does, and not all of them do without.
            (MOST + 1, 6_000, 12_000, (Lists::First(2), false)),
            (MOST + 1, MOST + 1, 1, (Lists::First(0), false)),
        ] {
            let sizes = Sizes {
                lists: [lists, lists, place],
                fixes,
                file: 0,
                row: (0, 0),
                ..Sizes::default()
            };
            let (form, _) = sizes.fitted(0);
            assert_eq!((form.lists, form.fixes), expected, "{lists} {place}");
        }
    }

    #[test]
    fn the_files_and_then_the_rows_are_given_what_room_is_left() {
        let sizes = Sizes {
            lists: [MOST * 2, MOST * 2, 2_000],
            fixes: 0,
            file: 100,
            row: (10, 9_999),
            ..Sizes::default()
        };
        let shown = |lists, files, rows| Form {
            lists,
            files,
            rows,
            ..Form::WHOLE
        };
        // Five of each kind take 10,000 bytes, and twenty files 2,000.
        assert_eq!(sizes.fitted(0).0, shown(Lists::First(5), FILES, 400));
        let sizes = Sizes { file: 700, ..sizes };
        assert_eq!(sizes.fitted(0).0, shown(Lists::First(5), 8, 40));
    }

    #[test]
    fn a_list_that_alone_is_too_long_leaves_the_diagnostics_whole() {
        let sizes = Sizes {
            lists: [6_000, 5_000, 1],
            fixes: 0,
            file: 0,
            row: (100, 200),
            ..Sizes::default()
        };
        let (form, _) = sizes.fitted(0);
        assert_eq!((form.lists, form.rows), (Lists::Whole, 100));
    }

    #[test]
    fn the_least_of_a_list_is_shown_whatever_else_is() {
        let sizes = Sizes {
            lists: [9_000, 9_000, 1_000],
            fixes: 0,
            file: 0,
            row: (4_000, 9),
            ..Sizes::default()
        };
        // Three of them leave room for four of each kind.
        let (form, _) = sizes.fitted(3);
        assert_eq!((form.lists, form.rows), (Lists::First(4), 3));
        // There is no more of a list than it has.
        let short = Sizes {
            row: (4_000, 2),
            ..sizes
        };
        let (form, _) = short.fitted(5);
        assert_eq!((form.lists, form.rows), (Lists::First(5), 2));
    }

    #[test]
    fn fewer_than_the_least_of_a_list_are_shown_where_that_has_no_room() {
        let sizes = Sizes {
            lists: [9_000, 9_000, 1_000],
            row: (4_000, 9),
            ..Sizes::default()
        };
        let (form, _) = sizes.fitted(5);
        assert_eq!((form.lists, form.rows), (Lists::First(0), 4));
        // As many of the other items are left out, and then there may be room
        // for some more rows.
        let sizes = Sizes {
            row: (3_000, 9),
            item: 3_000,
            ..sizes
        };
        let (form, _) = sizes.fitted(5);
        assert_eq!((form.items, form.rows), (2, 3));
        // The first is there where nothing makes the report fit, and none of
        // the others is then.
        for row in [(MOST + 1, 9), (MOST * 2, 9), (MOST + 1, 1)] {
            let (form, _) = Sizes { row, ..sizes }.fitted(5);
            assert_eq!((form.items, form.rows), (0, 1), "{row:?}");
        }
    }

    #[test]
    fn what_else_a_report_is_about_is_shown_while_any_form_has_room_for_it() {
        let sizes = Sizes {
            lists: [MOST * 2, MOST * 2, 1_000],
            item: 3_000,
            ..Sizes::default()
        };
        let (form, _) = sizes.fitted(0);
        assert_eq!((form.lists, form.items), (Lists::First(1), SHOWN));
        // It is what is left out last, once not even one place has room.
        let crowded = Sizes {
            lists: [MOST * 2, MOST * 2, MOST],
            item: 100,
            ..sizes
        };
        let (form, _) = crowded.fitted(0);
        assert_eq!((form.lists, form.items), (Lists::First(0), SHOWN));
        for (item, items) in [(3_201, 4), (8_000, 2), (MOST + 1, 0)] {
            let (form, _) = Sizes { item, ..sizes }.fitted(0);
            assert_eq!((form.lists, form.items), (Lists::First(0), items), "{item}");
        }
        // The first is there where nothing makes the report fit, as beside a
        // command that takes all the room, though the list the command is run
        // for has nothing in it.
        for item in [1, 100, MOST] {
            let beside = Sizes {
                always: MOST + 1,
                item,
                ..sizes
            };
            for least in [0, SHOWN] {
                let (form, _) = beside.fitted(least);
                assert_eq!((form.lists, form.items), (Lists::First(0), 1), "{item}");
            }
        }
    }

    #[test]
    fn the_most_that_fits_is_found_at_either_end_and_between() {
        for bound in 0..=20 {
            assert_eq!(most(0, 20, |tried| tried <= bound), bound);
            assert_eq!(most(7, 20, |tried| tried <= bound), bound.max(7));
        }
        assert_eq!(most(3, 3, |_| false), 3);
        assert_eq!(most(0, 0, |_| false), 0);
    }

    #[test]
    fn a_text_is_counted_in_bytes() {
        assert_eq!(Written::bytes(&"aé…".to_owned()), 6);
        assert_eq!(("aé…".to_owned(), Form::WHOLE).bytes(), 6);
    }

    #[test]
    fn both_streams_of_a_command_are_counted() {
        let output = CommandOutput {
            exit_code: 0,
            stdout: "abc".to_owned(),
            stderr: "é".to_owned(),
            stderr_first: false,
        };
        assert_eq!(output.bytes(), 5);
    }

    #[test]
    fn a_command_that_fails_has_less_room() {
        // As many bytes as its form has rows, on either stream.
        let shown = |exit_code: i32, all: usize| {
            let output = fitted(all, 0, |form| {
                let bytes = " ".repeat(form.rows.min(all));
                let (stdout, stderr) = match exit_code {
                    0 => (bytes, String::new()),
                    _ => (String::new(), bytes),
                };
                (
                    CommandOutput {
                        exit_code,
                        stdout,
                        stderr,
                        stderr_first: false,
                    },
                    form,
                )
            });
            output.bytes()
        };
        for (exit_code, room) in [(0, MOST), (1, FAILED), (2, FAILED)] {
            for all in [room - 1, room, room + 1, room * 2] {
                assert_eq!(shown(exit_code, all), all.min(room), "{exit_code} {all}");
            }
        }
    }
}
