// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! Automatic UI beyond the first profile: `document.getElementById()` as an
//! origin, `innerText` as a text sink, and text shown in a way the profile
//! does not follow, which stops the analysis where it is.
//!
//! Every expected range is found in the source text by searching for the
//! bytes it covers, never read back from the analysis under test.

mod support;

use intlify_authoring::{OccurrenceRole, ReasonFamily, UnitOutcome};
use intlify_authoring_js::{detail, Grammar, UnitAnalysis};
use support::{analyze_dom, analyze_dom_as, at, declared, diagnostics, expect, PRELUDE};

/// The diagnostics `literals` of `text` give, each of `detail`, in order.
fn stopped(
    text: &str,
    detail: intlify_authoring::Detail,
    literals: &[&str],
) -> Vec<support::Reported> {
    literals
        .iter()
        .map(|literal| {
            expect(
                ReasonFamily::AuthoringFormUnsupported,
                detail,
                at(text, literal),
            )
        })
        .collect()
}

/// Whether every diagnostic of `analysis` stops it, and some does.
fn blocked(analysis: &UnitAnalysis) -> bool {
    analysis.outcome() == UnitOutcome::Blocked
        && analysis
            .diagnostics()
            .iter()
            .all(intlify_authoring::Diagnostic::is_blocking)
}

#[test]
fn an_element_found_by_id_is_an_origin_as_one_found_by_a_selector_is() {
    let text = "const total = document.getElementById('total')\n\
                total.textContent = 'Total'\n\
                document.getElementById('save')!.title = 'Save now'\n";
    let analysis = analyze_dom_as(Grammar::TsModule, text);
    assert_eq!(diagnostics(&analysis), []);
    assert_eq!(
        declared(&analysis),
        [
            (OccurrenceRole::UiLiteral, at(text, "'Total'")),
            (OccurrenceRole::UiLiteral, at(text, "'Save now'")),
        ]
    );
}

#[test]
fn inner_text_is_a_text_sink_as_text_content_is() {
    let text = format!(
        "{PRELUDE}const footer = document.querySelector('#footer')\n\
         footer.innerText = 'Made for small teams'\n\
         footer.innerText = label\n"
    );
    let analysis = analyze_dom(&text);
    assert_eq!(
        declared(&analysis),
        [(
            OccurrenceRole::UiLiteral,
            at(&text, "'Made for small teams'")
        )]
    );
    assert_eq!(
        diagnostics(&analysis),
        [expect(
            ReasonFamily::AuthoringFormUnsupported,
            detail::sink_value_dynamic(),
            at(&text, "label")
        )]
    );
}

#[test]
fn text_written_to_an_element_the_analysis_does_not_follow_stops() {
    // A text sink of any receiver without a known origin, whatever is
    // written; an attribute property only on what is found through the
    // document, since objects that are no elements have these names too.
    let text = "export function render(element) {\n\
                \x20 element.textContent = 'Shown'\n\
                \x20 element.innerText = computed()\n\
                \x20 document.querySelectorAll('img')[0].alt = 'Logo'\n\
                \x20 document.querySelectorAll('img')[1].alt = describe()\n\
                \x20 element.title = 'Kept'\n\
                \x20 const page = { title: '' }\n\
                \x20 page.title = 'Home'\n\
                }\n";
    let analysis = analyze_dom(text);
    let unsupported = ReasonFamily::AuthoringFormUnsupported;
    assert_eq!(
        diagnostics(&analysis),
        [
            expect(
                unsupported,
                detail::receiver_unproven(),
                at(text, "'Shown'")
            ),
            expect(
                unsupported,
                detail::sink_value_dynamic(),
                at(text, "computed()")
            ),
            expect(unsupported, detail::receiver_unproven(), at(text, "'Logo'")),
            expect(
                unsupported,
                detail::attribute_value_dynamic(),
                at(text, "describe()")
            ),
        ]
    );
    assert!(blocked(&analysis));
    assert_eq!(declared(&analysis), []);
}

#[test]
fn an_empty_literal_or_explicit_authoring_passes() {
    let text = format!(
        "{PRELUDE}export function render(element, label) {{\n\
         \x20 element.textContent = ''\n\
         \x20 element.textContent += ''\n\
         \x20 element.innerHTML = ``\n\
         \x20 element.textContent = intent('Save')\n\
         \x20 element.innerText = noIntent(label, 'User name')\n\
         \x20 element.innerHTML = intent('Saved')\n\
         }}\n"
    );
    let analysis = analyze_dom(&text);
    assert_eq!(diagnostics(&analysis), []);
    assert_eq!(analysis.outcome(), UnitOutcome::Checked);
}

#[test]
fn markup_is_text_the_profile_does_not_follow() {
    let text = "export function render(help) {\n\
                \x20 help.innerHTML = 'Read the <a href=\"/docs\">docs</a>.'\n\
                \x20 help.outerHTML = '<p>Gone</p>'\n\
                \x20 help.insertAdjacentHTML('beforeend', '<b>New</b>')\n\
                }\n";
    let analysis = analyze_dom(text);
    assert_eq!(
        diagnostics(&analysis),
        stopped(
            text,
            detail::text_unfollowed(),
            &[
                "'Read the <a href=\"/docs\">docs</a>.'",
                "'<p>Gone</p>'",
                "'<b>New</b>'"
            ]
        )
    );
    assert!(blocked(&analysis));
}

#[test]
fn a_text_node_or_an_insertion_is_text_the_profile_does_not_follow() {
    let text = "export function render(list) {\n\
                \x20 const box = document.querySelector('#box')\n\
                \x20 box.append('Appended')\n\
                \x20 document.querySelector('#tail')?.append('Optional')\n\
                \x20 box.prepend(list, 'Prepended')\n\
                \x20 box.before('Before')\n\
                \x20 box.after('After')\n\
                \x20 box.replaceWith('Replaced')\n\
                \x20 document.body.replaceChildren('Children')\n\
                \x20 list.insertAdjacentText('afterbegin', 'Inserted')\n\
                \x20 box.appendChild(document.createTextNode('Node'))\n\
                }\n";
    let analysis = analyze_dom(text);
    assert_eq!(
        diagnostics(&analysis),
        stopped(
            text,
            detail::text_unfollowed(),
            &[
                "'Appended'",
                "'Optional'",
                "'Prepended'",
                "'Before'",
                "'After'",
                "'Replaced'",
                "'Children'",
                "'Inserted'",
                "'Node'"
            ]
        )
    );
}

#[test]
fn each_literal_an_insertion_shows_stops_at_its_own_place() {
    // An empty literal shows no text, so the literals after it still stop,
    // each at its own place.
    let text = "export function render() {\n\
                \x20 document.body.append('', 'Hello', 'World')\n\
                \x20 const list = document.querySelector('#list')\n\
                \x20 list.replaceChildren('First', '', 'Second')\n\
                }\n";
    let analysis = analyze_dom(text);
    assert_eq!(
        diagnostics(&analysis),
        stopped(
            text,
            detail::text_unfollowed(),
            &["'Hello'", "'World'", "'First'", "'Second'"]
        )
    );
}

#[test]
fn an_attribute_sink_set_through_an_optional_call_stops() {
    // An optional call is outside the profile, so it is not localized, and
    // what it sets stops, on any receiver: only an element has
    // `setAttribute()`. An empty literal sets no text.
    let text = "export function render(param) {\n\
                \x20 document.body?.setAttribute('title', 'Hello')\n\
                \x20 const field = document.querySelector('#name')\n\
                \x20 field?.setAttribute('placeholder', 'Your name')\n\
                \x20 field.setAttribute?.('aria-label', 'Name')\n\
                \x20 field?.setAttribute('alt', '')\n\
                \x20 param?.setAttribute('title', 'Not from the document')\n\
                }\n";
    let analysis = analyze_dom(text);
    assert_eq!(
        diagnostics(&analysis),
        stopped(
            text,
            detail::text_unfollowed(),
            &[
                "'Hello'",
                "'Your name'",
                "'Name'",
                "'Not from the document'"
            ]
        )
    );
    assert!(blocked(&analysis));
    assert_eq!(declared(&analysis), []);
}

#[test]
fn the_title_an_aria_attribute_and_a_dialog_are_text_the_profile_does_not_follow() {
    let text = "export function render(field) {\n\
                \x20 document.title = 'Inbox'\n\
                \x20 field.setAttribute('aria-description', 'Searches every message')\n\
                \x20 alert('Saved')\n\
                \x20 window.confirm('Discard?')\n\
                \x20 prompt('Your name')\n\
                }\n";
    let analysis = analyze_dom(text);
    assert_eq!(
        diagnostics(&analysis),
        stopped(
            text,
            detail::text_unfollowed(),
            &[
                "'Inbox'",
                "'Searches every message'",
                "'Saved'",
                "'Discard?'",
                "'Your name'"
            ]
        )
    );
}

#[test]
fn the_same_names_on_what_is_not_found_through_the_document_are_no_destination() {
    let text = "export function render(form) {\n\
                \x20 const params = new URLSearchParams()\n\
                \x20 params.append('locale', 'ja')\n\
                \x20 form.append('name', 'Ada')\n\
                \x20 const alert = (text) => text\n\
                \x20 alert('Not a dialog')\n\
                \x20 form.confirm('Not a dialog either')\n\
                \x20 const document = { title: '' }\n\
                \x20 document.title = 'Not the page'\n\
                \x20 form.setAttribute('data-label', 'Data')\n\
                }\n";
    let analysis = analyze_dom(text);
    assert_eq!(diagnostics(&analysis), []);
}
