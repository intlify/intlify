// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! Markup in the text and parts output of generated locale modules, run in
//! Node beside the services module: text shows none of a message's markup,
//! parts carry it with its options, and its variable options resolve alike
//! in both, as MF2 resolves markup.

use std::fs;
use std::process::Command;

use intlify_authoring::{
    analyze_message, AnalysisWorkspace, AuthoringLimits, ByteRange, IntegrityDigest, MessageInput,
    MessageProjection, Occurrence, OccurrenceRole, OwnerIdentity, OwnerKind, SourceSnapshot,
    VersionedIdentity,
};
use intlify_execution::{prepare, source_kinds};
use intlify_shared_json::encoding::digest_bytes;
use intlify_target_web::{emit_locale_module, emit_services_module, LocaleMessage};
use serde_json::{json, Value};

/// The projection of `mf2` and its canonical parameter names.
fn analyzed(mf2: &str) -> (MessageProjection, Vec<String>) {
    let owner = OwnerIdentity::new(OwnerKind::Application, "target-test").unwrap();
    let digest = IntegrityDigest::from_hash(digest_bytes(mf2.as_bytes()));
    let snapshot = SourceSnapshot::new(
        owner,
        "target.test",
        &digest.as_str()[7..23],
        VersionedIdentity::literal("intlify-target-web-test", "0"),
        mf2.len() as u64,
        digest.as_str(),
    )
    .unwrap();
    let occurrence = Occurrence::new(
        snapshot,
        ByteRange::new(0, mf2.len() as u64).unwrap(),
        OccurrenceRole::Mf2Declaration,
    )
    .unwrap();
    let limits = AuthoringLimits {
        declarations: 1,
        message_text_bytes: 64 * 1024,
        emitted_mf2_bytes: 128 * 1024,
        extraction_segments: 4096,
        parameter_names: 64,
        parameter_name_bytes: 256,
        metadata_value_bytes: 16 * 1024,
        vocabulary_members: 256,
        projection_nodes: 1 << 16,
        projection_depth: 64,
        diagnostics: 256,
    };
    let analysis = analyze_message(
        MessageInput::Mf2(mf2),
        &occurrence,
        &limits,
        &mut AnalysisWorkspace::new(),
    )
    .unwrap();
    let facts = analysis
        .facts()
        .filter(|_| !analysis.is_blocked())
        .unwrap_or_else(|| panic!("{mf2:?} is not valid: {:?}", analysis.diagnostics()));
    (facts.message().clone(), facts.parameters().to_vec())
}

/// The module message of `source`, defined by `translation` when given, in
/// `locale`.
fn message(source: &str, translation: Option<&str>, locale: &str) -> LocaleMessage {
    let (source, parameters) = analyzed(source);
    let kinds = source_kinds(&source, &parameters).unwrap();
    let definition = translation.map_or(source, |mf2| analyzed(mf2).0);
    LocaleMessage {
        prepared: prepare(&definition, &parameters, &kinds).unwrap(),
        parameters,
        locale: locale.to_owned(),
        text: true,
        markup: None,
    }
}

/// What `script` prints as JSON, run by Node beside the services module and
/// each of `modules`, written as `<name>.mjs`.
fn run(modules: &[(&str, String)], script: &str) -> Value {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("services.mjs"), emit_services_module()).unwrap();
    for (name, module) in modules {
        fs::write(dir.path().join(format!("{name}.mjs")), module).unwrap();
    }
    fs::write(dir.path().join("run.mjs"), script).unwrap();
    let output = Command::new("node")
        .arg("run.mjs")
        .current_dir(dir.path())
        .output()
        .expect("node runs the generated modules");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).unwrap()
}

/// What `check` prints, run after the module of `source` in English loads,
/// with `call(slots)` giving the text and the failures, as `[type, slot]`,
/// of a call.
fn checked(source: &str, check: &str) -> Value {
    let module =
        emit_locale_module("en", &[message(source, None, "en")], "./services.mjs").unwrap();
    run(
        &[("module", module)],
        &format!(
            "const {{ messages }} = await import('./module.mjs')\n\
             const call = slots => {{\n\
               const failures = []\n\
               const text = messages[0](slots, {{ fail: (type, slot) => failures.push([type, slot]), timeZone: 'UTC' }})\n\
               return [text, failures]\n\
             }}\n\
             {check}\n"
        ),
    )
}

/// `message` as a use that assembles it, and only such a use, asks for it.
fn assembled(mut message: LocaleMessage, markup: &[&str]) -> LocaleMessage {
    message.text = false;
    message.markup = Some(markup.iter().map(|name| (*name).to_owned()).collect());
    message
}

/// What `check` prints, run after the module of `messages` in English
/// loads, with `call(index, slots)` giving the parts of message `index`, or
/// its text where it has no parts, and the failures of a call, and
/// `text(index, slots)` the same with its text.
fn printed(messages: &[LocaleMessage], check: &str) -> Value {
    let module = emit_locale_module("en", messages, "./services.mjs").unwrap();
    run(
        &[("module", module)],
        &format!(
            "const module = await import('./module.mjs')\n\
             const formatted = (functions, index, slots) => {{\n\
               const failures = []\n\
               const output = functions[index](slots, {{ fail: (type, slot) => failures.push([type, slot]), timeZone: 'UTC' }})\n\
               return [output, failures]\n\
             }}\n\
             const call = (index, slots) => formatted(module.parts, index, slots)\n\
             const text = (index, slots) => formatted(module.messages, index, slots)\n\
             {check}\n"
        ),
    )
}

/// `value` between the isolating controls.
fn isolated(value: &str) -> String {
    format!("\u{2068}{value}\u{2069}")
}

#[test]
fn text_output_shows_no_markup() {
    let printed = checked(
        "Read the {#link href=|/docs|}documentation{/link}{#icon/} or {#b}{$name}{/b}.",
        "console.log(JSON.stringify(call(['Ada'])))",
    );
    assert_eq!(
        printed,
        json!([
            format!("Read the documentation or {}.", isolated("Ada")),
            []
        ])
    );
}

#[test]
fn a_variable_option_of_markup_resolves_in_text_output_too() {
    let printed = checked(
        "{#link href=$url}docs{/link}",
        "console.log(JSON.stringify([call(['/docs']), call([5]), call([undefined]), call([null])]))",
    );
    assert_eq!(
        printed,
        json!([
            ["docs", []],
            ["docs", []],
            ["docs", [["unresolved-variable", 0], ["bad-option", 0]]],
            ["docs", [["bad-option", 0]]]
        ])
    );
}

#[test]
fn markup_needs_no_locale_service() {
    // Markup formats nothing, so a message of text and markup is generated
    // for a locale the engine's `Intl` refuses, and one that formats a
    // number is not.
    let markup = message(
        "Read the {#link href=$url}docs{/link}{#icon/}.",
        None,
        "x-demo",
    );
    assert!(emit_locale_module("x-demo", &[markup], "./services.mjs").is_ok());
    let number = message("{#b}{$n :number}{/b}", None, "x-demo");
    assert!(emit_locale_module("x-demo", &[number], "./services.mjs").is_err());
}

#[test]
fn a_markup_option_is_read_before_a_declaration_a_later_placeholder_reads() {
    // Slots: `$url`, `$x`. Nothing before the markup records a failure,
    // and its option's failure still comes before the declaration's.
    let printed = checked(
        ".local $a = {$x :string}\n{{{#link href=$url}docs{/link} {$a}}}",
        "console.log(JSON.stringify(call([null, 5])))",
    );
    assert_eq!(
        printed,
        json!([
            format!("docs {}", isolated("{$a}")),
            [["bad-option", 0], ["bad-operand", 1]]
        ])
    );
}

#[test]
fn a_declaration_a_markup_option_reads_is_evaluated_once_in_reading_order() {
    // Slots: `$n`, `$url`. The declaration fails once, where the markup
    // first reads it, and its placeholder shows the fallback value.
    let printed = checked(
        ".local $u = {$url :string}\n{{{$n :number} {#link href=$u}docs{/link} {$u}}}",
        "console.log(JSON.stringify(call([null, 5])))",
    );
    assert_eq!(
        printed,
        json!([
            format!("{} docs {}", isolated("{$n}"), isolated("{$u}")),
            [["bad-operand", 0], ["bad-operand", 1], ["bad-option", 1]]
        ])
    );
}

#[test]
fn parts_list_text_values_and_markup_in_pattern_order() {
    let printed = printed(
        &[assembled(
            message(
                "Read the {#link href=|/docs| target=_blank}documentation{/link}{#icon/} or {#b}{$name}{/b}.",
                None,
                "en",
            ),
            &["b", "icon", "link"],
        )],
        "console.log(JSON.stringify(call(0, ['Ada'])))",
    );
    // Each text run and each value is its own string, the value with its
    // isolating characters; markup is not isolated.
    assert_eq!(
        printed,
        json!([
            [
                "Read the ",
                [0, "link", ["href", "/docs", "target", "_blank"]],
                "documentation",
                [1, "link"],
                [2, "icon"],
                " or ",
                [0, "b"],
                isolated("Ada"),
                [1, "b"],
                "."
            ],
            []
        ])
    );
}

#[test]
fn a_variable_option_of_markup_carries_the_value_or_is_left_out() {
    let printed = printed(
        &[assembled(
            message("{#link href=$url rel=nofollow}docs{/link}", None, "en"),
            &["link"],
        )],
        "const failed = slots => call(0, slots)[0][0][2][1] === undefined\n\
         console.log(JSON.stringify([call(0, ['/docs']), call(0, [5]), call(0, [undefined]), call(0, [null]), failed([null]), failed([true])]))",
    );
    // A number stays a number; an option whose value fails is `undefined`,
    // not the value, which the binding leaves out, and the markup keeps its
    // others. JSON writes `undefined` in an array as `null`, so the last two
    // ask JavaScript.
    let parts = |href: Value| {
        json!([
            [0, "link", ["href", href, "rel", "nofollow"]],
            "docs",
            [1, "link"]
        ])
    };
    assert_eq!(
        printed,
        json!([
            [parts(json!("/docs")), []],
            [parts(json!(5)), []],
            [
                parts(Value::Null),
                [["unresolved-variable", 0], ["bad-option", 0]]
            ],
            [parts(Value::Null), [["bad-option", 0]]],
            true,
            true
        ])
    );
}

#[test]
fn parts_read_a_markup_option_before_a_later_one_evaluates_a_declaration() {
    // Slots: `$n`, `$x`, `$y`, `$z`. The second and third options each read
    // a declaration evaluated there: parts record the failures of what comes
    // before each, the placeholder and the options before it, first, as text
    // does.
    let source = ".local $b = {$y :number}\n.local $c = {$z :number}\n\
                  {{{$n :number} {#link a=$x b=$b c=$c/}}}";
    let printed = printed(
        &[
            assembled(message(source, None, "en"), &["link"]),
            message(source, None, "en"),
        ],
        "const slots = [null, undefined, undefined, undefined]\n\
         console.log(JSON.stringify([call(0, slots), text(1, slots)]))",
    );
    let failures = json!([
        ["bad-operand", 0],
        ["unresolved-variable", 1],
        ["bad-option", 1],
        ["unresolved-variable", 2],
        ["bad-option", 2],
        ["unresolved-variable", 3],
        ["bad-option", 3]
    ]);
    assert_eq!(
        printed,
        json!([
            [
                [
                    isolated("{$n}"),
                    " ",
                    [2, "link", ["a", null, "b", null, "c", null]]
                ],
                failures
            ],
            [format!("{} ", isolated("{$n}")), failures]
        ])
    );
}

#[test]
fn a_message_in_both_forms_joins_its_parts_for_its_text() {
    let mut both = message(
        ".local $u = {$url :string}\n{{{$n :number} {#link href=$u}docs{/link} {$u}}}",
        None,
        "en",
    );
    both.markup = Some(vec!["link".to_owned()]);
    let printed = printed(
        &[both],
        "console.log(JSON.stringify([call(0, [null, 5]), text(0, [null, 5]), text(0, [2, '/a'])]))",
    );
    let fallback = isolated("{$n}");
    // One evaluation gives both: the same failures, in reading order, and
    // the text is the strings of the parts.
    let failures = json!([["bad-operand", 0], ["bad-operand", 1], ["bad-option", 1]]);
    assert_eq!(
        printed,
        json!([
            [
                [
                    fallback.clone(),
                    " ",
                    [0, "link", ["href", Value::Null]],
                    "docs",
                    [1, "link"],
                    " ",
                    isolated("{$u}")
                ],
                failures.clone()
            ],
            [format!("{fallback} docs {}", isolated("{$u}")), failures],
            [format!("{} docs {}", isolated("2"), isolated("/a")), []]
        ])
    );
}

#[test]
fn parts_record_failures_in_reading_order_across_declarations() {
    // Slots: `$n`, `$x`, `$y`. Each declaration is evaluated where a
    // placeholder first reads it, after the parts before it, twice here.
    let printed = printed(
        &[assembled(
            message(
                ".local $a = {$x :string}\n.local $b = {$y :string}\n{{{$n :number} {#b}{$a}{/b} {$b}}}",
                None,
                "en",
            ),
            &["b"],
        )],
        "console.log(JSON.stringify([call(0, [null, 5, 6]), call(0, [1, 'x', 'y'])]))",
    );
    assert_eq!(
        printed,
        json!([
            [
                [
                    isolated("{$n}"),
                    " ",
                    [0, "b"],
                    isolated("{$a}"),
                    [1, "b"],
                    " ",
                    isolated("{$b}")
                ],
                [["bad-operand", 0], ["bad-operand", 1], ["bad-operand", 2]]
            ],
            [
                [
                    isolated("1"),
                    " ",
                    [0, "b"],
                    isolated("x"),
                    [1, "b"],
                    " ",
                    isolated("y")
                ],
                []
            ]
        ])
    );
}

#[test]
fn text_keeps_what_comes_before_each_declaration_it_evaluates() {
    // Slots: `$n`, `$x`, `$y`. As parts are, text is written up to each
    // declaration a placeholder first reads, twice here.
    let printed = checked(
        ".local $a = {$x :string}\n.local $b = {$y :string}\n{{{$n :number} {#b}{$a}{/b} {$b}}}",
        "console.log(JSON.stringify([call([null, 5, 6]), call([1, 'x', 'y'])]))",
    );
    assert_eq!(
        printed,
        json!([
            [
                format!(
                    "{} {} {}",
                    isolated("{$n}"),
                    isolated("{$a}"),
                    isolated("{$b}")
                ),
                [["bad-operand", 0], ["bad-operand", 1], ["bad-operand", 2]]
            ],
            [
                format!("{} {} {}", isolated("1"), isolated("x"), isolated("y")),
                []
            ]
        ])
    );
}

#[test]
fn parts_of_a_message_with_variants_come_from_the_selected_variant() {
    let printed = printed(
        &[assembled(
            message(
                ".input {$count :number}\n.match $count\none {{{#b}One{/b} item}}\n* {{{#b}{$count}{/b} items}}",
                None,
                "en",
            ),
            &["b"],
        )],
        "console.log(JSON.stringify([call(0, [1]), call(0, [3])]))",
    );
    assert_eq!(
        printed,
        json!([
            [[[0, "b"], "One", [1, "b"], " item"], []],
            [[[0, "b"], isolated("3"), [1, "b"], " items"], []]
        ])
    );
}

#[test]
fn only_the_forms_a_message_is_used_in_are_generated() {
    let text_only = message("{#b}Bold{/b}", None, "en");
    let parts_only = assembled(message("{#i}Italic{/i}", None, "en"), &["i"]);
    let mut unused = message("Unused", None, "en");
    unused.text = false;
    let module = emit_locale_module(
        "en",
        &[text_only.clone(), parts_only, unused],
        "./services.mjs",
    )
    .unwrap();
    assert!(module.contains("export const messages = [message0, null, null]\n"));
    assert!(module.contains("export const parts = [null, parts1, null]\n"));
    assert!(module.contains("export const markup = [null, [\"i\"], null]\n"));
    assert!(!module.contains("function parts0") && !module.contains("function message1"));
    assert!(!module.contains("Unused"));
    // A module no use assembles exports no parts and ships no parts code.
    let module = emit_locale_module("en", &[text_only], "./services.mjs").unwrap();
    assert!(!module.contains("parts") && !module.contains("markup"));
    assert!(!module.contains("marked("));
}

#[test]
fn markup_and_option_names_stay_data() {
    let printed = printed(
        &[assembled(
            message(
                "{#__proto__ constructor=|x| __proto__=$v}a{/__proto__}{#constructor/}",
                None,
                "en",
            ),
            &["__proto__", "constructor"],
        )],
        "console.log(JSON.stringify(call(0, ['</a><script>'])))",
    );
    assert_eq!(
        printed,
        json!([
            [
                [
                    0,
                    "__proto__",
                    ["constructor", "x", "__proto__", "</a><script>"]
                ],
                "a",
                [1, "__proto__"],
                [2, "constructor"]
            ],
            []
        ])
    );
}
