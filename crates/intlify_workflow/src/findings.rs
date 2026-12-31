// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! What a command tells a reader of the diagnostics it found: those of the
//! part of the project it was asked for, how many there are in all, and where
//! to go on from there.

use std::cmp::Reverse;
use std::collections::HashMap;

use crate::identity::{option_words, stops_a_check, Blocking, Warning};
use crate::kinds::{kinds, Kind};
use crate::report::Next;
use crate::scope::Scope;
use crate::text::{count, indented};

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

    /// Each file with what is left to settle in it, from the one with the
    /// most; those with the same are in the order they are reported in.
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
}

/// How many places `kinds` are reported at.
fn places_of(kinds: &[Kind]) -> usize {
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
        }
    }

    /// Those of the part of the project the command was asked for.
    pub(crate) fn here(&self) -> &Found {
        &self.here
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

    /// Each kind that stops the command, for a reader.
    pub(crate) fn stopping_text(&self) -> String {
        by_kind(&self.here.stopping)
    }

    /// The warnings of the sources, the configuration, and the page, for a
    /// reader: how many there are and how many of them stop a production
    /// build, then each kind of them, with every place. Empty without one.
    pub(crate) fn warnings_text(&self) -> String {
        if self.here.warned.is_empty() {
            return String::new();
        }
        format!(
            "Warning: {}\n{}",
            self.warnings_headline(),
            by_kind(&self.here.warned)
        )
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
        let which = match places_of(&self.all.warned) {
            1 => "The project's one warning is".to_owned(),
            all if all == here => format!("All of the project's {all} warnings are"),
            all if here == 1 => format!("1 of the project's {all} warnings is"),
            all => format!("{here} of the project's {all} warnings are"),
        };
        let kind = self.scope.kind();
        format!(
            "{which}{}{}; {consequence}",
            kind.map_or_else(String::new, |code| format!(" {code}")),
            self.scope.within()
        )
    }

    /// That nothing is left to settle in the part of the project the command
    /// was asked for, as a sentence; `None` where something is, or where it was
    /// asked for all of it.
    pub(crate) fn nothing_left(&self) -> Option<String> {
        if self.scope.is_whole() || !self.here.is_empty() {
            return None;
        }
        let what = self.scope.kind().unwrap_or("diagnostic");
        let nothing = format!("No {what} is left{}.", self.scope.within());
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

    /// Whether something in the project stops the command, or a production
    /// build, until it is settled.
    pub(crate) fn stops_anywhere(&self) -> bool {
        self.all.by_file().iter().any(|(_, left)| left.stops())
    }

    /// What a reader runs next when nothing is left to settle in the part of
    /// the project the command was asked for: the command that lists what is
    /// left in the file that has the most, first in that part, when there is
    /// some of another kind; or else the check that says whether a build would
    /// stop. Each is given `options`.
    pub(crate) fn elsewhere(&self, options: &[String]) -> Next {
        let mut files = self.all.by_file();
        files.retain(|(_, left)| left.stops());
        let here = files.iter().find(|(path, _)| self.scope.holds(path));
        let Some((path, _)) = here.or_else(|| files.first()) else {
            return Next::of(
                "status",
                &[&["--check".to_owned()], options].concat(),
                "To see whether anything else would stop a build",
            );
        };
        Next::of(
            "status",
            &[&option_words("--path", path), options].concat(),
            "To list what is left in the file that has the most",
        )
    }
}

/// Each of `kinds`, indented by two spaces.
fn by_kind(kinds: &[Kind]) -> String {
    indented(&kinds.iter().map(ToString::to_string).collect::<Vec<_>>())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::reason::FALLBACK_UNUSED;
    use crate::scope::WHOLE;
    use crate::test_support::{blocking, warning};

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
        let text = Findings::new(&[], warned, scope).warnings_text();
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
    fn warnings_say_how_many_stop_a_production_build_and_show_each_kind() {
        assert_eq!(Findings::default().warnings_text(), "");
        let mixed = [
            warning("page-text", A, 1),
            warning(FALLBACK_UNUSED, A, 4),
            warning("page-text", A, 2),
        ];
        assert_eq!(
            Findings::new(&[], &mixed, &WHOLE).warnings_text(),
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
            left(&Scope::of(&[], Some("page-text"))).as_deref(),
            Some("No page-text is left.")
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
    fn after_a_part_comes_the_file_with_the_most_left_to_settle() {
        let options = ["--profile".to_owned(), "web".to_owned()];
        let next = |found: &Findings| found.elsewhere(&options).line();
        let part = Scope::of(&["src/c.ts"], None);
        // What stops the command comes before any number of warnings, and what
        // stops a build before any number of the others.
        let many = |code: &str, path: &str, count: usize| -> Vec<Warning> {
            (1..=count).map(|line| warning(code, path, line)).collect()
        };
        let warned = [
            many("text-undecided", "src/d.ts", 9),
            many(FALLBACK_UNUSED, "intlify.config.json", 20),
        ]
        .concat();
        assert_eq!(
            next(&stopped(&warned, &part)),
            "intlify status --path src/a.ts --profile web"
        );
        assert_eq!(
            next(&Findings::new(&[], &warned, &part)),
            "intlify status --path src/d.ts --profile web"
        );
        // Of those with as many, the first reported.
        let even = [warning("page-text", B, 1), warning("page-text", A, 1)];
        assert_eq!(
            next(&Findings::new(&[], &even, &part)),
            "intlify status --path src/ui/b.ts --profile web"
        );
        // Where another kind is left in the part asked for, that is next.
        assert_eq!(
            next(&stopped(&[], &Scope::of(&["src/ui"], Some("page-text")))),
            "intlify status --path src/ui/b.ts --profile web"
        );
        // What stops nothing is not left to settle.
        let unused = many(FALLBACK_UNUSED, "intlify.config.json", 2);
        let found = Findings::new(&[], &unused, &part);
        assert_eq!(next(&found), "intlify status --check --profile web");
        assert!(!found.stops_anywhere() && !found.stops_here());
        let found = Findings::new(&[], &warned, &part);
        assert!(found.stops_anywhere() && !found.stops_here());
        let part = Scope::of(&["src/d.ts"], None);
        assert!(Findings::new(&[], &warned, &part).stops_here());
        assert!(stopped(&[], &Scope::of(&[A], None)).stops_here());
    }
}
