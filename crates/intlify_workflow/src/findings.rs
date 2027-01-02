// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! What a command tells a reader of the diagnostics it found: those of the
//! part of the project it was asked for, how many there are in all, and where
//! to go on from there.
//!
//! Where a report has no room for each place, it lists the first few of each
//! kind and says how many there are, then how much is left in each of the
//! files to settle first, and the command that lists all there is in the first
//! of those. A list of one kind of diagnostic goes on from place to place
//! instead. What an author put off is listed the same way, by a command of its
//! own.

use std::cell::OnceCell;
use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};
use std::fmt::{self, Write as _};

use intlify_sync::place_key;

use crate::deferral::not_settled;
use crate::deferred::{self, is_deferrable, Deferral, Deferred};
use crate::fit::{room_of, Form, Lists, LINE};
use crate::html::{PAGE, PAGE_TEXT};
use crate::identity::{option_words, stops_a_check, Blocking, Warning};
use crate::kinds::{kinds, Kind, Told};
use crate::place::Place;
use crate::report::Next;
use crate::scope::{Scope, WHOLE};
use crate::table;
use crate::text::{count, indented, SHOWN};

/// The most files a command that lists what is left in them is given.
const TOGETHER: usize = 10;

/// What a report of a few files says besides their diagnostics, their paths,
/// and the command that was run, in bytes: a little more than that takes.
const BESIDE: usize = 1_000;

/// How many sentences of such a report name the files it is of.
const NAMING: usize = 4;

/// The diagnostics a command found, by kind.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Found {
    /// Those that stop the command.
    pub(crate) stopping: Vec<Kind>,
    /// Those that do not.
    pub(crate) warned: Vec<Kind>,
}

/// What is left to settle in a file, in the order a reader is to see it: what
/// stops a command comes before what stops a build, and that before the rest.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
struct Left {
    /// The places that stop the command.
    stopping: usize,
    /// The warnings that stop a production build.
    stopping_a_build: usize,
    /// The other warnings.
    others: usize,
}

impl Left {
    /// Whether something stops until it is settled.
    fn stops(self) -> bool {
        self.stopping + self.stopping_a_build > 0
    }

    /// How many warnings there are.
    fn warnings(self) -> usize {
        self.stopping_a_build + self.others
    }

    /// What is left, as places that are put off where they `are_deferred`.
    fn said(self, are_deferred: bool) -> String {
        if are_deferred {
            count(self.warnings(), "place", "places")
        } else {
            self.to_string()
        }
    }

    /// What is left in this and in `other`.
    fn and(self, other: Self) -> Self {
        Self {
            stopping: self.stopping + other.stopping,
            stopping_a_build: self.stopping_a_build + other.stopping_a_build,
            others: self.others + other.others,
        }
    }
}

impl fmt::Display for Left {
    /// As `2 diagnostics, 7 warnings`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let parts = [
            (self.stopping, "diagnostic", "diagnostics"),
            (self.warnings(), "warning", "warnings"),
        ];
        let parts = parts.into_iter().filter(|(items, ..)| *items > 0);
        let parts = parts.map(|(items, one, many)| count(items, one, many));
        f.write_str(&parts.collect::<Vec<_>>().join(", "))
    }
}

impl Found {
    /// Those in the part `scope` of the project.
    fn within(&self, scope: &Scope) -> Self {
        let part = |all: &[Kind]| {
            let named = all.iter().filter(|kind| scope.has_kind(&kind.reason));
            let named = named.map(|kind| Kind {
                places: kind
                    .places
                    .iter()
                    .filter(|told| scope.holds(&told.place.path))
                    .cloned()
                    .collect(),
                ..kind.clone()
            });
            named.filter(|kind| !kind.places.is_empty()).collect()
        };
        Self {
            stopping: part(&self.stopping),
            warned: part(&self.warned),
        }
    }

    /// Whether there are none.
    fn is_empty(&self) -> bool {
        self.stopping.is_empty() && self.warned.is_empty()
    }

    /// Each file with what is left to settle in it, in the order to settle
    /// them: by how much stops the command, then a production build, then
    /// nothing. Those with the same are in the order they are reported in.
    fn by_file(&self) -> Vec<(&str, Left)> {
        let mut files: Vec<(&str, Left)> = Vec::new();
        let mut seen: HashMap<&str, usize> = HashMap::new();
        let stopping = self.stopping.iter().map(|kind| (kind, true));
        let warned = self.warned.iter().map(|kind| (kind, false));
        for (kind, stops) in stopping.chain(warned) {
            for told in &kind.places {
                let path = told.place.path.as_str();
                let index = *seen.entry(path).or_insert_with(|| {
                    files.push((path, Left::default()));
                    files.len() - 1
                });
                let left = &mut files[index].1;
                *if stops {
                    &mut left.stopping
                } else if stops_a_check(&kind.reason) {
                    &mut left.stopping_a_build
                } else {
                    &mut left.others
                } += 1;
            }
        }
        files.sort_by_key(|(_, left)| Reverse(*left));
        files
    }

    /// The code of those that `lists` leave the most of to be listed: of what
    /// stops the command, or else a production build, or else of the others,
    /// the one with the most places that has some left out. `None` where they
    /// leave out nothing.
    fn left_out(&self, lists: Lists) -> Option<&str> {
        let warned = by_code(&self.warned).into_iter();
        let (stopping_a_build, others) = warned.partition(|code| stops_a_check(&code[0].reason));
        let groups: [(Vec<Vec<&Kind>>, Option<usize>); 3] = [
            (by_code(&self.stopping), lists.of_stopping()),
            (stopping_a_build, lists.of_warned()),
            (others, lists.of_warned()),
        ];
        groups.into_iter().find_map(|(codes, most)| {
            let most = most?;
            let codes = codes.into_iter();
            most_of(codes.filter(|code| !left_of(code, most).is_empty()))
        })
    }

    /// The code of those to list first for a reader who settles all there is
    /// part by part, where `lists` leave some of it out: as [`Self::left_out`]
    /// has it, but for what stops nothing. In a list of that alone there is
    /// nothing to settle, so before it comes what does stop something, however
    /// little of that there is.
    fn to_settle(&self, lists: Lists) -> Option<&str> {
        let left_out = self.left_out(lists)?;
        let warned = by_code(&self.warned).into_iter();
        let stopping_a_build = warned.filter(|code| stops_a_check(&code[0].reason));
        let stopping = most_of(by_code(&self.stopping)).or_else(|| most_of(stopping_a_build));
        Some(
            stopping
                .filter(|_| !stops_a_check(left_out))
                .unwrap_or(left_out),
        )
    }
}

/// The one of `codes`, each with its kinds, that has the most places, and the
/// first of those with as many.
fn most_of<'a>(codes: impl IntoIterator<Item = Vec<&'a Kind>>) -> Option<&'a str> {
    let places = |code: &[&Kind]| -> usize { code.iter().map(|kind| kind.places.len()).sum() };
    let most = codes.into_iter().reduce(|most, code| {
        if places(&code) > places(&most) {
            code
        } else {
            most
        }
    });
    most.map(|code| code[0].reason.as_str())
}

/// How many places `kinds` are reported at.
pub(crate) fn places_of(kinds: &[Kind]) -> usize {
    kinds.iter().map(|kind| kind.places.len()).sum()
}

/// The diagnostics a command found in a project, and the part of the project
/// it was asked for.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Findings {
    /// Those of the whole project.
    all: Found,
    /// Those of the part it was asked for.
    here: Found,
    scope: Scope,
    /// Whether they are the ones the author of the project put off, each as a
    /// warning.
    are_deferred: bool,
    /// How many others are put off in that part, where they are not.
    others_deferred: usize,
    /// How many more are put off in files that were not read, where they are.
    unread: usize,
}

impl Findings {
    /// Those that are `stopping` the command and those `warned` of, in the
    /// project, of which `scope` is the part the command was asked for.
    pub(crate) fn new(stopping: &[Blocking], warned: &[Warning], scope: &Scope) -> Self {
        let all = Found {
            stopping: kinds(stopping),
            warned: kinds(warned),
        };
        Self {
            here: all.within(scope),
            all,
            scope: scope.clone(),
            ..Self::default()
        }
    }

    /// Those that the author of the project put off, as `deferral` has them, of
    /// which `scope` is the part the command was asked for.
    pub(crate) fn deferred(deferral: &Deferral, scope: &Scope) -> Self {
        Self {
            are_deferred: true,
            unread: deferred::places_of(&deferral.unread),
            ..Self::new(&[], &deferral.places, scope)
        }
    }

    /// The same, where so many `others` are put off in the part of the project
    /// the command was asked for.
    pub(crate) fn beside_deferred(self, others: usize) -> Self {
        Self {
            others_deferred: others,
            ..self
        }
    }

    /// Those of a whole project that a build is `stopping` at, and those it
    /// `warned` of, by kind.
    pub(crate) fn of_a_build(stopping: Vec<Kind>, warned: Vec<Kind>) -> Self {
        let all = Found { stopping, warned };
        Self {
            here: all.clone(),
            all,
            scope: WHOLE.clone(),
            ..Self::default()
        }
    }

    /// Those of the part of the project the command was asked for.
    pub(crate) fn here(&self) -> &Found {
        &self.here
    }

    /// The most bytes of a report that lists what is left in a part of the
    /// project: its command fails while something in the project stops it.
    fn room(&self) -> usize {
        room_of(!self.all.stopping.is_empty())
    }

    /// How many places stop the command, and how many are warned of, in the
    /// whole project.
    pub(crate) fn totals(&self) -> (usize, usize) {
        (places_of(&self.all.stopping), places_of(&self.all.warned))
    }

    /// How many diagnostics stop the command, and how many of them are in the
    /// part it was asked for, as a sentence.
    pub(crate) fn stops(&self) -> String {
        let all = places_of(&self.all.stopping);
        let stop = if all == 1 {
            "1 diagnostic stops the command".to_owned()
        } else {
            format!("{all} diagnostics stop the command")
        };
        // Those of another kind than the one asked for are counted by where
        // they are, as they stop the command all the same.
        let kind = self.scope.kind().filter(|code| {
            let mut kinds = self.all.stopping.iter();
            kinds.any(|kind| kind.reason == *code)
        });
        let within = self.scope.within();
        let part = kind.map_or_else(String::new, |code| format!(" {code}")) + &within;
        if part.is_empty() {
            return format!("{stop}.");
        }
        let here = if kind.is_some() {
            places_of(&self.here.stopping)
        } else {
            let places = self.all.stopping.iter().flat_map(|kind| &kind.places);
            let here = places.filter(|told| self.scope.holds(&told.place.path));
            here.count()
        };
        match (all, here) {
            (1, 0) => format!("{stop}, and it is not{part}."),
            (1, _) => format!("{stop}, and it is{part}."),
            (_, 0) => format!("{stop}, none of them{part}."),
            (all, here) if all == here => format!("{stop}, all of them{part}."),
            (_, here) => format!("{stop}, {here} of them{part}."),
        }
    }

    /// Each kind that stops the command, for a reader, in `form`.
    pub(crate) fn stopping_text(&self, form: Form) -> String {
        self.listed(&self.here.stopping, form.lists.of_stopping(), form)
    }

    /// The warnings of the sources, the configuration, and the page, for a
    /// reader, in `form`: how many there are and how many of them stop a
    /// production build, then each kind of them. Empty without one.
    pub(crate) fn warnings_text(&self, form: Form) -> String {
        self.warnings_counted() + &self.warned_text(form)
    }

    /// The places that are put off, for a reader, in `form`: how many there
    /// are, and in how many files, then each kind of them. Empty without one.
    pub(crate) fn deferred_text(&self, form: Form) -> String {
        let here = places_of(&self.here.warned);
        if here == 0 {
            return String::new();
        }
        let headline = if self.scope.is_whole() {
            let files = self.here.by_file().len();
            not_settled(Deferred {
                places: here,
                files,
            })
        } else {
            self.which("deferred place", "deferred places")
        };
        format!("{headline}\n{}", self.warned_text(form))
    }

    /// Each kind the command warns of, for a reader, in `form`.
    pub(crate) fn warned_text(&self, form: Form) -> String {
        self.listed(&self.here.warned, form.lists.of_warned(), form)
    }

    /// How many warnings there are, and how many of them stop a production
    /// build, as a line for a reader. Empty without one.
    pub(crate) fn warnings_counted(&self) -> String {
        if self.here.warned.is_empty() {
            return String::new();
        }
        format!("Warning: {}\n", self.warnings_headline())
    }

    /// `kinds`, with at most `most` places of each code when it is given, in
    /// `form`; or the places of the one kind the command was asked for, from
    /// where its list starts.
    fn listed(&self, kinds: &[Kind], most: Option<usize>, form: Form) -> String {
        if self.scope.kind().is_some() {
            return self.page(kinds, form.rows).text();
        }
        most.map_or_else(
            || by_kind(kinds, form.fixes),
            |most| first_of_each(kinds, most, form.fixes, &[]),
        )
    }

    /// How many places a list of the one kind the command was asked for has
    /// from where it starts; none where it was asked for each kind.
    pub(crate) fn places_on(&self) -> usize {
        if self.scope.kind().is_none() {
            return 0;
        }
        let lists = [&self.here.stopping, &self.here.warned];
        let on = lists.map(|kinds| self.page(kinds, usize::MAX).shown.len());
        on.into_iter().sum()
    }

    /// At most `rows` places of `kinds`, all of one code, in the order of the
    /// places, from where the list the command was asked for starts. The next
    /// page starts at a place too, so what is reported at one is on one page:
    /// where that alone is more than `rows`, the page says how much of it is
    /// left, and the next one starts after it.
    fn page<'a>(&'a self, kinds: &'a [Kind], rows: usize) -> Page<'a> {
        let places = |kind: &'a Kind| kind.places.iter().map(move |told| (kind, told));
        let mut places: Vec<(&Kind, &Told)> = kinds.iter().flat_map(places).collect();
        places.sort_by(|(_, one), (_, other)| order(&one.place).cmp(&order(&other.place)));
        let start = self.scope.start();
        let before = start.map_or(0, |start| {
            places.partition_point(|(_, told)| order(&told.place) < place_key(start))
        });
        let mut shown = places.split_off(before);
        let place_at = |index: usize| shown.get(index).map(|(_, told)| order(&told.place));
        let (mut end, mut next) = (rows.min(shown.len()), rows.min(shown.len()));
        if let Some(cut) = place_at(end) {
            let first = shown.partition_point(|(_, told)| order(&told.place) < cut);
            next = first;
            if first > 0 {
                end = first;
            } else if end > 0 {
                next = shown.partition_point(|(_, told)| order(&told.place) <= cut);
            }
        }
        let after = shown.len() - next;
        let on = shown.get(next).map(|(_, told)| told.place.location());
        shown.truncate(end);
        Page {
            before,
            start,
            there: next - end,
            next: on,
            shown,
            after,
        }
    }

    /// The code of the diagnostics to list first of those that a report in
    /// `form` leaves some out of; or, where it lists each place but does not
    /// say how to fix it, the first. `None` where it leaves out nothing. The
    /// reader of a part settles what is listed of it, and lists the rest; that
    /// of the whole project is told where there is something to settle.
    fn left_out(&self, form: Form) -> Option<&str> {
        let left_out = if self.scope.is_whole() {
            self.here.to_settle(form.lists)
        } else {
            self.here.left_out(form.lists)
        };
        left_out.or_else(|| {
            let codes = [&self.here.stopping, &self.here.warned].map(|kinds| by_code(kinds));
            let mut kinds = codes.into_iter().flatten().flatten();
            let unfixed = kinds.find(|kind| kind.means.is_some() && !form.fixes);
            unfixed.map(|kind| kind.reason.as_str())
        })
    }

    /// How many warnings there are, and how many of them stop a production
    /// build.
    fn warnings_headline(&self) -> String {
        let here = places_of(&self.here.warned);
        let stopping = self.here.warned.iter();
        let stopping = stopping.filter(|kind| stops_a_check(&kind.reason));
        let stopping: usize = stopping.map(|kind| kind.places.len()).sum();
        let (stop, they) = if here == 1 {
            ("stops", "it")
        } else {
            ("stop", "they")
        };
        if self.scope.is_whole() {
            let consequence = if stopping == 0 {
                format!(", which {stop} nothing")
            } else if stopping == here {
                format!(" that {stop} a production build")
            } else {
                format!(
                    ", {stopping} of which stop{} a production build",
                    if stopping == 1 { "s" } else { "" }
                )
            };
            return format!(
                "The project has {}{consequence}",
                count(here, "warning", "warnings")
            );
        }
        let consequence = if stopping == 0 {
            format!("{they} {stop} nothing")
        } else if stopping == here {
            format!("{they} {stop} a production build")
        } else {
            format!(
                "{stopping} of these stop{} a production build",
                if stopping == 1 { "s" } else { "" }
            )
        };
        format!("{}; {consequence}", self.which("warning", "warnings"))
    }

    /// How many of the project's warnings, each `one` of `many`, are in the
    /// part the command was asked for, which has some, as a clause.
    fn which(&self, one: &str, many: &str) -> String {
        let here = places_of(&self.here.warned);
        let which = match places_of(&self.all.warned) + self.unread {
            1 => format!("The project's one {one} is"),
            all if all == here => format!("All of the project's {all} {many} are"),
            all if here == 1 => format!("1 of the project's {all} {many} is"),
            all => format!("{here} of the project's {all} {many} are"),
        };
        let kind = self.scope.kind();
        let kind = kind.map_or_else(String::new, |code| format!(" {code}"));
        format!("{which}{kind}{}", self.scope.within())
    }

    /// That nothing is left to settle in the part of the project the command
    /// was asked for, as a sentence, and how much is put off there; `None` where
    /// something is, or where it was asked for all of it.
    pub(crate) fn nothing_left(&self) -> Option<String> {
        if self.scope.is_whole() || !self.here.is_empty() {
            return None;
        }
        let kind = self.scope.kind();
        if self.are_deferred {
            let what = kind.unwrap_or("place");
            return Some(format!("No {what} is deferred{}.", self.scope.within()));
        }
        let what = kind.unwrap_or("diagnostic");
        let deferred = match (self.others_deferred, kind) {
            (0, _) => String::new(),
            (1, None) => ", but 1 place is deferred; --deferred lists it".to_owned(),
            (1, Some(_)) => ", but 1 is deferred; --deferred lists it".to_owned(),
            (many, None) => format!(", but {many} places are deferred; --deferred lists them"),
            (many, Some(_)) => format!(", but {many} are deferred; --deferred lists them"),
        };
        let nothing = match self.scope.within() {
            // The other pages are known to a build only.
            within if within.is_empty() && what == PAGE_TEXT.code => {
                format!("No {what} is left in {PAGE}{deferred}. A build reads each other page it serves too.")
            }
            within => format!("No {what} is left{within}{deferred}."),
        };
        // What reads the whole of the sources, such as the notes, waits for
        // what stops the analysis.
        Some(if self.all.stopping.is_empty() {
            nothing
        } else {
            format!("{nothing} Some kinds are found only once nothing stops the command.")
        })
    }

    /// Whether something in the part of the project the command was asked for
    /// stops it, or a production build, until it is settled.
    pub(crate) fn stops_here(&self) -> bool {
        self.here.by_file().iter().any(|(_, left)| left.stops())
    }

    /// Whether a warning in the part of the project the command was asked for
    /// stops a production build.
    pub(crate) fn warns_of_a_stop(&self) -> bool {
        let mut kinds = self.here.warned.iter();
        kinds.any(|kind| stops_a_check(&kind.reason))
    }

    /// Whether the part of the project the command was asked for has something
    /// its author may put off.
    pub(crate) fn may_be_put_off(&self) -> bool {
        let mut kinds = self.here.stopping.iter().chain(&self.here.warned);
        !self.are_deferred && kinds.any(|kind| is_deferrable(&kind.reason))
    }

    /// Whether something in the project stops the command, or a production
    /// build, until it is settled.
    pub(crate) fn stops_anywhere(&self) -> bool {
        self.all.by_file().iter().any(|(_, left)| left.stops())
    }

    /// Whether a report in `form` lists each warning of the part of the project
    /// the command was asked for.
    pub(crate) fn lists_each_warning(&self, form: Form) -> bool {
        let most = form.lists.of_warned();
        most.is_none_or(|most| !leaves_out(&self.here.warned, most))
    }

    /// What a reader runs next when nothing in the part of the project the
    /// command was asked for stops it: the command that lists what is left in
    /// the next files to settle, as many as one report lists whole; of a first
    /// one that no report does, a kind that stops the command, or else one there
    /// is much of; or else the check of the whole project. Each is given
    /// `options`.
    ///
    /// Of a part with warnings left, what stops the command is next, which may
    /// be in the same file. After one where nothing is left, what is next is
    /// first in that part, when there is some of another kind.
    pub(crate) fn elsewhere(&self, options: &[String]) -> Next {
        let mut files = self.all.by_file();
        files.retain(|(_, left)| left.stops());
        let is_blocked = files.iter().any(|(_, left)| left.stopping > 0);
        let is_next = |(path, left): &(&str, Left)| {
            if is_blocked && !self.here.is_empty() {
                left.stopping > 0
            } else {
                self.scope.holds(path)
            }
        };
        if files.iter().any(is_next) {
            files.retain(is_next);
        }
        let paths: Vec<&str> = files.iter().map(|(path, _)| *path).collect();
        let status =
            |words: &[String], when: &str| Next::of("status", &[words, options].concat(), when);
        let Some(next) = paths.first() else {
            return status(&["--check".to_owned()], "To check the whole project");
        };
        let files = together(&paths, &self.all, (&self.scope, self.room()), &[], options);
        let there = self.all.within(&Scope::files(&[next]));
        // However few those are that stop the command, nothing is settled for
        // good before them. So the kind is never the one it was asked for.
        let kind = most_of(by_code(&there.stopping));
        let kind = kind.or_else(|| there.to_settle(Lists::First(SHOWN)));
        let place = if self.scope.is_of(&[next]) {
            "there"
        } else {
            "in the next file to settle"
        };
        match (&files[..], kind) {
            ([], Some(kind)) => status(
                &of_kind(next, kind),
                &format!("To list each {kind} {place}"),
            ),
            ([] | [_], _) => status(&naming(&[next]), &format!("To list what is left {place}")),
            (many, _) => status(
                &naming(many),
                &format!(
                    "To list what is left in the next {} files to settle",
                    many.len()
                ),
            ),
        }
    }
}

/// The first of `files`, as many as one report of `room` bytes lists all that
/// is left in, which `all` has; none where it does not even for the very first.
/// They are never just those a command was `asked` for, as its report had no
/// room for them. The command that lists them is given the words `of` what it
/// lists, and `options`.
fn together<'a>(
    files: &[&'a str],
    all: &Found,
    (asked, room): (&Scope, usize),
    of: &[String],
    options: &[String],
) -> Vec<&'a str> {
    let paths = &files[..files.len().min(TOGETHER)];
    // Those of the first few files alone are looked at each time.
    let part = all.within(&Scope::files(paths));
    let fits = |many: &usize| {
        let paths = &paths[..*many];
        if asked.kind().is_none() && asked.is_of(paths) {
            return false;
        }
        let files = Scope::files(paths);
        let part = part.within(&files);
        let kinds = [&part.stopping, &part.warned].into_iter().flatten();
        let listed: usize = kinds.map(|kind| by_kind([kind], true).len()).sum();
        let command = Next::of("status", &[of, &naming(paths), options].concat(), "");
        let named = NAMING * files.within().len();
        listed + named + command.line().len() + BESIDE <= room
    };
    let many = (1..=paths.len()).take_while(fits).last();
    paths[..many.unwrap_or(0)].to_vec()
}

/// Where a reader goes on from a report that leaves out some of what a command
/// found: the files to settle first, and the command that lists what is left
/// out. A report is tried in one form after another until it fits, so what
/// takes a look at each diagnostic is worked out once for all of them.
pub(crate) struct Onward<'a> {
    found: &'a Findings,
    /// All that a command lists in the files of `found`, which the report may
    /// have only some of.
    all: &'a Found,
    /// The options each command is given.
    options: &'a [String],
    /// Whether the reader was told of others of the project's diagnostics
    /// before, which `found` does not have.
    again: bool,
    /// What has to be settled before a command runs, if anything.
    once: Option<&'a str>,
    files: OnceCell<Vec<(&'a str, Left)>>,
    first: OnceCell<Vec<&'a str>>,
    /// What is left in the very first file: what the report has, and all.
    there: OnceCell<[Found; 2]>,
    /// The words that ask a command for what the report is of.
    of: Vec<String>,
    /// Whether steps follow the report, which say how to settle only a part.
    before_steps: bool,
}

impl<'a> Onward<'a> {
    /// From a report of `found`, each command given `options`.
    pub(crate) fn from(found: &'a Findings, options: &'a [String]) -> Self {
        Self {
            found,
            all: &found.here,
            options,
            again: false,
            once: None,
            files: OnceCell::new(),
            first: OnceCell::new(),
            there: OnceCell::new(),
            of: if found.are_deferred {
                vec![format!("--{}", table::DEFERRED.name)]
            } else {
                Vec::new()
            },
            before_steps: false,
        }
    }

    /// The same, from a report that steps follow, which say how to settle only a
    /// part of what is left.
    pub(crate) fn before_steps(self) -> Self {
        Self {
            before_steps: true,
            ..self
        }
    }

    /// The same, from a report that has only some of what is in its files, which
    /// is `all`.
    pub(crate) fn beside(self, all: &'a Found) -> Self {
        Self { all, ..self }
    }

    /// The same, from a report that has only some of what is in its files, as
    /// nothing tells it of the rest. It names no more than a kind of what it has.
    pub(crate) fn beside_others(self) -> Self {
        Self {
            first: OnceCell::from(Vec::new()),
            ..self
        }
    }

    /// The same, from a report for a reader who was told of others before, if
    /// `again`.
    pub(crate) fn again(self, again: bool) -> Self {
        Self { again, ..self }
    }

    /// The same, where a command runs only once `settled` is true.
    pub(crate) fn once(self, settled: &'a str) -> Self {
        Self {
            once: Some(settled),
            ..self
        }
    }

    /// The files of the part of the project the command was asked for, with
    /// what is left in each, in the order to settle them.
    fn files(&self) -> &[(&'a str, Left)] {
        self.files.get_or_init(|| self.found.here.by_file())
    }

    /// The files to settle first, below a report in `form` that leaves
    /// something out, for a reader: how much is left in each, and in all the
    /// others. Empty where there is one file, which the report names.
    pub(crate) fn files_text(&self, form: Form) -> String {
        let files = self.files();
        if form.files == 0 || files.len() < 2 || self.found.left_out(form).is_none() {
            return String::new();
        }
        let (first, others) = files.split_at(form.files.min(files.len()));
        // Those that stop the command come first, whatever the others have.
        let are_deferred = self.found.are_deferred;
        let whose = match first[0].1.stopping {
            _ if are_deferred => "how much is deferred",
            0 if self.again => "these warnings",
            0 => "their warnings",
            _ => "their diagnostics, then their warnings",
        };
        // So do the warnings that stop a build, which is said where a reader
        // sees less in one file than in the next.
        let shown = |(_, left): &(&str, Left)| (left.stopping, left.warnings());
        let that = if first.is_sorted_by_key(|file| Reverse(shown(file))) {
            ""
        } else {
            " that stop a production build, then the others"
        };
        let mut out = format!("Files to settle first, by {whose}{that}:\n");
        for (path, left) in first {
            let _ = writeln!(out, "  {path}  {}", left.said(are_deferred));
        }
        if !others.is_empty() {
            let left = others.iter().map(|(_, left)| *left);
            let _ = writeln!(
                out,
                "  and {}: {}",
                count(others.len(), "more file", "more files"),
                left.fold(Left::default(), Left::and).said(are_deferred)
            );
        }
        out
    }

    /// What a command says below the lists of a report in `form`, for a reader:
    /// the files to settle first, and, where it leaves out some of what a whole
    /// project has, what tells how to settle only a part of that now. Whether to
    /// do so is for a person to decide, so no command that does it is named.
    pub(crate) fn below(&self, form: Form) -> String {
        const PART: &str = "Whether to settle only a part of this now is for a person to decide: \"Putting off what is not settled\" in node_modules/intlify/README.md shows how\n";
        let mut out = self.files_text(form);
        let found = self.found;
        let is_all = found.scope.is_whole() && !found.scope.lists_each();
        if is_all && !self.before_steps && found.left_out(form).is_some() && found.may_be_put_off()
        {
            if !out.is_empty() {
                out.push('\n');
            }
            out.push_str(PART);
        }
        out
    }

    /// The command that lists what a report in `form` leaves out, or the first
    /// of it; `None` where it leaves out nothing. For a list of one kind of
    /// diagnostic, that is what comes after it; and else the files to settle
    /// first, as many as one report lists whole. Of a file that no report does,
    /// or that the command was asked for, it is a kind there is much of.
    pub(crate) fn more(&self, form: Form) -> Option<Next> {
        let scope = &self.found.scope;
        let status = |words: &[String], when: &str| {
            let next = Next::of("status", &[&self.of, words, self.options].concat(), when);
            Some(match self.once {
                Some(settled) => next.once(settled),
                None => next,
            })
        };
        if scope.kind().is_some() {
            let lists = [&self.found.here.stopping, &self.found.here.warned];
            let pages = lists.map(|kinds| self.found.page(kinds, form.rows));
            let next = pages.iter().filter_map(|page| page.next.as_deref());
            if let Some(next) = next.min_by_key(|next| place_key(next)) {
                let on = option_words("--next", next);
                return status(&[scope.words(), on].concat(), "To go on from there");
            }
            let is_past = |page: &Page| page.shown.is_empty() && page.before > 0;
            return pages
                .iter()
                .any(is_past)
                .then(|| status(&scope.words(), "To list each from the first"))?;
        }
        let kind = self.found.left_out(form)?;
        // What it leaves out may be how to fix each, which the command has
        // room for.
        let (fix_it, fix_each) = if form.fixes {
            ("", "")
        } else {
            (", with how to fix it", ", with how to fix each")
        };
        let left = if self.found.are_deferred {
            "deferred"
        } else {
            "left"
        };
        let first = self.first();
        let files = self.files();
        if let [(only, _)] = files {
            return if first.is_empty() {
                let when = format!("To list each {kind} there{fix_it}");
                status(&of_kind(only, kind), &when)
            } else {
                let when = format!("To list what is {left} there{fix_each}");
                status(&naming(first), &when)
            };
        }
        let (of_first, in_first) = (files[0].0, "in the first file to settle");
        match (first, self.kind(form)) {
            ([], Some(kind)) => status(
                &of_kind(of_first, kind),
                &format!("To list each {kind} {in_first}{fix_it}"),
            ),
            ([], None) => status(
                &naming(&[of_first]),
                &format!("To list what is {left} {in_first}"),
            ),
            ([_], _) => status(
                &naming(first),
                &format!("To list what is {left} {in_first}{fix_each}"),
            ),
            (many, _) => status(
                &naming(many),
                &format!(
                    "To list what is {left} in the first {} files to settle{fix_each}",
                    many.len()
                ),
            ),
        }
    }

    /// The code of the diagnostics to list first in the first file to settle:
    /// one that a report in `form` leaves some out of, as a list of its first
    /// few places does, so that a reader is not sent to such a list; or, where
    /// those stop nothing, one that does. `None` where there is none.
    fn kind(&self, form: Form) -> Option<&str> {
        let there = self.there.get_or_init(|| {
            let first = Scope::files(&[self.files()[0].0]);
            [&self.found.here, self.all].map(|found| found.within(&first))
        });
        let lists = match form.lists {
            Lists::First(_) => Lists::First(SHOWN),
            lists => lists,
        };
        there.iter().find_map(|found| found.to_settle(lists))
    }

    /// The first files to settle, as many as one report lists all that is left
    /// in, as [`together`] finds them.
    fn first(&self) -> &[&'a str] {
        self.first.get_or_init(|| {
            let files = self.files().iter().take(TOGETHER);
            let paths: Vec<&str> = files.map(|(path, _)| *path).collect();
            let asked = (&self.found.scope, self.found.room());
            together(&paths, self.all, asked, &self.of, self.options)
        })
    }
}

/// Part of the places of one code, in their order.
struct Page<'a> {
    /// How many come before it.
    before: usize,
    /// The place it was asked to start at, if any.
    start: Option<&'a str>,
    /// Its places, each with the kind it is of.
    shown: Vec<(&'a Kind, &'a Told)>,
    /// How many more are at the place of the last of those, which no page has.
    there: usize,
    /// How many come after it.
    after: usize,
    /// The first of those.
    next: Option<String>,
}

impl Page<'_> {
    /// Each kind of it with its places, for a reader, then how many places are
    /// before and after it.
    fn text(&self) -> String {
        let mut kinds: Vec<(&Kind, Vec<&Told>)> = Vec::new();
        for (kind, told) in &self.shown {
            match kinds
                .iter_mut()
                .find(|(same, _)| std::ptr::eq(*same, *kind))
            {
                Some((_, places)) => places.push(told),
                None => kinds.push((kind, vec![told])),
            }
        }
        let kinds = kinds.into_iter().map(|(kind, places)| Kind {
            places: places.into_iter().cloned().collect(),
            ..kind.clone()
        });
        let mut out = by_kind(&kinds.collect::<Vec<_>>(), true);
        let before = self.start.filter(|_| self.before > 0);
        let before = before.map(|start| format!("{} before {start}", self.before));
        let last = self.shown.last().filter(|_| self.there > 0);
        let there = last.map(|(_, told)| {
            let place = told.place.location();
            format!("{} more at {place}, which --json lists", self.there)
        });
        let after = self.next.as_ref();
        let after = after.map(|next| format!("{} more from {next} on", self.after));
        let others = before.into_iter().chain(there).chain(after);
        let others: Vec<String> = others.collect();
        if !others.is_empty() {
            let _ = writeln!(out, "  and {}", others.join(", and "));
        }
        out
    }
}

/// The first places of each code of `kinds`, at most `most` of one, for a
/// reader, with how to fix each kind, if `fixes`. A kind that is `said` above
/// it is not said again.
pub(crate) fn first_of_each(kinds: &[Kind], most: usize, fixes: bool, said: &[Kind]) -> String {
    let codes = by_code(kinds);
    let codes = codes.iter().map(|code| first_of(code, most, fixes, said));
    indented(&codes.collect::<Vec<_>>())
}

/// What [`first_of_each`] leaves out of `kinds`: each kind with those of its
/// places.
pub(crate) fn others_of_each(kinds: &[Kind], most: usize) -> Vec<Kind> {
    let codes = by_code(kinds);
    let left = codes.iter().flat_map(|code| left_of(code, most));
    left.map(|(kind, places)| Kind {
        places: places.to_vec(),
        ..kind.clone()
    })
    .collect()
}

/// Whether [`first_of_each`] leaves out some of `kinds`.
pub(crate) fn leaves_out(kinds: &[Kind], most: usize) -> bool {
    let codes = by_code(kinds);
    codes.iter().any(|code| !left_of(code, most).is_empty())
}

/// The kinds of each code of `kinds`, as a reader asks for them together, and
/// so for those without a code. What stops a build comes first.
fn by_code(kinds: &[Kind]) -> Vec<Vec<&Kind>> {
    let mut codes: Vec<Vec<&Kind>> = Vec::new();
    for kind in kinds {
        let is_same = |code: &&mut Vec<&Kind>| match (&code[0].means, &kind.means) {
            (None, None) => true,
            (Some(_), Some(_)) => code[0].reason == kind.reason,
            _ => false,
        };
        match codes.iter_mut().find(is_same) {
            Some(code) => code.push(kind),
            None => codes.push(vec![kind]),
        }
    }
    codes.sort_by_key(|code| !stops_a_check(&code[0].reason));
    codes
}

/// How many of so many `kinds` of one code a list has that has at most `most`
/// places of a kind: as many, and one in any case.
fn kinds_shown(kinds: usize, most: usize) -> usize {
    kinds.min(most.max(1))
}

/// How many of the places of `kind` a list has that has at most `most` of
/// them. It has each where that is one line more, as is saying how many there
/// are, but the only one of a list of none that takes no more than such a line.
fn places_shown(kind: &Kind, most: usize) -> usize {
    match &kind.places[..] {
        [only] if most == 0 && only.shown().len() > LINE => 0,
        places if places.len() < most.saturating_add(2) => places.len(),
        _ => most,
    }
}

/// What a list with at most `most` places of a kind leaves out of `kinds`,
/// which are of one code: each kind with those of its places.
fn left_of<'a>(kinds: &[&'a Kind], most: usize) -> Vec<(&'a Kind, &'a [Told])> {
    let shown = kinds_shown(kinds.len(), most);
    let kinds = kinds.iter().enumerate().map(|(index, kind)| {
        let first = if index < shown {
            places_shown(kind, most)
        } else {
            0
        };
        (*kind, &kind.places[first..])
    });
    kinds.filter(|(_, places)| !places.is_empty()).collect()
}

/// The first of `kinds`, which are of one code, each with at most `most` of its
/// places, and with how to fix it, if `fixes`, unless it is `said` before; then
/// how many places the others have, which may say another thing each.
fn first_of(kinds: &[&Kind], most: usize, fixes: bool, said: &[Kind]) -> String {
    let (first, others) = kinds.split_at(kinds_shown(kinds.len(), most));
    let mut texts: Vec<String> = first
        .iter()
        .map(|kind| {
            let is_said = |other: &Kind| other.reason == kind.reason && other.means == kind.means;
            let head = if said.iter().any(is_said) {
                format!("{}, as above:", kind.reason)
            } else {
                kind.said(fixes)
            };
            first_places(kind, most, &head)
        })
        .collect();
    let code = kinds[0].reason.as_str();
    let more: usize = others.iter().map(|kind| kind.places.len()).sum();
    if more > 0 {
        let its_own = "its own meaning and fix";
        texts.push(match (&kinds[0].means, more) {
            (None, more) => format!("and {more} more"),
            (_, 1) => format!("and 1 more {code}, with {its_own}"),
            (_, more) => format!("and {more} more {code}, each with {its_own}"),
        });
    }
    texts.join("\n")
}

/// `kind`, for a reader, below `head`, which says what it is: how many places
/// it has, and the first of them, at most `most`; or each of them.
fn first_places(kind: &Kind, most: usize, head: &str) -> String {
    let shown = places_shown(kind, most);
    let mut out = head.to_owned();
    if shown < kind.places.len() {
        let files: HashSet<&str> = kind.places.iter().map(|told| &*told.place.path).collect();
        let within = match files.iter().next() {
            Some(only) if files.len() == 1 && only.len() <= LINE => (*only).to_owned(),
            _ => count(files.len(), "file", "files"),
        };
        let _ = write!(
            out,
            "\n{} in {within}{}",
            count(kind.places.len(), "place", "places"),
            match shown {
                0 => String::new(),
                1 => "; the first:".to_owned(),
                shown => format!("; the first {shown}:"),
            }
        );
    }
    for told in &kind.places[..shown] {
        let _ = write!(out, "\n  {}", told.shown());
    }
    out
}

/// Each of `kinds`, indented by two spaces, with how to fix it, if `fixes`.
pub(crate) fn by_kind<'a>(kinds: impl IntoIterator<Item = &'a Kind>, fixes: bool) -> String {
    let kinds = kinds.into_iter().map(|kind| kind.listed(fixes));
    indented(&kinds.collect::<Vec<_>>())
}

/// What `place` is ordered by among others: its path, its line, and its
/// column, as [`place_key`] orders one written as a text.
fn order(place: &Place) -> (&str, usize, usize) {
    (&place.path, place.line, place.column)
}

/// The options that name each of `paths`.
fn naming(paths: &[&str]) -> Vec<String> {
    let paths = paths.iter().map(|path| option_words("--path", path));
    paths.flatten().collect()
}

/// The options that name the diagnostics of the file at `path` whose code is
/// `kind`.
fn of_kind(path: &str, kind: &str) -> Vec<String> {
    [option_words("--path", path), option_words("--kind", kind)].concat()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fit::{Lists, FAILED, MOST};
    use crate::reason::FALLBACK_UNUSED;
    use crate::test_support::{blocking, put_off, warning};

    const A: &str = "src/a.ts";
    const B: &str = "src/ui/b.ts";

    /// What a command says of the part `scope` of a project with a
    /// `sink-value-dynamic` and a `text-assembled` in `src/a.ts`, and another of
    /// the first in `src/ui/b.ts`, and with `warned`.
    fn stopped(warned: &[Warning], scope: &Scope) -> Findings {
        let stopping = [
            blocking("sink-value-dynamic", A, 1),
            blocking("text-assembled", A, 2),
            blocking("sink-value-dynamic", B, 3),
        ];
        Findings::new(&stopping, warned, scope)
    }

    /// The first line of what a command says of `warned` in `scope`.
    fn headline(warned: &[Warning], scope: &Scope) -> String {
        let text = Findings::new(&[], warned, scope).warnings_text(Form::WHOLE);
        text.lines().next().unwrap_or_default().to_owned()
    }

    #[test]
    fn a_part_has_the_places_of_its_files_and_the_one_kind_asked_for() {
        let warned = [
            warning("page-text", "index.html", 1),
            warning("text-undecided", A, 1),
            warning("text-undecided", B, 2),
        ];
        for (scope, stopping, warnings) in [
            (WHOLE.clone(), "a:1 b:3 | a:2", "index:1 | a:1 b:2"),
            (Scope::of(&["src/ui"], None), "b:3", "b:2"),
            (Scope::of(&[], Some("text-undecided")), "", "a:1 b:2"),
            (Scope::of(&[A], Some("sink-value-dynamic")), "a:1", ""),
            (Scope::of(&["src/c.ts"], None), "", ""),
        ] {
            let found = stopped(&warned, &scope);
            let places = |kinds: &[Kind]| -> String {
                let kinds = kinds.iter().map(|kind| {
                    let places = kind.places.iter().map(|told| {
                        let file = told.place.path.rsplit('/').next().unwrap();
                        format!("{}:{}", file.split('.').next().unwrap(), told.place.line)
                    });
                    places.collect::<Vec<_>>().join(" ")
                });
                kinds.collect::<Vec<_>>().join(" | ")
            };
            assert_eq!(places(&found.here().stopping), stopping, "{scope:?}");
            assert_eq!(places(&found.here().warned), warnings, "{scope:?}");
            // The project has all of them, whatever the part has.
            assert_eq!(found.totals(), (3, 3));
        }
    }

    #[test]
    fn what_stops_the_command_is_counted_in_the_project_and_in_the_part() {
        for (scope, said) in [
            (WHOLE.clone(), "3 diagnostics stop the command."),
            (
                Scope::of(&[A], None),
                "3 diagnostics stop the command, 2 of them in src/a.ts.",
            ),
            (
                Scope::of(&["src"], None),
                "3 diagnostics stop the command, all of them in src.",
            ),
            (
                Scope::of(&["src/c.ts"], None),
                "3 diagnostics stop the command, none of them in src/c.ts.",
            ),
            (
                Scope::of(&[], Some("sink-value-dynamic")),
                "3 diagnostics stop the command, 2 of them sink-value-dynamic.",
            ),
            (
                Scope::of(&[A], Some("sink-value-dynamic")),
                "3 diagnostics stop the command, 1 of them sink-value-dynamic in src/a.ts.",
            ),
            (
                Scope::of(&[B], Some("text-assembled")),
                "3 diagnostics stop the command, none of them text-assembled in src/ui/b.ts.",
            ),
            // Of a kind that stops nothing, where the others are is said.
            (
                Scope::of(&[A], Some("text-undecided")),
                "3 diagnostics stop the command, 2 of them in src/a.ts.",
            ),
            (
                Scope::of(&[], Some("text-undecided")),
                "3 diagnostics stop the command.",
            ),
        ] {
            assert_eq!(stopped(&[], &scope).stops(), said);
        }
        let one = |scope: &Scope| Findings::new(&[blocking("a", A, 1)], &[], scope).stops();
        assert_eq!(one(&WHOLE), "1 diagnostic stops the command.");
        assert_eq!(
            one(&Scope::of(&[A], None)),
            "1 diagnostic stops the command, and it is in src/a.ts."
        );
        assert_eq!(
            one(&Scope::of(&[B], None)),
            "1 diagnostic stops the command, and it is not in src/ui/b.ts."
        );
    }

    #[test]
    fn a_part_lists_what_stops_the_command_in_its_files_alone() {
        let found = stopped(&[], &Scope::of(&["src/ui"], None));
        assert_eq!(
            found.stopping_text(Form::WHOLE),
            "  sink-value-dynamic: It is sink-value-dynamic.\n  fix: Fix it.\n    src/ui/b.ts:3:1  'a'\n"
        );
    }

    #[test]
    fn warnings_say_how_many_stop_a_production_build_and_show_each_kind() {
        assert_eq!(Findings::default().warnings_text(Form::WHOLE), "");
        let mixed = [
            warning("page-text", A, 1),
            warning(FALLBACK_UNUSED, A, 4),
            warning("page-text", A, 2),
        ];
        assert_eq!(
            Findings::new(&[], &mixed, &WHOLE).warnings_text(Form::WHOLE),
            concat!(
                "Warning: The project has 3 warnings, 2 of which stop a production build\n",
                "  page-text: It is page-text.\n",
                "  fix: Fix it.\n",
                "    src/a.ts:1:1  'a'\n",
                "    src/a.ts:2:1  'a'\n",
                "  fallback_unused: It is fallback_unused.\n",
                "  fix: Fix it.\n",
                "    src/a.ts:4:1  'a'\n",
            )
        );
        let stops = warning("page-text", A, 1);
        let unused = warning(FALLBACK_UNUSED, A, 1);
        for (warned, said) in [
            (vec![&stops], "1 warning that stops a production build"),
            (
                vec![&stops, &stops],
                "2 warnings that stop a production build",
            ),
            (vec![&unused], "1 warning, which stops nothing"),
            (vec![&unused, &unused], "2 warnings, which stop nothing"),
            (
                vec![&unused, &stops],
                "2 warnings, 1 of which stops a production build",
            ),
        ] {
            let warned: Vec<Warning> = warned.into_iter().cloned().collect();
            assert_eq!(
                headline(&warned, &WHOLE),
                format!("Warning: The project has {said}")
            );
        }
    }

    #[test]
    fn the_warnings_of_a_part_are_counted_among_those_of_the_project() {
        let (stops, unused) = ("page-text", FALLBACK_UNUSED);
        let part = Scope::of(&[A], None);
        for (warned, said) in [
            (
                vec![(stops, A), (stops, A), (stops, B)],
                "2 of the project's 3 warnings are in src/a.ts; they stop a production build",
            ),
            (
                vec![(stops, A), (unused, B)],
                "1 of the project's 2 warnings is in src/a.ts; it stops a production build",
            ),
            (
                vec![(stops, A), (unused, A), (unused, A), (stops, B)],
                "3 of the project's 4 warnings are in src/a.ts; 1 of these stops a production build",
            ),
            (
                vec![(stops, A), (stops, A), (unused, A), (stops, B)],
                "3 of the project's 4 warnings are in src/a.ts; 2 of these stop a production build",
            ),
            (
                vec![(unused, A), (stops, B)],
                "1 of the project's 2 warnings is in src/a.ts; it stops nothing",
            ),
            (
                vec![(unused, A), (unused, A)],
                "All of the project's 2 warnings are in src/a.ts; they stop nothing",
            ),
            (
                vec![(stops, A)],
                "The project's one warning is in src/a.ts; it stops a production build",
            ),
        ] {
            let warned: Vec<_> = warned
                .into_iter()
                .map(|(code, path)| warning(code, path, 1))
                .collect();
            assert_eq!(headline(&warned, &part), format!("Warning: {said}"));
        }
        let warned = [
            warning(stops, A, 1),
            warning(unused, A, 1),
            warning(stops, B, 1),
        ];
        assert_eq!(
            headline(&warned, &Scope::of(&[A], Some(stops))),
            "Warning: 1 of the project's 3 warnings is page-text in src/a.ts; it stops a production build"
        );
        // A part without one says nothing of them.
        assert_eq!(headline(&warned, &Scope::of(&["src/c.ts"], None)), "");
    }

    #[test]
    fn a_part_with_nothing_left_says_so_and_that_more_may_follow() {
        let warned = [warning("text-undecided", A, 1)];
        let left = |scope: &Scope| Findings::new(&[], &warned, scope).nothing_left();
        assert_eq!(left(&Scope::of(&[A], None)), None);
        assert_eq!(
            left(&Scope::of(&[B], None)).as_deref(),
            Some("No diagnostic is left in src/ui/b.ts.")
        );
        assert_eq!(
            left(&Scope::of(&[A], Some("page-text"))).as_deref(),
            Some("No page-text is left in src/a.ts.")
        );
        assert_eq!(
            left(&Scope::of(&[], Some("markup-text"))).as_deref(),
            Some("No markup-text is left.")
        );
        // A build finds it in pages that no command knows of.
        assert_eq!(
            left(&Scope::of(&[], Some("page-text"))).as_deref(),
            Some(
                "No page-text is left in index.html. A build reads each other page it serves too."
            )
        );
        // Of all of the project, what is said of its messages is enough.
        assert_eq!(Findings::new(&[], &[], &WHOLE).nothing_left(), None);
        assert_eq!(
            stopped(&[], &Scope::of(&["src/c.ts"], None))
                .nothing_left()
                .as_deref(),
            Some("No diagnostic is left in src/c.ts. Some kinds are found only once nothing stops the command.")
        );
    }

    #[test]
    fn a_part_that_only_stops_the_command_has_something_left() {
        assert_eq!(stopped(&[], &Scope::of(&[A], None)).nothing_left(), None);
    }

    /// What a reader runs after a part of the project that `found` is of, and
    /// what that does.
    fn next(found: &Findings) -> (String, String) {
        let next = found.elsewhere(&["--profile".to_owned(), "web".to_owned()]);
        (next.when.clone(), next.line())
    }

    /// The files that command names.
    fn next_files(found: &Findings) -> Vec<String> {
        let next = found.elsewhere(&[]);
        let named = next.argv.windows(2).filter(|words| words[0] == "--path");
        named.map(|words| words[1].clone()).collect()
    }

    #[test]
    fn after_a_part_come_the_files_with_the_most_left_to_settle() {
        let part = Scope::of(&["src/c.ts"], None);
        // What stops the command comes before any number of warnings, and what
        // stops a build before any number of the others.
        let all = [
            warned("text-undecided", &lines("src/d.ts", 9)),
            warned("page-text", &lines("index.html", 1)),
            warned(FALLBACK_UNUSED, &lines("intlify.config.json", 20)),
        ]
        .concat();
        assert_eq!(
            next(&stopped(&all, &part)),
            (
                "To list what is left in the next 4 files to settle".to_owned(),
                "intlify status --path src/a.ts --path src/ui/b.ts --path src/d.ts --path index.html --profile web".to_owned()
            )
        );
        let found = Findings::new(&[], &all, &part);
        assert_eq!(next_files(&found), ["src/d.ts", "index.html"]);
        // Of those with as many, the first reported.
        let even = [warning("page-text", B, 1), warning("page-text", A, 1)];
        assert_eq!(next_files(&Findings::new(&[], &even, &part)), [B, A]);
        // One is named as one.
        let one = Findings::new(&[], &even[..1], &part);
        assert_eq!(
            next(&one),
            (
                "To list what is left in the next file to settle".to_owned(),
                "intlify status --path src/ui/b.ts --profile web".to_owned()
            )
        );
    }

    #[test]
    fn what_stops_nothing_is_not_left_to_settle() {
        let part = Scope::of(&["src/c.ts"], None);
        let unused = warned(FALLBACK_UNUSED, &lines("intlify.config.json", 2));
        let found = Findings::new(&[], &unused, &part);
        assert_eq!(
            next(&found),
            (
                "To check the whole project".to_owned(),
                "intlify status --check --profile web".to_owned()
            )
        );
        assert!(!found.stops_anywhere() && !found.stops_here());
        let all = warned("text-undecided", &lines("src/d.ts", 9));
        let found = Findings::new(&[], &all, &part);
        assert!(found.stops_anywhere() && !found.stops_here());
        let part = Scope::of(&["src/d.ts"], None);
        assert!(Findings::new(&[], &all, &part).stops_here());
        assert!(stopped(&[], &Scope::of(&[A], None)).stops_here());
    }

    #[test]
    fn a_warning_is_of_a_stop_unless_each_of_the_part_is_a_note() {
        let notes = warned(FALLBACK_UNUSED, &lines("intlify.config.json", 2));
        let both = [notes.clone(), warned("text-undecided", &lines(A, 1))].concat();
        let warns = |all: &[Warning], paths: &[&str]| {
            Findings::new(&[], all, &Scope::of(paths, None)).warns_of_a_stop()
        };
        assert!(!warns(&[], &[]));
        assert!(!warns(&notes, &[]));
        assert!(warns(&both, &[]));
        assert!(warns(&both, &[A]));
        assert!(!warns(&both, &["intlify.config.json"]));
        // What stops the command is no warning.
        assert!(!stopped(&notes, &Scope::default()).warns_of_a_stop());
    }

    #[test]
    fn as_many_of_the_next_files_are_named_as_one_report_lists_whole() {
        let part = Scope::of(&["src/c.ts"], None);
        let of = |files: usize, last: usize| {
            let paths: Vec<String> = (10..10 + files).map(|n| format!("src/{n}.ts")).collect();
            let all = paths
                .iter()
                .map(|path| warned("page-text", &lines(path, last)));
            Findings::new(&[], &all.collect::<Vec<_>>().concat(), &part)
        };
        // However little is in each, there is an end to a command.
        assert_eq!(next_files(&of(30, 1)).len(), TOGETHER);
        let found = of(10, 150);
        let named = next_files(&found);
        assert!(named.len() > 1 && named.len() < 10, "{named:?}");
        assert_eq!(
            next(&found).0,
            format!(
                "To list what is left in the next {} files to settle",
                named.len()
            )
        );
        // Those that the report after that part lists first are the same.
        let whole = Findings::new(&[], &found_warnings(&found), &WHOLE);
        let onward = Onward::from(&whole, &[]);
        assert_eq!(onward.first(), named);
        assert_eq!(next_files(&of(10, 400)).len(), 1);
    }

    /// Each warning of the project that `found` is of.
    fn found_warnings(found: &Findings) -> Vec<Warning> {
        let kinds = found.all.warned.iter();
        let places = kinds.flat_map(|kind| kind.places.iter().map(move |told| (kind, told)));
        places
            .map(|(kind, told)| warning(&kind.reason, &told.place.path, told.place.line))
            .collect()
    }

    #[test]
    fn of_a_next_file_that_no_report_lists_whole_a_kind_is_next() {
        let part = Scope::of(&["src/c.ts"], None);
        let all = [
            warned("message-repeated", &lines(A, 900)),
            warned("text-undecided", &lines(A, 700)),
            warned("page-text", &lines(B, 2)),
        ]
        .concat();
        assert_eq!(
            next(&Findings::new(&[], &all, &part)),
            (
                "To list each text-undecided in the next file to settle".to_owned(),
                "intlify status --path src/a.ts --kind text-undecided --profile web".to_owned()
            )
        );
        // One of a few long places of each kind is named as it is.
        let long = format!("src/{}.ts", "a".repeat(2_000));
        let codes = ["page-text", "text-undecided", "top-level-statement"];
        let all = codes.map(|code| warned(code, &lines(&long, 4))).concat();
        assert_eq!(
            next(&Findings::new(&[], &all, &part)),
            (
                "To list what is left in the next file to settle".to_owned(),
                format!("intlify status --path {long} --profile web")
            )
        );
    }

    #[test]
    fn after_a_part_without_what_was_asked_for_come_its_files_with_another_kind() {
        let all = warned("text-undecided", &lines("src/ui/d.ts", 9));
        let part = Scope::of(&["src/ui"], Some("page-text"));
        let found = stopped(&all, &part);
        assert!(found.nothing_left().is_some());
        assert_eq!(next_files(&found), [B, "src/ui/d.ts"]);
        // Where the part has none, those of the others are next.
        let part = Scope::of(&["src/lib"], Some("page-text"));
        assert_eq!(next_files(&stopped(&all, &part)), [A, B, "src/ui/d.ts"]);
    }

    #[test]
    fn after_a_part_that_does_not_stop_the_command_comes_what_does() {
        let all = [
            warned("text-undecided", &lines("src/ui/d.ts", 9)),
            warned("text-undecided", &lines("src/e.ts", 9)),
        ]
        .concat();
        // Its own warnings are listed, so they are not next.
        let part = Scope::of(&["src/ui/d.ts"], None);
        assert_eq!(next_files(&stopped(&all, &part)), [A, B]);
        // Nor are they where it was asked for a kind that stops no command, and
        // others in its files do.
        let part = Scope::of(&["src/ui"], Some("text-undecided"));
        assert_eq!(next_files(&stopped(&all, &part)), [A, B]);
        // Where nothing stops the command, what stops a build is next.
        let notes = warned("message-repeated", &lines("src/lib/f.ts", 9));
        let part = Scope::of(&["src/lib"], None);
        let found = Findings::new(&[], &[all, notes].concat(), &part);
        assert_eq!(next_files(&found), ["src/ui/d.ts", "src/e.ts"]);
    }

    #[test]
    fn of_a_next_file_that_stops_the_command_the_kind_that_does_is_next() {
        // The report of the whole project names a kind of the first file, the
        // one with the most, and lists the few that stop the command itself.
        let many = warned("text-undecided", &lines(A, 900));
        let kind = Scope::of(&[A], Some("text-undecided"));
        let of_kind = "intlify status --path src/a.ts --kind sink-value-dynamic --profile web";
        for start in [kind.clone(), kind.from("src/a.ts:400:1")] {
            assert_eq!(
                next(&stopped(&many, &start)),
                (
                    "To list each sink-value-dynamic there".to_owned(),
                    of_kind.to_owned()
                )
            );
        }
        // From another part it is in the next file.
        let all = [many, warned("page-text", &lines("index.html", 1))].concat();
        for part in [
            Scope::of(&["index.html"], None),
            Scope::of(&["src/c.ts"], None),
        ] {
            assert_eq!(
                next(&stopped(&all, &part)),
                (
                    "To list each sink-value-dynamic in the next file to settle".to_owned(),
                    of_kind.to_owned()
                )
            );
        }
        // The one there is the most of, where several do.
        let stopping = [
            blocking("sink-value-dynamic", A, 1),
            blocking("text-assembled", A, 2),
            blocking("text-assembled", A, 3),
        ];
        let found = Findings::new(&stopping, &all, &kind);
        assert_eq!(next(&found).0, "To list each text-assembled there");
        // A file that one report lists whole is named as it is.
        let few = warned("text-undecided", &lines(A, 9));
        assert_eq!(
            next(&Findings::new(&stopping, &few, &kind)),
            (
                "To list what is left there".to_owned(),
                "intlify status --path src/a.ts --profile web".to_owned()
            )
        );
    }

    #[test]
    fn a_report_lists_each_warning_or_leaves_some_out() {
        let found = Findings::new(&[], &warned("page-text", &lines(A, 7)), &WHOLE);
        for (lists, each) in [
            (Lists::Whole, true),
            (Lists::Stopping, false),
            (Lists::First(6), true),
            (Lists::First(5), false),
        ] {
            assert_eq!(found.lists_each_warning(form(lists, 0)), each, "{lists:?}");
        }
        // It is of the part of the project the command was asked for.
        let part = Scope::of(&[B], None);
        let found = Findings::new(&[], &warned("page-text", &lines(A, 7)), &part);
        assert!(found.lists_each_warning(form(Lists::First(1), 0)));
    }

    /// `places` of the kind `code`, each in the file and on the line it names.
    fn warned(code: &str, places: &[(&str, usize)]) -> Vec<Warning> {
        let places = places.iter();
        places
            .map(|(path, line)| warning(code, path, *line))
            .collect()
    }

    /// The places from line `1` to line `last` of the file at `path`.
    fn lines(path: &str, last: usize) -> Vec<(&str, usize)> {
        (1..=last).map(|line| (path, line)).collect()
    }

    /// The form that shows `lists`, and `files` files below them.
    fn form(lists: Lists, files: usize) -> Form {
        Form {
            lists,
            files,
            rows: 0,
            ..Form::WHOLE
        }
    }

    /// The form that shows `rows` items of the list the command is run for.
    fn rows(rows: usize) -> Form {
        Form {
            rows,
            ..form(Lists::Whole, 0)
        }
    }

    /// The command and what it is said to do, that lists more of what `found`
    /// leaves out in `form`.
    fn more(found: &Findings, form: Form) -> Option<(String, String)> {
        let options = ["--profile".to_owned(), "web".to_owned()];
        let next = Onward::from(found, &options).more(form);
        next.map(|next| (next.when.clone(), next.line()))
    }

    /// The files to settle first of `found`, below a report in `form`.
    fn files_text(found: &Findings, form: Form) -> String {
        Onward::from(found, &[]).files_text(form)
    }

    #[test]
    fn a_short_report_of_the_project_says_what_tells_how_to_settle_only_a_part() {
        const PART: &str = "Whether to settle only a part of this now is for a person to decide: \"Putting off what is not settled\" in node_modules/intlify/README.md shows how\n";
        let short = form(Lists::First(1), 20);
        let asked = |code: &str| warned(code, &[lines(A, 2), lines(B, 1)].concat());
        let below = |warned: &[Warning], scope: &Scope, form: Form| {
            Onward::from(&Findings::new(&[], warned, scope), &[]).below(form)
        };
        let undecided = asked("text-undecided");
        assert_eq!(
            below(&undecided, &WHOLE, short),
            format!(
                "Files to settle first, by their warnings:\n  {A}  2 warnings\n  {B}  1 warning\n\n{PART}"
            )
        );
        // Of one file, which the report names, that alone.
        assert_eq!(
            below(&warned("text-undecided", &lines(A, 3)), &WHOLE, short),
            PART
        );
        // Not where all is listed, nor of a part, nor of the whole project where
        // each is listed by turns.
        for (scope, form) in [
            (WHOLE.clone(), Form::WHOLE),
            (Scope::of(&["src"], None), short),
            (Scope::of(&[], Some("text-undecided")), short),
            (Scope::files(&[]), short),
        ] {
            let said = below(&undecided, &scope, form);
            assert!(!said.contains("Putting off"), "{scope:?}: {said}");
        }
        // Not where nobody can put it off, where steps follow, or of what is put
        // off.
        assert!(!below(&asked("top-level-statement"), &WHOLE, short).contains(PART));
        let found = Findings::new(&[], &undecided, &WHOLE);
        let before = Onward::from(&found, &[]).before_steps();
        assert_eq!(before.below(short), files_text(&found, short));
        let deferred = Findings::deferred(&put_off(undecided, &[]), &WHOLE);
        assert!(!Onward::from(&deferred, &[]).below(short).contains(PART));
        // A diagnostic that stops the command may be put off as well.
        let stopping = lines(A, 3)
            .into_iter()
            .map(|(path, line)| blocking("markup-text", path, line));
        let found = Findings::new(&stopping.collect::<Vec<_>>(), &[], &WHOLE);
        assert_eq!(Onward::from(&found, &[]).below(short), PART);
    }

    #[test]
    fn a_part_where_all_is_put_off_says_how_much() {
        let of = |scope: &Scope, others: usize| {
            let found = Findings::new(&[], &[], scope).beside_deferred(others);
            found.nothing_left().unwrap()
        };
        let file = Scope::of(&[A], None);
        let kind = Scope::of(&[A], Some("text-undecided"));
        for (scope, others, said) in [
            (&file, 0, "No diagnostic is left in src/a.ts."),
            (
                &file,
                1,
                "No diagnostic is left in src/a.ts, but 1 place is deferred; --deferred lists it.",
            ),
            (
                &file,
                2,
                "No diagnostic is left in src/a.ts, but 2 places are deferred; --deferred lists them.",
            ),
            (
                &kind,
                1,
                "No text-undecided is left in src/a.ts, but 1 is deferred; --deferred lists it.",
            ),
            (
                &kind,
                2,
                "No text-undecided is left in src/a.ts, but 2 are deferred; --deferred lists them.",
            ),
            (
                &Scope::of(&[], Some("page-text")),
                2,
                "No page-text is left in index.html, but 2 are deferred; --deferred lists them. A build reads each other page it serves too.",
            ),
        ] {
            assert_eq!(of(scope, others), said);
        }
    }

    #[test]
    fn a_kind_of_which_places_are_left_out_says_how_many_there_are_and_where() {
        let all = [lines(A, 6), lines(B, 2)].concat();
        let found = Findings::new(&[], &warned("page-text", &all), &WHOLE);
        let counted = "  page-text: It is page-text.\n  fix: Fix it.\n  8 places in 2 files";
        let listed = |most: usize| {
            let text = found.warnings_text(form(Lists::First(most), 0));
            let (_, kinds) = text.split_once('\n').unwrap();
            kinds.strip_prefix(counted).unwrap().to_owned()
        };
        assert_eq!(
            listed(2),
            "; the first 2:\n    src/a.ts:1:1  'a'\n    src/a.ts:2:1  'a'\n"
        );
        assert_eq!(listed(1), "; the first:\n    src/a.ts:1:1  'a'\n");
        assert_eq!(listed(0), "\n");
    }

    #[test]
    fn a_kind_in_one_file_names_it() {
        let found = Findings::new(&[], &warned("page-text", &lines(A, 7)), &WHOLE);
        let text = found.warnings_text(form(Lists::First(1), 0));
        assert!(
            text.contains("  7 places in src/a.ts; the first:\n"),
            "{text}"
        );
    }

    #[test]
    fn a_kind_with_one_place_more_than_the_first_shows_each() {
        // A line that counts them would take the place of that one.
        let found = Findings::new(&[], &warned("page-text", &lines(A, 6)), &WHOLE);
        let whole = found.warnings_text(Form::WHOLE);
        assert_eq!(found.warnings_text(form(Lists::First(5), 0)), whole);
        assert_eq!(found.warnings_text(form(Lists::First(6), 0)), whole);
        assert!(found
            .warnings_text(form(Lists::First(4), 0))
            .contains("the first 4:"));
    }

    #[test]
    fn what_stops_the_command_is_whole_while_the_warnings_are_not() {
        let stopping: Vec<_> = (1..=9)
            .map(|line| blocking("text-assembled", A, line))
            .collect();
        let found = Findings::new(&stopping, &warned("page-text", &lines(B, 9)), &WHOLE);
        let short = form(Lists::Stopping, 0);
        assert_eq!(found.stopping_text(short), found.stopping_text(Form::WHOLE));
        assert!(found
            .warnings_text(short)
            .contains("9 places in src/ui/b.ts; the first 5:"));
        let shorter = form(Lists::First(3), 0);
        assert!(found
            .stopping_text(shorter)
            .contains("9 places in src/a.ts; the first 3:"));
    }

    #[test]
    fn what_stops_a_build_comes_first_in_a_short_list_alone() {
        let found = Findings::new(
            &[],
            &[
                warned(FALLBACK_UNUSED, &lines(A, 2)),
                warned("page-text", &lines(A, 7)),
            ]
            .concat(),
            &WHOLE,
        );
        let kinds = |form: Form| {
            let text = found.warnings_text(form);
            let kinds = text.lines().filter_map(|line| line.split_once(": It is "));
            kinds
                .map(|(kind, _)| kind.trim().to_owned())
                .collect::<Vec<_>>()
        };
        assert_eq!(kinds(Form::WHOLE), [FALLBACK_UNUSED, "page-text"]);
        assert_eq!(
            kinds(form(Lists::Stopping, 0)),
            ["page-text", FALLBACK_UNUSED]
        );
    }

    /// `warning` of `code` at the line `line` of `src/a.ts`, whose meaning is
    /// about the locale `about`.
    fn of_locale(code: &str, line: usize, about: &str) -> Warning {
        let mut warning = warning(code, A, line);
        let explained = warning.explained.as_mut().unwrap();
        explained.meaning = format!("It is of {about}.");
        warning
    }

    #[test]
    fn the_kinds_of_one_code_are_listed_as_one() {
        let all = [
            of_locale(FALLBACK_UNUSED, 1, "ja"),
            of_locale(FALLBACK_UNUSED, 2, "fr"),
            of_locale(FALLBACK_UNUSED, 3, "de"),
            of_locale(FALLBACK_UNUSED, 4, "de"),
        ];
        let listed = |warned: &[Warning], most: usize| {
            let found = Findings::new(&[], warned, &WHOLE);
            let text = found.warnings_text(form(Lists::First(most), 0));
            text.split_once('\n').unwrap().1.to_owned()
        };
        let kind = |about: &str, line: usize| {
            format!(
                "  fallback_unused: It is of {about}.\n  fix: Fix it.\n    src/a.ts:{line}:1  'a'\n"
            )
        };
        let others = |others: &str| format!("  and {others} its own meaning and fix\n");
        assert_eq!(
            listed(&all, 1),
            kind("ja", 1) + &others("3 more fallback_unused, each with")
        );
        // One is said to mean something whatever room there is.
        assert_eq!(listed(&all, 0), listed(&all, 1));
        assert_eq!(
            listed(&all[..3], 2),
            kind("ja", 1) + &kind("fr", 2) + &others("1 more fallback_unused, with")
        );
        // Each is there where there is room for so many.
        assert_eq!(
            listed(&all[..3], 3),
            kind("ja", 1) + &kind("fr", 2) + &kind("de", 3)
        );
    }

    #[test]
    fn diagnostics_without_a_code_are_listed_as_one_kind() {
        let sentence = |line: usize| Warning {
            explained: None,
            ..warning(&format!("the {line} translation"), A, line)
        };
        let all: Vec<Warning> = (1..=4).map(sentence).collect();
        let found = Findings::new(&[], &all, &WHOLE);
        assert!(found
            .warnings_text(form(Lists::First(2), 0))
            .ends_with(concat!(
                "  the 1 translation\n    src/a.ts:1:1  'a'\n",
                "  the 2 translation\n    src/a.ts:2:1  'a'\n",
                "  and 2 more\n",
            )));
    }

    #[test]
    fn a_kind_that_has_a_code_is_counted_apart_from_those_without() {
        let sentences = (1..=3).map(|line| Warning {
            explained: None,
            ..warning(&format!("the {line} translation"), A, line)
        });
        let mut all: Vec<Warning> = sentences.collect();
        all.extend(warned("page-text", &lines(A, 4)));
        let found = Findings::new(&[], &all, &WHOLE);
        assert!(found
            .warnings_text(form(Lists::First(1), 0))
            .ends_with(concat!(
                "  the 1 translation\n    src/a.ts:1:1  'a'\n  and 2 more\n",
                "  page-text: It is page-text.\n  fix: Fix it.\n",
                "  4 places in src/a.ts; the first:\n    src/a.ts:1:1  'a'\n",
            )));
    }

    #[test]
    fn a_report_without_room_for_the_fixes_names_what_says_them() {
        let bare = |lists| Form {
            fixes: false,
            ..form(lists, 20)
        };
        // Each place is listed, and no kind says how to fix it.
        let found = stopped(&warned("page-text", &lines(B, 2)), &WHOLE);
        for lists in [Lists::Whole, Lists::Stopping, Lists::First(5)] {
            let form = bare(lists);
            let text = found.stopping_text(form) + &found.warned_text(form);
            assert_eq!(text.matches("  fix: ").count(), 0, "{text}");
            assert_eq!(text.matches("\n    src/").count(), 5, "{text}");
            assert!(files_text(&found, form).starts_with("Files to settle first, by "));
            assert_eq!(
                more(&found, form).unwrap().1,
                "intlify status --path src/a.ts --path src/ui/b.ts --profile web"
            );
        }
        // Of one file, it is the first kind that stops, or that is warned of.
        let one = Scope::of(&[A], None);
        for (found, kind) in [
            (stopped(&[], &one), "sink-value-dynamic"),
            (
                Findings::new(&[], &warned("page-text", &lines(A, 1)), &one),
                "page-text",
            ),
        ] {
            assert_eq!(
                more(&found, bare(Lists::Whole)).unwrap(),
                (
                    format!("To list each {kind} there, with how to fix it"),
                    format!("intlify status --path src/a.ts --kind {kind} --profile web")
                )
            );
        }
        // Nothing is left out where there is nothing.
        assert_eq!(more(&Findings::default(), bare(Lists::Whole)), None);
    }

    #[test]
    fn a_report_without_room_for_the_fixes_says_that_the_next_one_has_them() {
        let whole = &WHOLE;
        let one = &Scope::of(&["src"], None);
        let of = |path: &str, last: usize| warned("page-text", &lines(path, last));
        // Of a file with so many, no report lists each.
        let most = 1_000;
        for (scope, all, what) in [
            (
                whole,
                [of(A, 9), of(B, 9)],
                "To list what is left in the first 2 files to settle, with how to fix each",
            ),
            (
                whole,
                [of(A, 300), of(B, 299)],
                "To list what is left in the first file to settle, with how to fix each",
            ),
            (
                whole,
                [of(A, most), of(B, 9)],
                "To list each page-text in the first file to settle, with how to fix it",
            ),
            (
                one,
                [of(A, 9), Vec::new()],
                "To list what is left there, with how to fix each",
            ),
            (
                one,
                [of(A, most), Vec::new()],
                "To list each page-text there, with how to fix it",
            ),
        ] {
            let found = Findings::new(&[], &all.concat(), scope);
            let mut form = form(Lists::First(1), 0);
            let (said, _) = what.rsplit_once(", with ").unwrap();
            assert_eq!(more(&found, form).unwrap().0, said);
            form.fixes = false;
            assert_eq!(more(&found, form).unwrap().0, what);
        }
        // No report may have room for those of a file of a few long places.
        let long = format!("src/{}.ts", "a".repeat(2_000));
        let codes = ["page-text", "text-undecided", "top-level-statement"];
        let all = codes.map(|code| warned(code, &lines(&long, 4)));
        let found = Findings::new(&[], &[all.concat(), of(A, 1)].concat(), whole);
        let bare = Form {
            fixes: false,
            ..form(Lists::First(1), 0)
        };
        assert_eq!(
            more(&found, bare).unwrap().0,
            "To list what is left in the first file to settle"
        );
    }

    #[test]
    fn files_with_fewer_warnings_first_are_said_to_be_so_for_what_stops_a_build() {
        let notes = |path: &str, last: usize| warned("message-repeated", &lines(path, last));
        let texts = |path: &str, last: usize| warned("page-text", &lines(path, last));
        let first = |stopping: &[Blocking], all: &[Warning], files: usize| {
            let found = Findings::new(stopping, all, &WHOLE);
            let text = files_text(&found, form(Lists::First(1), files));
            text.lines().next().unwrap_or_default().to_owned()
        };
        let plain = "Files to settle first, by their warnings:";
        let that = "Files to settle first, by their warnings that stop a production build, then the others:";
        // A reader sees 3 warnings above 9.
        let all = [notes(B, 9), texts(A, 3)].concat();
        assert_eq!(first(&[], &all, 2), that);
        // The other one is not named.
        assert_eq!(first(&[], &all, 1), plain);
        // The counts are in the order that they are in without a word on it.
        let all = [notes(B, 9), texts(A, 9)].concat();
        assert_eq!(first(&[], &all, 2), plain);
        // Of files that stop the command, those are counted before.
        let stopping = [A, A, B].map(|path| blocking("text-assembled", path, 1));
        let all = [notes(B, 9), texts(A, 3)].concat();
        let by_diagnostics = "Files to settle first, by their diagnostics, then their warnings";
        assert_eq!(first(&stopping, &all, 2), format!("{by_diagnostics}:"));
        assert_eq!(
            first(&stopping[1..], &all, 2),
            format!("{by_diagnostics} that stop a production build, then the others:")
        );
    }

    #[test]
    fn the_files_are_named_in_the_order_to_settle_them() {
        let stopping = [
            blocking("text-assembled", "src/c.ts", 1),
            blocking("text-assembled", B, 1),
            blocking("text-assembled", B, 2),
        ];
        let all = [
            lines(A, 9),
            lines(B, 1),
            lines("src/d.ts", 2),
            lines("src/e.ts", 2),
        ]
        .concat();
        let found = Findings::new(&stopping, &warned("page-text", &all), &WHOLE);
        let named = |files: usize| files_text(&found, form(Lists::First(1), files));
        let first = concat!(
            "Files to settle first, by their diagnostics, then their warnings:\n",
            "  src/ui/b.ts  2 diagnostics, 1 warning\n",
            "  src/c.ts  1 diagnostic\n",
            "  src/a.ts  9 warnings\n",
        );
        assert_eq!(named(3), format!("{first}  and 2 more files: 4 warnings\n"));
        assert_eq!(
            named(4),
            format!("{first}  src/d.ts  2 warnings\n  and 1 more file: 2 warnings\n")
        );
        assert_eq!(
            named(20),
            format!("{first}  src/d.ts  2 warnings\n  src/e.ts  2 warnings\n")
        );
        assert_eq!(named(0), "");
        // Without one that stops the command, it is by the warnings alone.
        let found_less = Findings::new(&[], &warned("page-text", &all), &WHOLE);
        let first = "  src/a.ts  9 warnings\n";
        let short = form(Lists::First(1), 1);
        assert!(files_text(&found_less, short).starts_with(&format!(
            "Files to settle first, by their warnings:\n{first}"
        )));
        // To a reader who was told of others, these are not all of a file's.
        let again = Onward::from(&found_less, &[]).again(true);
        assert!(again.files_text(short).starts_with(&format!(
            "Files to settle first, by these warnings:\n{first}"
        )));
        // A report that has each place in it needs no such list.
        assert_eq!(files_text(&found, form(Lists::Whole, 20)), "");
        assert_eq!(files_text(&found, form(Lists::First(14), 20)), "");
    }

    #[test]
    fn a_file_is_named_with_all_that_is_left_in_it() {
        let stopping = [(A, 9), (B, 2), ("src/c.ts", 1)].map(|(path, last)| {
            let lines = (1..=last).map(move |line| blocking("text-assembled", path, line));
            lines.collect::<Vec<_>>()
        });
        let all = [
            warned("page-text", &[lines(B, 3), lines("src/c.ts", 2)].concat()),
            warned(
                "message-repeated",
                &[lines(B, 4), lines("src/c.ts", 1)].concat(),
            ),
        ];
        let found = Findings::new(&stopping.concat(), &all.concat(), &WHOLE);
        let named = |files: usize| files_text(&found, form(Lists::First(1), files));
        let first = concat!(
            "Files to settle first, by their diagnostics, then their warnings:\n",
            "  src/a.ts  9 diagnostics\n",
        );
        assert_eq!(
            named(2),
            format!("{first}  src/ui/b.ts  2 diagnostics, 7 warnings\n  and 1 more file: 1 diagnostic, 3 warnings\n")
        );
        // Of several others, each thing is added up.
        assert_eq!(
            named(1),
            format!("{first}  and 2 more files: 3 diagnostics, 10 warnings\n")
        );
    }

    #[test]
    fn files_with_as_much_left_are_in_the_order_they_are_reported_in() {
        // What stops the command is reported before what it warns of.
        let stopping = [B, A].map(|path| blocking("text-assembled", path, 1));
        let warned = [A, B].map(|path| warning("page-text", path, 2));
        let found = Findings::new(&stopping, &warned, &WHOLE);
        assert_eq!(
            files_text(&found, form(Lists::First(0), 20)),
            "Files to settle first, by their diagnostics, then their warnings:\n  src/ui/b.ts  1 diagnostic, 1 warning\n  src/a.ts  1 diagnostic, 1 warning\n"
        );
    }

    #[test]
    fn one_file_is_not_named_again() {
        let found = Findings::new(&[], &warned("page-text", &lines(A, 9)), &WHOLE);
        assert_eq!(files_text(&found, form(Lists::First(1), 20)), "");
    }

    #[test]
    fn nothing_more_is_to_be_listed_after_all_of_it() {
        let found = stopped(&warned("page-text", &lines(A, 9)), &WHOLE);
        assert_eq!(more(&found, Form::WHOLE), None);
        assert_eq!(more(&found, form(Lists::First(9), 0)), None);
        assert_eq!(more(&Findings::default(), form(Lists::First(0), 0)), None);
    }

    #[test]
    fn the_files_that_have_the_most_are_listed_next_as_many_as_fit() {
        // Each place takes 23 bytes and the line of its own 5 more.
        let files: Vec<String> = (0..30).map(|n| format!("src/{n:02}.ts")).collect();
        let listed = |places: usize, count: usize| {
            let all = files[..count].iter().map(|file| lines(file, places));
            let all = warned("page-text", &all.collect::<Vec<_>>().concat());
            let found = Findings::new(&[], &all, &WHOLE);
            let next = Onward::from(&found, &[]).more(form(Lists::First(1), 0));
            let next = next.unwrap();
            let named = next.argv.iter().filter(|word| *word == "--path").count();
            (named, next.when, found, next.argv)
        };
        let (named, when, ..) = listed(10, 30);
        assert_eq!(named, TOGETHER);
        assert_eq!(when, "To list what is left in the first 10 files to settle");
        assert_eq!(listed(10, 3).0, 3);
        let (named, when, found, argv) = listed(150, 30);
        assert_eq!(
            when,
            format!("To list what is left in the first {named} files to settle")
        );
        // They do fit together, and one more would not.
        let size = |files: &[String]| {
            let paths: Vec<&str> = files.iter().map(String::as_str).collect();
            let part = found.here.within(&Scope::files(&paths));
            by_kind(&part.warned, true).len()
        };
        assert!(named > 1 && named < TOGETHER, "{argv:?}");
        assert!(size(&files[..named]) + BESIDE < MOST);
        assert!(size(&files[..=named]) + BESIDE + argv.concat().len() > MOST);
        // The first is listed by itself where even two are too many.
        let (named, when, _, argv) = listed(400, 30);
        assert_eq!(named, 1);
        assert_eq!(when, "To list what is left in the first file to settle");
        assert_eq!(argv.last().unwrap(), "src/00.ts");
    }

    #[test]
    fn a_kind_of_the_first_file_is_next_where_no_report_lists_all_of_that_file() {
        let of = |code: &str, path: &str, last: usize| warned(code, &lines(path, last));
        let stopping = |last: usize| -> Vec<Blocking> {
            let lines = (1..=last).map(|line| blocking("text-assembled", A, line));
            lines.collect()
        };
        let next = |stopping: &[Blocking], warned: &[Warning]| {
            let others = of("message-repeated", B, 1);
            let found = Findings::new(stopping, &[warned, &others].concat(), &WHOLE);
            more(&found, form(Lists::First(1), 0)).unwrap()
        };
        let named = |kind: &str| {
            (
                format!("To list each {kind} in the first file to settle"),
                format!("intlify status --path src/a.ts --kind {kind} --profile web"),
            )
        };
        // What stops the command comes first, and then what stops a build,
        // though there is more of the others.
        let notes = of("message-repeated", A, 900);
        let undecided = of("text-undecided", A, 700);
        let all = [&notes[..], &undecided].concat();
        assert_eq!(next(&stopping(500), &all), named("text-assembled"));
        assert_eq!(next(&[], &all), named("text-undecided"));
        assert_eq!(next(&[], &notes), named("message-repeated"));
        // One that a list of the first few has each place of is not next.
        assert_eq!(next(&stopping(SHOWN + 1), &all), named("text-undecided"));
        assert_eq!(next(&stopping(SHOWN + 2), &all), named("text-assembled"));
        // Nor is one that the report itself has.
        let all = [&all[..], &of("message-repeated", B, 1)].concat();
        let found = Findings::new(&stopping(500), &all, &WHOLE);
        assert_eq!(
            more(&found, form(Lists::Stopping, 0)).unwrap(),
            named("text-undecided")
        );
    }

    #[test]
    fn of_one_file_a_kind_that_stops_nothing_is_next_after_the_others() {
        let notes = warned("message-repeated", &lines(A, 20));
        let undecided = warned("text-undecided", &lines(A, 9));
        let one = Scope::of(&[A], None);
        let next = |all: &[Warning]| {
            let found = Findings::new(&[], all, &one);
            more(&found, form(Lists::First(5), 0)).unwrap().0
        };
        assert_eq!(
            next(&[&notes[..], &undecided].concat()),
            "To list each text-undecided there"
        );
        // Where each of the other is listed, there is only more of this one.
        assert_eq!(
            next(&[&notes[..], &undecided[..6]].concat()),
            "To list each message-repeated there"
        );
    }

    /// Two strings to decide about and many notes that stop nothing, all of
    /// them in `src/a.ts`.
    fn few_beside_many_notes() -> Vec<Warning> {
        let notes = warned("message-repeated", &lines(A, 900));
        [notes, warned("text-undecided", &lines(A, 2))].concat()
    }

    #[test]
    fn the_only_file_is_next_by_what_is_to_be_settled_in_it_and_not_by_its_notes() {
        // The report has both of the strings. Those who go on from it settle
        // what the command that it names lists, which is nothing of the notes.
        let first = form(Lists::First(SHOWN), 0);
        let next = |warned: &[Warning], scope: &Scope| {
            more(&Findings::new(&[], warned, scope), first).unwrap()
        };
        let named = |kind: &str| {
            (
                format!("To list each {kind} there"),
                format!("intlify status --path src/a.ts --kind {kind} --profile web"),
            )
        };
        let all = few_beside_many_notes();
        assert_eq!(next(&all, &WHOLE), named("text-undecided"));
        // Without them, the notes are all there is.
        assert_eq!(next(&all[..900], &WHOLE), named("message-repeated"));
        // After a part, what is settled of it is brought in at once.
        let part = Scope::of(&["src"], None);
        assert_eq!(next(&all, &part), named("message-repeated"));
    }

    #[test]
    fn the_first_file_is_next_by_what_is_to_be_settled_in_it_and_not_by_its_notes() {
        let others = warned("text-undecided", &lines(B, 1));
        let all = [few_beside_many_notes(), others].concat();
        for scope in [WHOLE.clone(), Scope::of(&["src"], None)] {
            assert_eq!(
                more(&Findings::new(&[], &all, &scope), form(Lists::First(1), 0)).unwrap(),
                (
                    "To list each text-undecided in the first file to settle".to_owned(),
                    "intlify status --path src/a.ts --kind text-undecided --profile web".to_owned()
                )
            );
        }
    }

    #[test]
    fn a_next_file_is_named_by_what_is_to_be_settled_in_it_and_not_by_its_notes() {
        let part = Scope::of(&["src/c.ts"], None);
        assert_eq!(
            next(&Findings::new(&[], &few_beside_many_notes(), &part)),
            (
                "To list each text-undecided in the next file to settle".to_owned(),
                "intlify status --path src/a.ts --kind text-undecided --profile web".to_owned()
            )
        );
    }

    #[test]
    fn what_stops_the_command_is_next_though_the_report_leaves_out_nothing_but_notes() {
        let found = Findings::new(
            &[blocking("text-assembled", A, 1)],
            &few_beside_many_notes(),
            &WHOLE,
        );
        assert_eq!(
            more(&found, form(Lists::Stopping, 0)).unwrap().0,
            "To list each text-assembled there"
        );
    }

    #[test]
    fn how_to_fix_what_is_to_be_settled_is_next_before_how_to_fix_a_note() {
        let all = [
            warned("message-repeated", &lines(A, 1)),
            warned("text-undecided", &lines(A, 2)),
        ]
        .concat();
        let bare = Form {
            fixes: false,
            ..form(Lists::Whole, 0)
        };
        assert_eq!(
            more(&Findings::new(&[], &all, &Scope::of(&[A], None)), bare)
                .unwrap()
                .0,
            "To list each text-undecided there, with how to fix it"
        );
    }

    #[test]
    fn a_file_of_a_few_long_places_of_each_kind_is_next_by_its_name() {
        // Of none of the kinds would a list of the first few leave out some.
        let codes = ["page-text", "text-undecided", "top-level-statement"];
        let long = format!("src/{}.ts", "a".repeat(2_000));
        let all = codes.map(|code| warned(code, &lines(&long, 4)));
        let all = [all.concat(), warned("page-text", &lines(A, 1))].concat();
        let found = Findings::new(&[], &all, &WHOLE);
        assert_eq!(
            more(&found, form(Lists::First(1), 0)).unwrap(),
            (
                "To list what is left in the first file to settle".to_owned(),
                format!("intlify status --path {long} --profile web")
            )
        );
    }

    #[test]
    fn files_are_listed_together_up_to_the_last_byte_there_is_for_them() {
        let warned = warned("page-text", &[lines(A, 120), lines(B, 120)].concat());
        // While something stops it, the command that lists them fails.
        for (stopping, room) in [
            (vec![blocking("text-assembled", A, 1)], FAILED),
            (Vec::new(), MOST),
        ] {
            let found = Findings::new(&stopping, &warned, &WHOLE);
            let listed = [&found.here.stopping, &found.here.warned];
            let listed: usize = listed.map(|kinds| by_kind(kinds, true).len()).iter().sum();
            let named = NAMING * Scope::files(&[A, B]).within().len();
            // The command takes a byte more for each letter of its option.
            let next = |letters: usize| {
                let options = ["x".repeat(letters)];
                let onward = Onward::from(&found, &options);
                onward.more(form(Lists::First(1), 0)).unwrap()
            };
            let letters = room - BESIDE - named - listed - (next(1).line().len() - 1);
            let files = |next: Next| next.argv.iter().filter(|word| *word == "--path").count();
            assert_eq!(files(next(letters)), 2, "{room}");
            assert_eq!(files(next(letters + 1)), 1, "{room}");
        }
    }

    #[test]
    fn the_files_of_a_part_alone_are_named_and_listed_next() {
        let all = [
            lines(B, 9),
            lines("src/menu/c.ts", 5),
            lines("src/menu/d.ts", 4),
        ]
        .concat();
        let part = Scope::of(&["src/menu"], None);
        let found = Findings::new(&[], &warned("page-text", &all), &part);
        let short = form(Lists::First(1), 20);
        assert_eq!(
            files_text(&found, short),
            "Files to settle first, by their warnings:\n  src/menu/c.ts  5 warnings\n  src/menu/d.ts  4 warnings\n"
        );
        assert_eq!(
            more(&found, short).unwrap().1,
            "intlify status --path src/menu/c.ts --path src/menu/d.ts --profile web"
        );
    }

    #[test]
    fn of_one_file_a_kind_that_is_listed_whole_is_not_next() {
        // There are more of what stops the command, and each is listed.
        let stopping: Vec<_> = (1..=12)
            .map(|line| blocking("text-assembled", A, line))
            .collect();
        let one = Scope::of(&[A], None);
        let found = Findings::new(&stopping, &warned("page-text", &lines(A, 9)), &one);
        assert_eq!(
            more(&found, form(Lists::Stopping, 0)).unwrap().1,
            "intlify status --path src/a.ts --kind page-text --profile web"
        );
    }

    #[test]
    fn a_kind_is_next_for_one_place_that_means_something_else() {
        let all = [
            of_locale(FALLBACK_UNUSED, 1, "ja"),
            of_locale(FALLBACK_UNUSED, 2, "fr"),
        ];
        let found = Findings::new(&[], &all, &Scope::of(&[A], None));
        assert_eq!(
            more(&found, form(Lists::First(1), 0)).unwrap().1,
            "intlify status --path src/a.ts --kind fallback_unused --profile web"
        );
    }

    #[test]
    fn the_kind_with_the_most_places_is_next_though_more_of_another_is_left_out() {
        // Two of its eight places are left out, as the first meanings are listed
        // whole, and five of the seven of the other.
        let about = ["ja", "ja", "ja", "fr", "fr", "fr", "de", "de"];
        let places = about.iter().zip(1..);
        let mut all: Vec<_> = places
            .map(|(about, line)| of_locale("text-undecided", line, about))
            .collect();
        all.extend(warned("page-text", &lines(A, 7)));
        let found = Findings::new(&[], &all, &Scope::of(&[A], None));
        assert_eq!(
            more(&found, form(Lists::First(2), 0)).unwrap().1,
            "intlify status --path src/a.ts --kind text-undecided --profile web"
        );
    }

    #[test]
    fn the_only_file_with_some_left_is_listed_whole_where_a_report_can() {
        let whole = |found: &Findings| more(found, form(Lists::First(1), 0)).unwrap();
        let there = (
            "To list what is left there".to_owned(),
            "intlify status --path src/a.ts --profile web".to_owned(),
        );
        let of_kind = (
            "To list each page-text there".to_owned(),
            "intlify status --path src/a.ts --kind page-text --profile web".to_owned(),
        );
        let some = warned("page-text", &lines(A, 300));
        for scope in [WHOLE.clone(), Scope::of(&["src"], None)] {
            assert_eq!(whole(&Findings::new(&[], &some, &scope)), there);
        }
        // It is what the reader asked for.
        let asked = Scope::of(&[A], None);
        assert_eq!(whole(&Findings::new(&[], &some, &asked)), of_kind);
        // No report has room for so much.
        let much = warned("page-text", &lines(A, 900));
        assert_eq!(whole(&Findings::new(&[], &much, &WHOLE)), of_kind);
    }

    #[test]
    fn a_report_is_not_followed_by_one_of_the_same_files() {
        // It had no room for all that is left in them.
        let all = warned("page-text", &[lines(A, 9), lines(B, 8)].concat());
        let next = |paths: &[&str]| {
            let found = Findings::new(&[], &all, &Scope::of(paths, None));
            more(&found, form(Lists::First(1), 0)).unwrap()
        };
        let first = (
            "To list what is left in the first file to settle".to_owned(),
            "intlify status --path src/a.ts --profile web".to_owned(),
        );
        assert_eq!(next(&[A, B]), first);
        assert_eq!(next(&[B, A]), first);
        // One of those alone is of less than that of another file as well, or
        // of their directory.
        let both = (
            "To list what is left in the first 2 files to settle".to_owned(),
            "intlify status --path src/a.ts --path src/ui/b.ts --profile web".to_owned(),
        );
        assert_eq!(next(&[A, B, "src/c.ts"]), both);
        assert_eq!(next(&["src"]), both);
    }

    #[test]
    fn the_sentences_that_name_the_files_are_counted_in_the_report_of_them() {
        // Each of the first two takes some 7,000 bytes for its places.
        let files = ["a", "b", "c"].map(|name| format!("src/{}/{name}.ts", "d".repeat(170)));
        let all = files.iter().map(|file| lines(file, 36));
        let all = warned("page-text", &all.collect::<Vec<_>>().concat());
        let found = Findings::new(&[], &all, &WHOLE);
        let (when, _) = more(&found, form(Lists::First(1), 0)).unwrap();
        assert_eq!(when, "To list what is left in the first file to settle");
    }

    #[test]
    fn a_command_that_runs_only_later_says_after_what() {
        let options = [];
        let all = warned("page-text", &[lines(A, 9), lines(B, 4)].concat());
        let found = Findings::new(&[], &all, &WHOLE);
        let onward = Onward::from(&found, &options).once("it is settled");
        let next = onward.more(form(Lists::First(1), 0)).unwrap();
        assert_eq!(
            next.when,
            "Once it is settled, to list what is left in the first 2 files to settle"
        );
        assert_eq!(
            next.line(),
            "intlify status --path src/a.ts --path src/ui/b.ts"
        );
    }

    #[test]
    fn the_command_that_lists_more_is_given_the_options_of_the_run() {
        let all = [lines(A, 9), lines(B, 4)].concat();
        let found = Findings::new(&[], &warned("page-text", &all), &WHOLE);
        assert_eq!(
            more(&found, form(Lists::First(1), 0)).unwrap().1,
            "intlify status --path src/a.ts --path src/ui/b.ts --profile web"
        );
    }

    #[test]
    fn of_one_file_the_kind_with_the_most_left_out_is_listed_next() {
        let stopping: Vec<_> = (1..=3)
            .map(|line| blocking("text-assembled", A, line))
            .collect();
        let all = [
            warned("page-text", &lines(A, 4)),
            warned("text-undecided", &lines(A, 9)),
            warned("top-level-statement", &lines(A, 9)),
        ]
        .concat();
        let found = Findings::new(&stopping, &all, &Scope::of(&[A], None));
        let next = |lists: Lists| more(&found, form(lists, 0)).unwrap();
        let line = |code: &str| {
            (
                format!("To list each {code} there"),
                format!("intlify status --path src/a.ts --kind {code} --profile web"),
            )
        };
        // What stops the command is first, while some of it is left out.
        assert_eq!(next(Lists::First(1)), line("text-assembled"));
        assert_eq!(next(Lists::First(2)), line("text-undecided"));
        assert_eq!(next(Lists::Stopping), line("text-undecided"));
    }

    #[test]
    fn a_list_of_one_kind_goes_on_from_the_first_place_it_leaves_out() {
        let of_kind = Scope::of(&["src"], Some("page-text"));
        let all = warned("page-text", &[lines(A, 12), lines(B, 3)].concat());
        let page = |scope: &Scope, most: usize| {
            let found = Findings::new(&[], &all, scope);
            let text = found.warnings_text(rows(most));
            let places: Vec<String> = text
                .lines()
                .filter_map(|line| Some(line.strip_prefix("    ")?.split_once("  ")?.0.to_owned()))
                .collect();
            let others = text.lines().find(|line| line.starts_with("  and "));
            let others = others.map(|line| line.trim_start().to_owned());
            (places, others, more(&found, rows(most)))
        };
        let on = |from: &str| {
            Some((
                "To go on from there".to_owned(),
                format!("intlify status --path src --kind page-text --next {from} --profile web"),
            ))
        };
        let (places, others, next) = page(&of_kind, 10);
        assert_eq!((places.len(), places[9].as_str()), (10, "src/a.ts:10:1"));
        assert_eq!(others.unwrap(), "and 5 more from src/a.ts:11:1 on");
        assert_eq!(next, on("src/a.ts:11:1"));
        // The lines are in their order as numbers, not as texts.
        let (places, others, next) = page(&of_kind.from("src/a.ts:11:1"), 3);
        assert_eq!(
            places,
            ["src/a.ts:11:1", "src/a.ts:12:1", "src/ui/b.ts:1:1"]
        );
        assert_eq!(
            others.unwrap(),
            "and 10 before src/a.ts:11:1, and 2 more from src/ui/b.ts:2:1 on"
        );
        assert_eq!(next, on("src/ui/b.ts:2:1"));
        let (places, others, next) = page(&of_kind.from("src/ui/b.ts:2:1"), 3);
        assert_eq!(places, ["src/ui/b.ts:2:1", "src/ui/b.ts:3:1"]);
        assert_eq!(others.unwrap(), "and 13 before src/ui/b.ts:2:1");
        assert_eq!(next, None);
        // All of it says nothing of others.
        let (places, others, next) = page(&of_kind, usize::MAX);
        assert_eq!((places.len(), others, next), (15, None, None));
    }

    #[test]
    fn a_list_of_a_kind_that_stops_the_command_goes_on_too() {
        let stopping: Vec<_> = (1..=4)
            .map(|line| blocking("text-assembled", A, line))
            .collect();
        let of_kind = Scope::of(&[], Some("text-assembled"));
        let found = Findings::new(&stopping, &[], &of_kind);
        assert!(found
            .stopping_text(rows(3))
            .ends_with("    src/a.ts:3:1  'a'\n  and 1 more from src/a.ts:4:1 on\n"));
        assert_eq!(
            more(&found, rows(3)).unwrap().1,
            "intlify status --kind text-assembled --next src/a.ts:4:1 --profile web"
        );
    }

    #[test]
    fn a_list_goes_on_from_the_first_place_it_leaves_out_of_what_stops_or_warns() {
        let of_kind = Scope::of(&[], Some("text-assembled"));
        let places = |path: &'static str| (1..=4).map(move |line| (path, line));
        let stopping =
            |path| places(path).map(|(path, line)| blocking("text-assembled", path, line));
        let warns = |path| places(path).map(|(path, line)| warning("text-assembled", path, line));
        for (stops_in, warns_in) in [(A, B), (B, A)] {
            let (stopping, warns): (Vec<_>, Vec<_>) =
                (stopping(stops_in).collect(), warns(warns_in).collect());
            let found = Findings::new(&stopping, &warns, &of_kind);
            assert_eq!(
                more(&found, rows(2)).unwrap().1,
                "intlify status --kind text-assembled --next src/a.ts:3:1 --profile web"
            );
        }
    }

    #[test]
    fn a_list_from_its_first_place_says_nothing_of_others_before_it() {
        let from_first = Scope::of(&[], Some("page-text")).from("src/a.ts:1:1");
        let found = Findings::new(&[], &warned("page-text", &lines(A, 3)), &from_first);
        assert!(found
            .warnings_text(rows(2))
            .ends_with("    src/a.ts:2:1  'a'\n  and 1 more from src/a.ts:3:1 on\n"));
        assert!(found
            .warnings_text(Form::WHOLE)
            .ends_with("    src/a.ts:3:1  'a'\n"));
    }

    #[test]
    fn what_is_reported_at_one_place_is_on_one_page_of_a_list() {
        // So many at each of the lines from 1 on.
        let list = |counts: &[usize], scope: &Scope, most: usize| {
            let lines = counts.iter().zip(1..);
            let places = lines.flat_map(|(count, line)| vec![(A, line); *count]);
            let all = warned("page-text", &places.collect::<Vec<_>>());
            let found = Findings::new(&[], &all, scope);
            let text = found.warnings_text(rows(most));
            let shown = text.matches("\n    src/a.ts:").count();
            let others = text.lines().find(|line| line.starts_with("  and "));
            let others = others.map(|line| line.trim_start().to_owned());
            (shown, others.unwrap_or_default(), more(&found, rows(most)))
        };
        let of_kind = Scope::of(&[], Some("page-text"));
        let on = |from: &str| {
            Some((
                "To go on from there".to_owned(),
                format!("intlify status --kind page-text --next {from} --profile web"),
            ))
        };
        // The next page starts at line 2, so this one ends before it.
        for most in [2, 3, 4] {
            let (shown, others, next) = list(&[2, 3, 1], &of_kind, most);
            assert_eq!(shown, 2);
            assert_eq!(others, "and 4 more from src/a.ts:2:1 on");
            assert_eq!(next, on("src/a.ts:2:1"));
        }
        let (shown, others, next) = list(&[2, 3, 1], &of_kind.from("src/a.ts:2:1"), 3);
        assert_eq!(shown, 3);
        assert_eq!(
            others,
            "and 2 before src/a.ts:2:1, and 1 more from src/a.ts:3:1 on"
        );
        assert_eq!(next, on("src/a.ts:3:1"));
        // Where a page has no room for all of them, it goes on after them.
        let (shown, others, next) = list(&[9, 1], &of_kind, 5);
        assert_eq!(shown, 5);
        assert_eq!(
            others,
            "and 4 more at src/a.ts:1:1, which --json lists, and 1 more from src/a.ts:2:1 on"
        );
        assert_eq!(next, on("src/a.ts:2:1"));
        let (shown, others, next) = list(&[9], &of_kind, 5);
        assert_eq!(shown, 5);
        assert_eq!(others, "and 4 more at src/a.ts:1:1, which --json lists");
        assert_eq!(next, None);
    }

    #[test]
    fn a_list_of_the_first_and_what_it_leaves_out_have_each_place_once() {
        let all = [
            of_locale(FALLBACK_UNUSED, 11, "ja"),
            of_locale(FALLBACK_UNUSED, 12, "fr"),
            of_locale(FALLBACK_UNUSED, 13, "de"),
        ];
        let all = [
            warned("page-text", &lines(A, 9)),
            warned("page-text", &lines(B, 1)),
            warned("module-unread", &lines("src/c.ts", 4)),
            all.to_vec(),
        ]
        .concat();
        let all = kinds(&all);
        for most in 0..12 {
            let first = first_of_each(&all, most, true, &[]);
            let shown = first.matches("\n    src/").count();
            let left = others_of_each(&all, most);
            assert_eq!(shown + places_of(&left), places_of(&all), "{most}");
            assert_eq!(leaves_out(&all, most), !left.is_empty(), "{most}");
            for kind in &left {
                assert!(!kind.places.is_empty());
                for told in &kind.places {
                    let line = format!("\n    {}\n", told.shown());
                    assert!(!first.contains(&line), "{most} {line}");
                }
            }
        }
    }

    #[test]
    fn the_only_place_of_a_kind_is_counted_where_that_is_far_shorter() {
        let at = |bytes: usize| {
            let end = "/a.ts:1:1  'a'";
            let path = format!("src/{}/a.ts", "d".repeat(bytes - "src/".len() - end.len()));
            kinds(&warned("page-text", &lines(&path, 1)))
        };
        let shown = |kinds: &[Kind], most: usize| {
            let text = first_of_each(kinds, most, false, &[]);
            let line = text.lines().nth(1).unwrap().to_owned();
            assert_eq!(
                leaves_out(kinds, most),
                line.starts_with("  1 place"),
                "{line}"
            );
            assert_eq!(
                places_of(&others_of_each(kinds, most)),
                usize::from(leaves_out(kinds, most))
            );
            line
        };
        let place = |kinds: &[Kind]| kinds[0].places[0].shown();
        let line = at(LINE);
        assert_eq!(place(&line).len(), LINE);
        assert_eq!(shown(&line, 0), format!("    {}", place(&line)));
        // Its file is still short enough to name.
        let more = at(LINE + 1);
        let file = &more[0].places[0].place.path;
        assert_eq!(shown(&more, 0), format!("  1 place in {file}"));
        // It is there in a list that has some, however long it is.
        assert_eq!(shown(&more, 1), format!("    {}", place(&more)));
        let file = |bytes: usize| at(bytes + ":1:1  'a'".len());
        assert_eq!(file(LINE)[0].places[0].place.path.len(), LINE);
        assert!(shown(&file(LINE), 0).starts_with("  1 place in src/"));
        assert_eq!(shown(&file(LINE + 1), 0), "  1 place in 1 file");
    }

    #[test]
    fn the_places_of_one_file_are_said_to_be_in_it_unless_its_name_is_long() {
        let counted = |letters: usize| {
            let path = format!("src/{}.ts", "d".repeat(letters));
            let kinds = kinds(&warned("page-text", &lines(&path, 9)));
            let text = first_of_each(&kinds, 0, false, &[]);
            text.lines().nth(1).unwrap().to_owned()
        };
        let named = LINE - "src/.ts".len();
        assert_eq!(
            counted(named),
            format!("  9 places in src/{}.ts", "d".repeat(named))
        );
        assert_eq!(counted(named + 1), "  9 places in 1 file");
    }

    #[test]
    fn a_kind_that_was_said_is_not_said_again() {
        let all = kinds(&warned("page-text", &lines(A, 9)));
        let other = kinds(&warned("module-unread", &lines(B, 1)));
        assert_eq!(
            first_of_each(&all, 1, true, &all),
            "  page-text, as above:\n  9 places in src/a.ts; the first:\n    src/a.ts:1:1  'a'\n"
        );
        assert_eq!(
            first_of_each(&other, 1, true, &all),
            first_of_each(&other, 1, true, &[])
        );
    }

    #[test]
    fn a_list_asked_for_from_after_its_end_starts_over() {
        let scope = Scope::of(&[], Some("page-text")).from("src/z.ts:1:1");
        let found = Findings::new(&[], &warned("page-text", &lines(A, 2)), &scope);
        assert_eq!(
            found.warnings_text(Form::WHOLE),
            "Warning: All of the project's 2 warnings are page-text; they stop a production build\n  and 2 before src/z.ts:1:1\n"
        );
        assert_eq!(
            more(&found, Form::WHOLE).unwrap(),
            (
                "To list each from the first".to_owned(),
                "intlify status --kind page-text --profile web".to_owned()
            )
        );
        // Where none is left, there is nothing to list from the first.
        let none = Findings::new(&[], &[], &scope);
        assert_eq!(more(&none, Form::WHOLE), None);
    }

    #[test]
    fn a_list_of_one_code_has_each_of_its_meanings_from_where_it_starts() {
        let all = [
            of_locale(FALLBACK_UNUSED, 5, "ja"),
            of_locale(FALLBACK_UNUSED, 1, "fr"),
            of_locale(FALLBACK_UNUSED, 3, "ja"),
        ];
        let scope = Scope::of(&[], Some(FALLBACK_UNUSED));
        let text = |scope: &Scope, most: usize| {
            let text = Findings::new(&[], &all, scope).warnings_text(rows(most));
            text.split_once('\n').unwrap().1.to_owned()
        };
        assert_eq!(
            text(&scope, 2),
            concat!(
                "  fallback_unused: It is of fr.\n  fix: Fix it.\n    src/a.ts:1:1  'a'\n",
                "  fallback_unused: It is of ja.\n  fix: Fix it.\n    src/a.ts:3:1  'a'\n",
                "  and 1 more from src/a.ts:5:1 on\n",
            )
        );
        assert_eq!(
            text(&scope.from("src/a.ts:2:1"), 2),
            concat!(
                "  fallback_unused: It is of ja.\n  fix: Fix it.\n",
                "    src/a.ts:3:1  'a'\n    src/a.ts:5:1  'a'\n",
                "  and 1 before src/a.ts:2:1\n",
            )
        );
    }

    #[test]
    fn the_places_of_the_one_kind_are_counted_from_where_its_list_starts() {
        let found = |scope: &Scope| stopped(&warned("page-text", &lines(A, 4)), scope).places_on();
        assert_eq!(found(&WHOLE), 0);
        assert_eq!(found(&Scope::of(&[A], None).from("src/a.ts:2:1")), 0);
        let of_kind = Scope::of(&[], Some("page-text"));
        assert_eq!(found(&of_kind), 4);
        assert_eq!(found(&of_kind.from("src/a.ts:2:1")), 3);
        assert_eq!(found(&Scope::of(&[], Some("sink-value-dynamic"))), 2);
    }
}
