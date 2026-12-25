// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! What two places of a project say of one text together.
//!
//! A text kept as written in one place and localized in another, or a
//! message declared in more than one, may be what its author wants: a word
//! is a brand here and UI text there, and two messages that read alike may
//! mean different things. But it is also what a slip looks like, and neither
//! place shows it. So each is a note for the author, with the other places:
//! a warning the commands list, which fails no check and stops no build.
//!
//! What the author has decided makes no note: a text written with `intent()`
//! is localized on purpose, whatever is kept elsewhere, and messages that
//! read alike and say what each is for are different ones.

use std::collections::{BTreeMap, BTreeSet};

use intlify_authoring::explanation::Explanation;
use intlify_authoring::{
    MessageBody, MessageProjection, NonemptyText, OccurrenceRole, PatternPart,
};

use crate::analysis::Analysis;
use crate::html::words;
use crate::identity::{About, Warning};
use crate::place::{Place, Places};
use crate::sources::CapturedUnit;

/// What the note on a localized text that is kept as written elsewhere
/// means, and what to do about it.
pub const TEXT_KEPT_ELSEWHERE: Explanation = Explanation {
    code: "text-kept-elsewhere",
    meaning: "This string is localized, but the same text is kept as written elsewhere, so a translation may change it in one place alone; this stops nothing.",
    fix: "If it must stay as written here too, such as a brand name, write it with `noIntent(text, reason)`. If it is UI text here, write it with `intent()`, which says so. Where it has an ID already, the update then asks whether to continue it, and its translations are to be imported once more.",
};

/// What the note on a message declared in more than one place means, and
/// what to do about it.
pub const MESSAGE_REPEATED: Explanation = Explanation {
    code: "message-repeated",
    meaning: "The same message is declared in more than one place, so it is translated more than once, and its translations may differ; this stops nothing.",
    fix: "Declare it once with `mf2`, in a `const` right after the imports at the top of the file, or, where more than one file uses it, in a file that holds only such declarations. Use that in each place with `intent()`, or `intentNodes()` where it holds markup, and run `intlify registry update`. It may then have the translations of any one of the places, or none: check them with `intlify sync --revise` and its place, and change those that do not fit. If it means something else in one of the places, say what each is for with a `description`, in an annotation before a statement that declares it alone, and import its translations once more.",
};

/// The notes on the project whose sources are `units`, analyzed as
/// `analysis`, and whose page keeps each text of `page` as written: on each
/// string that is localized and kept elsewhere, then on each message that is
/// repeated, at its first place, each in the order of the sources.
pub(crate) fn of_project(
    units: &[CapturedUnit],
    analysis: &Analysis,
    page: Vec<(String, Place)>,
) -> Vec<Warning> {
    let places = Places::new(units);
    let kept = kept_by_text(&places, analysis, page);
    let mut notes = Vec::new();
    // The places of each message, by what it says and what it is for.
    let mut messages: Vec<Vec<Place>> = Vec::new();
    let mut indexes: BTreeMap<(String, Option<&str>), usize> = BTreeMap::new();
    for declaration in analysis.inventory.inventory().declarations() {
        let projection = declaration.projection();
        let place = places.of(declaration.occurrence());
        // A string written as it is where it is shown is localized without a
        // word of its author's. Whether it should be comes before whether it
        // is repeated.
        let elsewhere = text_alone(&projection.message)
            .filter(|_| declaration.occurrence().role() == OccurrenceRole::UiLiteral)
            .and_then(|text| kept.get(&words(text)));
        if let Some(elsewhere) = elsewhere {
            let about = Some(elsewhere.clone());
            notes.push(Warning::explained_by(place, &TEXT_KEPT_ELSEWHERE, about));
            continue;
        }
        let says = serde_json::to_string(&as_shown(&projection.message));
        let says = says.expect("a message serializes");
        let is_for = projection.description.as_ref().map(NonemptyText::as_str);
        let index = *indexes.entry((says, is_for)).or_insert(messages.len());
        if index == messages.len() {
            messages.push(Vec::new());
        }
        messages[index].push(place);
    }
    for places in messages {
        if let [first, others @ ..] = places.as_slice() {
            if !others.is_empty() {
                let others = others.iter().map(Place::location).collect();
                let about = About::Places("also at", others);
                notes.push(Warning::explained_by(
                    first.clone(),
                    &MESSAGE_REPEATED,
                    Some(about),
                ));
            }
        }
    }
    notes
}

/// Where each text is kept as written, in the sources and then in the page,
/// by its words, since a name with a no-break space in it is the same name.
/// It is as each note on it says: some of the places, and how many more there
/// are, in a document too, which a text localized in many places and kept in
/// many would fill with them. What `intlify status` says is kept has each.
fn kept_by_text(
    places: &Places<'_>,
    analysis: &Analysis,
    page: Vec<(String, Place)>,
) -> BTreeMap<String, About> {
    let mut kept: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut seen = BTreeSet::new();
    let sources = analysis.kept_texts.iter().map(|text| {
        let place = places.at(text.source(), Some(text.range()));
        (text.text().to_owned(), place)
    });
    for (text, place) in sources.chain(page) {
        let words = words(&text);
        let place = place.location();
        // One `noIntent()` may hold a text more than once.
        if seen.insert((words.clone(), place.clone())) {
            kept.entry(words).or_default().push(place);
        }
    }
    kept.into_iter()
        .map(|(text, places)| {
            let kept = About::Places("kept at", places).to_string();
            (text, About::Name(kept))
        })
        .collect()
}

/// The text of `message`, when it is text alone.
fn text_alone(message: &MessageProjection) -> Option<&str> {
    let MessageBody::Pattern(body) = &message.body else {
        return None;
    };
    match &*body.parts {
        [PatternPart::Text(text)] => Some(&text.value),
        _ => None,
    }
}

/// `message` with the white space of its text as a page shows it: each run
/// as one space, and none around the message.
fn as_shown(message: &MessageProjection) -> MessageProjection {
    let mut message = message.clone();
    let patterns: Vec<&mut [PatternPart]> = match &mut message.body {
        MessageBody::Pattern(body) => vec![&mut body.parts],
        MessageBody::Match(body) => {
            let variants = body.variants.iter_mut();
            variants.map(|variant| &mut *variant.parts).collect()
        }
    };
    let is_space = |ch: char| ch.is_ascii_whitespace();
    let space = |shown: bool| if shown { " " } else { "" };
    for parts in patterns {
        let count = parts.len();
        for (index, part) in parts.iter_mut().enumerate() {
            if let PatternPart::Text(text) = part {
                // One beside a placeholder is shown.
                let before = index > 0 && text.value.starts_with(is_space);
                let after = index + 1 < count && text.value.ends_with(is_space);
                let (before, after) = (space(before), space(after));
                text.value = format!("{before}{}{after}", collapsed(&text.value));
            }
        }
    }
    message
}

/// `text` with each run of white space as one space, and none around it, as
/// a page shows it. Any other space, such as a no-break or an ideographic
/// one, is shown as it is.
fn collapsed(text: &str) -> String {
    text.split_ascii_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;
    use crate::analysis;
    use crate::config::read_config;
    use crate::html::{page_kept_texts, PAGE};
    use crate::project::capture_and_analyze;
    use crate::test_support::CONFIG;

    /// The imports each unit of a fixture starts with.
    const IMPORTS: &str = "import { intent, mf2, noIntent } from 'intlify'\n";

    /// The notes on a project with `units` and the page `page`: the code of
    /// each, where it is with the text there, and what it is about.
    fn notes(units: &[(&str, &str)], page: &str) -> Vec<(String, String, String)> {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("intlify.config.json"), CONFIG).unwrap();
        fs::create_dir_all(dir.path().join("src")).unwrap();
        for (path, text) in units {
            fs::write(dir.path().join(path), format!("{IMPORTS}{text}")).unwrap();
        }
        fs::write(dir.path().join(PAGE), page).unwrap();
        let config = read_config(&dir.path().join("intlify.config.json"), None).unwrap();
        let context = analysis::context_for(&config).unwrap();
        let (units, analysis) =
            capture_and_analyze(&config, &context, &BTreeMap::new()).expect("nothing stops");
        of_project(&units, &analysis, page_kept_texts(&config.root))
            .into_iter()
            .map(|note| {
                assert!(!note.stops_a_check());
                let about = note.explained.expect("a note is explained").about;
                let about = about.expect("a note names the other places");
                // A document names each place of a repeated message, and says
                // where a text is kept as a line does.
                if note.reason == TEXT_KEPT_ELSEWHERE.code {
                    assert_eq!(about.whole(), about.to_string());
                }
                (note.reason, note.place.to_string(), about.to_string())
            })
            .collect()
    }

    fn note(code: &Explanation, place: &str, about: &str) -> (String, String, String) {
        (code.code.to_owned(), place.to_owned(), about.to_owned())
    }

    /// A function that writes `value` where its text is shown.
    fn shows(value: &str) -> String {
        format!("export function render(): void {{\n  document.querySelector('#a')!.textContent = {value}\n}}\n")
    }

    #[test]
    fn a_string_localized_as_it_is_and_kept_elsewhere_is_noted_where_it_is_localized() {
        for (keeps, at) in [
            ("export const brand = noIntent('Acme Mail', 'The brand')\n", "2:22"),
            (
                "/* @intlify { \"noIntent\": \"Names of products\" } */\nexport const PRODUCTS = ['Acme Mail', 'Acme Chat']\n",
                "3:26",
            ),
        ] {
            assert_eq!(
                notes(&[("src/app.ts", &shows("'Acme Mail'")), ("src/brand.ts", keeps)], ""),
                [note(
                    &TEXT_KEPT_ELSEWHERE,
                    "src/app.ts:3:47  'Acme Mail'",
                    &format!("kept at src/brand.ts:{at}")
                )],
                "{keeps}"
            );
        }
    }

    #[test]
    fn a_text_the_page_keeps_is_one_that_is_kept() {
        // The page spells it with a line break and two character references.
        assert_eq!(
            notes(
                &[("src/app.ts", &shows("'Tom & Jerry’s Mail'"))],
                "<title translate=\"no\">Tom &amp; Jerry&#146;s\n  Mail</title>\n"
            ),
            [note(
                &TEXT_KEPT_ELSEWHERE,
                "src/app.ts:3:47  'Tom & Jerry’s Mail'",
                "kept at index.html:1:23"
            )]
        );
    }

    #[test]
    fn a_name_a_page_does_not_break_is_the_same_name() {
        let page = "<b translate=no>Acme&nbsp;Mail</b>";
        for shown in ["Acme Mail", "Acme\u{a0}Mail"] {
            let unit = shows(&format!("'{shown}'"));
            let found = notes(&[("src/app.ts", &unit)], page);
            assert_eq!(found.len(), 1, "{shown:?}");
        }
    }

    #[test]
    fn a_text_is_the_same_whatever_its_white_space() {
        for (shown, keeps) in [
            ("'Acme  Mail'", "'Acme Mail'"),
            ("'Acme Mail'", "'Acme  Mail'"),
            ("' Acme Mail'", "'Acme Mail '"),
        ] {
            assert_eq!(
                notes(
                    &[
                        ("src/app.ts", &shows(shown)),
                        (
                            "src/brand.ts",
                            &format!("export const brand = noIntent({keeps}, 'The brand')\n")
                        ),
                    ],
                    ""
                ),
                [note(
                    &TEXT_KEPT_ELSEWHERE,
                    &format!("src/app.ts:3:47  {shown}"),
                    "kept at src/brand.ts:2:22"
                )],
                "{shown} and {keeps}"
            );
        }
    }

    #[test]
    fn a_text_a_part_of_what_is_kept_spells_is_not_noted() {
        for (keeps, page) in [
            ("export const line = (at: number) => noIntent('Read' + at, 'A log')\n", ""),
            (
                "declare function find(name: string): string\nexport const name = noIntent(find('Read'), 'What the server calls it')\n",
                "",
            ),
            (
                "/* @intlify { \"noIntent\": \"A log\" } */\nexport const line = 'Read' + Date.now()\n",
                "",
            ),
            ("", "<p translate=\"no\">Read <b>the guide</b></p>\n"),
            ("", "<p translate=\"no\"><b>1</b> Read <i>the guide</i></p>\n"),
        ] {
            assert_eq!(
                notes(
                    &[("src/app.ts", &shows("'Read'")), ("src/log.ts", keeps)],
                    page
                ),
                [],
                "{keeps}{page}"
            );
        }
    }

    #[test]
    fn a_text_kept_in_more_places_than_one_names_them() {
        assert_eq!(
            notes(
                &[
                    ("src/app.ts", &shows("'Acme'")),
                    (
                        "src/a.ts",
                        "export const a = noIntent('Acme', 'The brand')\n"
                    ),
                    (
                        "src/b.ts",
                        "export const b = noIntent('Acme', 'The brand')\n"
                    ),
                ],
                "<h1 translate=\"no\">Acme</h1>\n"
            ),
            [note(
                &TEXT_KEPT_ELSEWHERE,
                "src/app.ts:3:47  'Acme'",
                "kept at src/a.ts:2:18, src/b.ts:2:18, and index.html:1:20"
            )]
        );
    }

    #[test]
    fn a_text_one_call_keeps_more_than_once_is_kept_in_one_place() {
        let names = "export const names = noIntent({ en: 'Acme', fr: 'Acme', ja: '\u{30a2}\u{30af}\u{30e1}', de: 'Acme' }, 'The brand')\n";
        // It keeps each of its texts there.
        let of_a = "kept at src/a.ts:2:22";
        assert_eq!(
            notes(
                &[
                    ("src/a.ts", names),
                    ("src/b.ts", &shows("'Acme'")),
                    ("src/c.ts", &shows("'\u{30a2}\u{30af}\u{30e1}'")),
                ],
                ""
            ),
            [
                note(&TEXT_KEPT_ELSEWHERE, "src/b.ts:3:47  'Acme'", of_a),
                note(
                    &TEXT_KEPT_ELSEWHERE,
                    "src/c.ts:3:47  '\u{30a2}\u{30af}\u{30e1}'",
                    of_a
                ),
            ]
        );
    }

    #[test]
    fn a_text_kept_in_a_call_and_in_one_inside_it_is_kept_in_two_places() {
        let names = "export const names = noIntent(['Acme', noIntent('Acme', 'The brand'), 'Acme'], 'Names')\n";
        assert_eq!(
            notes(&[("src/a.ts", names), ("src/b.ts", &shows("'Acme'"))], ""),
            [note(
                &TEXT_KEPT_ELSEWHERE,
                "src/b.ts:3:47  'Acme'",
                "kept at src/a.ts:2:22 and src/a.ts:2:40"
            )]
        );
    }

    #[test]
    fn a_text_kept_in_many_places_names_some_and_counts_the_others() {
        let keeps = "export const all = [noIntent('Acme', 'One'), noIntent('Acme', 'Two'), noIntent('Acme', 'Three'), noIntent('Acme', 'Four'), noIntent('Acme', 'Five')]\n";
        let about = "kept at src/b.ts:2:21, src/b.ts:2:46, src/b.ts:2:71, and 2 more places";
        // Each note says so, however many the text is localized in.
        assert_eq!(
            notes(
                &[
                    ("src/a.ts", &shows("'Acme'")),
                    ("src/b.ts", keeps),
                    ("src/c.ts", &shows("'Acme'")),
                ],
                ""
            ),
            [
                note(&TEXT_KEPT_ELSEWHERE, "src/a.ts:3:47  'Acme'", about),
                note(&TEXT_KEPT_ELSEWHERE, "src/c.ts:3:47  'Acme'", about),
            ]
        );
    }

    #[test]
    fn a_text_localized_on_purpose_is_not_noted_for_what_is_kept() {
        let brand = "export const brand = noIntent('Acme', 'The brand')\n";
        for value in [
            "intent('Acme')",
            "intent(acme)",
            "noIntent('Acme', 'The brand')",
            "'Acme!'",
            "'Acme{#icon/}'",
        ] {
            let app = format!("const acme = mf2`Acme`\n{}", shows(value));
            let app = if value == "intent(acme)" {
                app
            } else {
                shows(value)
            };
            assert_eq!(
                notes(&[("src/app.ts", &app), ("src/brand.ts", brand)], ""),
                [],
                "{value}"
            );
        }
    }

    #[test]
    fn a_message_declared_again_is_noted_at_its_first_place() {
        // However each is written, and wherever it is shown.
        for (first, column, again, at) in [
            ("'Search'", 47, shows("'Search'"), "3:47"),
            ("'Search'", 47, shows("intent('Search')"), "3:54"),
            (
                "intent('Search')",
                54,
                "export const search = mf2`Search`\n".to_owned(),
                "2:23",
            ),
            (
                "'Search'",
                47,
                "export function render(field: HTMLInputElement): void {\n  field.placeholder = intent('Search')\n}\n"
                    .to_owned(),
                "3:30",
            ),
        ] {
            let text = first.trim_start_matches("intent(").trim_end_matches(')');
            assert_eq!(
                notes(&[("src/a.ts", &shows(first)), ("src/b.ts", &again)], ""),
                [note(
                    &MESSAGE_REPEATED,
                    &format!("src/a.ts:3:{column}  {text}"),
                    &format!("also at src/b.ts:{at}")
                )],
                "{first} and {again}"
            );
        }
    }

    #[test]
    fn messages_a_page_shows_alike_are_one_message() {
        let count = "intent(mf2`.input {$n :number}\n.match $n\none {{{$n}  item}}\n* {{{$n} items }}`, { n: 1 })";
        for (first, again) in [
            ("'Save changes'", "'Save  changes'"),
            ("'Save changes'", "`Save\n    changes`"),
            ("' Save changes'", "'Save changes '"),
            ("intent('Hi  {$n}  .', { n: 1 })", "intent('Hi {$n} . ', { n: 1 })"),
            (
                count,
                "intent(mf2`.input {$n :number}\n.match $n\none {{{$n} item}}\n* {{{$n}  items}}`, { n: 1 })",
            ),
        ] {
            let found = notes(&[("src/a.ts", &shows(first)), ("src/b.ts", &shows(again))], "");
            let reasons: Vec<&str> = found.iter().map(|note| note.0.as_str()).collect();
            assert_eq!(reasons, [MESSAGE_REPEATED.code], "{first} and {again}");
        }
        for (first, again) in [
            ("'Save changes'", "'Savechanges'"),
            // A page shows each of these as it is.
            ("'10 km'", "'10\u{a0}km'"),
            ("'10 km'", "'10\u{3000}km'"),
            ("'10 km'", "'10  \u{a0}km'"),
            (
                "intent('Hi\u{a0}{$n}', { n: 1 })",
                "intent('Hi\u{a0} {$n}', { n: 1 })",
            ),
            // A space beside a placeholder is shown.
            ("intent('Hi {$n}', { n: 1 })", "intent('Hi{$n}', { n: 1 })"),
            ("intent('{$n} left', { n: 1 })", "intent('{$n}left', { n: 1 })"),
            (count, "intent(mf2`.input {$n :number}\n.match $n\none {{{$n}item}}\n* {{{$n} items}}`, { n: 1 })"),
        ] {
            assert_eq!(
                notes(&[("src/a.ts", &shows(first)), ("src/b.ts", &shows(again))], ""),
                [],
                "{first} and {again}"
            );
        }
    }

    #[test]
    fn each_message_that_repeats_is_noted_once_in_the_order_of_the_sources() {
        let units = [
            (
                "src/a.ts",
                "export const one = () => intent('One')\nexport const two = () => intent('{$n} left', { n: 1 })\n",
            ),
            (
                "src/b.ts",
                "export const two = () => intent('{$n} left', { n: 2 })\nexport const one = () => intent('One')\nexport const three = () => intent('Three')\n",
            ),
            ("src/c.ts", "export const one = () => intent('One')\n"),
        ];
        assert_eq!(
            notes(&units, ""),
            [
                note(
                    &MESSAGE_REPEATED,
                    "src/a.ts:2:33  'One'",
                    "also at src/b.ts:3:33 and src/c.ts:2:33"
                ),
                note(
                    &MESSAGE_REPEATED,
                    "src/a.ts:3:33  '{$n} left'",
                    "also at src/b.ts:2:33"
                ),
            ]
        );
    }

    #[test]
    fn a_declaration_used_in_many_places_is_declared_once() {
        let app = "const search = mf2`Search`\nexport const label = () => intent(search)\nexport const hint = () => intent(search)\n";
        assert_eq!(notes(&[("src/app.ts", app)], ""), []);
    }

    #[test]
    fn messages_that_say_what_each_is_for_are_not_one_message() {
        let described = |what: &str| {
            format!(
                "/* @intlify {{ \"description\": \"{what}\" }} */\nexport const save = mf2`Open`\n"
            )
        };
        let (adjective, verb) = (described("A file that is open"), described("Opens a file"));
        let plain = "export const save = mf2`Open`\n";
        assert_eq!(
            notes(&[("src/a.ts", &adjective), ("src/b.ts", &verb)], ""),
            []
        );
        assert_eq!(
            notes(&[("src/a.ts", &adjective), ("src/b.ts", plain)], ""),
            []
        );
        // The same thing said of both leaves them one.
        assert_eq!(
            notes(&[("src/a.ts", &verb), ("src/b.ts", &verb)], ""),
            [note(
                &MESSAGE_REPEATED,
                "src/a.ts:3:21  mf2`Open`",
                "also at src/b.ts:3:21"
            )]
        );
    }

    #[test]
    fn a_text_that_is_repeated_and_kept_is_noted_for_what_is_kept_alone() {
        let kept = "kept at index.html:1:20";
        assert_eq!(
            notes(
                &[
                    ("src/a.ts", &shows("'Acme'")),
                    ("src/b.ts", &shows("'Acme'"))
                ],
                "<h1 translate=\"no\">Acme</h1>\n"
            ),
            [
                note(&TEXT_KEPT_ELSEWHERE, "src/a.ts:3:47  'Acme'", kept),
                note(&TEXT_KEPT_ELSEWHERE, "src/b.ts:3:47  'Acme'", kept),
            ]
        );
    }

    #[test]
    fn texts_are_compared_as_a_page_shows_them() {
        assert_eq!(collapsed("  Acme\n\t Mail "), "Acme Mail");
        assert_eq!(
            collapsed(" Acme\u{a0} Mail\u{3000}"),
            "Acme\u{a0} Mail\u{3000}"
        );
        assert_eq!(collapsed("Acme"), "Acme");
        assert_ne!(collapsed("Acme"), collapsed("acme"));
    }
}
