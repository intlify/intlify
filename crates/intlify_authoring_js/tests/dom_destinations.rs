// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! Every known destination of UI text, by each form of value written there.
//!
//! A literal written to a sink of a proven receiver is localized. Explicit
//! authoring, a value traced to it, and an empty literal pass wherever they
//! are written. Anything else stops the analysis, so no text a known
//! destination shows is left as written without a word, except where the
//! destination may be no element's, such as the `title` of a parameter, and
//! where a name or a call is inserted, which may give a node.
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
    at_place("element.innerHTML = @", Place::Shown),
    at_place("element.outerHTML = @", Place::Shown),
    at_place("element.outerText = @", Place::Shown),
    at_place("element.ariaDescription = @", Place::Shown),
    at_place("element.ariaValueText = @", Place::Shown),
    at_place("element.setAttribute('aria-description', @)", Place::Shown),
    at_place("element?.setAttribute('title', @)", Place::Shown),
    at_place("document.title = @", Place::Shown),
    at_place("element.insertAdjacentHTML('beforeend', @)", Place::Shown),
    at_place("element.insertAdjacentText('beforeend', @)", Place::Shown),
    at_place("element.append(document.createTextNode(@))", Place::Shown),
    at_place("element.append(new Text(@))", Place::Shown),
    at_place("document.write(@)", Place::Shown),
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
    /// Explicit authoring, a value traced to it, or an empty literal.
    Settled,
}

/// One form of the value written: how it is spelled, how many messages a
/// proven sink declares from it, what it is, and whether it is a literal,
/// which a sink of no known receiver counts.
struct Form {
    value: &'static str,
    messages: usize,
    kind: Kind,
    literal: bool,
}

const fn form(value: &'static str, messages: usize, kind: Kind, literal: bool) -> Form {
    Form {
        value,
        messages,
        kind,
        literal,
    }
}

const FORMS: [Form; 12] = [
    form("'Shown'", 1, Kind::Literal, true),
    form("ok ? 'Shown' : 'Hidden'", 2, Kind::Literal, false),
    form("'Shown ' + name", 0, Kind::Spelled, false),
    form("`Shown ${name}`", 0, Kind::Spelled, false),
    form("name", 0, Kind::Opaque, false),
    form("describe()", 0, Kind::Opaque, false),
    form("intent('Explicit')", 0, Kind::Settled, false),
    form("kept", 0, Kind::Settled, false),
    form("noIntent(name, 'User name')", 0, Kind::Settled, false),
    form("''", 0, Kind::Settled, true),
    form("ok ? intent('Explicit') : ''", 0, Kind::Settled, false),
    form(
        "ok ? intent('Explicit') : 'Hidden'",
        1,
        Kind::Literal,
        false,
    ),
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
}

/// What a computed value gives at a sink: it cannot be one message.
fn computed(text: bool) -> Outcome {
    if text {
        Outcome::Stops("sink-value-dynamic", Point::Value)
    } else {
        Outcome::Stops("attribute-value-dynamic", Point::Value)
    }
}

/// What writing `kind` to `place` gives, `compound` when it is added with
/// `+=`.
fn expected(place: Place, kind: Kind, messages: usize, compound: bool) -> Outcome {
    let sink = matches!(
        place,
        Place::Proven { .. } | Place::Captured { .. } | Place::Unknown { .. }
    );
    match (place, kind) {
        (_, Kind::Settled) | (Place::MaybeNoElement, _) => Outcome::Passes,
        _ if compound && sink => Outcome::Stops("sink-compound-assignment", Point::Write),
        (Place::Proven { .. }, Kind::Literal) => Outcome::Localized(messages),
        (Place::Captured { .. }, Kind::Literal) => {
            Outcome::Stops("receiver-captured", Point::Write)
        }
        (Place::Unknown { .. }, Kind::Literal) => Outcome::Stops("receiver-unproven", Point::Value),
        (
            Place::Proven { text } | Place::Captured { text } | Place::Unknown { text },
            Kind::Spelled | Kind::Opaque,
        ) => computed(text),
        (Place::Inserted, Kind::Opaque) => Outcome::Passes,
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
    let value = if compound { "'Shown'" } else { form.value };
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
    let outcome = expected(destination.place, form.kind, form.messages, compound);
    let (wanted, blocked): (Vec<Reported>, bool) = match outcome {
        Outcome::Localized(_) | Outcome::Passes => (Vec::new(), false),
        Outcome::Stops(code, point) => {
            let range = match point {
                Point::Value => within(&text, start, value),
                Point::Write => within(&text, start, &write),
            };
            (
                vec![expect(
                    ReasonFamily::AuthoringFormUnsupported,
                    Detail::literal(code),
                    range,
                )],
                true,
            )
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
    let outcome_wanted = if blocked {
        UnitOutcome::Blocked
    } else {
        UnitOutcome::Checked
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
        }
        if destination.write.ends_with(" = @") {
            cases += 1;
            wrong.extend(mismatches(destination, &FORMS[0], true));
        }
    }
    // Sixteen of the destinations are assigned to, so `+=` can add to them.
    assert_eq!(cases, 33 * 12 + 16);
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
            "text-unfollowed"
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
    let analysis = analyze_dom(text);
    assert_eq!(
        diagnostics(&analysis),
        ["'One'", "'Two'", "'Three'", "'Four'"].map(|literal| expect(
            ReasonFamily::AuthoringFormUnsupported,
            detail::text_unfollowed(),
            support::at(text, literal)
        ))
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
