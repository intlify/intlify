// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! What a reader sees of markup the code writes is told of text by text: each
//! stops where the markup is shown, and is asked about anywhere else.
//!
//! Every expected text is spelled as the source spells it, and the analysis is
//! asked for the source its records point at.

mod support;

use intlify_authoring::{ByteRange, OccurrenceRole, Severity, UnitOutcome};
use intlify_authoring_js::{Grammar, KeptText, UnitAnalysis};
use support::{at, declared, dom_profile, limits, records, source, try_analyze};

/// Analyze `text` with each string asked about.
fn ask(text: &str) -> UnitAnalysis {
    let profile = dom_profile().with_text_check(true);
    try_analyze(Grammar::TsModule, text, &profile, &limits()).expect("the analysis runs")
}

/// The unit that runs `statement` in a function.
fn unit(statement: &str) -> String {
    source(&format!(
        "export function render(view: HTMLElement, count, user, html, make, ok) {{\n  \
         {statement}\n}}\n"
    ))
}

/// What `statement` is told of: each detail, and the source it is reported
/// at, first of what stops, and then of what is asked about.
fn told(statement: &str) -> Vec<(String, String)> {
    let text = unit(statement);
    let analysis = ask(&text);
    let mut told = records(&analysis, &text, Severity::Error);
    let outcome = if told.is_empty() {
        UnitOutcome::Checked
    } else {
        UnitOutcome::Blocked
    };
    assert_eq!(analysis.outcome(), outcome, "{statement}");
    told.extend(records(&analysis, &text, Severity::Warning));
    told
}

/// Check that each statement is told of what is beside it.
fn check(rows: &[(&str, &[(&str, &str)])]) {
    for (statement, expected) in rows {
        let told = told(statement);
        let told: Vec<(&str, &str)> = told
            .iter()
            .map(|(detail, source)| (detail.as_str(), source.as_str()))
            .collect();
        assert_eq!(told, *expected, "{statement}");
    }
}

#[test]
fn each_text_of_markup_stops_where_it_is_shown() {
    check(&[
        (
            "view.innerHTML = `<h1>Drafts</h1><button title=\"Close\">Add</button>`",
            &[
                ("markup-text", "Drafts"),
                ("markup-text", "Close"),
                ("markup-text", "Add"),
            ],
        ),
        (
            "view.innerHTML = `<p>You have ${count} items</p>`",
            &[("markup-text", "You have ${count} items")],
        ),
        (
            "view.innerHTML = `<p>Read the <a href=\"/a\">guide</a> first.</p>`",
            &[("markup-text", "Read the <a href=\"/a\">guide</a> first.")],
        ),
        // One of a letter only, as `done`, is seen as it is there.
        ("view.innerHTML = '<b>done</b>'", &[("markup-text", "done")]),
        (
            "view.innerHTML = String.raw`<b>Hello</b>`",
            &[("markup-text", "Hello")],
        ),
        // What another tag makes of it is not known.
        (
            "view.innerHTML = user.raw`<b>Hello</b>`",
            &[
                ("text-unfollowed", "user.raw`<b>Hello</b>`"),
                ("markup-text-undecided", "Hello"),
            ],
        ),
        // There is no text in it.
        ("view.innerHTML = '<hr>'", &[]),
        ("view.innerHTML = '&times;'", &[]),
        ("view.innerHTML = `<div class=\"card\"></div>`", &[]),
        ("view.innerHTML = ''", &[]),
    ]);
}

#[test]
fn each_place_that_shows_markup_takes_it_so() {
    check(&[
        ("view.outerHTML = '<p>Gone</p>'", &[("markup-text", "Gone")]),
        (
            "view.insertAdjacentHTML('beforeend', '<p>New</p>')",
            &[("markup-text", "New")],
        ),
        (
            "document.write('<p>One</p>', '<p>Two</p>')",
            &[("markup-text", "One"), ("markup-text", "Two")],
        ),
        ("document.writeln('<p>One</p>')", &[("markup-text", "One")]),
        // It is a tag for one who reads this.
        (
            "view.outerText = '<p>Gone</p>'",
            &[("text-unfollowed", "'<p>Gone</p>'")],
        ),
        (
            "view.insertAdjacentText('beforeend', '<p>New</p>')",
            &[("text-unfollowed", "'<p>New</p>'")],
        ),
    ]);
}

#[test]
fn one_report_stands_for_the_values_of_markup() {
    check(&[
        (
            "view.innerHTML = `<td>${user.name}</td><td>${user.age}</td>`",
            &[("markup-value", "user.name")],
        ),
        (
            "view.innerHTML = `<b>Name:</b> ${user.name} <i>${user.age}</i>`",
            &[("markup-text", "Name:"), ("markup-value", "user.name")],
        ),
        // Each write has one.
        (
            "view.innerHTML = `<b>${count}</b>`; view.outerHTML = `<b>${html}</b>`",
            &[("markup-value", "count"), ("markup-value", "html")],
        ),
        // None of it is written there.
        ("view.innerHTML = html", &[("text-unfollowed", "html")]),
        (
            "view.innerHTML = make(user)",
            &[("text-unfollowed", "make(user)")],
        ),
    ]);
}

#[test]
fn a_value_that_is_localized_or_is_no_text_passes_in_markup() {
    for value in [
        "intent('Drafts')",
        "(intent('Drafts') as string)",
        "noIntent(user.name, 'A name')",
        "ok ? intent('On') : intent('Off')",
        "ok ? intent('On') : ''",
        "ok && intent('On')",
        "intent('On') || '—'",
        "ok ? '×' : ''",
        "'×'",
        "12",
        // A call may hand on what it is given.
        "make(intent('Drafts'))",
        "make(intent('Drafts'), '×')",
        "user.make(make(intent('Drafts')))",
        "intent('Drafts').replace('<', noIntent('&lt;', 'It is escaped'))",
    ] {
        check(&[(&format!("view.innerHTML = `<h1>${{{value}}}</h1>`"), &[])]);
    }
}

#[test]
fn a_value_that_may_be_a_text_left_as_it_is_stops_in_markup() {
    for value in [
        "user.name",
        "make()",
        "make(12, '×')",
        "make(user.name)",
        "make(intent('Drafts'), user.name)",
        "make(...intent('Drafts'))",
        "user.all.join('')",
        "user.all.join(intent(', '))",
        "['×', user.name].join('')",
        "ok ? intent('On') : user.name",
        "user.name || intent('Nobody')",
        "ok && user.name",
        "count + 1",
    ] {
        let told = told(&format!("view.innerHTML = `<h1>${{{value}}}</h1>`"));
        assert_eq!(told, [("markup-value".to_owned(), value.to_owned())]);
    }
    // A side of a condition that has no text is read for itself.
    check(&[(
        "view.innerHTML = `<h1>${ok ? user.name : ''}</h1>`",
        &[("markup-value", "user.name")],
    )]);
}

#[test]
fn a_value_a_const_holds_is_read_in_markup_as_it_is_anywhere() {
    let text = source(
        "const LABELS = { save: intent('Save'), more: intent('More') }\n\
         const more = () => intent('More of them')\n\
         export function render(view, key) {\n  \
         const title = intent('Drafts')\n  \
         const late = 'Late'\n  \
         view.innerHTML = `<h1>${title}</h1><b>${LABELS.save}</b>${more()}`\n  \
         view.innerHTML = `<b>${late}</b>`\n}\n",
    );
    let analysis = ask(&text);
    assert_eq!(
        records(&analysis, &text, Severity::Error),
        [("markup-value".to_owned(), "late".to_owned())]
    );
    // What it holds is asked about where it is written.
    assert_eq!(
        records(&analysis, &text, Severity::Warning),
        [("text-undecided".to_owned(), "'Late'".to_owned())]
    );
}

#[test]
fn a_table_put_in_markup_is_told_of_once() {
    let text = source(
        "const LABELS = { save: intent('Save') }\n\
         export function render(view, ok) {\n  \
         view.innerHTML = ok ? '<b>Hello</b>' : LABELS\n}\n",
    );
    assert_eq!(
        records(&ask(&text), &text, Severity::Error),
        [
            ("markup-text".to_owned(), "Hello".to_owned()),
            ("markup-value".to_owned(), "LABELS".to_owned()),
        ]
    );
}

#[test]
fn a_message_that_is_declared_only_is_no_text_to_put_in_markup() {
    check(&[(
        "view.innerHTML = `<h1>${mf2`Declared`}</h1><b>${count}</b>`",
        &[
            ("sink-descriptor", "mf2`Declared`"),
            ("markup-value", "count"),
        ],
    )]);
    // One that a name holds is told of where it is read, and once.
    let text = source(
        "const declared = mf2`Declared`\n\
         export function render(view: HTMLElement) {\n  \
         view.innerHTML = `<h1>${declared}</h1>`\n}\n",
    );
    assert_eq!(
        records(&ask(&text), &text, Severity::Error),
        [("declaration-read".to_owned(), "declared".to_owned())]
    );
}

#[test]
fn a_message_that_holds_a_tag_is_no_markup() {
    let text = source(
        "export const read = mf2`Read <b>this</b>`\n\
         export const first = () => intent('Read <i>that</i> first')\n",
    );
    let analysis = ask(&text);
    assert_eq!(analysis.outcome(), UnitOutcome::Checked);
    assert_eq!(analysis.diagnostics(), []);
    assert_eq!(parts_of(&text, analysis.unasked_markup()), [""; 0]);
}

#[test]
fn a_message_in_markup_is_declared_as_it_is_anywhere() {
    let text = unit(
        "view.innerHTML = `<h1>${intent('Drafts')}</h1>\
         <i title=\"${ok ? intent('On') : ''}\">${make(intent('Close'))}</i>`\n  \
         return noIntent(`<b>${intent('Kept')}</b>`, 'It is made elsewhere')",
    );
    let analysis = ask(&text);
    let messages: Vec<(u64, u64)> = declared(&analysis)
        .into_iter()
        .filter(|(role, _)| *role == OccurrenceRole::IntentLiteral)
        .map(|(_, range)| range)
        .collect();
    assert_eq!(
        messages,
        ["'Drafts'", "'On'", "'Close'", "'Kept'"].map(|message| at(&text, message))
    );
}

#[test]
fn what_is_written_in_a_value_of_markup_is_told_of_where_it_is() {
    check(&[
        (
            "view.innerHTML = `<ul>${user.all.map((one) => `<li>${one.name} (new)</li>`)\
             .join('')}</ul>`",
            &[
                (
                    "markup-value",
                    "user.all.map((one) => `<li>${one.name} (new)</li>`).join('')",
                ),
                ("markup-text-undecided", "${one.name} (new)"),
            ],
        ),
        (
            "view.innerHTML = `<b>${make('Label')}</b>`",
            &[
                ("markup-value", "make('Label')"),
                ("text-undecided", "'Label'"),
            ],
        ),
        // What chooses a side is no part of the markup.
        (
            "view.innerHTML = `<b>${make('Chosen') ? 'On' : '×'}</b>`",
            &[("markup-text", "'On'"), ("text-undecided", "'Chosen'")],
        ),
        (
            "view.innerHTML = `<b>${make('Chosen') && 'On'}</b>`",
            &[("markup-text", "'On'"), ("text-undecided", "'Chosen'")],
        ),
        // Nor is what a call that makes all of it is given.
        (
            "view.innerHTML = user.all.map((one) => `<li>${one.name} (new)</li>`).join('')",
            &[
                (
                    "text-unfollowed",
                    "user.all.map((one) => `<li>${one.name} (new)</li>`).join('')",
                ),
                ("markup-text-undecided", "${one.name} (new)"),
            ],
        ),
        // Nothing is made of a value where no reader sees it, but what it is
        // made with is written for a place of its own.
        (
            "view.innerHTML = `<b class=\"${'Lead ' + (ok ? 'On' : 'Off')}\"></b>`",
            &[],
        ),
        (
            "view.innerHTML = `<b class=\"${make('Lead')}\"></b>`",
            &[("text-undecided", "'Lead'")],
        ),
    ]);
}

#[test]
fn a_call_that_shows_nothing_is_no_text_where_no_reader_sees_it() {
    // As in the value of a property that holds no text.
    check(&[
        (
            "view.innerHTML = `<b class=\"${['Lead', 'Wide'].join(' ')}\"></b>`",
            &[],
        ),
        (
            "view.innerHTML = `<b title=\"${['Lead', 'Wide'].join(' ')}\"></b>`",
            &[
                ("markup-value", "['Lead', 'Wide'].join(' ')"),
                ("text-undecided", "'Lead'"),
                ("text-undecided", "'Wide'"),
            ],
        ),
    ]);
}

#[test]
fn each_text_of_markup_is_asked_about_where_it_may_be_shown() {
    check(&[
        ("const card = `<div class=\"card\"></div>`", &[]),
        (
            "const card = `<div>Archive</div><p>Empty the bin</p>`",
            &[
                ("markup-text-undecided", "Archive"),
                ("markup-text-undecided", "Empty the bin"),
            ],
        ),
        (
            "return `<p title=\"Now\">You have ${count} items</p>`",
            &[
                ("markup-text-undecided", "Now"),
                ("markup-text-undecided", "You have ${count} items"),
            ],
        ),
        // One of a letter only is a name anywhere else.
        (
            "make('done', '<b>done</b>')",
            &[("markup-text-undecided", "done")],
        ),
        // A value is what its author makes it.
        ("return `<td>${user.name}</td>`", &[]),
        (
            "return '<td>' + user.name + '</td><td>Total</td>'",
            &[("markup-text-undecided", "Total")],
        ),
        (
            "let rows = '<ul>'; rows += '<li>One</li>'; rows += '</ul>'",
            &[("markup-text-undecided", "One")],
        ),
        (
            "return html`<p>Shown ${make`<b>Inner</b>`}</p>`",
            &[
                ("markup-text-undecided", "Shown ${make`<b>Inner</b>`}"),
                ("markup-text-undecided", "Inner"),
            ],
        ),
        (
            "return String.raw`<b>\\d</b>`",
            &[("markup-text-undecided", "\\d")],
        ),
        // The one tag may be in a value.
        (
            "make(`${ok ? '<b>Open</b>' : ''}`)",
            &[("markup-text-undecided", "Open")],
        ),
        (
            "return `<p>${ok ? 'On' : 'Off'}</p>`",
            &[
                ("markup-text-undecided", "'On'"),
                ("markup-text-undecided", "'Off'"),
            ],
        ),
        // A value beside them may be of the same text, but for a message.
        (
            "return `<p>${make(user)} ${ok ? 'On' : 'Off'}</p>`",
            &[(
                "markup-text-undecided",
                "${make(user)} ${ok ? 'On' : 'Off'}",
            )],
        ),
        (
            "return `<p>${intent('Seats')} ${ok ? 'On' : 'Off'}</p>`",
            &[
                ("markup-text-undecided", "'On'"),
                ("markup-text-undecided", "'Off'"),
            ],
        ),
    ]);
}

#[test]
fn what_one_side_of_a_condition_writes_hides_no_text_from_another() {
    check(&[
        (
            "view.innerHTML = `<p>${ok ? '<b translate=\"no\">' : '<b>'}\
             ${noIntent(user.name, 'A name')}</b> wrote to you</p>`",
            &[(
                "markup-text",
                "${ok ? '<b translate=\"no\">' : '<b>'}\
                 ${noIntent(user.name, 'A name')}</b> wrote to you",
            )],
        ),
        (
            "view.innerHTML = `<input type=\"${ok ? 'submit' : 'button'}\" value=\"Save\">`",
            &[("markup-text", "Save")],
        ),
        (
            "view.innerHTML = `<b ${ok ? 'title' : 'aria-label'}=\"Close\">×</b>`",
            &[("markup-text", "Close")],
        ),
        (
            "return `<b ${ok && 'translate=\"no\"'}>${count} items</b>`",
            &[("markup-text-undecided", "${count} items")],
        ),
    ]);
}

#[test]
fn a_text_that_goes_on_in_another_line_is_told_of_once() {
    check(&[(
        "view.innerHTML = '<p>Write <span>by phone<br>or mail</span></p>'",
        &[("markup-text", "Write <span>by phone<br>or mail</span>")],
    )]);
}

#[test]
fn a_text_is_where_it_is_though_a_condition_may_write_more() {
    check(&[
        (
            "view.innerHTML = `Saved${problem ? `<br>${problem}` : ''}`",
            &[("markup-text", "Saved"), ("markup-value", "problem")],
        ),
        (
            "view.innerHTML = '<b>Saved</b> it' + (problem ? '<br>' + problem : '')",
            &[
                ("markup-text", "'<b>Saved</b> it'"),
                ("markup-value", "problem"),
            ],
        ),
        // What it writes on the same line is a part of the text.
        (
            "view.innerHTML = `Saved${count ? ' all' : ''}<br>`",
            &[("markup-text", "Saved${count ? ' all' : ''}")],
        ),
        (
            "view.innerHTML = '<b>Saved</b> ' + (count ? 'all' : 'one')",
            &[("markup-text", "'<b>Saved</b> ' + (count ? 'all' : 'one')")],
        ),
    ]);
}

#[test]
fn what_is_put_in_an_attribute_that_may_hold_a_text_is_asked_about_as_anywhere() {
    check(&[
        // A tag gives each of these the value itself.
        (
            "return html`<my-list .items=${[{ name: 'First one' }]}></my-list>`",
            &[("text-undecided", "'First one'")],
        ),
        (
            "return html`<my-tip .text=${ok ? 'Close it' : 'close'}></my-tip>`",
            &[("text-undecided", "'Close it'")],
        ),
        // It may be markup, which is read as anywhere.
        (
            "return html`<my-icon .innerHTML=${'<i class=\"dot\"></i>'}></my-icon>`",
            &[],
        ),
        (
            "return html`<my-card .body=${`<${tag}>loading...</${tag}>`}></my-card>`",
            &[("markup-text-undecided", "loading...")],
        ),
        (
            "return html`<my-card .body=${`<b>${intent('Save it')}</b>`}></my-card>`",
            &[],
        ),
        // What is in it does not say what the markup around it is.
        ("return html`<${Bar} style=${`width: ${percent}%`} />`", &[]),
        (
            "return html`<${Bar} label=${`${intent('Save it')} (${ok})`} />`",
            &[],
        ),
        // A reader is told this one, whatever word it is.
        (
            "return html`<b title=${ok ? 'Open it now' : 'close'}>×</b>`",
            &[
                ("markup-text-undecided", "'Open it now'"),
                ("markup-text-undecided", "'close'"),
            ],
        ),
        (
            "return html`<b title=${ok ? intent('Open it') : `close ${count}`}>×</b>`",
            &[("markup-text-undecided", "`close ${count}`")],
        ),
        // What is localized in it already is no part of the text beside it.
        (
            "return html`<b title=${`${intent('Open it')} ${ok ? 'now' : ''}`}>×</b>`",
            &[("markup-text-undecided", "'now'")],
        ),
        (
            "return html`<b title=${`${name} ${ok ? 'now' : ''}`}>×</b>`",
            &[("markup-text-undecided", "`${name} ${ok ? 'now' : ''}`")],
        ),
        (
            "return noIntent(html`<b title=${ok && 'close'}>×</b>`, 'Names')",
            &[("markup-text-undecided", "'close'")],
        ),
        // Signs in quotes before it are no end of the tag, and what is in
        // quotes with it is one text.
        (
            "return html`<my-tip class=\"[&>svg]:p-1\" title=${'close'} .text=${'Close it'}></my-tip>`",
            &[
                ("markup-text-undecided", "'close'"),
                ("text-undecided", "'Close it'"),
            ],
        ),
        (
            "return html`<b title=\"State=${ok ? 'Open' : 'Closed'}\">×</b>`",
            &[(
                "markup-text-undecided",
                "State=${ok ? 'Open' : 'Closed'}",
            )],
        ),
        // One that is a part of a value is named with that, once.
        (
            "return html`<b title=${'Open'}-now>×</b>`",
            &[("markup-text-undecided", "${'Open'}-now")],
        ),
        (
            "return html`<b title=${'Open'}/now>×</b>`",
            &[("markup-text-undecided", "${'Open'}/now")],
        ),
        (
            "return html`<b title=${'Open'}${'It'}>×</b>`",
            &[("markup-text-undecided", "${'Open'}${'It'}")],
        ),
        (
            "return html`<b title=a=${'Open'}>×</b>`",
            &[("markup-text-undecided", "a=${'Open'}")],
        ),
        // After the tag, a `=` is a part of the text.
        (
            "return html`<b>5 =${'apples'} </b>`",
            &[("markup-text-undecided", "5 =${'apples'}")],
        ),
        // Nothing says that a reader is told this one, and one side of the
        // condition does so of the next.
        (
            "return html`<input type=${last ? 'submit' : 'text'} value=${'Save it'}>`",
            &[("text-undecided", "'Save it'")],
        ),
        (
            "return html`<input type=\"${last ? 'submit' : 'text'}\" value=${'save'}>`",
            &[("markup-text-undecided", "'save'")],
        ),
        (
            "return `<input type=\"${last ? 'submit' : 'text'}\" value=\"${'Save it'}\">`",
            &[("markup-text-undecided", "'Save it'")],
        ),
        // The tag is made with this, and the markup is not.
        (
            "return html({ label: 'Save it' })`<b>5</b>`",
            &[("text-undecided", "'Save it'")],
        ),
        (
            "return noIntent(html({ label: 'Save it' })`<b>5</b>`, 'Names')",
            &[],
        ),
        // It reads as a name where it is as it is spelled.
        (
            "return `<my-tip text=\"${`a\\x20b`}\"></my-tip>`",
            &[("text-undecided", "`a\\x20b`")],
        ),
        (
            "return `<my-tip text=\"${String.raw`a\\x20b`}\"></my-tip>`",
            &[],
        ),
        (
            "return html`<my-tip ...${{ text: 'Close it' }}></my-tip>`",
            &[("text-undecided", "'Close it'")],
        ),
        // In markup, it is a part of that.
        (
            "return `<my-tip text=\"${ok ? 'Close it' : `Close ${count}`}\"></my-tip>`",
            &[
                ("text-undecided", "'Close it'"),
                ("text-undecided", "`Close ${count}`"),
            ],
        ),
        (
            "view.innerHTML = '<my-tip text=\"' + (ok ? 'Close it' : 'close') + '\"></my-tip>'",
            &[("text-undecided", "'Close it'")],
        ),
        // An attribute that holds none does so here too.
        (
            "return html`<b class=${ok ? 'Is on' : ''} id=\"${'The one'}\"></b>`",
            &[],
        ),
        // Nor is one that starts before the attribute, or ends after it.
        (
            "return '<my-tip text=\"Close it' + count + ' now\"></my-tip>'",
            &[],
        ),
        // `noIntent()` keeps it, as anywhere.
        (
            "return noIntent(html`<my-list .items=${[{ name: 'First one' }]}></my-list>`, 'Names')",
            &[],
        ),
        (
            "return noIntent(`<my-tip text=\"${'Close it'}\">${user.name}</my-tip>`, 'Names')",
            &[],
        ),
    ]);
}

#[test]
fn a_string_that_is_no_markup_is_asked_about_as_one() {
    check(&[
        (
            "return 'Items < 10 and > 5'",
            &[("text-undecided", "'Items < 10 and > 5'")],
        ),
        (
            "return `Give an Array<${count}>`",
            &[("text-undecided", "`Give an Array<${count}>`")],
        ),
        (
            "return 'Usage: open <path>'",
            &[("text-undecided", "'Usage: open <path>'")],
        ),
        (
            "return `Ada <${user.mail}>`",
            &[("text-undecided", "`Ada <${user.mail}>`")],
        ),
        // Read as markup, none of these would show a word, or not all.
        (
            "return user.name ?? '<Unassigned>'",
            &[("text-undecided", "'<Unassigned>'")],
        ),
        (
            "return ['<select one>', '<Image missing>']",
            &[
                ("text-undecided", "'<select one>'"),
                ("text-undecided", "'<Image missing>'"),
            ],
        ),
        (
            "return '<script> tags are not allowed'",
            &[("text-undecided", "'<script> tags are not allowed'")],
        ),
        (
            "return 'Usage: copy <source> <target>'",
            &[("text-undecided", "'Usage: copy <source> <target>'")],
        ),
        // What is only compared is not joined.
        (
            "return (user.kind === 'Draft <1>') + ' kept'",
            &[("text-undecided", "' kept'")],
        ),
        // Each of what is joined is one.
        (
            "return 'At ' + count + ' < ' + user.most + ' of all'",
            &[("text-undecided", "'At '"), ("text-undecided", "' of all'")],
        ),
        // One that starts with a tag does not start the text.
        (
            "return 'Press ' + `<b>${user.key} now`",
            &[
                ("text-undecided", "'Press '"),
                ("text-undecided", "`<b>${user.key} now`"),
            ],
        ),
        // One of them may be markup by itself.
        (
            "return make('Hello ' + user.name) + ' <b>'",
            &[("text-undecided", "'Hello '")],
        ),
    ]);
}

#[test]
fn a_place_that_holds_no_text_holds_no_markup() {
    check(&[
        ("console.log(`<b>Hello</b>`)", &[]),
        ("view.id = '<b>Hello</b>'", &[]),
        ("if (html === '<b>Hello</b>') return", &[]),
    ]);
}

#[test]
fn no_intent_around_markup_keeps_its_values_and_not_its_texts() {
    check(&[
        ("return noIntent(`<b>${user.name}</b>`, 'A name')", &[]),
        (
            "view.innerHTML = noIntent(`<b>${user.name}</b><i>${user.age}</i>`, 'A user')",
            &[],
        ),
        (
            "view.innerHTML = noIntent(`<b>Hello ${user.name}</b><i>New</i>`, 'A user')",
            &[
                ("markup-text-undecided", "Hello ${user.name}"),
                ("markup-text-undecided", "New"),
            ],
        ),
        (
            "view.innerHTML = noIntent('<b>' + (ok ? 'On' : user.name) + '</b>', 'A mode')",
            &[("markup-text-undecided", "'On'")],
        ),
        // What makes a value is written for a place of its own.
        (
            "return noIntent(`<b>${make('Label')}</b>`, 'A name')",
            &[("text-undecided", "'Label'")],
        ),
        (
            "return noIntent(`<b>${noIntent('Acme', 'The brand')}</b>`, 'A name')",
            &[],
        ),
        // So is what chooses one.
        (
            "return noIntent(`<b>${make('Mode') ? user.name : ''}</b>`, 'A name')",
            &[("text-undecided", "'Mode'")],
        ),
        // It keeps what else it holds as it is.
        (
            "return noIntent(['<b>Acme</b>', 'Beta'], 'Names')",
            &[("markup-text-undecided", "Acme")],
        ),
        // One that is no markup is kept, whatever it reads as.
        ("return noIntent('Hello', 'A name')", &[]),
        ("return noIntent('Usage: open <path>', 'A name')", &[]),
        (
            "return noIntent('Usage: copy <source> <target>', 'A name')",
            &[],
        ),
        (
            "return noIntent('data:image/svg+xml,<svg xmlns=\"a\"><path/></svg>', 'An icon')",
            &[],
        ),
    ]);
}

#[test]
fn what_no_intent_keeps_in_markup_is_listed_as_the_source_has_it() {
    let text = unit(
        "return `<b>${make(noIntent('Mode', 'A key')) ? noIntent('Acme', 'The brand') : ''}</b>`",
    );
    let analysis = ask(&text);
    let kept: Vec<&str> = analysis.kept_texts().iter().map(KeptText::text).collect();
    assert_eq!(kept, ["Mode", "Acme"]);
}

#[test]
fn what_no_intent_keeps_where_text_is_shown_is_no_markup() {
    check(&[
        ("view.textContent = noIntent('<b>Hello</b>', 'Code')", &[]),
        (
            "view.title = ok ? noIntent('<b>Hello</b>', 'Code') : ''",
            &[],
        ),
        (
            "view.textContent = noIntent('<b>Hello</b>', 'Code') || ''",
            &[],
        ),
        ("view.append(noIntent('<b>Hello</b>', 'Code'))", &[]),
        ("alert(noIntent('<b>Hello</b>', 'Code'))", &[]),
        (
            "document.querySelector('p').textContent = noIntent('<b>Hello</b>', 'Code')",
            &[],
        ),
        // Its value may be shown as either.
        (
            "make(noIntent('<b>Hello</b>', 'Code'))",
            &[("markup-text-undecided", "Hello")],
        ),
    ]);
}

#[test]
fn what_an_annotation_keeps_is_no_markup() {
    let text = source(
        "/* @intlify { \"noIntent\": \"Samples of code\" } */\n\
         const SAMPLES = ['<b>Hello</b>', `<i>${2} times</i>`]\n",
    );
    let analysis = ask(&text);
    assert_eq!(analysis.diagnostics(), []);
    assert_eq!(
        parts_of(&text, analysis.kept()[0].strings()),
        ["'<b>Hello</b>'", "`<i>${2} times</i>`"]
    );
}

/// The parts of `text` at `ranges`.
fn parts_of<'t>(text: &'t str, ranges: &[ByteRange]) -> Vec<&'t str> {
    let at = |offset| usize::try_from(offset).expect("a small unit");
    ranges
        .iter()
        .map(|range| &text[at(range.start())..at(range.end())])
        .collect()
}

#[test]
fn what_an_element_marked_not_to_be_translated_holds_is_kept() {
    let text = unit(
        "view.innerHTML = `<b translate=\"no\">Acme ${count}</b><i>New</i>`\n  \
         return '<code translate=no title=\"The code\">run</code>'",
    );
    // It is said whether the strings are asked about or not.
    for asks in [true, false] {
        let profile = dom_profile().with_text_check(asks);
        let analysis = try_analyze(Grammar::TsModule, &text, &profile, &limits());
        let analysis = analysis.expect("the analysis runs");
        assert_eq!(
            records(&analysis, &text, Severity::Error),
            [("markup-text".to_owned(), "New".to_owned())]
        );
        assert_eq!(records(&analysis, &text, Severity::Warning), []);
        assert_eq!(
            parts_of(&text, analysis.kept_markup()),
            ["Acme ${count}", "The code", "run"]
        );
    }
}

#[test]
fn a_string_read_as_markup_is_told_apart_from_one_that_reads_as_a_name() {
    let text = unit(
        "make('done', `<b>${make('<i>In</i>')}</b>`, '<hr>', '<b>One</b>' + make('<b>Now</b>') + '<b>Two</b>')\n  \
         view.innerHTML = '<b>Shown</b>'\n  \
         make(noIntent('<b>Kept</b>', 'Code'))",
    );
    let analysis = ask(&text);
    assert_eq!(parts_of(&text, analysis.unasked()), ["'done'"]);
    // Each that holds a letter is, a tag's too, but for one a place shows, and
    // one that is kept.
    assert_eq!(
        parts_of(&text, analysis.unasked_markup()),
        [
            "`<b>${make('<i>In</i>')}</b>`",
            "'<i>In</i>'",
            "'<hr>'",
            "'<b>One</b>'",
            "'<b>Now</b>'",
            "'<b>Two</b>'"
        ]
    );
}

#[test]
fn what_a_tag_gives_an_attribute_is_listed_as_what_is_in_its_quotes_is() {
    let text = unit(
        "make(html`<b title=${'Open'}>×</b>`)\n  \
         make(noIntent(html`<i title=${'Close'}>×</i>`, 'Names'))",
    );
    let analysis = ask(&text);
    assert_eq!(
        records(&analysis, &text, Severity::Warning),
        [
            ("markup-text-undecided".to_owned(), "'Open'".to_owned()),
            ("markup-text-undecided".to_owned(), "'Close'".to_owned())
        ]
    );
    // One that `noIntent()` keeps is not.
    assert_eq!(
        parts_of(&text, analysis.unasked_markup()),
        ["`<b title=${'Open'}>×</b>`", "'Open'"]
    );
}

#[test]
fn a_unit_tells_of_no_text_of_markup_where_strings_are_not_asked_about() {
    let text = unit("view.innerHTML = '<b>Shown</b>'\n  return '<b>Hello</b>'");
    let analysis = try_analyze(Grammar::TsModule, &text, &dom_profile(), &limits());
    let analysis = analysis.expect("the analysis runs");
    assert_eq!(records(&analysis, &text, Severity::Warning), []);
    // What a place shows stops all the same.
    assert_eq!(
        records(&analysis, &text, Severity::Error),
        [("markup-text".to_owned(), "Shown".to_owned())]
    );
}

/// What `statement` is asked about where one string is listed, and one record
/// stands for the rest.
fn asked_by_one(statement: &str) -> Vec<(String, String)> {
    let text = unit(statement);
    let profile = dom_profile().with_text_check(true);
    let mut bounds = limits();
    bounds.undecided_strings = 1;
    let analysis =
        try_analyze(Grammar::TsModule, &text, &profile, &bounds).expect("the analysis runs");
    records(&analysis, &text, Severity::Warning)
}

#[test]
fn the_texts_of_markup_are_listed_as_the_source_has_them() {
    let listed = asked_by_one("return '<p>' + make('Inner') + '</p><p>Later</p>'");
    assert_eq!(
        listed,
        [
            ("text-undecided".to_owned(), "'Inner'".to_owned()),
            ("text-undecided-rest".to_owned(), "Later".to_owned()),
        ]
    );
}

#[test]
fn the_texts_not_listed_run_to_the_end_of_the_last_to_end() {
    let listed = asked_by_one("make('First', '<p>Read <a title=\"More\">this one</a></p>')");
    assert_eq!(
        listed,
        [
            ("text-undecided".to_owned(), "'First'".to_owned()),
            (
                "text-undecided-rest".to_owned(),
                "Read <a title=\"More\">this one</a>".to_owned()
            ),
        ]
    );
}
