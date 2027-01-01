// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! What a build and a dev server tell their reader of a project: the
//! diagnostics that stop them, the warnings, and what they show in another
//! locale than the one requested.
//!
//! Each is one report, so it says as much as one has room for: all there is,
//! as `path:line:column` and the text there below what the kind means and how
//! to fix it, or the first of each list, how much is left in which files, and
//! the `intlify status` that lists it. What only the build tool finds, such as
//! a module that no analysis reads, no command lists, so a report has as much
//! of that as there is room for.

use crate::build::{Build, Mode};
use crate::deferral;
use crate::deferred::Deferral;
use crate::findings::{
    by_kind, first_of_each, leaves_out, others_of_each, places_of, Findings, Found, Onward,
};
use crate::fit::{fitted_in, share_of, Form, ASIDE, STOPPED};
use crate::identity::{intlify_line, Blocking, Warning};
use crate::kinds::{kinds, merged, Kind};
use crate::place::Place;
use crate::scope::WHOLE;
use crate::text::{self, below, SHOWN};
use crate::translations::first_fallbacks;

/// That the sources have diagnostics that stop their analysis, `items`, for
/// the reader of a build of `mode`, with the `warnings` of the project, and what
/// its author put off, as `deferral` has it. A dev server logs those by
/// themselves, and would give them again for each module it is asked for. The
/// command that lists the rest is given `options`.
pub(crate) fn blocked(
    mode: Mode,
    items: &[Blocking],
    warnings: &[Warning],
    deferral: &Deferral,
    options: &[String],
) -> String {
    let found = Findings::new(items, warnings, &WHOLE);
    let onward = Onward::from(&found, options);
    let headline = format!("the sources have {} blocking diagnostic(s):", items.len());
    fitted_in(mode.room(), 0, 0, |form| {
        let mut out = below(&headline, &found.stopping_text(form));
        if mode == Mode::Production {
            out.push_str(&also_warned(&found, form));
            let besides = deferral::besides(items.len(), deferral, options);
            if !besides.is_empty() {
                out.push_str("\n\n");
                out.push_str(besides.trim_end());
            }
        }
        out + &rest(&onward, form)
    })
}

/// That the module to build holds what no build can make at its top level, at
/// each of `refused`, for the reader of a build of `mode`. It is one of so many
/// `modules` of the project. The command that lists the rest is given `options`.
pub(crate) fn refused(
    mode: Mode,
    refused: &[Warning],
    modules: usize,
    options: &[String],
) -> String {
    let found = Findings::of_a_build(kinds(refused), Vec::new());
    let onward = Onward::from(&found, options).beside_others();
    let room = mode.room().min(share_of(modules));
    fitted_in(room, 0, 0, |form| {
        let stopping = found.stopping_text(form);
        below("a module cannot be built:", &stopping) + &rest(&onward, form)
    })
}

/// Why a build cannot begin, as `stopped` says it in a form, with the
/// `warnings` of the project. The command that lists the rest is given
/// `options`; where what stops the build `stops_commands` too, it runs only
/// once that is settled.
pub(crate) fn stopped(
    stopped: impl Fn(Form) -> String,
    stops_commands: bool,
    warnings: &[Warning],
    options: &[String],
) -> String {
    let found = Findings::new(&[], warnings, &WHOLE);
    let mut onward = Onward::from(&found, options);
    if stops_commands {
        onward = onward.once(UNSTUCK);
    }
    fitted_in(STOPPED, 0, 0, |form| {
        stopped(form) + &also_warned(&found, form) + &rest(&onward, form)
    })
}

/// The warnings of `found`, besides what stops a build, in `form`, on lines
/// after that; empty without one.
fn also_warned(found: &Findings, form: Form) -> String {
    let (_, warned) = found.totals();
    if warned == 0 {
        return String::new();
    }
    let headline = format!("\nwarning: the project also has {warned} warning(s):");
    below(&headline, &found.warned_text(form))
}

/// Where a reader goes on from a report in `form`, as `onward` says it: the
/// files to settle first, and the command that lists what is left in them, on
/// lines after it; empty where it leaves out nothing.
fn rest(onward: &Onward<'_>, form: Form) -> String {
    let mut out = String::new();
    let files = onward.files_text(form);
    if !files.is_empty() {
        out.push('\n');
        out.push_str(files.trim_end());
    }
    if let Some(more) = onward.more(form) {
        out.push_str("\n\n");
        out.push_str(text::steps(&[more], 1, form).trim_end());
    }
    out
}

/// What has to be before a command runs that stops where a build does.
const UNSTUCK: &str = "what stops the build is settled";

/// Some warnings of a project, to tell the reader of a build of.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Telling {
    /// The project's own, of which `intlify status` lists each that has a code.
    pub listed: Vec<Kind>,
    /// Those that only the build tool finds.
    pub outside: Vec<Kind>,
    /// All the project has in the files of those `listed`, or none where they
    /// are all.
    pub beside: Vec<Kind>,
    /// Whether a production build stops at them, or they stop nothing.
    pub stops: bool,
    /// At how many of their places the reader was not told of them before, or
    /// none where they were told of no warning.
    pub news: Option<usize>,
    /// Whether a command stops too at what keeps the project from being built.
    pub stops_commands: bool,
}

/// What a report says of the warnings of a build.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Worded {
    /// It, for one log entry, or for the error of a build that stops at them.
    pub text: String,
    /// Those it leaves out that no command lists: each kind with those of its
    /// places. The next report is to say them.
    pub unsaid: Vec<Kind>,
}

/// Say what the warnings of `telling` are: how many there are, then each kind,
/// with what it means, how to fix it, and each place it is at, every line
/// indented under the first. Each command is given `options`.
#[must_use]
pub fn warnings(telling: Telling, options: &[String]) -> Worded {
    let all = merged(&[&telling.listed, &telling.outside]);
    let count = places_of(&all);
    let headline = match telling.news {
        _ if telling.stops => {
            format!("{count} warning(s) stop a production build: fix each where it is")
        }
        None => format!("{count} warning(s):"),
        Some(news) if news < count => format!("{count} warning(s), {news} of them new:"),
        Some(_) => format!("{count} more warning(s):"),
    };
    let room = if telling.stops { STOPPED } else { ASIDE };
    let has_code = |kind: &Kind| kind.means.is_some();
    let (listed, sentences): (Vec<Kind>, Vec<Kind>) =
        telling.listed.into_iter().partition(has_code);
    let mut apart = by_place(sentences);
    apart.extend(telling.outside);
    let found = Findings::of_a_build(Vec::new(), listed);
    let beside = Found {
        warned: telling.beside.into_iter().filter(has_code).collect(),
        ..Found::default()
    };
    let mut onward = Onward::from(&found, options).again(telling.news.is_some());
    if !beside.warned.is_empty() {
        onward = onward.beside(&beside);
    }
    if telling.stops_commands {
        onward = onward.once(UNSTUCK);
    }
    let (text, form) = fitted_in(room, places_of(&apart), SHOWN, |form| {
        if form.is_whole() {
            return (below(&headline, &by_kind(&all, true)), form);
        }
        let said = &found.here().warned;
        let mut kinds = found.warned_text(form);
        kinds.push_str(&first_of_each(&apart, form.rows, form.fixes, said));
        if leaves_out(&apart, form.rows) {
            kinds.push_str("  No command lists the others: once these are settled, the next report goes on with them.\n");
        }
        (below(&headline, &kinds) + &rest(&onward, form), form)
    });
    let unsaid = if form.is_whole() {
        Vec::new()
    } else {
        others_of_each(&apart, form.rows)
    };
    Worded { text, unsaid }
}

/// `kinds`, each with its places in their order, in the order of the first of
/// those.
fn by_place(mut kinds: Vec<Kind>) -> Vec<Kind> {
    let order = |place: &Place| (place.path.clone(), place.line, place.column);
    for kind in &mut kinds {
        kind.places.sort_by_cached_key(|told| order(&told.place));
    }
    kinds.sort_by_cached_key(|kind| kind.places.first().map(|told| order(&told.place)));
    kinds
}

/// Say which messages `build` shows as source text, as no translation of them
/// can be used, by the place and the text of each; empty where there is none.
/// The command that writes them for translation is given `options`.
#[must_use]
pub fn untranslated(build: &Build, options: &[String]) -> String {
    let mut messages: Vec<_> = build
        .untranslated()
        .iter()
        .map(|requirement| {
            let place = build.place_of(&requirement.intent_id);
            let line = match place {
                Some(place) => format!("{place}  in {}", requirement.locale),
                None => format!("{} in {}", requirement.intent_id, requirement.locale),
            };
            (place, line)
        })
        .collect();
    if messages.is_empty() {
        return String::new();
    }
    let headline = format!(
        "{} message(s) show their source text until translated (run `{}`):",
        messages.len(),
        intlify_line("sync", options)
    );
    let lines = |messages: &[(_, String)]| -> Vec<String> {
        messages.iter().map(|(_, line)| line.clone()).collect()
    };
    let by_id = lines(&messages);
    // Those of one file are together where only the first are listed.
    messages.sort_by_key(|(place, _)| {
        let at = place.map(|at| (&at.path, at.line, at.column));
        (at.is_none(), at)
    });
    let by_place = lines(&messages);
    fitted_in(ASIDE, 0, 0, |form| {
        let lines = if form.is_whole() { &by_id } else { &by_place };
        below(&headline, &text::listed(lines, form))
    })
}

/// How much of a project its author put off, as a build of `mode` says it, and
/// how much of that is gone from the sources; empty where there is neither. The
/// commands it names are given `options`.
#[must_use]
pub fn deferred(deferral: &Deferral, mode: Mode, options: &[String]) -> String {
    deferral::in_a_build(deferral, mode, options)
}

/// What `build` shows in another locale than the one requested, as the
/// configuration allows, for one log entry: a line for each requested locale
/// that shows any, or for the first of them with how many more there are, and
/// the command that shows each message, given `options`. Empty where nothing
/// falls back.
#[must_use]
pub fn fallbacks(build: &Build, options: &[String]) -> String {
    let lines = build.fallbacks();
    if lines.is_empty() {
        return String::new();
    }
    let status = intlify_line("status --path .", options);
    fitted_in(ASIDE, 0, 0, |form| {
        let lines = if form.is_whole() {
            lines.to_vec()
        } else {
            first_fallbacks(lines, form.items)
        };
        format!("{}\n  `{status}` shows each", lines.join("\n  "))
    })
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;
    use crate::build::{prepare_for, BuildFailure, Unbegun, Uncovered};
    use crate::config::read_config;
    use crate::identity::{init, update, IdentityFailure};
    use crate::sources::CaptureFailure;
    use crate::test_support::{blocking, put_off, warning, CONFIG};

    /// That the registry holds none of `count` declarations of `src/a.ts`.
    fn not_covered(count: usize) -> BuildFailure {
        let item = |line| Uncovered {
            place: warning("", "src/a.ts", line).place,
            reason: "the registry holds no identity for it yet".to_owned(),
        };
        BuildFailure::Unresolved((1..=count).map(item).collect())
    }

    /// That `src/a.ts`, one of so many `modules`, holds what no build can make
    /// at `count` places.
    fn refused_at(count: usize, modules: usize) -> BuildFailure {
        BuildFailure::TopLevel {
            places: warned("top-level-use", &["src/a.ts"], count),
            modules,
        }
    }

    /// The options a build gives each command.
    fn options() -> Vec<String> {
        ["--config", "web.json"].map(str::to_owned).to_vec()
    }

    /// `count` warnings of `code` in each of the files at `paths`.
    fn warned(code: &str, paths: &[&str], count: usize) -> Vec<Warning> {
        let lines = |path: &&str| -> Vec<Warning> {
            (1..=count).map(|line| warning(code, path, line)).collect()
        };
        paths.iter().flat_map(lines).collect()
    }

    /// A warning that only a build reports, as a sentence, at `line`.
    fn sentence(line: usize) -> Warning {
        Warning {
            reason: format!("the ja translation formats $n{} apart", line % 2),
            explained: None,
            ..warning("", "src/a.ts", line)
        }
    }

    /// What a build says of the warnings `listed` and `outside`.
    fn worded(listed: &[Warning], outside: &[Warning], stops: bool) -> Worded {
        let telling = Telling {
            listed: kinds(listed),
            outside: kinds(outside),
            stops,
            ..Telling::default()
        };
        warnings(telling, &options())
    }

    /// The same, as a reader sees it.
    fn said(listed: &[Warning], outside: &[Warning], stops: bool) -> String {
        worded(listed, outside, stops).text
    }

    /// The last line of a list of what no command lists, some of which it
    /// leaves out.
    const ON: &str = "\n  No command lists the others: once these are settled, the next report goes on with them.";

    /// The commands `text` names, each on a line of its own.
    fn commands(text: &str) -> Vec<&str> {
        let lines = text.lines().map(str::trim);
        lines.filter(|line| line.starts_with("intlify ")).collect()
    }

    #[test]
    fn warnings_that_fit_are_said_whole_each_kind_once() {
        let listed = [
            warning("page-text", "index.html", 1),
            warning("text-undecided", "src/a.ts", 3),
        ];
        let outside = [
            warning("module-unread", "lib/a.ts", 1),
            warning("page-text", "about.html", 4),
        ];
        let kinds = concat!(
            "\n  page-text: It is page-text.\n  fix: Fix it.\n",
            "    index.html:1:1  'a'\n    about.html:4:1  'a'\n",
            "  text-undecided: It is text-undecided.\n  fix: Fix it.\n",
            "    src/a.ts:3:1  'a'\n",
            "  module-unread: It is module-unread.\n  fix: Fix it.\n",
            "    lib/a.ts:1:1  'a'",
        );
        assert_eq!(
            said(&listed, &outside, false),
            format!("4 warning(s):{kinds}")
        );
        assert_eq!(
            said(&listed, &outside, true),
            format!("4 warning(s) stop a production build: fix each where it is{kinds}")
        );
    }

    #[test]
    fn what_stops_nothing_is_said_in_less_room() {
        // Each place takes 22 bytes or so.
        let some = warned("text-undecided", &["src/a.ts"], 250);
        let stops = said(&some, &[], true);
        assert!(stops.len() > ASIDE, "{}", stops.len());
        assert_eq!(stops.matches("\n    src/a.ts:").count(), 250);
        assert!(commands(&stops).is_empty(), "{stops}");
        let goes_on = said(&some, &[], false);
        assert_eq!(
            goes_on,
            concat!(
                "250 warning(s):\n",
                "  text-undecided: It is text-undecided.\n  fix: Fix it.\n",
                "  250 places in src/a.ts; the first 5:\n",
                "    src/a.ts:1:1  'a'\n    src/a.ts:2:1  'a'\n    src/a.ts:3:1  'a'\n",
                "    src/a.ts:4:1  'a'\n    src/a.ts:5:1  'a'\n",
                "\n",
                "To list what is left there, run:\n",
                "    intlify status --path src/a.ts --config web.json",
            )
        );
        // More of them than a build that stops has room for are said alike,
        // but no command has room for each at once.
        let many = warned("text-undecided", &["src/a.ts"], 3_000);
        let stops = said(&many, &[], true);
        let headline = "3000 warning(s) stop a production build: fix each where it is\n";
        assert!(stops.starts_with(headline), "{stops}");
        let (listed, next) = goes_on
            .split_once('\n')
            .unwrap()
            .1
            .split_once("\n\n")
            .unwrap();
        assert_eq!(
            stops.split_once('\n').unwrap().1,
            format!(
                "{}\n\n{}",
                listed.replace("250", "3000"),
                next.replace("what is left", "each text-undecided")
                    .replace("src/a.ts", "src/a.ts --kind text-undecided")
            )
        );
    }

    #[test]
    fn a_reader_who_was_told_of_others_is_told_that_these_are_more() {
        let more = |listed: &[Warning], news: usize| {
            let telling = Telling {
                listed: kinds(listed),
                news: Some(news),
                ..Telling::default()
            };
            warnings(telling, &options()).text
        };
        let one = [warning("text-undecided", "src/a.ts", 3)];
        assert_eq!(
            more(&one, 1),
            "1 more warning(s):\n  text-undecided: It is text-undecided.\n  fix: Fix it.\n    src/a.ts:3:1  'a'"
        );
        // The same text is there at two places, and either may be the new one.
        let two = warned("text-undecided", &["src/a.ts"], 2);
        assert_eq!(
            more(&two, 1),
            "2 warning(s), 1 of them new:\n  text-undecided: It is text-undecided.\n  fix: Fix it.\n    src/a.ts:1:1  'a'\n    src/a.ts:2:1  'a'"
        );
        // How many a file has of them is not how many there are in it.
        let many = more(
            &warned("text-undecided", &["src/a.ts", "src/b.ts"], 200),
            400,
        );
        assert!(many.starts_with("400 more warning(s):\n"), "{many}");
        assert!(
            many.contains(
                "\nFiles to settle first, by these warnings:\n  src/a.ts  200 warnings\n"
            ),
            "{many}"
        );
    }

    #[test]
    fn a_command_is_named_that_lists_the_others_whatever_else_its_files_hold() {
        let (a, b) = ("src/a.ts", "src/b.ts");
        let undecided = |path: &str, count: usize| warned("text-undecided", &[path], count);
        let named = |listed: &[Warning], beside: &[Warning]| {
            let telling = Telling {
                listed: kinds(listed),
                beside: kinds(beside),
                news: Some(listed.len()),
                ..Telling::default()
            };
            let text = warnings(telling, &options()).text;
            let [command] = commands(&text)[..] else {
                panic!("one command: {text}");
            };
            command
                .trim_start_matches("intlify status ")
                .trim_end_matches(" --config web.json")
                .to_owned()
        };
        let new = undecided(a, 200);
        assert_eq!(named(&new, &[]), "--path src/a.ts");
        assert_eq!(named(&new, &undecided(a, 250)), "--path src/a.ts");
        // A report on the file has no room for each.
        let of_a = "--path src/a.ts --kind text-undecided";
        assert_eq!(named(&new, &undecided(a, 900)), of_a);
        let more_of_another = [new.clone(), warned("page-text", &[a], 900)].concat();
        assert_eq!(named(&new, &more_of_another), of_a);
        // Nor on both files.
        let both = [new, undecided(b, 200)].concat();
        assert_eq!(named(&both, &both), "--path src/a.ts --path src/b.ts");
        let many_in_b = [undecided(a, 200), undecided(b, 900)].concat();
        assert_eq!(named(&both, &many_in_b), "--path src/a.ts");
        let many_in_a = [undecided(a, 900), undecided(b, 200)].concat();
        assert_eq!(named(&both, &many_in_a), of_a);
        // The report has each of the new ones in the first file.
        let few_in_a = [
            warned("page-text", &[a], 5),
            warned("text-kept-elsewhere", &[b], 200),
        ]
        .concat();
        let all = [few_in_a.clone(), undecided(a, 900)].concat();
        assert_eq!(named(&few_in_a, &all), of_a);
        // A sentence is in no list of a command.
        let sentences: Vec<Warning> = (1..=900).map(sentence).collect();
        let beside = [undecided(a, 200), sentences].concat();
        assert_eq!(named(&undecided(a, 200), &beside), "--path src/a.ts");
    }

    #[test]
    fn a_command_that_stops_where_the_build_does_is_said_to_run_after_that() {
        let telling = |count: usize| Telling {
            listed: kinds(&warned("text-undecided", &["src/a.ts"], count)),
            stops_commands: true,
            ..Telling::default()
        };
        let said = warnings(telling(200), &options()).text;
        let last = concat!(
            "\n\nOnce what stops the build is settled, to list what is left there, run:\n",
            "    intlify status --path src/a.ts --config web.json",
        );
        assert!(said.ends_with(last), "{said}");
        let whole = warnings(telling(2), &options()).text;
        assert!(!whole.contains("settled"), "{whole}");
    }

    #[test]
    fn only_the_files_that_a_command_lists_are_named_for_it() {
        let listed = warned("text-undecided", &["src/a.ts", "src/b.ts", "src/c.ts"], 900);
        let outside = warned("page-text", &["about.html"], 950);
        let stops = said(&listed, &outside, true);
        assert!(stops.len() <= STOPPED, "{}", stops.len());
        assert_eq!(
            commands(&stops),
            ["intlify status --path src/a.ts --kind text-undecided --config web.json"]
        );
        assert!(
            stops.contains(
                "\nFiles to settle first, by their warnings:\n  src/a.ts  900 warnings\n"
            ),
            "{stops}"
        );
        // Of what no command lists, there is as much as there is room for, and
        // then how to see the rest.
        let shown = stops.matches("\n    about.html:").count();
        assert!((200..950).contains(&shown), "{shown}");
        let counted = format!("  950 places in about.html; the first {shown}:\n");
        assert!(stops.contains(&counted), "{stops}");
        let last = format!("\n    about.html:{shown}:1  'a'{ON}\nFiles to settle first");
        assert!(stops.contains(&last), "{stops}");
    }

    #[test]
    fn what_a_kind_means_is_said_once_for_the_project_and_the_other_pages() {
        let (page, other) = ("index.html", "about.html");
        let text = said(
            &warned("page-text", &[page], 300),
            &warned("page-text", &[other], 300),
            false,
        );
        let listed = concat!(
            "600 warning(s):\n  page-text: It is page-text.\n  fix: Fix it.\n",
            "  300 places in index.html; the first 5:\n    index.html:1:1  'a'\n",
        );
        assert!(text.starts_with(listed), "{text}");
        let also = concat!(
            "\n    index.html:5:1  'a'\n  page-text, as above:\n",
            "  300 places in about.html; the first ",
        );
        assert!(text.contains(also), "{text}");
        assert_eq!(text.matches("It is page-text.").count(), 1);
    }

    #[test]
    fn what_no_command_lists_is_said_with_as_much_of_it_as_fits() {
        let sentences: Vec<Warning> = (1..=2_000).map(sentence).collect();
        let modules = warned("module-unread", &["lib/a.ts"], 2_000);
        for (listed, outside) in [
            (&sentences[..], &[][..]),
            (&[][..], &modules[..]),
            (&sentences[..], &modules[..]),
        ] {
            for (stops, room) in [(true, STOPPED), (false, ASIDE)] {
                let said = said(listed, outside, stops);
                // There is room for no other place.
                assert!(said.len() <= room, "{}", said.len());
                assert!(said.len() > room - 200, "{}", said.len());
                assert!(commands(&said).is_empty(), "{said}");
                assert!(!said.contains("Files to settle"), "{said}");
                assert!(said.ends_with(ON), "{said}");
            }
        }
        // Both of the kinds that say another sentence are of the same list.
        let said = said(&sentences, &[], false);
        for reason in ["$n0", "$n1"] {
            assert_eq!(said.matches(reason).count(), 1, "{said}");
        }
    }

    #[test]
    fn what_no_command_lists_is_told_of_in_one_report_after_another() {
        let sentences: Vec<Warning> = (1..=400).map(sentence).collect();
        let modules = warned("module-unread", &["lib/a.ts", "lib/b.ts"], 300);
        let listed = [
            &sentences[..],
            &warned("text-undecided", &["src/z.ts"], 400),
        ]
        .concat();
        let mut left = 1_000;
        let mut now = worded(&listed, &modules, false);
        let mut reports = 1;
        while !now.unsaid.is_empty() {
            assert!(now.text.contains(ON), "{}", now.text);
            // It says some of them, and leaves out every other.
            let shown = ["\n    src/a.ts:", "\n    lib/"].map(|at| now.text.matches(at).count());
            let unsaid = places_of(&now.unsaid);
            assert!(unsaid < left, "{unsaid}");
            assert_eq!(shown.iter().sum::<usize>() + unsaid, left);
            left = unsaid;
            let (listed, outside) = now
                .unsaid
                .into_iter()
                .partition(|kind| kind.means.is_none());
            let telling = Telling {
                listed,
                outside,
                news: Some(left),
                ..Telling::default()
            };
            now = warnings(telling, &[]);
            reports += 1;
        }
        assert!((5..50).contains(&reports), "{reports}");
        assert!(!now.text.contains(ON), "{}", now.text);
    }

    #[test]
    fn sentences_that_do_not_all_fit_are_said_in_the_order_of_their_places() {
        // One sentence for each, as they are of messages in the order of IDs.
        let told = |line: usize| Warning {
            reason: format!("the ja translation formats $n{line} apart"),
            ..sentence(line)
        };
        let lines: Vec<usize> = (1..=200).map(|n| n * 73 % 200 + 1).collect();
        let all: Vec<Warning> = lines.iter().map(|line| told(*line)).collect();
        let shown = |text: &str| -> Vec<usize> {
            let places = text
                .lines()
                .filter_map(|line| line.strip_prefix("    src/a.ts:"));
            places
                .map(|place| place.split(':').next().unwrap().parse().unwrap())
                .collect()
        };
        let some = shown(&said(&all, &[], false));
        assert_eq!(some, (1..=some.len()).collect::<Vec<_>>());
        // All of them are in the order they are reported in.
        assert_eq!(shown(&said(&all[..9], &[], false)), lines[..9]);
    }

    #[test]
    fn some_of_what_no_command_lists_is_said_beside_much_else() {
        let kinds = [
            "page-text",
            "text-undecided",
            "namespace-read",
            "page-unread",
        ];
        let paths: Vec<String> = (0..40)
            .map(|n| format!("src/{n}/{}.ts", "a".repeat(60)))
            .collect();
        let paths: Vec<&str> = paths.iter().map(String::as_str).collect();
        let listed: Vec<Warning> = kinds
            .iter()
            .flat_map(|code| warned(code, &paths, 9))
            .collect();
        let outside = warned("module-unread", &["lib/a.ts"], 90);
        let said = said(&listed, &outside, false);
        assert!(said.len() <= ASIDE, "{}", said.len());
        assert!(said.matches("\n    lib/a.ts:").count() >= SHOWN, "{said}");
        assert_eq!(commands(&said).len(), 1, "{said}");
    }

    #[test]
    fn a_few_places_that_no_command_lists_are_said_where_there_is_no_room_for_them() {
        // What so many kinds mean takes more than there is room for.
        let codes: Vec<String> = (0..120).map(|n| format!("kind-{n}")).collect();
        let listed: Vec<Warning> = codes
            .iter()
            .flat_map(|code| warned(code, &["src/a.ts"], 9))
            .collect();
        let outside = warned("module-unread", &["lib/a.ts"], 90);
        let said = said(&listed, &outside, false);
        assert!(said.len() > ASIDE, "{}", said.len());
        assert_eq!(said.matches("\n    src/a.ts:").count(), 0, "{said}");
        // One of them, so that each report goes on from the one before.
        assert_eq!(said.matches("\n    lib/a.ts:").count(), 1, "{said}");
    }

    #[test]
    fn places_whose_path_takes_the_room_of_a_log_are_counted() {
        // There is room for the path in the command, and not for a line of each.
        let path = format!("src/{}/a.ts", "d".repeat(ASIDE / 5));
        let listed: Vec<Warning> = (1..=6)
            .map(|line| warning(&format!("kind-{line}"), &path, line))
            .collect();
        let text = said(&listed, &[], false);
        assert!(text.len() <= ASIDE, "{}", text.len());
        assert_eq!(text.matches("\n  1 place in 1 file").count(), 6, "{text}");
        assert!(text.contains(&format!("--path {path}")), "{text}");
    }

    #[test]
    fn the_files_are_right_below_the_places_and_the_command_is_apart_from_them() {
        let listed = warned("text-undecided", &["src/a.ts", "src/b.ts"], 200);
        let said = said(&listed, &[], false);
        let (_, below) = said.split_once("    src/a.ts:5:1  'a'\n").unwrap();
        assert_eq!(
            below,
            concat!(
                "Files to settle first, by their warnings:\n",
                "  src/a.ts  200 warnings\n  src/b.ts  200 warnings\n",
                "\n",
                "To list what is left in the first 2 files to settle, run:\n",
                "    intlify status --path src/a.ts --path src/b.ts --config web.json",
            )
        );
    }

    #[test]
    fn what_stops_the_analysis_is_said_with_the_warnings_and_what_to_run() {
        let items: Vec<Blocking> = (1..=200)
            .map(|line| blocking("sink-value-dynamic", "src/a.ts", line))
            .collect();
        let few = blocked(
            Mode::Production,
            &items[..2],
            &[warning("page-text", "index.html", 1)],
            &Deferral::default(),
            &options(),
        );
        assert_eq!(
            few,
            concat!(
                "the sources have 2 blocking diagnostic(s):\n",
                "  sink-value-dynamic: It is sink-value-dynamic.\n  fix: Fix it.\n",
                "    src/a.ts:1:1  'a'\n    src/a.ts:2:1  'a'\n",
                "warning: the project also has 1 warning(s):\n",
                "  page-text: It is page-text.\n  fix: Fix it.\n",
                "    index.html:1:1  'a'",
            )
        );
        // A build says what is put off besides, and a dev server by itself.
        let deferral = put_off(warned("text-undecided", &["src/c.ts"], 3), &[]);
        let said = [Mode::Production, Mode::Development]
            .map(|mode| blocked(mode, &items[..1], &[], &deferral, &options()));
        assert!(
            said[0].ends_with(concat!(
                "\n    src/a.ts:1:1  'a'\n\n",
                "Already deferred, and not this one: 3 places in 1 file; `intlify status --deferred --config web.json` lists them",
            )),
            "{}",
            said[0]
        );
        assert!(!said[1].contains("eferred"), "{}", said[1]);
        // What stops it is said whole while that fits, and the warnings are not.
        let warnings = warned("text-undecided", &["src/a.ts", "src/b.ts"], 600);
        let none = Deferral::default();
        let many = blocked(Mode::Production, &items, &warnings, &none, &options());
        assert!(many.len() <= STOPPED, "{}", many.len());
        let (stopping, others) = many
            .split_once("\nwarning: the project also has 1200 warning(s):\n")
            .unwrap();
        assert_eq!(stopping.matches("\n    src/a.ts:").count(), 200);
        assert!(others.contains("  1200 places in 2 files; the first 5:\n"));
        assert!(others.ends_with(concat!(
            "\nFiles to settle first, by their diagnostics, then their warnings:\n",
            "  src/a.ts  200 diagnostics, 600 warnings\n",
            "  src/b.ts  600 warnings\n",
            "\nTo list each text-undecided in the first file to settle, run:\n",
            "    intlify status --path src/a.ts --kind text-undecided --config web.json",
        )));
        // A failure says the same of them by itself.
        let failure = IdentityFailure::Blocked(items, warnings, Box::default());
        assert_eq!(failure.report(&options()), many);
        assert_eq!(failure.to_string(), many.replace(" --config web.json", ""));
        let empty = blocked(Mode::Production, &[], &[], &none, &[]);
        assert_eq!(empty, "the sources have 0 blocking diagnostic(s):");
    }

    #[test]
    fn what_is_put_off_is_said_by_a_build_and_by_a_dev_server() {
        let deferral = put_off(warned("text-undecided", &["src/a.ts", "src/b.ts"], 2), &[]);
        let as_written = ", so their text may be shown as written in every locale";
        for (mode, shown) in [(Mode::Production, as_written), (Mode::Development, "")] {
            assert_eq!(
                deferred(&deferral, mode, &options()),
                format!("Deferred: 4 places in 2 files are not settled yet{shown}; `intlify status --deferred --config web.json` lists them")
            );
            assert_eq!(deferred(&Deferral::default(), mode, &options()), "");
        }
    }

    #[test]
    fn what_no_build_can_make_of_a_module_is_said_with_the_list_of_the_rest() {
        assert_eq!(
            refused_at(2, 1).report(Mode::Production, &options()),
            concat!(
                "a module cannot be built:\n",
                "  top-level-use: It is top-level-use.\n  fix: Fix it.\n",
                "    src/a.ts:1:1  'a'\n    src/a.ts:2:1  'a'",
            )
        );
        let many = refused_at(1_000, 1).report(Mode::Production, &options());
        assert!(many.contains("\n  1000 places in src/a.ts; the first 5:\n"));
        // The module may hold more than what no build can make.
        assert!(
            many.contains("\n\nTo list each top-level-use there, run:\n"),
            "{many}"
        );
        assert_eq!(
            commands(&many),
            ["intlify status --path src/a.ts --kind top-level-use --config web.json"]
        );
        // A dev server says the same of it.
        assert_eq!(
            refused_at(1_000, 1).report(Mode::Development, &options()),
            many
        );
        assert_eq!(
            refused_at(1_000, 1).to_string(),
            many.replace(" --config web.json", "")
        );
    }

    #[test]
    fn a_module_that_is_one_of_several_no_build_can_make_has_a_share_of_the_room() {
        for (mode, modules, room) in [
            (Mode::Production, 1, STOPPED),
            (Mode::Production, 2, STOPPED / 2),
            (Mode::Production, 5, STOPPED / 5),
            // The build tool names five of them.
            (Mode::Production, 30, STOPPED / 5),
            // A dev server has no more for one than for anything else.
            (Mode::Development, 1, ASIDE),
            (Mode::Development, 2, STOPPED / 2),
            (Mode::Development, 30, STOPPED / 5),
        ] {
            let said = |count| refused_at(count, modules).report(mode, &options());
            let is_whole = |count: &usize| !said(*count).contains("; the first ");
            let most = (1..1_000).take_while(is_whole).last().unwrap();
            let len = said(most).len();
            assert!(len <= room && len > room - 30, "{len} of {room}");
        }
    }

    #[test]
    fn a_dev_server_says_less_at_once_of_what_stops_it() {
        let items: Vec<Blocking> = (1..=200)
            .map(|line| blocking("sink-value-dynamic", "src/a.ts", line))
            .collect();
        let names = (0..100).map(|n| format!("src/{n}\\{}.ts", "a".repeat(40)));
        for (failure, listed_by) in [
            (
                BuildFailure::Identity(IdentityFailure::Blocked(items, Vec::new(), Box::default())),
                Some("intlify status --path src/a.ts --config web.json"),
            ),
            (not_covered(100), None),
            (
                BuildFailure::Identity(IdentityFailure::Capture(CaptureFailure::UnitNames(
                    names.collect(),
                ))),
                None,
            ),
        ] {
            let build = failure.report(Mode::Production, &options());
            assert!((ASIDE + 1..=STOPPED).contains(&build.len()), "{build}");
            assert!(commands(&build).is_empty(), "{build}");
            let served = failure.report(Mode::Development, &options());
            assert!(served.len() <= ASIDE, "{served}");
            // Its first lines are the same, and it says how many it leaves out.
            assert!(build.starts_with(served.lines().next().unwrap()));
            assert_eq!(commands(&served), Vec::from_iter(listed_by));
            let counted = ["; the first 5:\n", "\n  and 95 more"];
            assert!(counted.iter().any(|said| served.contains(said)), "{served}");
        }
    }

    #[test]
    fn a_dev_server_names_the_command_a_build_does_and_leaves_out_the_warnings() {
        let paths = ["src/a.ts", "src/b.ts"];
        let items: Vec<Blocking> = paths
            .iter()
            .flat_map(|path| (1..=100).map(|line| blocking("sink-value-dynamic", path, line)))
            .collect();
        let warnings = warned("text-undecided", &paths, 150);
        let none = Deferral::default();
        let build = blocked(Mode::Production, &items, &warnings, &none, &options());
        let served = blocked(Mode::Development, &items, &warnings, &none, &options());
        assert!(build.contains("\nwarning: the project also has 300 warning(s):\n"));
        assert!(!served.contains("warning:"), "{served}");
        assert!(served.len() <= ASIDE, "{}", served.len());
        // No report has room for the warnings of both files.
        for said in [&build, &served] {
            assert_eq!(
                commands(said),
                ["intlify status --path src/a.ts --config web.json"]
            );
            assert!(said.contains("\n  src/a.ts  100 diagnostics, 150 warnings\n"));
        }
        // Without the warnings, it would have.
        let alone = blocked(Mode::Development, &items, &[], &none, &options());
        assert_eq!(
            commands(&alone),
            ["intlify status --path src/a.ts --path src/b.ts --config web.json"]
        );
    }

    /// Why a build of a project with `warnings` cannot begin, which is
    /// `failure`.
    fn cannot_begin(failure: BuildFailure, warnings: Vec<Warning>) -> String {
        Unbegun { failure, warnings }.report(&options())
    }

    #[test]
    fn why_a_build_cannot_begin_is_one_report_with_the_warnings() {
        let page = || vec![warning("page-text", "index.html", 1)];
        let update = "run `intlify registry update --config web.json`:";
        assert_eq!(
            cannot_begin(not_covered(1), page()),
            format!(
                "the identity registry does not cover 1 declaration(s); {update}\n  src/a.ts:1:1  'a'\n    the registry holds no identity for it yet\nwarning: the project also has 1 warning(s):\n  page-text: It is page-text.\n  fix: Fix it.\n    index.html:1:1  'a'"
            )
        );
        // Either list is cut where both do not fit.
        for (declarations, warnings) in [(2_000, 1), (2_000, 2_000)] {
            let warnings = warned("text-undecided", &["src/a.ts", "src/b.ts"], warnings);
            let said = cannot_begin(not_covered(declarations), warnings.clone());
            assert!(said.len() <= STOPPED, "{}", said.len());
            let headline = format!("the identity registry does not cover 2000 declaration(s); {update}\n  src/a.ts:1:1  'a'\n");
            assert!(said.starts_with(&headline), "{said}");
            assert!(said.contains("  src/a.ts:5:1  'a'\n    the registry holds no identity for it yet\n  and 1995 more\nwarning: the project also has "), "{said}");
            let listed = commands(&said);
            assert_eq!(listed.len(), usize::from(warnings.len() > 2), "{said}");
            // The command stops at the same, until that is settled.
            let last = "\n\nOnce what stops the build is settled, to list each text-undecided in the first file to settle, run:\n    ";
            assert_eq!(said.contains(last), warnings.len() > 2, "{said}");
        }
        // The sources cannot be read, so only the configuration is warned of.
        let names = (0..900).map(|n| format!("src/{n}\\{}.ts", "a".repeat(20)));
        let unread = CaptureFailure::UnitNames(names.collect());
        let said = cannot_begin(
            BuildFailure::Identity(IdentityFailure::Capture(unread.clone())),
            page(),
        );
        assert!(said.contains("\n  and 895 more\nwarning: the project also has 1 warning(s):\n"));
        assert_eq!(
            said.split("\nwarning: ").next().unwrap(),
            unread.to_string()
        );
    }

    #[test]
    fn sources_that_cannot_be_read_are_named_in_the_room_that_the_warnings_leave() {
        // The names fit in a report, and not with a warning beside them.
        let named = |count: usize| {
            let names = (0..count).map(|n| format!("src/{n:03}\\{}.ts", "a".repeat(20)));
            CaptureFailure::UnitNames(names.collect())
        };
        let said = |count: usize, warnings: Vec<Warning>| {
            let unread = IdentityFailure::Capture(named(count));
            cannot_begin(BuildFailure::Identity(unread), warnings)
        };
        let whole = |count: &usize| !said(*count, Vec::new()).ends_with(" more");
        let most = (1..1_000).take_while(whole).last().unwrap();
        let alone = said(most, Vec::new()).len();
        assert!((STOPPED - 100..=STOPPED).contains(&alone), "{alone}");
        let beside = said(most, vec![warning("page-text", "index.html", 1)]);
        assert!(beside.len() <= STOPPED, "{}", beside.len());
        assert!(
            beside.contains(" more\nwarning: the project also has 1 warning(s):\n"),
            "{beside}"
        );
    }

    #[test]
    fn why_a_build_cannot_begin_has_the_room_of_what_stops_a_build() {
        let said = cannot_begin(not_covered(100), Vec::new());
        let room = ASIDE + 1..=STOPPED;
        assert!(room.contains(&said.len()), "{}", said.len());
        assert_eq!(said.matches("\n  src/a.ts:").count(), 100, "{said}");
    }

    #[test]
    fn the_warnings_of_a_build_that_cannot_begin_are_listed_with_its_configuration() {
        let said = cannot_begin(not_covered(1), warned("page-text", &["index.html"], 900));
        assert_eq!(
            commands(&said),
            ["intlify status --path index.html --kind page-text --config web.json"]
        );
    }

    #[test]
    fn a_command_that_runs_while_the_build_stops_is_said_as_such() {
        // It lists the messages with the translations they lack.
        let unusable = BuildFailure::Translations(Vec::new());
        let many = || warned("text-undecided", &["src/a.ts", "src/b.ts"], 900);
        let said = cannot_begin(unusable, many());
        assert!(
            said.contains("\n\nTo list each text-undecided in the first file to settle, run:\n"),
            "{said}"
        );
        // It cannot read the kept registry either.
        let missing = IdentityFailure::Uninitialized("registry".into());
        let said = cannot_begin(BuildFailure::Identity(missing), many());
        assert!(said.contains("\n\nOnce what stops the build is settled, to list each text-undecided in the first file to settle, run:\n"), "{said}");
    }

    /// What [`CONFIG`] declares last.
    const GROUPS: &str = "\"deploymentGroups\": {}";

    /// A project of `count` messages in `src/a.ts` and one in `src/b.ts`, in
    /// English, which requests `locales` and declares `more`, and a development
    /// build of it.
    fn developed(count: usize, locales: &str, more: &str) -> (tempfile::TempDir, Build) {
        let messages = |name: &str, count: usize| -> String {
            let lines =
                (1..=count).map(|n| format!("export const {name}{n} = intent('{name} {n}')\n"));
            lines.collect()
        };
        developed_from([&messages("a", count), &messages("b", 1)], locales, more)
    }

    /// The same of what `units` declare, `src/a.ts` and `src/b.ts`, each below
    /// its import.
    fn developed_from(units: [&str; 2], locales: &str, more: &str) -> (tempfile::TempDir, Build) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("intlify.config.json");
        let declared = CONFIG.replace("[\"en\"]", locales);
        fs::write(&path, declared.replace("\"deploymentGroups\": {}", more)).unwrap();
        fs::create_dir_all(dir.path().join("src")).unwrap();
        for (name, declares) in ["src/a.ts", "src/b.ts"].into_iter().zip(units) {
            let unit = format!("import {{ intent }} from 'intlify'\n{declares}");
            fs::write(dir.path().join(name), unit).unwrap();
        }
        let config = read_config(&path, None).unwrap();
        init(&config).unwrap();
        update(&config).unwrap();
        let build = prepare_for(&config, Mode::Development).unwrap();
        (dir, build)
    }

    #[test]
    fn messages_shown_as_source_text_are_said_by_their_places() {
        let (_dir, build) = developed(1, "[\"en\", \"ja\"]", GROUPS);
        let said = untranslated(&build, &options());
        let mut lines: Vec<&str> = said.lines().collect();
        assert_eq!(
            lines.remove(0),
            "2 message(s) show their source text until translated (run `intlify sync --config web.json`):"
        );
        // They are in the order of their IDs.
        lines.sort_unstable();
        assert_eq!(
            lines,
            [
                "  src/a.ts:2:26  'a 1'  in ja",
                "  src/b.ts:2:26  'b 1'  in ja"
            ]
        );
        // Nothing is, in the locale the messages are written in.
        let (_dir, build) = developed(1, "[\"en\"]", GROUPS);
        assert_eq!(untranslated(&build, &options()), "");
    }

    #[test]
    fn messages_shown_as_source_text_are_in_the_order_of_their_ids_where_each_is_said() {
        let (_dir, build) = developed(11, "[\"en\", \"ja\"]", GROUPS);
        let lines = build.untranslated().iter().map(|requirement| {
            let place = build.place_of(&requirement.intent_id).unwrap();
            format!("  {place}  in ja")
        });
        let said = untranslated(&build, &[]);
        let said: Vec<&str> = said.lines().skip(1).collect();
        assert_eq!(said, lines.collect::<Vec<_>>());
    }

    #[test]
    fn a_message_shown_as_source_text_is_counted_in_each_locale() {
        let (_dir, build) = developed(1, "[\"en\", \"ja\", \"fr\"]", GROUPS);
        let said = untranslated(&build, &[]);
        assert!(
            said.starts_with("4 message(s) show their source text"),
            "{said}"
        );
        assert_eq!(said.lines().count(), 5, "{said}");
    }

    #[test]
    fn the_first_messages_shown_as_source_text_are_in_the_order_of_their_files_and_lines() {
        // The second line of the first file has two, and the third one that
        // starts before either.
        let first = "export const zeroth = intent('A 1'), first = intent('A 2')\nconst b = intent('A 3')\nexport { b }\n";
        let others = (0..150).map(|n| format!("export const c{n} = intent('C {n}')\n"));
        let others: Vec<String> = others.collect();
        let units = [first, &others.concat()];
        let (_dir, build) = developed_from(units, "[\"en\", \"ja\"]", GROUPS);
        let said = untranslated(&build, &[]);
        let said: Vec<&str> = said.lines().skip(1).collect();
        assert_eq!(
            said,
            [
                "  src/a.ts:2:30  'A 1'  in ja",
                "  src/a.ts:2:53  'A 2'  in ja",
                "  src/a.ts:3:18  'A 3'  in ja",
                "  src/b.ts:2:26  'C 0'  in ja",
                "  src/b.ts:3:26  'C 1'  in ja",
                "  and 148 more"
            ]
        );
    }

    #[test]
    fn the_first_of_many_messages_shown_as_source_text_are_those_that_come_first() {
        let (_dir, build) = developed(150, "[\"en\", \"ja\"]", GROUPS);
        assert_eq!(
            untranslated(&build, &[]),
            concat!(
                "151 message(s) show their source text until translated (run `intlify sync`):\n",
                "  src/a.ts:2:26  'a 1'  in ja\n  src/a.ts:3:26  'a 2'  in ja\n",
                "  src/a.ts:4:26  'a 3'  in ja\n  src/a.ts:5:26  'a 4'  in ja\n",
                "  src/a.ts:6:26  'a 5'  in ja\n  and 146 more",
            )
        );
    }

    #[test]
    fn the_first_of_very_many_locales_that_fall_back_are_said() {
        let letters = || (b'a'..=b'z').map(char::from);
        let tags = letters().flat_map(|one| letters().map(move |other| format!("{one}{other}")));
        let tags: Vec<String> = tags.filter(|tag| tag != "en").take(200).collect();
        let said = |locales: &[String]| {
            let requested = format!("[\"en\", \"{}\"]", locales.join("\", \""));
            let orders: Vec<String> = locales
                .iter()
                .map(|locale| format!("\"{locale}\": [\"en\"]"))
                .collect();
            let falling = format!(
                "{GROUPS},\n      \"messageFallback\": {{ {} }},\n      \"coverage\": {{ \"defaultMode\": \"fallback-allowed\" }}",
                orders.join(", ")
            );
            let (_dir, build) = developed(1, &requested, &falling);
            fallbacks(&build, &options())
        };
        let line = |locale: &String| format!("{locale} falls back to en for 2 messages\n  ");
        let ends = "`intlify status --path . --config web.json` shows each";
        let whole = |locales: &[String]| locales.iter().map(line).collect::<String>() + ends;
        // As many as an entry has room for, with what is between their lines and
        // the command below them.
        let fits = |most: &usize| whole(&tags[..*most]).len() <= ASIDE;
        let most = (1..tags.len()).take_while(fits).last().unwrap();
        assert!(whole(&tags[..most]).len() > ASIDE - 40);
        for some in [1, 10, most] {
            assert_eq!(said(&tags[..some]), whole(&tags[..some]));
        }
        for many in [most + 1, 200] {
            let first: String = tags[..SHOWN].iter().map(line).collect();
            let others = many - SHOWN;
            assert_eq!(
                said(&tags[..many]),
                format!("{first}{others} more locales fall back\n  {ends}")
            );
        }
    }

    #[test]
    fn a_build_in_which_nothing_falls_back_says_nothing_of_it() {
        let (_dir, build) = developed(1, "[\"en\", \"ja\"]", GROUPS);
        assert_eq!(fallbacks(&build, &options()), "");
    }
}
