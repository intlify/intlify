// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! Every known destination of UI text, by each form of value written there.
//!
//! A literal written to a sink of a proven receiver is localized. Explicit
//! authoring, a value traced to it, and one that shows no letter pass wherever
//! they are written. Anything else stops the analysis, so no text a known
//! destination shows is left as written without a word, except where the
//! destination may be no element's, such as the `title` of a parameter, and
//! where a name or a call is inserted, which may give a node. Where markup is
//! shown, each text in it stops where it is.
//!
//! Every expected range is found in the source text by searching for the
//! bytes it covers, never read back from the analysis under test.

mod support;

use intlify_authoring::{Detail, Diagnostic, OccurrenceRole, ReasonFamily, UnitOutcome};
use intlify_authoring_js::detail;
use support::{analyze_dom, declared, diagnostics, expect, Reported, PRELUDE};

/// What a destination is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Place {
    /// A sink of a receiver the analysis proves: `textContent` or
    /// `innerText` when `text`, else an attribute.
    Proven { text: bool },
    /// A sink of a receiver found in another function.
    Captured { text: bool },
    /// A sink of a receiver with no known origin that only an element has.
    Unknown { text: bool },
    /// An attribute property of something that may be no element.
    MaybeNoElement,
    /// A DOM API the profile localizes nothing at, which shows any value.
    Shown,
    /// One that shows it as markup.
    Markup,
    /// An insertion, whose argument is a node or a text.
    Inserted,
}

/// One destination: the write, with `@` where the value goes, and the
/// statement around it, with `#` where the write goes, when there is one.
struct Destination {
    write: &'static str,
    wrap: Option<&'static str>,
    place: Place,
}

const LISTENER: Option<&str> = Some("a.addEventListener('click', () => {\n    #\n  })");

const fn at_place(write: &'static str, place: Place) -> Destination {
    Destination {
        write,
        wrap: None,
        place,
    }
}

const DESTINATIONS: [Destination; 33] = [
    at_place("a.textContent = @", Place::Proven { text: true }),
    at_place("a.innerText = @", Place::Proven { text: true }),
    at_place("a.title = @", Place::Proven { text: false }),
    at_place("a.ariaLabel = @", Place::Proven { text: false }),
    at_place(
        "a.setAttribute('aria-label', @)",
        Place::Proven { text: false },
    ),
    Destination {
        write: "a.textContent = @",
        wrap: LISTENER,
        place: Place::Captured { text: true },
    },
    Destination {
        write: "a.placeholder = @",
        wrap: LISTENER,
        place: Place::Captured { text: false },
    },
    at_place("element.textContent = @", Place::Unknown { text: true }),
    at_place("element.innerText = @", Place::Unknown { text: true }),
    at_place(
        "element.setAttribute('alt', @)",
        Place::Unknown { text: false },
    ),
    at_place(
        "document.querySelectorAll('img')[0].alt = @",
        Place::Unknown { text: false },
    ),
    at_place("element.title = @", Place::MaybeNoElement),
    at_place("element.innerHTML = @", Place::Markup),
    at_place("element.outerHTML = @", Place::Markup),
    at_place("element.outerText = @", Place::Shown),
    at_place("element.ariaDescription = @", Place::Shown),
    at_place("element.ariaValueText = @", Place::Shown),
    at_place("element.setAttribute('aria-description', @)", Place::Shown),
    at_place("element?.setAttribute('title', @)", Place::Shown),
    at_place("document.title = @", Place::Shown),
    at_place("element.insertAdjacentHTML('beforeend', @)", Place::Markup),
    at_place("element.insertAdjacentText('beforeend', @)", Place::Shown),
    at_place("element.append(document.createTextNode(@))", Place::Shown),
    at_place("element.append(new Text(@))", Place::Shown),
    at_place("document.write(@)", Place::Markup),
    at_place("alert(@)", Place::Shown),
    at_place("globalThis.confirm(@)", Place::Shown),
    at_place("self.prompt(@)", Place::Shown),
    at_place("element.append(@)", Place::Inserted),
    at_place("element.prepend(@)", Place::Inserted),
    at_place("element.after(@)", Place::Inserted),
    at_place("element.replaceWith(@)", Place::Inserted),
    at_place("element.replaceChildren(@)", Place::Inserted),
];

/// What a form of value is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// A literal, or a conditional of literals: text to localize.
    Literal,
    /// A value computed at run time that is a string as it is spelled.
    Spelled,
    /// A name or a call, which may give anything, a node included.
    Opaque,
    /// Explicit authoring, or a value traced to it.
    Settled,
    /// A string without a letter, or a number.
    Letterless,
}

/// One form of the value written: how it is spelled, how many messages a
/// proven sink declares from it, what it is, whether it is a literal with
/// text in it, which a sink of no known receiver counts, and what stops where
/// it is shown as markup.
struct Form {
    value: &'static str,
    messages: usize,
    kind: Kind,
    literal: bool,
    in_markup: &'static [(&'static str, &'static str)],
}

const fn form(value: &'static str, messages: usize, kind: Kind, literal: bool) -> Form {
    Form {
        value,
        messages,
        kind,
        literal,
        in_markup: &[],
    }
}

impl Form {
    /// The form with what stops where it is shown as markup: each detail, and
    /// the part of the value it is reported at.
    const fn in_markup(mut self, stops: &'static [(&'static str, &'static str)]) -> Self {
        self.in_markup = stops;
        self
    }
}

const FORMS: [Form; 21] = [
    form("'Shown'", 1, Kind::Literal, true).in_markup(&[("markup-text", "'Shown'")]),
    form("ok ? 'Shown' : 'Hidden'", 2, Kind::Literal, false)
        .in_markup(&[("markup-text", "'Shown'"), ("markup-text", "'Hidden'")]),
    form("'Shown ' + name", 0, Kind::Spelled, false)
        .in_markup(&[("markup-text", "'Shown ' + name")]),
    form("`Shown ${name}`", 0, Kind::Spelled, false)
        .in_markup(&[("markup-text", "`Shown ${name}`")]),
    form("name", 0, Kind::Opaque, false).in_markup(&[("text-unfollowed", "name")]),
    form("describe()", 0, Kind::Opaque, false).in_markup(&[("text-unfollowed", "describe()")]),
    form("intent('Explicit')", 0, Kind::Settled, false),
    form("kept", 0, Kind::Settled, false),
    form("noIntent(name, 'User name')", 0, Kind::Settled, false),
    form("''", 0, Kind::Letterless, false),
    form("' '", 0, Kind::Letterless, false),
    form("'×'", 0, Kind::Letterless, false),
    form("`12:30`", 0, Kind::Letterless, false),
    form("0", 0, Kind::Letterless, false),
    form("-1.5", 0, Kind::Letterless, false),
    form("ok ? '▲' : 0", 0, Kind::Letterless, false),
    form("ok ? intent('Explicit') : ''", 0, Kind::Settled, false),
    form("ok ? intent('Explicit') : '—'", 0, Kind::Settled, false),
    form("ok ? 'Shown' : '—'", 1, Kind::Literal, false).in_markup(&[("markup-text", "'Shown'")]),
    form("'×' + name", 0, Kind::Spelled, false).in_markup(&[("markup-value", "name")]),
    form(
        "ok ? intent('Explicit') : 'Hidden'",
        1,
        Kind::Literal,
        false,
    )
    .in_markup(&[("markup-text", "'Hidden'")]),
];

/// Where a report points.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Point {
    /// At the value.
    Value,
    /// At the whole write: the assignment, or the call.
    Write,
}

/// What a write gives.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Outcome {
    /// Its text is localized: this many messages, and nothing reported.
    Localized(usize),
    /// Nothing is reported or localized.
    Passes,
    /// The analysis stops, with one diagnostic of this detail, there.
    Stops(&'static str, Point),
    /// The analysis stops, with a diagnostic of each detail, at the part of
    /// the value beside it.
    StopsIn(&'static [(&'static str, &'static str)]),
}

/// What a computed value gives at a sink: it cannot be one message.
fn computed(text: bool) -> Outcome {
    if text {
        Outcome::Stops("sink-value-dynamic", Point::Value)
    } else {
        Outcome::Stops("attribute-value-dynamic", Point::Value)
    }
}

/// What writing `form` to `place` gives, `compound` when it is added with
/// `+=`.
fn expected(place: Place, form: &Form, compound: bool) -> Outcome {
    let (kind, messages) = (form.kind, form.messages);
    let sink = matches!(
        place,
        Place::Proven { .. } | Place::Captured { .. } | Place::Unknown { .. }
    );
    match (place, kind) {
        // It is no text, whether it is all there is or is added to one.
        (_, Kind::Letterless) => Outcome::Passes,
        // Markup added to markup is markup of its own.
        (Place::Markup, _) if !form.in_markup.is_empty() => Outcome::StopsIn(form.in_markup),
        // Text added with `+=` builds the text from pieces.
        _ if compound && (sink || place == Place::Shown) => {
            Outcome::Stops("sink-compound-assignment", Point::Write)
        }
        // A name or a call inserted may be a node.
        (_, Kind::Settled)
        | (Place::MaybeNoElement | Place::Markup, _)
        | (Place::Inserted, Kind::Opaque) => Outcome::Passes,
        (Place::Proven { .. }, Kind::Literal) => Outcome::Localized(messages),
        (Place::Captured { .. }, Kind::Literal) => {
            Outcome::Stops("receiver-captured", Point::Write)
        }
        (Place::Unknown { .. }, Kind::Literal) => Outcome::Stops("receiver-unproven", Point::Value),
        (
            Place::Proven { text } | Place::Captured { text } | Place::Unknown { text },
            Kind::Spelled | Kind::Opaque,
        ) => computed(text),
        (Place::Shown | Place::Inserted, _) => Outcome::Stops("text-unfollowed", Point::Value),
    }
}

/// The unit that writes `statement` in a function, after a proven receiver
/// `a` and a value `kept` traced to `intent()`.
fn unit(statement: &str) -> String {
    format!(
        "{PRELUDE}export function render(element, name, ok, describe) {{\n  \
         const a = document.querySelector('#a')\n  \
         const kept = intent('Kept')\n  \
         {statement}\n}}\n"
    )
}

/// The range of `needle` in `text`, which holds it once from `from`.
fn within(text: &str, from: usize, needle: &str) -> (u64, u64) {
    let start = from + text[from..].find(needle).expect("the needle is there");
    (start as u64, (start + needle.len()) as u64)
}

/// Each case that did not give what the rules say, described.
fn mismatches(destination: &Destination, form: &Form, compound: bool) -> Option<String> {
    let value = form.value;
    let write = if compound {
        destination.write.replace(" = @", " += @")
    } else {
        destination.write.to_owned()
    }
    .replace('@', value);
    let statement = destination
        .wrap
        .map_or_else(|| write.clone(), |wrap| wrap.replace('#', &write));
    let text = unit(&statement);
    let analysis = analyze_dom(&text);
    let start = text.find(&write).expect("the write is in the unit");
    let messages = declared(&analysis)
        .iter()
        .filter(|(role, _)| *role == OccurrenceRole::UiLiteral)
        .count();
    let outcome = expected(destination.place, form, compound);
    let stops_at = |code: &'static str, part: &str| -> Reported {
        expect(
            ReasonFamily::AuthoringFormUnsupported,
            Detail::literal(code),
            within(&text, start, part),
        )
    };
    let wanted: Vec<Reported> = match outcome {
        Outcome::Localized(_) | Outcome::Passes => Vec::new(),
        Outcome::Stops(code, Point::Value) => vec![stops_at(code, value)],
        Outcome::Stops(code, Point::Write) => vec![stops_at(code, &write)],
        Outcome::StopsIn(parts) => {
            let parts = parts.iter().map(|(code, part)| stops_at(code, part));
            parts.collect()
        }
    };
    let localized = match outcome {
        Outcome::Localized(count) => count,
        _ => 0,
    };
    let counted = u64::from(
        matches!(
            destination.place,
            Place::Unknown { .. } | Place::MaybeNoElement
        ) && !compound
            && form.literal,
    );
    let got = diagnostics(&analysis);
    let outcome_wanted = if wanted.is_empty() {
        UnitOutcome::Checked
    } else {
        UnitOutcome::Blocked
    };
    let blocking = analysis.diagnostics().iter().all(Diagnostic::is_blocking);
    (got != wanted
        || messages != localized
        || analysis.outcome() != outcome_wanted
        || !blocking
        || analysis.outside_profile() != counted)
        .then(|| {
            format!(
                "{write}: wanted {outcome:?}, got {got:?} with {messages} message(s), {:?}, {} counted",
                analysis.outcome(),
                analysis.outside_profile()
            )
        })
}

#[test]
fn each_destination_takes_each_form_of_value_as_the_rules_say() {
    let mut cases = 0;
    let mut wrong = Vec::new();
    for destination in &DESTINATIONS {
        for form in &FORMS {
            cases += 1;
            wrong.extend(mismatches(destination, form, false));
            if destination.write.ends_with(" = @") {
                cases += 1;
                wrong.extend(mismatches(destination, form, true));
            }
        }
    }
    // Sixteen of the destinations are assigned to, so `+=` can add to them.
    assert_eq!(cases, (33 + 16) * 21);
    assert!(
        wrong.is_empty(),
        "{} of {cases}:\n{}",
        wrong.len(),
        wrong.join("\n")
    );
}

#[test]
fn what_stops_at_a_known_destination_stops_the_unit() {
    // Each of these was once left as written with a warning, or without a
    // word, and stops now.
    let text = format!(
        "{PRELUDE}export function render(element, name) {{\n  \
         const a = document.querySelector('#a')\n  \
         a.addEventListener('click', () => {{\n    a.textContent = 'Saved ' + name\n  }})\n  \
         element.textContent = 'Shown'\n  \
         a.title = name\n  \
         element.innerHTML = '<b>' + name + '</b>'\n}}\n"
    );
    let analysis = analyze_dom(&text);
    assert_eq!(analysis.outcome(), UnitOutcome::Blocked);
    let severities: Vec<bool> = analysis
        .diagnostics()
        .iter()
        .map(Diagnostic::is_blocking)
        .collect();
    assert_eq!(severities, [true, true, true, true]);
    let details: Vec<&str> = analysis
        .diagnostics()
        .iter()
        .map(|diagnostic| diagnostic.detail().expect("a detail").as_str())
        .collect();
    assert_eq!(
        details,
        [
            "sink-value-dynamic",
            "receiver-unproven",
            "attribute-value-dynamic",
            "markup-value"
        ]
    );
}

#[test]
fn a_global_is_known_by_its_name_or_as_a_property_of_the_global_object() {
    let text = "export function render() {\n  \
                window.alert('One')\n  \
                globalThis.document.title = 'Two'\n  \
                self.document.body.append('Three')\n  \
                window.document.write('Four')\n}\n";
    assert_eq!(
        found(text),
        owned(&[
            ("text-unfollowed", "'One'"),
            ("text-unfollowed", "'Two'"),
            ("text-unfollowed", "'Three'"),
            ("markup-text", "'Four'"),
        ])
    );
}

#[test]
fn a_binding_named_as_a_global_is_not_the_global() {
    let text = "export function render(window, self) {\n  \
                const alert = (text) => text\n  \
                alert('One')\n  \
                window.alert('Two')\n  \
                self.confirm('Three')\n  \
                const Text = class {}\n  \
                new Text('Four')\n  \
                const document = { title: '', write() {}, createTextNode() {} }\n  \
                document.title = 'Five'\n  \
                document.write('Six')\n  \
                document.createTextNode('Seven')\n}\n";
    let analysis = analyze_dom(text);
    assert_eq!(diagnostics(&analysis), []);
}

#[test]
fn an_insertion_with_a_text_as_it_is_spelled_stops_and_a_node_passes() {
    let text = format!(
        "{PRELUDE}export function render(element, node, name, ok) {{\n  \
         element.prepend(node, make(), first + last, ok === 'yes')\n  \
         element.append(ok ? node : '→')\n  \
         element.append(ok ? '' : node)\n  \
         element.append(intent('Explicit') + ' more')\n  \
         element.append(intent('Alone') + name)\n  \
         element.append(name || 'Guest')\n  \
         element.append((0, 'Last'))\n  \
         element.append(ok ? node : 'Fallback')\n  \
         element.append(ok ? intent('A') : intent('B'))\n  \
         element.append(mf2`Declared`)\n}}\n"
    );
    let analysis = analyze_dom(&text);
    let form = ReasonFamily::AuthoringFormUnsupported;
    assert_eq!(
        diagnostics(&analysis),
        [
            expect(
                form,
                detail::text_unfollowed(),
                support::at(&text, "intent('Explicit') + ' more'")
            ),
            expect(
                form,
                detail::text_unfollowed(),
                support::at(&text, "intent('Alone') + name")
            ),
            expect(
                form,
                detail::text_unfollowed(),
                support::at(&text, "name || 'Guest'")
            ),
            expect(
                form,
                detail::text_unfollowed(),
                support::at(&text, "(0, 'Last')")
            ),
            expect(
                form,
                detail::text_unfollowed(),
                support::at(&text, "ok ? node : 'Fallback'")
            ),
            expect(
                form,
                detail::sink_descriptor(),
                support::at(&text, "mf2`Declared`")
            ),
        ]
    );
}

#[test]
fn a_declaration_shown_anywhere_is_reported_as_read_and_only_so() {
    let text = format!(
        "{PRELUDE}const greeting = mf2`Hi`\n\
         export function render(element) {{\n  \
         alert(greeting)\n  \
         element.innerHTML = (greeting)\n  \
         element.textContent = greeting\n}}\n"
    );
    let analysis = analyze_dom(&text);
    let details: Vec<&str> = analysis
        .diagnostics()
        .iter()
        .map(|diagnostic| diagnostic.detail().expect("a detail").as_str())
        .collect();
    assert_eq!(
        details,
        ["declaration-read", "declaration-read", "declaration-read"]
    );
}

#[test]
fn an_append_that_may_take_a_name_and_a_value_is_left_to_its_owner() {
    // `FormData`, `URLSearchParams` and `Headers` append a name and a value,
    // with a file name for a file: two or three arguments on what is not
    // found through the document. Any other count, or what is found
    // through it, is an element's.
    let text = "export function render(form, element) {\n  \
                const params = new URLSearchParams()\n  \
                params.append('locale', 'ja')\n  \
                form.append('file', blob, 'report.txt')\n  \
                element.append('One')\n  \
                element.append('Two', 'Three', 'Four', 'Five')\n  \
                document.body.append('Six', 'Seven')\n  \
                const box = document.querySelector('#box')\n  \
                box.append('Eight', 'Nine')\n}\n";
    let analysis = analyze_dom(text);
    assert_eq!(
        diagnostics(&analysis),
        [
            "'One'", "'Two'", "'Three'", "'Four'", "'Five'", "'Six'", "'Seven'", "'Eight'",
            "'Nine'"
        ]
        .map(|literal| expect(
            ReasonFamily::AuthoringFormUnsupported,
            detail::text_unfollowed(),
            support::at(text, literal)
        ))
    );
}

#[test]
fn an_aria_attribute_that_holds_no_text_is_no_destination() {
    let text = "export function render(element) {\n  \
                element.setAttribute('aria-expanded', 'true')\n  \
                element.setAttribute('aria-controls', 'menu')\n  \
                element.ariaHidden = 'true'\n  \
                element.setAttribute('aria-placeholder', 'Search')\n  \
                element.ariaRoleDescription = 'Slide'\n}\n";
    let analysis = analyze_dom(text);
    assert_eq!(
        diagnostics(&analysis),
        ["'Search'", "'Slide'"].map(|literal| expect(
            ReasonFamily::AuthoringFormUnsupported,
            detail::text_unfollowed(),
            support::at(text, literal)
        ))
    );
}

/// The details `text` gives, each with the source of its range.
fn found(text: &str) -> Vec<(String, String)> {
    analyze_dom(text)
        .diagnostics()
        .iter()
        .map(|diagnostic| {
            let intlify_authoring::Location::Region(region) = diagnostic.location() else {
                panic!("a record points into the unit");
            };
            let range = region.range();
            (
                diagnostic.detail().expect("a detail").as_str().to_owned(),
                text[range.start() as usize..range.end() as usize].to_owned(),
            )
        })
        .collect()
}

/// Each of `pairs`, as `found` gives it.
fn owned(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
    pairs
        .iter()
        .map(|(detail, source)| ((*detail).to_owned(), (*source).to_owned()))
        .collect()
}

#[test]
fn an_attribute_property_of_what_is_no_element_is_no_destination() {
    // A `dataset` writes a `data-` attribute, and the document is no
    // element, though each has these names.
    let text = "export function render(track) {\n  \
                const player = document.querySelector('#player')\n  \
                player.dataset.title = track.name\n  \
                player.dataset.placeholder = 'search-box'\n  \
                document.body.dataset.alt = track.id\n  \
                player.style.title = track.name\n  \
                document.alt = 'Not an element'\n}\n";
    assert_eq!(found(text), []);
}

#[test]
fn an_element_found_through_the_document_another_way_takes_its_attributes() {
    let text = "export function render(name) {\n  \
                const a = document.querySelector('#a')\n  \
                document.body.title = name\n  \
                a.parentElement.title = 'Parent'\n  \
                a.closest('form').ariaLabel = 'Form'\n  \
                document.images[0].alt = 'Logo'\n  \
                const img = document.querySelectorAll('img')[0]\n  \
                img.alt = 'Image'\n  \
                const first = document.body.firstElementChild\n  \
                first.title = 'First'\n  \
                const items = document.getElementsByTagName('li')\n  \
                items[0].title = 'Item'\n  \
                a.children[0].title = 'Child'\n  \
                for (const each of document.querySelectorAll('p')) {\n    each.title = 'Each'\n  }\n}\n";
    assert_eq!(
        found(text),
        owned(&[
            ("attribute-value-dynamic", "name"),
            ("receiver-unproven", "'Parent'"),
            ("receiver-unproven", "'Form'"),
            ("receiver-unproven", "'Logo'"),
            ("receiver-unproven", "'Image'"),
            ("receiver-unproven", "'First'"),
            ("receiver-unproven", "'Item'"),
            ("receiver-unproven", "'Child'"),
            ("receiver-unproven", "'Each'"),
        ])
    );
}

#[test]
fn a_const_that_holds_the_document_is_the_document() {
    let text = "export function render(count) {\n  \
                const doc = document\n  \
                doc.title = `Inbox (${count})`\n  \
                doc.write('Written')\n  \
                doc.body.append(doc.createTextNode('Node'))\n  \
                doc.body.title = 'Body'\n}\n";
    assert_eq!(
        found(text),
        owned(&[
            ("text-unfollowed", "`Inbox (${count})`"),
            ("markup-text", "'Written'"),
            ("text-unfollowed", "'Node'"),
            ("receiver-unproven", "'Body'"),
        ])
    );
}

#[test]
fn what_is_added_to_a_text_with_an_operator_stops_whatever_it_is() {
    let text = format!(
        "{PRELUDE}export function render(element) {{\n  \
         const a = document.querySelector('#a')\n  \
         const label = intent('Label')\n  \
         a.textContent += intent('More')\n  \
         element.textContent += label\n  \
         document.title += intent('Title')\n  \
         element.innerHTML += ''\n  \
         a.textContent += ''\n}}\n"
    );
    assert_eq!(
        found(&text),
        owned(&[
            (
                "sink-compound-assignment",
                "a.textContent += intent('More')"
            ),
            ("sink-compound-assignment", "element.textContent += label"),
            (
                "sink-compound-assignment",
                "document.title += intent('Title')"
            ),
        ])
    );
}

#[test]
fn what_is_added_to_markup_with_an_operator_is_read_as_markup_is() {
    let text = format!(
        "{PRELUDE}export function render(element, name) {{\n  \
         const label = intent('Label')\n  \
         element.innerHTML += label\n  \
         element.innerHTML += `<li>${{intent('Item')}}</li>`\n  \
         element.innerHTML += '<li>Next</li>'\n  \
         element.outerHTML += '<li>' + name + '</li>'\n  \
         element.innerHTML ||= `<p>Empty</p>`\n  \
         element.innerHTML ??= name\n}}\n"
    );
    assert_eq!(
        found(&text),
        owned(&[
            ("markup-text", "Next"),
            ("markup-value", "name"),
            ("markup-text", "Empty"),
            ("text-unfollowed", "name"),
        ])
    );
}

#[test]
fn a_logical_expression_of_settled_values_is_settled() {
    let text = format!(
        "{PRELUDE}export function render(element, name) {{\n  \
         const a = document.querySelector('#a')\n  \
         a.textContent = intent('Hello') || ''\n  \
         element.innerHTML = intent('Markup') ?? ''\n  \
         a.title = intent('Hint') || 'Fallback'\n  \
         a.textContent = name || 'Guest'\n}}\n"
    );
    let analysis = analyze_dom(&text);
    // A literal one of them may give is localized where a literal is.
    let messages: Vec<(u64, u64)> = declared(&analysis)
        .into_iter()
        .filter(|(role, _)| *role == OccurrenceRole::UiLiteral)
        .map(|(_, range)| range)
        .collect();
    assert_eq!(messages, [support::at(&text, "'Fallback'")]);
    assert_eq!(
        found(&text),
        owned(&[("sink-value-dynamic", "name || 'Guest'")])
    );
}

#[test]
fn the_answer_a_prompt_offers_is_shown_too() {
    let text = format!(
        "{PRELUDE}export function render() {{\n  \
         prompt(intent('Your name?'), 'Anonymous')\n  \
         prompt(intent('Your city?'), '')\n}}\n"
    );
    assert_eq!(found(&text), owned(&[("text-unfollowed", "'Anonymous'")]));
}

#[test]
fn an_attribute_set_in_another_way_than_a_sink_reads_stops() {
    let text = "export function render(element) {\n  \
                element.setAttribute('TITLE', 'Upper')\n  \
                element.setAttribute('Aria-Description', 'Mixed')\n  \
                element.setAttributeNS(null, 'title', 'Namespaced')\n  \
                element.setAttributeNS(null, 'aria-description', 'Described')\n  \
                element.setAttributeNS(null, 'data-label', 'Data')\n  \
                element.setAttribute('alt', 'Alt', 'more')\n}\n";
    assert_eq!(
        found(text),
        owned(&[
            ("text-unfollowed", "'Upper'"),
            ("text-unfollowed", "'Mixed'"),
            ("text-unfollowed", "'Namespaced'"),
            ("text-unfollowed", "'Described'"),
            ("text-unfollowed", "'Alt'"),
        ])
    );
}

#[test]
fn an_insertion_of_a_library_is_no_destination_and_another_window_is_a_window() {
    let text = "import * as A from 'fp-ts/Array'\n\
                import R from 'ramda'\n\
                export function render(builder, xs) {\n  \
                A.prepend('root')(xs)\n  \
                R.prepend('first', xs)\n  \
                builder.append('Built')\n  \
                parent.alert('Parent')\n  \
                top.document.title = 'Top'\n  \
                const fragment = document.createDocumentFragment()\n  \
                fragment.append('Hello', ' world')\n  \
                const host = document.querySelector('#host')\n  \
                const root = host.attachShadow({ mode: 'open' })\n  \
                root.append('Shadow', ' text')\n  \
                host.shadowRoot.append('Again', ' here')\n  \
                document.body.append(String.raw`Raw`)\n}\n";
    assert_eq!(
        found(text),
        owned(&[
            ("text-unfollowed", "'Built'"),
            ("text-unfollowed", "'Parent'"),
            ("text-unfollowed", "'Top'"),
            ("text-unfollowed", "'Hello'"),
            ("text-unfollowed", "' world'"),
            ("text-unfollowed", "'Shadow'"),
            ("text-unfollowed", "' text'"),
            ("text-unfollowed", "'Again'"),
            ("text-unfollowed", "' here'"),
            ("text-unfollowed", "String.raw`Raw`"),
        ])
    );
}

#[test]
fn what_a_const_holds_is_known_whatever_order_the_bindings_are_declared_in() {
    // The function reads `doc` before the unit declares it, and `body`
    // holds what `doc` holds; the function runs after both are made.
    let text = "export function render() {\n  \
                const body = doc.body\n  \
                body.title = 'Inbox'\n  \
                const first = header.firstElementChild\n  \
                first.title = 'First'\n}\n\
                const header = doc.querySelector('header')\n\
                const doc = document\n\
                export function later() {\n  \
                let maybe = document.body\n  \
                maybe.title = 'Maybe'\n}\n";
    // A `let` may hold something else by the time it is written to.
    assert_eq!(
        found(text),
        owned(&[
            ("receiver-unproven", "'Inbox'"),
            ("receiver-unproven", "'First'"),
        ])
    );
}

#[test]
fn a_text_inside_an_addition_is_a_text() {
    let text = "export function render(name, ok, node) {\n  \
                document.body.append((ok ? 'Hello ' : 'Bye ') + name)\n  \
                document.body.append(String.raw`Raw ` + name)\n  \
                document.body.append((ok, 'Last ') + name)\n  \
                document.body.append((name || 'Guest') + '!')\n  \
                document.body.append((ok ? 'Hello ' : node) + name)\n  \
                document.body.append((name || 'Guest') + node)\n}\n";
    // A conditional or a logical expression of which one operand may be no
    // string is not one.
    assert_eq!(
        found(text),
        owned(&[
            ("text-unfollowed", "(ok ? 'Hello ' : 'Bye ') + name"),
            ("text-unfollowed", "String.raw`Raw ` + name"),
            ("text-unfollowed", "(ok, 'Last ') + name"),
            ("text-unfollowed", "(name || 'Guest') + '!'"),
        ])
    );
}
