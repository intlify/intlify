// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! Each string of a unit that nothing decides about is asked about, unless it
//! reads as a name.
//!
//! A string is decided when it is a message, is kept as written, stops the
//! analysis where it is written, or is written where no reader sees a
//! string. Every expected string is spelled as the source spells it, and the
//! analysis is asked for the source its records point at.

mod support;

use intlify_authoring::{ByteRange, Detail, OccurrenceRole, Severity, UnitOutcome};
use intlify_authoring_js::{Grammar, JsAuthoringLimits, JsAuthoringProfile, UnitAnalysis};
use support::{declared, dom_profile, limits, records, source, try_analyze};

/// Analyze `text` with each string asked about.
fn ask_as(grammar: Grammar, text: &str) -> UnitAnalysis {
    ask_within(grammar, text, &limits())
}

/// Analyze `text` with each string asked about, within `limits`.
fn ask_within(grammar: Grammar, text: &str, limits: &JsAuthoringLimits) -> UnitAnalysis {
    let profile = dom_profile().with_text_check(true);
    try_analyze(grammar, text, &profile, limits).expect("no unit fails for what it is asked about")
}

/// Where the strings are that `text` asks about, and those it does not ask
/// about as each reads as a name, after checking that every warning asks and
/// nothing stops.
fn asked_and_not(grammar: Grammar, text: &str) -> [Vec<ByteRange>; 2] {
    let analysis = ask_as(grammar, text);
    let warned = analysis.diagnostics().iter().map(|diagnostic| {
        let detail = diagnostic.detail().map_or("", Detail::as_str);
        assert_eq!(detail, "text-undecided", "{text}");
        diagnostic.location().range().expect("a place in the unit")
    });
    [warned.collect(), analysis.unasked().to_vec()]
}

/// The strings of `text` that nothing decides about, whether it asks about
/// them or not.
fn undecided_as(grammar: Grammar, text: &str) -> Vec<String> {
    let mut undecided = asked_and_not(grammar, text).concat();
    undecided.sort_by_key(|range| (range.start(), range.end()));
    let parts = parts_of(text, &undecided).into_iter();
    parts.map(str::to_owned).collect()
}

/// The strings of `statement` in a function that nothing decides about.
fn undecided(statement: &str) -> Vec<String> {
    undecided_as(
        Grammar::JsModule,
        &source(&format!(
            "export function render(el, x, map, node) {{\n  {statement}\n}}\n"
        )),
    )
}

/// Check that each statement asks about the strings beside it, and say every
/// one that does not.
fn check(rows: &[(&str, &[&str])]) {
    let wrong: Vec<String> = rows
        .iter()
        .filter_map(|(statement, expected)| {
            let found = undecided(statement);
            (found != *expected).then(|| format!("{statement}: wanted {expected:?}, got {found:?}"))
        })
        .collect();
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn a_string_with_a_letter_is_asked_about_wherever_it_may_be_shown() {
    check(&[
        ("const a = 'Shown'", &["'Shown'"]),
        ("const a = ['One', 'Two']", &["'One'", "'Two'"]),
        ("const a = { title: 'Shown' }", &["'Shown'"]),
        ("return 'Shown'", &["'Shown'"]),
        ("x.push('Shown')", &["'Shown'"]),
        ("show('Shown')", &["'Shown'"]),
        ("el.append(node, make('Shown'))", &["'Shown'"]),
        ("el.title = 'Shown'", &["'Shown'"]),
        ("const a = x || 'Shown'", &["'Shown'"]),
        ("const a = 'Shown ' + x", &["'Shown '"]),
        ("const a = x - 'Shown'", &["'Shown'"]),
        ("const a = (y = 'Shown') => y", &["'Shown'"]),
        ("const a = class { label = 'Shown' }", &["'Shown'"]),
        // A letter of any script, and no letter at all.
        ("const a = '保存'", &["'保存'"]),
        ("const a = ['', ' ', '#', ', ', '×', '123', '\\n']", &[]),
    ]);
    // What a module gives another may be shown there.
    let exported = "export const label = 'Shown'\nexport default 'Default'\n";
    assert_eq!(
        undecided_as(Grammar::JsModule, exported),
        ["'Shown'", "'Default'"]
    );
}

/// The strings `statement`, in a function, asks about, and those it does not
/// as each reads as a name.
fn asked_and_not_of(statement: &str) -> [Vec<String>; 2] {
    let text = source(&format!(
        "export function render(el, x, map, node) {{\n  {statement}\n}}\n"
    ));
    asked_and_not(Grammar::JsModule, &text).map(|ranges| {
        let parts = parts_of(&text, &ranges).into_iter();
        parts.map(str::to_owned).collect()
    })
}

#[test]
fn a_string_that_reads_as_a_name_is_not_asked_about() {
    for string in [
        "'done'",
        "'user-id'",
        "'userId'",
        "'#fff'",
        "'#FFF'",
        "'./a.png'",
        "'/Users'",
        "'@media'",
        "'--Accent'",
        "'2fa'",
        "'3D'",
        "'a,b'",
        "'(none)'",
        "'[data-id]'",
        "'**/*.js'",
        "`(${x})Name`",
        "'loading...'",
        "'a<1'",
        "`a<${x}`",
        "`a<${x}/${x}/b`",
        "`done`",
        "`user-${x}`",
        "`${x}px`",
        "`${x}px${x}Em`",
        "`${x}${x}`.concat('done')",
        "html`done`",
        "String.raw`\\d+`",
        "String.raw`a\\x20b`",
        "html`\\xshown`",
    ] {
        let [asked, not] = asked_and_not_of(&format!("const a = {string}"));
        assert_eq!((asked.len(), not.len()), (0, 1), "{string}");
    }
}

#[test]
fn a_string_that_may_be_a_text_is_asked_about() {
    for string in [
        // A capital begins it.
        "'Save'",
        "'OK'",
        "'GET'",
        "`Save`",
        "`Hello-${x}`",
        "`${x}Items`",
        "`${x}${x}M`",
        "'(None)'",
        "'[Draft]'",
        "'*Required'",
        "'**(You)**'",
        "`${x}(Copy)`",
        "`(${x}Copy)`",
        // A space of any kind is in it.
        "'add item'",
        "' in '",
        "'done '",
        "'\\nname'",
        "'a\\tb'",
        "`a\\x20b`",
        "`${x} items`",
        "`${x}-${x} of`",
        "`user ${x}`",
        // It is not in ASCII.
        "'été'",
        "'保存'",
        "'loading…'",
        "'a\\u00a0b'",
        "`${x}°c`",
        "`a${x}—`",
        "'a\\ud800'",
        // It holds what looks like a tag, and is no markup.
        "'<unknown>'",
        "'a<b'",
        "`${x}</Card>`",
        "String.raw`<\\d><path>`",
        "`a<${x}b`",
        "`<${x}/b>`",
        "`a<${x}/${x}b>`",
    ] {
        let [asked, not] = asked_and_not_of(&format!("const a = {string}"));
        assert_eq!((asked.len(), not.len()), (1, 0), "{string}");
    }
}

#[test]
fn each_string_is_asked_about_by_what_it_is_alone() {
    let [asked, not] =
        asked_and_not_of("return x ? [`tab-${x ? 'One' : 'two'}`, 'three'] : 'Four'");
    assert_eq!(asked, ["'One'", "'Four'"]);
    assert_eq!(not, ["`tab-${x ? 'One' : 'two'}`", "'two'", "'three'"]);
}

#[test]
fn a_string_something_decides_is_not_told_with_those_not_asked_about() {
    for decided in [
        // It is a message, or kept as written, or no reader sees it there.
        "document.createElement('b').textContent = 'save'",
        "return intent('save')",
        "return noIntent('save', 'A mode')",
        "x.classList.add('save')",
        "if (x === 'save') return x",
    ] {
        assert_eq!(
            asked_and_not_of(decided).concat(),
            Vec::<String>::new(),
            "{decided}"
        );
    }
    let kept =
        source("/* @intlify { \"noIntent\": \"Modes\" } */\nconst MODES = ['dark', 'Light']\n");
    let analysis = ask_as(Grammar::JsModule, &kept);
    assert_eq!(analysis.unasked(), []);
    assert_eq!(
        parts_of(&kept, analysis.kept()[0].strings()),
        ["'dark'", "'Light'"]
    );
}

#[test]
fn a_profile_that_asks_about_no_string_tells_of_none() {
    let text = "export const MODES = ['dark', 'Light']\n";
    let analysis = try_analyze(Grammar::JsModule, text, &dom_profile(), &limits());
    assert_eq!(analysis.expect("it runs").unasked(), []);
}

#[test]
fn a_template_is_asked_about_once_for_the_text_it_holds() {
    check(&[
        (
            "const a = `Hello ${x}, and ${node}`",
            &["`Hello ${x}, and ${node}`"],
        ),
        ("const a = `Shown`", &["`Shown`"]),
        ("const a = `${x}-${node}`", &[]),
        ("const a = `${x} items`", &["`${x} items`"]),
        // A string it is given is a string of its own.
        ("const a = `${x ? 'Yes' : 'No'}`", &["'Yes'", "'No'"]),
        (
            "const a = `Hello ${'World'}`",
            &["`Hello ${'World'}`", "'World'"],
        ),
        ("const a = html`Shown`", &["`Shown`"]),
        // So is one that what makes the tag is given.
        ("const a = html('Shown')`${x}`", &["'Shown'"]),
        // A tag may read one that holds no string of the language.
        ("const a = html`\\xShown`", &["`\\xShown`"]),
    ]);
}

#[test]
fn a_lone_surrogate_is_no_letter() {
    // The parser spells one with the digits of its number.
    let surrogate = format!("{}uD800", '\\');
    check(&[
        (&format!("const a = ['{surrogate}']"), &[]),
        (&format!("const a = [`{surrogate}`]"), &[]),
        (
            &format!("const a = ['{surrogate} One', `{surrogate} Two`]"),
            &[&format!("'{surrogate} One'"), &format!("`{surrogate} Two`")],
        ),
    ]);
}

#[test]
fn a_string_given_to_a_call_in_a_place_that_holds_no_text_is_asked_about() {
    check(&[
        ("if (show('Shown') === x) return", &["'Shown'"]),
        (
            "if (show({ title: 'Shown' }) === 'yes') return",
            &["'Shown'"],
        ),
        ("if (show(...['Shown']) === 'yes') return", &["'Shown'"]),
        ("if (x.show('Shown') === 'yes') return", &["'Shown'"]),
        ("if (show?.('Shown') === 'yes') return", &["'Shown'"]),
        ("if (show`Shown` === 'yes') return", &["`Shown`"]),
        ("if (new Shown('Shown') === x) return", &["'Shown'"]),
        ("if ((x = 'Shown') === 'yes') return", &["'Shown'"]),
        ("switch (x) { case show('Shown'): return }", &["'Shown'"]),
        ("return map[show('Shown')]", &["'Shown'"]),
        ("return map.get(show('Shown'))", &["'Shown'"]),
        ("return { [show('Shown')]: 1 }", &["'Shown'"]),
        ("el.dataset.mode = show('Shown')", &["'Shown'"]),
        ("console.log(show('Shown'))", &["'Shown'"]),
        ("new Date(show('Shown'))", &["'Shown'"]),
        (
            "fetch('/api', { body: JSON.stringify({ title: 'Shown' }) })",
            &["'Shown'"],
        ),
        ("return import(`./${show('Shown')}.js`)", &["'Shown'"]),
        // One that holds none itself, there or anywhere.
        ("if (x.get('key') === 'yes') return", &[]),
    ]);
    let asking = "export async function* render(x) {\n  \
                  if ((await x('Awaited')) === 'yes') return\n  \
                  if ((yield 'Yielded') === 'yes') return\n}\n";
    assert_eq!(
        undecided_as(Grammar::JsModule, asking),
        ["'Awaited'", "'Yielded'"]
    );
}

#[test]
fn what_leads_to_a_value_is_a_place_of_its_own() {
    check(&[
        ("el.id = show('Shown') ? 'one' : 'other'", &["'Shown'"]),
        ("el.id = (show('Shown'), 'one')", &["'Shown'"]),
        ("if (x in show('Shown')) return", &["'Shown'"]),
        ("x[show('Shown')] = node", &["'Shown'"]),
        ("({ a: x = 'Shown' } = node)", &["'Shown'"]),
        // Nothing is made of a value that is only tested, or dropped.
        ("el.id = (x || 'one') ? 'two' : 'three'", &[]),
        ("el.id = ('one', 'two')", &[]),
    ]);
}

#[test]
fn a_value_made_of_what_is_written_holds_what_its_place_does() {
    check(&[
        ("el.id = x ? 'one' : (node ? 'two' : 'three')", &[]),
        ("el.id = x || 'one'", &[]),
        ("el.id = x ?? 'one'", &[]),
        ("el.id = x && 'one'", &[]),
        ("el.id = 'one-' + x + '-two'", &[]),
        ("el.id = `one-${x ? 'two' : 'three'}`", &[]),
        ("el.id = String.raw`one\\two`", &[]),
        ("el.id = ['one', 'two'][x]", &[]),
        ("el.id = { a: 'one', b: 'two' }[x]", &[]),
        ("el.id = { a: 'one' }.a", &[]),
        ("el.id = 'One'.toLowerCase()", &[]),
        ("el.id = ['one', 'two'].filter(Boolean).join('-and-')", &[]),
        ("el.id = ['one', 'two']?.join('-and-')", &[]),
        ("el.id = 'one'.concat('two', 'three')", &[]),
        ("el.id = x.replace('one', 'two')", &[]),
        ("el.id = x.replaceAll('one', 'two')", &[]),
        ("el.id = x.padStart(8, 'one')", &[]),
        ("el.id = x.padEnd(8, 'one')", &[]),
        ("el.id = (x, 'one')", &[]),
        ("new RegExp(['one', 'two'].join('|or|'))", &[]),
        ("console.log(...['one', ['two', { a: 'three' }]])", &[]),
        // The same forms anywhere else.
        (
            "const a = ['One', 'Two'].join(' and ')",
            &["'One'", "'Two'", "' and '"],
        ),
        ("const a = String.raw`One`", &["`One`"]),
        // A tag of the project's own may show what it is given.
        ("const String = x; el.id = String.raw`One`", &["`One`"]),
        ("el.id = x.raw`One`", &["`One`"]),
        ("el.id = String.dedent`One`", &["`One`"]),
    ]);
    let typed = "export async function render(el: HTMLElement) {\n  \
                 el.id = ('one' as string)\n  \
                 el.id = 'one' satisfies string\n  \
                 el.id = 'one'!\n  \
                 el.id = <string>'one'\n  \
                 el.id = await 'one'\n}\n";
    assert_eq!(undecided_as(Grammar::TsModule, typed), Vec::<String>::new());
}

#[test]
fn what_chooses_a_message_is_asked_about_and_the_message_is_not() {
    let text = source(
        "const one = mf2`One`\n\
         const two = mf2`Two`\n\
         export const pick = (show) => intent(show('Shown') ? one : two)\n",
    );
    assert_eq!(undecided_as(Grammar::JsModule, &text), ["'Shown'"]);
}

#[test]
fn a_message_and_what_is_kept_as_written_are_decided() {
    let text = source(
        "const greeting = mf2`Hello {$name}`\n\
         export function render(el, name) {\n  \
         const a = document.querySelector('#a')\n  \
         a.textContent = 'Localized'\n  \
         a.title = name ? 'One' : 'Other'\n  \
         el.textContent = intent('Explicit {$name}', { name })\n  \
         el.textContent = intent(greeting, { name })\n  \
         el.textContent = noIntent('Acme', 'The brand')\n  \
         el.textContent = noIntent(name ?? 'Nobody', 'A user name')\n}\n",
    );
    let analysis = ask_as(Grammar::JsModule, &text);
    assert_eq!(records(&analysis, &text, Severity::Warning), []);
    let messages = declared(&analysis)
        .iter()
        .filter(|(role, _)| *role == OccurrenceRole::UiLiteral)
        .count();
    assert_eq!(messages, 3);
}

#[test]
fn a_string_given_to_a_message_as_a_value_is_asked_about() {
    check(&[
        (
            "return intent('By {$field}', { field: 'Date' })",
            &["'Date'"],
        ),
        ("return intent('{$text}', { text: `Shown` })", &["`Shown`"]),
        (
            "return intent('By {$field}', { field: x ? 'Date' : 'Name' })",
            &["'Date'", "'Name'"],
        ),
        (
            "return intent('{$a} {$b}', { 'a': x, b: 'pcs ' + x })",
            &["'pcs '"],
        ),
        // A message or a value kept as written, given as a value, is decided.
        (
            "return intent('By {$field}', { field: intent('Date') })",
            &[],
        ),
        (
            "return intent('By {$name}', { name: noIntent('Ada', 'A name') })",
            &[],
        ),
        // So is one that no reader sees, by what it is given to.
        (
            "return intent('At {$at :date}', { at: new Date('2026-12-24T00:00Z') })",
            &[],
        ),
    ]);
}

#[test]
fn a_string_that_stops_where_it_is_written_is_not_asked_about_again() {
    let text = source(
        "export function render(el, name) {\n  \
         el.innerHTML = '<b>' + name + '</b>'\n  \
         el.textContent = 'Unproven'\n  \
         alert(`Hello ${name}`)\n  \
         const label = 'Label'\n  \
         el.textContent = label\n}\n",
    );
    let analysis = ask_as(Grammar::JsModule, &text);
    assert_eq!(analysis.outcome(), UnitOutcome::Blocked);
    let stops: Vec<String> = records(&analysis, &text, Severity::Error)
        .into_iter()
        .map(|(detail, _)| detail)
        .collect();
    assert_eq!(
        stops,
        [
            "markup-value",
            "receiver-unproven",
            "text-unfollowed",
            "sink-value-dynamic"
        ]
    );
    // Only the string the last one reads elsewhere is still undecided.
    assert_eq!(
        records(&analysis, &text, Severity::Warning),
        [("text-undecided".to_owned(), "'Label'".to_owned())]
    );
}

#[test]
fn asking_changes_nothing_a_unit_declares_and_stops_nothing() {
    let text = source(
        "const a = document.querySelector('#a')\na.textContent = 'Localized'\nconst b = 'Asked'\n",
    );
    let asking = ask_as(Grammar::JsModule, &text);
    let silent = try_analyze(Grammar::JsModule, &text, &dom_profile(), &limits()).unwrap();
    assert_eq!(asking.outcome(), UnitOutcome::Checked);
    assert_eq!(declared(&asking), declared(&silent));
    assert_eq!(asking.diagnostics().len(), 1);
    // A profile asks about nothing unless it is told to.
    assert!(silent.diagnostics().is_empty());
    assert!(!dom_profile().asks());
}

#[test]
fn the_name_of_a_module_and_a_directive_hold_no_text() {
    let text = "'use strict'\n\
                import page from './page'\n\
                import data from './data.json' with { type: 'json' }\n\
                import './side-effect'\n\
                export * from './all'\n\
                export { one as 'other name' } from './one'\n\
                export const lazy = () => import('./lazy')\n\
                export const pages = import.meta.glob('./pages/*.js', { import: 'default' })\n\
                export const old = require('./old')\n";
    assert_eq!(undecided_as(Grammar::JsModule, text), Vec::<String>::new());
}

#[test]
fn a_type_holds_no_text_and_a_value_beside_it_may() {
    let text = "type State = 'idle' | 'busy'\n\
                interface View { mode: 'dark' | 'light'; 'data-x': string }\n\
                declare module 'elsewhere' { const x: 'y' }\n\
                enum Kind { 'some name' = 1, Label = 'Shown' }\n\
                import old = require('./old')\n\
                export function render(state: 'idle' | 'busy' = 'idle'): `on${string}` {\n  \
                const modes = ['dark' as const, <'light'>'light']\n  \
                return modes satisfies ('dark' | 'light')[]\n}\n\
                namespace View { export const label = 'Named' }\n";
    assert_eq!(
        undecided_as(Grammar::TsModule, text),
        ["'Shown'", "'idle'", "'dark'", "'light'", "'Named'"]
    );
}

#[test]
fn what_a_value_is_compared_with_is_no_text() {
    check(&[
        ("if (x === 'idle') return", &[]),
        ("if ('idle' !== x) return", &[]),
        ("if (x == `idle`) return", &[]),
        ("if (x != 'idle') return", &[]),
        ("if (typeof x === 'string') return", &[]),
        ("if ('key' in x) return", &[]),
        ("if (x in { one: 'two' }) return", &[]),
        ("switch (x) { case 'idle': return 'Shown' }", &["'Shown'"]),
        ("x.includes('part')", &[]),
        ("x.startsWith('part')", &[]),
        ("x.endsWith('part')", &[]),
        ("x.indexOf('part')", &[]),
        ("x.lastIndexOf('part')", &[]),
        ("x.split(' and ')", &[]),
        ("x.match('part')", &[]),
        ("x.matchAll('part')", &[]),
        ("x.search('part')", &[]),
        ("/part/.test('part')", &[]),
        ("x.localeCompare('part', 'ja')", &[]),
        // What is put in the place of what is searched for may be shown.
        ("x.replace('part', 'Shown')", &["'Shown'"]),
        ("x.replaceAll('part', 'Shown')", &["'Shown'"]),
        ("x?.includes('part')", &[]),
        ("x['includes']('part')", &[]),
        (
            "if (x > 'a' || x < 'b' || x >= 'c' || x <= 'd') return",
            &[],
        ),
    ]);
}

#[test]
fn what_is_only_searched_is_no_text() {
    check(&[
        ("if (['one', 'two'].includes(x)) return", &[]),
        ("if (['one', 'two'].indexOf(x) < 0) return", &[]),
        ("if (['one', 'two'].lastIndexOf(x) < 0) return", &[]),
        ("if ('one two'.startsWith(x)) return", &[]),
        ("if ('one two'.endsWith(x)) return", &[]),
        ("if ('one two'.search(x) < 0) return", &[]),
        ("if ('one two'.localeCompare(x) < 0) return", &[]),
        ("return ['one', 'two'].indexOf(x)", &[]),
        ("return ['one', 'two'].lastIndexOf(x)", &[]),
        ("return 'one two'.search(x)", &[]),
        ("return 'one two'.localeCompare(x)", &[]),
        ("if ((x ? ['one'] : ['two', node]).includes(x)) return", &[]),
        // What it is made with is not.
        ("if (show('Shown').includes(x)) return", &["'Shown'"]),
        // Another method may give each one to what shows it.
        ("['One', 'Two'].forEach(x)", &["'One'", "'Two'"]),
        ("return 'One Two'.split(x)", &["'One Two'"]),
    ]);
}

#[test]
fn a_key_is_no_text() {
    check(&[
        (
            "const a = { 'some key': 1, [`k`]: 2, plain: 'Shown' }",
            &["'Shown'"],
        ),
        ("const a = x['some key']", &[]),
        ("x['some key'] = 'Shown'", &["'Shown'"]),
        ("map.get('key')", &[]),
        ("map.has('key')", &[]),
        ("map.delete('key')", &[]),
        ("localStorage.getItem('key')", &[]),
        ("localStorage.removeItem('key')", &[]),
        ("map.set('key', 'Shown')", &["'Shown'"]),
        ("localStorage.setItem('key', 'Shown')", &["'Shown'"]),
    ]);
}

#[test]
fn an_append_to_a_list_of_entries_names_what_it_puts_there() {
    check(&[
        ("new FormData().append('key', 'Shown')", &["'Shown'"]),
        (
            "const a = new FormData(); a.append('key', 'Shown')",
            &["'Shown'"],
        ),
        (
            "const a = new FormData(el); a.append('key', node, 'Shown')",
            &["'Shown'"],
        ),
        ("let a = new URLSearchParams(x); a.append('key', x)", &[]),
        ("const a = new window.Headers(); a.append('key', x)", &[]),
        ("const a = (new Headers()); (a).append('key', x)", &[]),
        ("x.searchParams.append('key', x)", &[]),
        ("x.headers.append('key', x)", &[]),
        // It is known wherever it is declared.
        (
            "const add = () => a.append('key', x); const a = new FormData()",
            &[],
        ),
        (
            "const add = () => { const a = new FormData(); a.append('key', x) }",
            &[],
        ),
    ]);
}

#[test]
fn an_append_to_what_may_be_an_element_may_show_each_argument() {
    check(&[
        ("x.append('See also: ', node)", &["'See also: '"]),
        ("x.append('See also: ', ...node)", &["'See also: '"]),
        ("el.shadowRoot.append(`One ${x}`, node)", &["`One ${x}`"]),
        ("this.append('One', node, 'Two')", &["'One'", "'Two'"]),
        ("show().append('One', node)", &["'One'"]),
        (
            "const a = new DocumentFragment(); a.append('One', node)",
            &["'One'"],
        ),
        // A variable that may hold something else by then.
        (
            "let a = new FormData(); a = x; a.append('One', node)",
            &["'One'"],
        ),
        // A name of the project's own, and what is taken out of a list.
        (
            "const FormData = x; new FormData().append('One', node)",
            &["'One'"],
        ),
        (
            "const { a } = new FormData(); a.append('One', node)",
            &["'One'"],
        ),
    ]);
}

#[test]
fn a_selector_a_tag_and_an_event_are_no_text() {
    check(&[
        ("x.querySelector('main p')", &[]),
        ("x.querySelectorAll('main p')", &[]),
        ("x.getElementById('main')", &[]),
        ("x.getElementsByClassName('main')", &[]),
        ("x.getElementsByName('main')", &[]),
        ("x.getElementsByTagName('main')", &[]),
        ("x.getElementsByTagNameNS('ns', 'main')", &[]),
        ("el.closest('main')", &[]),
        ("el.matches('main')", &[]),
        ("document.createElement('main')", &[]),
        ("document.createElementNS('ns', 'svg')", &[]),
        ("el.attachShadow({ mode: 'open' })", &[]),
        ("el.removeEventListener('click', x)", &[]),
        ("el.dispatchEvent(new Event('change'))", &[]),
        (
            "new CustomEvent('change', { detail: 'Shown' })",
            &["'Shown'"],
        ),
        ("new KeyboardEvent('keydown')", &[]),
        ("addEventListener('click', x)", &[]),
        ("removeEventListener('click', x)", &[]),
        ("customElements.define('my-element', x)", &[]),
        ("customElements.whenDefined('my-element')", &[]),
        // The same names of the project's own are functions like any other.
        ("x.define('Shown', node)", &["'Shown'"]),
        ("const KeyEvent = x; new KeyEvent('Shown')", &["'Shown'"]),
        (
            "const addEventListener = x; addEventListener('Shown')",
            &["'Shown'"],
        ),
        // A function given to one holds code of its own.
        (
            "el.addEventListener('click', () => { x = 'Shown' })",
            &["'Shown'"],
        ),
        (
            "el.addEventListener('click', function () { return 'Shown' })",
            &["'Shown'"],
        ),
    ]);
}

#[test]
fn a_class_and_an_attribute_that_holds_no_text_are_no_text() {
    check(&[
        ("el.classList.add('one', 'two')", &[]),
        ("el.classList.remove('one')", &[]),
        ("el.classList.toggle('one', x)", &[]),
        ("el.classList.contains('one')", &[]),
        ("el.classList.replace('one', 'two')", &[]),
        ("const { classList } = el; classList.add('one')", &[]),
        ("el['classList'].add('one')", &[]),
        ("el.getAttribute('title')", &[]),
        ("el.hasAttribute('title')", &[]),
        ("el.removeAttribute('title')", &[]),
        ("el.toggleAttribute('hidden', x)", &[]),
        ("el.setAttribute('class', 'one')", &[]),
        ("el.setAttribute('ROLE', 'button')", &[]),
        ("el.setAttribute('data-mode', 'dark')", &[]),
        ("el.setAttribute('aria-expanded', 'true')", &[]),
        ("el.setAttribute('aria-labelledby', 'title')", &[]),
        ("el.setAttributeNS('ns', 'xlink:href', x)", &[]),
        ("el.setAttributeNS('ns', 'class', 'one')", &[]),
        ("el.setAttributeNS('ns', 'label', 'Shown')", &["'Shown'"]),
        ("el.setAttributeNS('class', x, 'Shown')", &["'Shown'"]),
        // Another attribute, one that is misspelt, or one named at run time,
        // may hold text.
        ("el.setAttribute('label', 'Shown')", &["'Shown'"]),
        ("el.setAttribute('aria-labl', 'Shown')", &["'Shown'"]),
        ("el.setAttribute(x, 'Shown')", &["'Shown'"]),
        // `add` of anything but a class list.
        ("x.add('Shown')", &["'Shown'"]),
        ("x.names.add('Shown')", &["'Shown'"]),
    ]);
}

#[test]
fn a_property_that_holds_no_text_is_no_text() {
    check(&[
        ("el.className = 'one two'", &[]),
        ("el.id = 'main'", &[]),
        ("el.type = 'button'", &[]),
        ("el.href = '/docs'", &[]),
        ("el.src = '/logo.svg'", &[]),
        ("el.name = 'field'", &[]),
        ("el.htmlFor = 'field'", &[]),
        ("el.role = 'button'", &[]),
        ("el.rel = 'noopener'", &[]),
        ("el.target = '_blank'", &[]),
        ("el.method = 'post'", &[]),
        ("el.action = '/send'", &[]),
        ("document.documentElement.lang = 'en'", &[]),
        ("el.dir = 'ltr'", &[]),
        ("el.sandbox = 'allow-forms allow-scripts'", &[]),
        ("el.srcset = 'a.png 1x, b.png 2x'", &[]),
        ("el.style.color = 'red'", &[]),
        ("el.style['color'] = 'red'", &[]),
        ("el.style = 'color: red'", &[]),
        ("el.style.setProperty('color', 'red')", &[]),
        ("el.style.removeProperty('color')", &[]),
        ("getComputedStyle(el).getPropertyValue('color')", &[]),
        ("const { style } = el; style.color = 'red'", &[]),
        ("el['className'] = 'one'", &[]),
        ("el['label'] = 'Shown'", &["'Shown'"]),
        ("el.dataset.mode = 'dark'", &[]),
        ("el.href = x ? '/docs' : '/help'", &[]),
        ("el.value = 'Shown'", &["'Shown'"]),
        ("x.label = 'Shown'", &["'Shown'"]),
        ("x.transform = 'Shown'", &["'Shown'"]),
    ]);
}

#[test]
fn a_url_a_format_and_what_only_a_developer_reads_are_no_text() {
    check(&[
        (
            "fetch('/api', { method: 'POST', headers: { accept: 'text/html' } })",
            &[],
        ),
        ("new URL('./logo.svg', x)", &[]),
        ("new URLSearchParams({ q: 'part' })", &[]),
        ("new Request('/api')", &[]),
        ("new WebSocket('wss://example.com')", &[]),
        ("new Intl.NumberFormat('en', { style: 'percent' })", &[]),
        ("Intl.getCanonicalLocales('EN-us')", &[]),
        ("x.toLocaleString('en')", &[]),
        ("x.toLocaleDateString('en', { month: 'long' })", &[]),
        ("x.toLocaleTimeString('en')", &[]),
        ("x.toLocaleUpperCase('tr')", &[]),
        ("new RegExp('part', 'gu')", &[]),
        ("new Date('January 1, 2024')", &[]),
        ("console.log('debug', { state: 'idle' })", &[]),
        ("console.error(`failed ${x}`)", &[]),
        ("throw new Error('not reached')", &[]),
        ("throw TypeError('not reached')", &[]),
        ("throw new AggregateError([], 'not reached')", &[]),
        ("new Headers({ accept: 'text/html' })", &[]),
        ("new EventSource('/events')", &[]),
        (
            "new Worker(new URL('./count.ts', x), { type: 'module' })",
            &[],
        ),
        ("new SharedWorker('/count.js', 'count')", &[]),
        (
            "navigator.serviceWorker.register('/sw.js', { type: 'module' })",
            &[],
        ),
        ("x.register('/sw.js')", &["'/sw.js'"]),
        ("x.toLocaleLowerCase('tr')", &[]),
        // A function given to one holds code of its own.
        ("fetch('/api', { body: () => 'Shown' })", &["'Shown'"]),
        ("console.log(class { a = 'Shown' })", &["'Shown'"]),
        // A global is a property of the global object.
        ("window.fetch('/api')", &[]),
        ("open('/docs', '_blank')", &[]),
        ("location.assign('/docs')", &[]),
        ("window.location.assign('/docs')", &[]),
        ("globalThis.console.log('debug')", &[]),
        ("new self.URL('/docs', x)", &[]),
        ("x.fetch('Shown')", &["'Shown'"]),
        ("api.fetch('Shown')", &["'Shown'"]),
        ("x.open('Shown')", &["'Shown'"]),
        ("x.assign('Shown')", &["'Shown'"]),
        ("new x.Toast('Shown')", &["'Shown'"]),
        ("const window = x; window.fetch('Shown')", &["'Shown'"]),
        // The same names of the project's own are functions like any other.
        ("const fetch = (y) => y; fetch('Shown')", &["'Shown'"]),
        ("const console = x; console.log('Shown')", &["'Shown'"]),
    ]);
}

#[test]
fn where_something_is_inserted_is_no_text() {
    let text = source(
        "export function render(el, node) {\n  \
         el.insertAdjacentText('beforeend', intent('One'))\n  \
         el.insertAdjacentHTML('beforeend', noIntent(node, 'Its own markup'))\n  \
         el.insertAdjacentElement('beforeend', node)\n}\n",
    );
    assert_eq!(undecided_as(Grammar::JsModule, &text), Vec::<String>::new());
}

#[test]
fn what_an_error_of_the_projects_own_passes_on_is_for_a_developer() {
    check(&[
        (
            "class A extends Error { constructor() { super('One') } }",
            &[],
        ),
        (
            "class A extends window.TypeError { constructor() { (() => super('One'))() } }",
            &[],
        ),
        (
            "class A extends CustomEvent { constructor() { super('a', { detail: 'Shown' }) } }",
            &["'Shown'"],
        ),
        // Another class may show it, and so may one written in an error's.
        (
            "class A extends x { constructor() { super('Shown') } }",
            &["'Shown'"],
        ),
        ("class A { constructor() { show('Shown') } }", &["'Shown'"]),
        (
            "class A extends Error { constructor() { \
             super(new (class extends x { constructor() { super('Shown') } })()) } }",
            &["'Shown'"],
        ),
        (
            "class A extends Error { constructor() { \
             new (class extends x {})(); super('One') } }",
            &[],
        ),
    ]);
}

#[test]
fn what_an_error_says_is_for_a_developer_however_it_is_made() {
    for name in [
        "AggregateError",
        "Error",
        "EvalError",
        "RangeError",
        "ReferenceError",
        "SyntaxError",
        "TypeError",
        "URIError",
    ] {
        for statement in [
            format!("throw new {name}('m')"),
            format!("throw {name}('m')"),
        ] {
            assert_eq!(undecided(&statement), Vec::<String>::new(), "{statement}");
        }
    }
    check(&[("throw new DOMException('m', 'AbortError')", &[])]);
}

#[test]
fn each_attribute_that_holds_no_text_takes_any_value() {
    for name in [
        "action",
        "class",
        "d",
        "dir",
        "for",
        "href",
        "id",
        "lang",
        "method",
        "name",
        "points",
        "rel",
        "role",
        "sandbox",
        "src",
        "srcset",
        "style",
        "target",
        "transform",
        "type",
    ] {
        let statement = format!("el.setAttribute('{name}', 'M3 4 h5')");
        assert_eq!(undecided(&statement), Vec::<String>::new(), "{statement}");
    }
    check(&[
        ("el.getAttributeNS('ns', 'title')", &[]),
        ("el.hasAttributeNS('ns', 'title')", &[]),
        ("el.removeAttributeNS('ns', 'title')", &[]),
    ]);
}

#[test]
fn an_append_of_an_import_may_show_each_argument() {
    let text = "import * as list from 'elsewhere'\n\
                export function render() {\n  \
                list.append('key', 'Two')\n  \
                list.append('key', 'Three', 'file')\n  \
                list.append('One')\n  \
                list.append('A', 'B', 'C', 'D')\n}\n";
    assert_eq!(
        undecided_as(Grammar::JsModule, text),
        ["'key'", "'Two'", "'key'", "'Three'", "'file'", "'One'", "'A'", "'B'", "'C'", "'D'"]
    );
}

#[test]
fn a_value_that_the_unit_declares_by_the_name_of_an_import_is_its_own() {
    let asked = |declared: &str| {
        let text = format!(
            "import {{ list }} from 'elsewhere'\n{declared}\n\
             export function render() {{\n  list.append('key', 'Two')\n}}\n"
        );
        undecided_as(Grammar::TsModule, &text)
    };
    assert_eq!(asked(""), ["'key'", "'Two'"]);
    assert_eq!(asked("interface list {}"), ["'key'", "'Two'"]);
    assert_eq!(asked("const list = new FormData()"), ["'Two'"]);
}

#[test]
fn a_function_of_a_module_that_takes_no_text_is_given_none() {
    let text = "import { createLocalizer, other as renamed } from 'fixture-runtime'\n\
                import { create } from 'elsewhere'\n\
                export async function start() {\n  \
                renamed('system')\n  \
                create('Shown')\n  \
                return createLocalizer({ locale: 'en', timeZone: 'Asia/Tokyo' })\n}\n";
    let profile = dom_profile()
        .with_text_check(true)
        .with_silent_modules(["fixture-runtime"]);
    let analysis = try_analyze(Grammar::JsModule, text, &profile, &limits()).unwrap();
    assert_eq!(
        records(&analysis, text, Severity::Warning),
        [("text-undecided".to_owned(), "'Shown'".to_owned())]
    );
    // One that the unit declares by the name of such a function is another.
    for (declared, asked) in [
        ("interface show {}", &[][..]),
        ("function show(text: string) {}", &["'Shown'"]),
    ] {
        let text = format!("import {{ show }} from 'fixture-runtime'\n{declared}\nshow('Shown')\n");
        let analysis = try_analyze(Grammar::TsModule, &text, &profile, &limits()).unwrap();
        let found = records(&analysis, &text, Severity::Warning).into_iter();
        let found: Vec<String> = found.map(|(_, text)| text).collect();
        assert_eq!(found, asked, "{declared}");
    }
}

#[test]
fn a_module_that_takes_no_text_is_known_however_it_is_read() {
    let silent = |text: &str| {
        let profile = dom_profile()
            .with_text_check(true)
            .with_silent_modules(["fixture-runtime"]);
        let analysis = try_analyze(Grammar::JsModule, text, &profile, &limits()).unwrap();
        records(&analysis, text, Severity::Warning)
            .into_iter()
            .map(|(_, asked)| asked)
            .collect::<Vec<_>>()
    };
    for text in [
        "import * as runtime from 'fixture-runtime'\nruntime.create({ locale: 'en' })\n",
        "import runtime from 'fixture-runtime'\nruntime('en')\n",
        "const { create } = await import('fixture-runtime')\ncreate('en')\n",
        "const { create: make } = (await import('fixture-runtime'))\nmake('en')\n",
        "const runtime = await import('fixture-runtime')\nruntime.create('en')\n",
        "const start = () => create('en')\nconst { create } = await import('fixture-runtime')\n",
        "const { other, ...more } = await import('fixture-runtime')\nmore.create('en')\n",
    ] {
        assert_eq!(silent(text), Vec::<String>::new(), "{text}");
    }
    // The name of an intrinsic is no function of it, and is given text.
    for text in [
        "import { intent } from 'fixture-runtime'\nintent('Shown')\n",
        "import { create, intent as show } from 'fixture-runtime'\ncreate('en')\nshow('Shown')\n",
        "import { 'mf2' as show } from 'fixture-runtime'\nshow('Shown')\n",
        "import * as runtime from 'fixture-runtime'\nruntime.create('en')\nruntime.intent('Shown')\n",
        "import runtime from 'fixture-runtime'\nruntime['noIntent']('Shown')\n",
        "const { create, intent } = await import('fixture-runtime')\ncreate('en')\nintent('Shown')\n",
        "const { 'intent': show } = await import('fixture-runtime')\nshow('Shown')\n",
        "const runtime = await import('fixture-runtime')\nruntime.intent('Shown')\n",
    ] {
        assert_eq!(silent(text), ["'Shown'"], "{text}");
    }
    for text in [
        "const { create } = await import('elsewhere')\ncreate('Shown')\n",
        "const { create } = import('fixture-runtime')\ncreate('Shown')\n",
        "let { create } = await import('fixture-runtime')\ncreate = x\ncreate('Shown')\n",
        "const { create = alert } = await import('fixture-runtime')\ncreate('Shown')\n",
        "const [create] = await import('fixture-runtime')\ncreate('Shown')\n",
        "const x = 1\ncreate('Shown')\n",
    ] {
        assert_eq!(silent(text), ["'Shown'"], "{text}");
    }
}

#[test]
fn what_is_under_import_meta_takes_no_text() {
    let text = "import.meta.hot?.accept('./counter.js', (next) => { next.label = 'Shown' })\n\
                import.meta.hot.on('event', console.log)\n\
                import.meta.glob('./pages/*.js')\n";
    assert_eq!(undecided_as(Grammar::JsModule, text), ["'Shown'"]);
}

#[test]
fn an_annotation_keeps_the_strings_of_its_statement_alone() {
    let kept = r#"/* @intlify { "noIntent": "Names of modes" } */"#;
    let text = format!(
        "{kept}\nexport const MODES = ['dark', 'light', `${{1}} system`]\n\
         const other = 'Asked'\n\
         export function render(x) {{\n  \
         {kept}\n  const mode = x ?? 'dark'\n  \
         {kept}\n  const table = {{ a: 'dark', b: () => 'In a function', c: class {{ d = 'In a class' }}, d: (e = 'A default') => e, f: 'light' }}\n  \
         {kept}\n  if (x) {{\n    x = 'In a block'\n  }} else x = 'dark'\n  \
         return 'Asked too'\n}}\n"
    );
    // A statement of a block is a statement of its own, and one written
    // without a block is a part of the one it is in.
    assert_eq!(
        undecided_as(Grammar::JsModule, &text),
        [
            "'Asked'",
            "'In a function'",
            "'In a class'",
            "'A default'",
            "'In a block'",
            "'Asked too'"
        ]
    );
}

/// The part of `text` at `range`.
fn part_of(text: &str, range: ByteRange) -> &str {
    let at = |offset| usize::try_from(offset).expect("a small unit");
    &text[at(range.start())..at(range.end())]
}

/// The parts of `text` at `ranges`.
fn parts_of<'t>(text: &'t str, ranges: &[ByteRange]) -> Vec<&'t str> {
    ranges.iter().map(|range| part_of(text, *range)).collect()
}

#[test]
fn what_each_annotation_keeps_is_said_with_its_reason() {
    let text = source(
        "/* @intlify { \"noIntent\": \"Names of modes\" } */\n\
         const MODES = { a: 'dark', b: '#', c: 'light', d: () => 'In a function' }\n\
         /* @intlify { \"noIntent\": \"An icon\" } */\n\
         const save = { icon: 'disk', label: intent('Save'), hint: mf2`Save it` }\n\
         /* @intlify { \"noIntent\": \"The size\" } */\n\
         const size = { ['size']: intent('Small'), more: () => intent('In a function') }\n\
         /* @intlify { \"noIntent\": \"Nothing here\" } */\n\
         const none = document.querySelector('main')\n",
    );
    // It is said whether the other strings are asked about or not.
    for asks in [true, false] {
        let profile = dom_profile().with_text_check(asks);
        let analysis = try_analyze(Grammar::JsModule, &text, &profile, &limits()).unwrap();
        let kept: Vec<(Vec<&str>, &str)> = analysis
            .kept()
            .iter()
            .map(|kept| (parts_of(&text, kept.strings()), kept.reason()))
            .collect();
        assert_eq!(
            kept,
            [
                (vec!["'dark'", "'light'"], "Names of modes"),
                (vec!["'disk'"], "An icon"),
                // They keep no string that is asked about, and are there.
                (vec![], "The size"),
                (vec![], "Nothing here"),
            ]
        );
        assert_eq!(analysis.diagnostics().len(), usize::from(asks));
    }
}

/// The text of each string `text` keeps as written, and what is listed as
/// kept, under a profile that asks about the others or not.
fn kept_texts(text: &str, asks: bool) -> Vec<(String, String)> {
    let profile = dom_profile().with_text_check(asks);
    let analysis = try_analyze(Grammar::JsModule, text, &profile, &limits()).unwrap();
    analysis
        .kept_texts()
        .iter()
        .map(|kept| {
            let range = kept.range();
            let at = |offset| usize::try_from(offset).expect("a small unit");
            (
                kept.text().to_owned(),
                text[at(range.start())..at(range.end())].to_owned(),
            )
        })
        .collect()
}

#[test]
fn the_text_of_each_string_kept_is_said_as_the_program_holds_it() {
    let text = source(
        "export const brand = noIntent('Acme\\u0020Mail', 'The brand')\n\
         /* @intlify { \"noIntent\": \"Names of modes\" } */\n\
         const MODES = ['dark', `light`, '#', `${brand} mode`, document.querySelector('main')]\n\
         /* @intlify { \"noIntent\": \"What no character spells\" } */\n\
         const BROKEN = ['a\\uD800', `a\\uD800`]\n\
         const other = 'Asked'\n",
    );
    // It is said whether the other strings are asked about or not.
    for asks in [true, false] {
        assert_eq!(
            kept_texts(&text, asks),
            [
                (
                    "Acme Mail".to_owned(),
                    "noIntent('Acme\\u0020Mail', 'The brand')".to_owned()
                ),
                ("dark".to_owned(), "'dark'".to_owned()),
                ("light".to_owned(), "`light`".to_owned()),
            ]
        );
    }
}

#[test]
fn a_text_no_intent_keeps_is_listed_as_the_innermost_call_that_does() {
    let inner = "noIntent('Inner', 'A name')";
    let outer = format!("noIntent([{inner}, x ? 'One' : 'Other'], 'Names')");
    let text = source(&format!("export const names = (x) => {outer}\n"));
    assert_eq!(
        kept_texts(&text, false),
        [
            ("Inner".to_owned(), inner.to_owned()),
            ("One".to_owned(), outer.clone()),
            ("Other".to_owned(), outer),
        ]
    );
}

#[test]
fn what_no_intent_keeps_is_every_string_its_value_may_be() {
    let text = source(
        "export const show = (x, map) => [\n  \
         noIntent(x ? 'One' : 'Other', 'A name'),\n  \
         noIntent(map.get('key') ?? 'Nobody', 'A user name'),\n  \
         noIntent(() => 'In a function', 'A name'),\n  \
         noIntent(`Hello ${x}`, 'A name'),\n  \
         x === noIntent('compared', 'A name'),\n]\n",
    );
    let kept: Vec<String> = kept_texts(&text, false)
        .into_iter()
        .map(|(kept, _)| kept)
        .collect();
    assert_eq!(kept, ["One", "Other", "Nobody", "In a function"]);
}

/// The texts kept where `value` is kept by an annotation, and where it is by
/// `noIntent()`.
fn kept_both_ways(value: &str) -> [Vec<String>; 2] {
    let annotated = format!(
        "export const keep = (x, find) => {{\n  /* @intlify {{ \"noIntent\": \"A line of a log\" }} */\n  const line = {value}\n  return line\n}}\n"
    );
    let given = format!("export const keep = (x, find) => noIntent({value}, 'A line of a log')\n");
    [annotated, given].map(|body| {
        let texts = kept_texts(&source(&body), false).into_iter();
        texts.map(|(text, _)| text).collect()
    })
}

#[test]
fn a_part_of_a_text_is_not_a_text_that_is_kept() {
    let none: [&str; 0] = [];
    for value in [
        "'Page ' + x",
        "x + ' done'",
        "'Total: ' + x + ' done'",
        "`${x ? 'One' : 'Two'} left`",
        "['Page', x].join(' of ')",
        "'Page '.concat(x, ' done')",
        "'{x} left'.replace('{x}', 'One')",
        "'Page'.padEnd(x, 'of')",
        "x ? 'Page ' + x : x",
        "'Page ' + (x ?? 'one')",
        "'Page ' + find('Search')",
        "x.map(() => 'One').join(' of ')",
        "[() => x, 'One'].join(' of ')",
    ] {
        assert_eq!(kept_both_ways(value), [none, none], "{value}");
    }
    for (value, expected) in [
        ("'Page'", &["Page"][..]),
        ("x ? 'One' : 'Two'", &["One", "Two"]),
        ("x === 'compared' ? 'One' : x", &["One"]),
        ("x - 1 || 'One'", &["One"]),
        ("['One', 'Two'].length - x", &["One", "Two"]),
        ("[{ name: 'One' }, 'Two']", &["One", "Two"]),
        ("String.raw`One`", &["One"]),
        ("String.raw`One\\ntwo`", &["One\\ntwo"]),
        // One that is kept is whole, whatever it is joined to.
        ("'By ' + noIntent('Acme', 'The brand')", &["Acme"]),
        // What comes after a text that is joined is not joined to it.
        ("['By ' + x, 'Two']", &["Two"]),
    ] {
        assert_eq!(kept_both_ways(value), [expected, expected], "{value}");
    }
}

#[test]
fn a_text_a_function_keeps_is_whole_whatever_is_made_of_what_it_gives() {
    let keeps =
        "/* @intlify { \"noIntent\": \"The brand\" } */\n const brand = 'Acme'\n return brand";
    for value in [
        format!("x.map((each) => {{ {keeps} }})"),
        format!("x.map((each) => {{ {keeps} }}).join(' ')"),
        format!("'By ' + find(function () {{ {keeps} }})"),
        format!("`By ${{find(() => {{ {keeps} }})}}`"),
        format!("'By ' + new (class {{ name() {{ {keeps} }} }})().name()"),
    ] {
        let body = format!("export const shown = (x, find) => {value}\n");
        let texts = kept_texts(&source(&body), false).into_iter();
        let texts: Vec<String> = texts.map(|(text, _)| text).collect();
        assert_eq!(texts, ["Acme"], "{value}");
    }
}

#[test]
fn what_a_kept_value_is_made_from_is_not_kept_with_it() {
    let none: [&str; 0] = [];
    for value in [
        "find('Search')",
        "find('Search').name",
        "find(x, ['Search'])",
        "new x('Search')",
        "find`Search`",
    ] {
        // An annotation keeps each string of its statement.
        assert_eq!(kept_both_ways(value), [&["Search"][..], &none], "{value}");
    }
    // A tag is given what the escapes of its text stand for.
    let given = kept_both_ways("find`One\\ntwo`");
    assert_eq!(given, [&["One\ntwo"][..], &none]);
}

#[test]
fn a_string_that_stops_the_analysis_is_not_kept_with_the_others() {
    let text = source(
        "/* @intlify { \"noIntent\": \"Names of modes\" } */\n\
         const MODES = [alert('Dark mode'), 'dark', 'light', alert('Light mode')]\n",
    );
    let analysis = ask_as(Grammar::JsModule, &text);
    assert_eq!(
        records(&analysis, &text, Severity::Error),
        [
            ("text-unfollowed".to_owned(), "'Dark mode'".to_owned()),
            ("text-unfollowed".to_owned(), "'Light mode'".to_owned()),
        ]
    );
    let [kept] = analysis.kept() else {
        panic!("one annotation keeps strings: {:?}", analysis.kept());
    };
    assert_eq!(parts_of(&text, kept.strings()), ["'dark'", "'light'"]);
    let texts: Vec<String> = kept_texts(&text, true)
        .into_iter()
        .map(|(kept, _)| kept)
        .collect();
    assert_eq!(texts, ["dark", "light"]);
}

#[test]
fn what_is_given_to_an_intrinsic_that_stops_is_not_asked_about_too() {
    let text = source(
        "export const show = () => intent?.('Shown')\n\
         export const keep = (x) => noIntent?.(x ?? 'Kept', 'A brand')\n",
    );
    let analysis = ask_as(Grammar::JsModule, &text);
    let stops = records(&analysis, &text, Severity::Error);
    assert_eq!(
        stops,
        ["intent", "noIntent"]
            .map(|name| ("intrinsic-use-unsupported".to_owned(), name.to_owned()))
    );
    assert_eq!(records(&analysis, &text, Severity::Warning), []);
}

#[test]
fn an_annotation_may_keep_strings_and_describe_the_message_beside_them() {
    let text = source(
        "/* @intlify { \"noIntent\": \"The name of an icon\", \"description\": \"A button\" } */\n\
         export const save = { icon: 'disk', label: intent('Save') }\n",
    );
    assert_eq!(undecided_as(Grammar::JsModule, &text), Vec::<String>::new());
    let analysis = ask_as(Grammar::JsModule, &text);
    let [save] = analysis.inspection_facts().declarations() else {
        panic!("one message");
    };
    let description = save.projection().description.as_ref();
    assert_eq!(
        description.map(intlify_authoring::NonemptyText::as_str),
        Some("A button")
    );
}

#[test]
fn an_annotation_keeps_strings_where_a_profile_declares_nothing() {
    let text = "/* @intlify { \"noIntent\": \"The name of a state\" } */\n\
                export const state = 'idle'\n\
                export const other = 'Busy'\n";
    let profile = JsAuthoringProfile::new().with_text_check(true);
    let analysis = try_analyze(Grammar::JsModule, text, &profile, &limits()).unwrap();
    assert_eq!(
        records(&analysis, text, Severity::Warning),
        [("text-undecided".to_owned(), "'Busy'".to_owned())]
    );
}

#[test]
fn an_annotation_that_is_refused_keeps_nothing() {
    let text = "const a = document.querySelector('#a')\n\
                /* @intlify { \"noIntent\": \"The brand\" } */\n\
                render(a.textContent = 'Acme', 'Other')\n";
    let analysis = ask_as(Grammar::JsModule, text);
    assert_eq!(
        records(&analysis, text, Severity::Error),
        [(
            "metadata-keeps-message".to_owned(),
            "/* @intlify { \"noIntent\": \"The brand\" } */".to_owned()
        )]
    );
    assert_eq!(
        records(&analysis, text, Severity::Warning),
        [("text-undecided".to_owned(), "'Other'".to_owned())]
    );
}

/// What a unit that lists the strings `'One'`, `'Two'` and `'Three'` after
/// `before` is warned of, where it may have `most` records.
fn warned_within(before: &str, most: u64) -> Vec<(String, String)> {
    let text = source(&format!(
        "{before}export const labels = ['One', 'Two', 'Three']\n"
    ));
    let mut limits = limits();
    limits.authoring.diagnostics = most;
    let analysis = ask_within(Grammar::JsModule, &text, &limits);
    records(&analysis, &text, Severity::Warning)
}

#[test]
fn a_unit_lists_no_more_strings_than_it_has_records_left() {
    let one = |detail: &str, asked: &str| (detail.to_owned(), asked.to_owned());
    // Where not all fit, one record stands for those not listed.
    assert_eq!(
        warned_within("", 1),
        [one("text-undecided-rest", "'One', 'Two', 'Three'")]
    );
    assert_eq!(
        warned_within("", 2),
        [
            one("text-undecided", "'One'"),
            one("text-undecided-rest", "'Two', 'Three'")
        ]
    );
    assert_eq!(
        warned_within("", 3),
        ["'One'", "'Two'", "'Three'"].map(|asked| one("text-undecided", asked))
    );
}

#[test]
fn what_stops_a_unit_takes_its_records_before_the_strings_do() {
    assert_eq!(
        warned_within("export const show = () => intent?.('Shown')\n", 3),
        [
            ("text-undecided".to_owned(), "'One'".to_owned()),
            (
                "text-undecided-rest".to_owned(),
                "'Two', 'Three'".to_owned()
            )
        ]
    );
}

#[test]
fn an_annotation_that_would_keep_text_the_statement_shows_is_reported() {
    let text = "const a = document.querySelector('#a')\n\
                /* @intlify { \"noIntent\": \"The brand\" } */\n\
                a.textContent = 'Acme'\n";
    let analysis = ask_as(Grammar::JsModule, text);
    assert_eq!(
        records(&analysis, text, Severity::Error),
        [(
            "metadata-keeps-message".to_owned(),
            "/* @intlify { \"noIntent\": \"The brand\" } */".to_owned()
        )]
    );
    assert_eq!(records(&analysis, text, Severity::Warning), []);
}

#[test]
fn a_new_application_is_asked_about_whole() {
    // In the shape of the template a new Vite project starts from: a module
    // that writes the page with one template, and one that counts.
    let main = "import { setupCounter } from './counter'\n\
                import logo from './logo.svg'\n\
                document.querySelector<HTMLDivElement>('#app')!.innerHTML = `\n  \
                <a href=\"https://example.com\" target=\"_blank\"><img src=\"${logo}\" alt=\"A logo\" /></a>\n  \
                <h1>A new project</h1>\n  <button id=\"counter\" type=\"button\"></button>\n`\n\
                setupCounter(document.querySelector<HTMLButtonElement>('#counter')!)\n";
    let analysis = ask_as(Grammar::TsModule, main);
    assert_eq!(
        records(&analysis, main, Severity::Error),
        ["A logo", "A new project"].map(|text| ("markup-text".to_owned(), text.to_owned()))
    );
    assert_eq!(records(&analysis, main, Severity::Warning), []);

    let counter = "export function setupCounter(element: HTMLButtonElement) {\n  \
                   let counter = 0\n  \
                   const setCounter = (count: number) => {\n    \
                   counter = count\n    element.innerHTML = `Count is ${counter}`\n  }\n  \
                   element.addEventListener('click', () => setCounter(counter + 1))\n  \
                   setCounter(0)\n}\n";
    let analysis = ask_as(Grammar::TsModule, counter);
    assert_eq!(
        records(&analysis, counter, Severity::Error),
        [("markup-text".to_owned(), "`Count is ${counter}`".to_owned())]
    );
    assert_eq!(records(&analysis, counter, Severity::Warning), []);
}

#[test]
fn a_unit_of_many_strings_is_asked_about_some_and_the_rest_at_once() {
    // Four are asked about one by one, and one record stands for the rest.
    let bounded = |strings: usize| {
        let words: Vec<String> = (0..strings)
            .map(|index| format!("  'word {index}',\n"))
            .collect();
        let text = format!("export const WORDS = [\n{}]\n", words.concat());
        let mut bounds = limits();
        bounds.undecided_strings = 4;
        let analysis = ask_within(Grammar::JsModule, &text, &bounds);
        assert_eq!(analysis.outcome(), UnitOutcome::Checked);
        records(&analysis, &text, Severity::Warning)
    };
    let each = |index: usize| ("text-undecided".to_owned(), format!("'word {index}'"));
    assert_eq!(bounded(4), (0..4).map(each).collect::<Vec<_>>());
    let mut six: Vec<(String, String)> = (0..4).map(each).collect();
    six.push((
        "text-undecided-rest".to_owned(),
        "'word 4',\n  'word 5'".to_owned(),
    ));
    assert_eq!(bounded(6), six);
    assert_eq!(bounded(500).len(), 5);
}
