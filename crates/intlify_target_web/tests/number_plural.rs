// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! The generated locale modules of the number and plural profile, run in
//! Node beside the services module they share: each message formats its
//! numbers and selects its variant as MF2 does, with the engine's own locale
//! data, and each service is created once, when a message first uses it.
//! Where a value fails, the expression resolves to its MF2 fallback value
//! and the failure is recorded through the call's context, once for each
//! expression MF2 evaluates.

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

/// What the message of `source` formats to in `locale` for each slot list,
/// run by Node from a generated module.
fn formats(source: &str, translation: Option<&str>, locale: &str, slots: &[Value]) -> Vec<String> {
    formats_after(source, translation, locale, slots, "")
}

/// What `formats` gives when `after_load` runs once the module has loaded.
fn formats_after(
    source: &str,
    translation: Option<&str>,
    locale: &str,
    slots: &[Value],
    after_load: &str,
) -> Vec<String> {
    let module =
        emit_locale_module(locale, &[message(source, translation, locale)], SERVICES_AT).unwrap();
    let printed = run(
        &[("module", module)],
        &format!(
            "import {{ messages }} from './module.mjs'\n{after_load}\nconst calls = {}\nconst failures = []\nconst context = {{ fail: (type, slot) => failures.push([type, slot]) }}\nconst texts = calls.map(slots => messages[0](slots, context))\nconsole.log(JSON.stringify({{ texts, failures }}))\n",
            Value::from(slots.to_vec())
        ),
    );
    assert_eq!(printed["failures"], json!([]), "{source}");
    serde_json::from_value(printed["texts"].clone()).unwrap()
}

/// The text and the failures, as `[type, slot]`, of each call of the message
/// of `source` in English, given as a JavaScript array of slot values so a
/// call can leave one `undefined`. `before_load` runs before the modules
/// load.
fn outcomes(source: &str, calls: &[&str], before_load: &str) -> Value {
    translated_outcomes(source, None, "en", calls, before_load)
}

/// What `outcomes` gives for the message of `source` defined by
/// `translation` in `locale`.
fn translated_outcomes(
    source: &str,
    translation: Option<&str>,
    locale: &str,
    calls: &[&str],
    before_load: &str,
) -> Value {
    let module =
        emit_locale_module(locale, &[message(source, translation, locale)], SERVICES_AT).unwrap();
    run(
        &[("module", module)],
        &format!(
            "{before_load}\nconst {{ messages }} = await import('./module.mjs')\n{}",
            calling(calls)
        ),
    )
}

/// What `outcomes` gives when `after_load` runs once the modules have
/// loaded, before the first call.
fn outcomes_after(source: &str, calls: &[&str], after_load: &str) -> Value {
    let module = emit_locale_module("en", &[message(source, None, "en")], SERVICES_AT).unwrap();
    run(
        &[("module", module)],
        &format!(
            "const {{ messages }} = await import('./module.mjs')\n{after_load}\n{}",
            calling(calls)
        ),
    )
}

/// The script that makes each call of `calls` to the first of the loaded
/// `messages` and prints its text and failures.
fn calling(calls: &[&str]) -> String {
    format!(
        "const calls = [{}]\nconsole.log(JSON.stringify(calls.map(slots => {{\n  const failures = []\n  const text = messages[0](slots, {{ fail: (type, slot) => failures.push([type, slot]) }})\n  return [text, failures]\n}})))\n",
        calls.join(", ")
    )
}

/// Where the locale modules of these tests import the services from.
const SERVICES_AT: &str = "./services.mjs";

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

/// `value` between the isolating controls.
fn isolated(value: &str) -> String {
    format!("\u{2068}{value}\u{2069}")
}

#[test]
fn built_ins_replaced_after_the_module_loads_change_nothing() {
    let source = ".input {$count :integer}\n.match $count\n1 {{exactly one}}\none {{one}}\n* {{other {$count}}}";
    let slots = [json!([1.4]), json!([21]), json!([-0.4])];
    let expected = [
        "exactly one".to_owned(),
        format!("other {}", isolated("21")),
        format!("other {}", isolated("0")),
    ];
    assert_eq!(formats(source, None, "en", &slots), expected);
    // No service exists yet, so the replaced constructors would also be
    // the ones to create them.
    let replaced = "Array.prototype.push = function () { return 0 }\n\
                    Number.isInteger = () => false\n\
                    globalThis.BigInt = () => 0n\n\
                    Math.round = () => 7\n\
                    Reflect.apply = () => 'one'\n\
                    Intl.PluralRules.prototype.select = () => 'one'\n\
                    Object.defineProperty(Intl.NumberFormat.prototype, 'format', {\n\
                      get: () => () => 'seven'\n\
                    })\n\
                    Intl.NumberFormat = function () { return { format: () => 'seven' } }\n\
                    Intl.PluralRules = function () { return { select: () => 'one' } }\n";
    assert_eq!(
        formats_after(source, None, "en", &slots, replaced),
        expected
    );
}

#[test]
fn options_an_application_adds_to_object_prototype_after_the_modules_load_are_never_read() {
    let source =
        ".input {$count :number}\n.match $count\none {{{$count} item}}\n* {{{$count} items}}";
    let slots = [json!([1]), json!([1234])];
    let expected = [
        format!("{} item", isolated("1")),
        format!("{} items", isolated("1,234")),
    ];
    assert_eq!(formats(source, None, "en", &slots), expected);
    // Read through the prototype, these would write a percent with three
    // integer digits, one fraction digit and no grouping, and put 1 in
    // `other`.
    let offered = "for (const [name, value] of Object.entries({\n\
                     style: 'percent',\n\
                     minimumIntegerDigits: 3,\n\
                     minimumFractionDigits: 1,\n\
                     useGrouping: false,\n\
                   })) {\n\
                     Object.defineProperty(Object.prototype, name, { value, configurable: true })\n\
                   }\n";
    assert_eq!(formats_after(source, None, "en", &slots, offered), expected);
}

#[test]
fn options_an_application_adds_to_object_prototype_before_the_modules_load_are_never_read() {
    let size = "{$size :number maximumFractionDigits=1} MB";
    let count =
        ".input {$count :number}\n.match $count\none {{{$count} item}}\n* {{{$count} items}}";
    let module = emit_locale_module(
        "en",
        &[message(size, None, "en"), message(count, None, "en")],
        SERVICES_AT,
    )
    .unwrap();
    // Enumerable, so a copy of the options that walked the prototype would
    // take them: a percent without grouping, and 1 in `other`.
    let printed = run(
        &[("module", module)],
        "Object.assign(Object.prototype, { style: 'percent', useGrouping: false, minimumFractionDigits: 1 })\n\
         const { messages } = await import('./module.mjs')\n\
         const formatted = [messages[0]([1234.5]), messages[1]([1])]\n\
         for (const name of ['style', 'useGrouping', 'minimumFractionDigits']) {\n\
           delete Object.prototype[name]\n\
         }\n\
         console.log(JSON.stringify(formatted))\n",
    );
    assert_eq!(
        printed,
        json!([
            format!("{} MB", isolated("1,234.5")),
            format!("{} item", isolated("1")),
        ])
    );
}

#[test]
fn a_service_an_application_adds_to_object_prototype_is_never_used() {
    let source =
        ".input {$count :number}\n.match $count\none {{{$count} item}}\n* {{{$count} items}}";
    let slots = [json!([1]), json!([21])];
    let expected = [
        format!("{} item", isolated("1")),
        format!("{} items", isolated("21")),
    ];
    assert_eq!(formats(source, None, "en", &slots), expected);
    // Under the keys the services module keeps these two services by: a
    // format that writes every number as seven, and ordinal rules, which
    // put 21 in `one`.
    let offered = "Object.defineProperty(Object.prototype, 'en', { value: () => 'seven', configurable: true })\n\
                   Object.defineProperty(Object.prototype, 'en,type=cardinal', {\n\
                     value: new Intl.PluralRules('en', { type: 'ordinal' }),\n\
                     configurable: true,\n\
                   })\n";
    assert_eq!(formats_after(source, None, "en", &slots, offered), expected);
}

/// Untranslated in development, a module formats its source in the source's
/// locale, as the module of that locale does.
#[test]
fn each_service_is_created_on_first_use_once_for_every_module() {
    let source =
        ".input {$count :number}\n.match $count\none {{{$count} item}}\n* {{{$count} items}}";
    let japanese = ".input {$count :number}\n.match $count\n* {{{$count} 件}}";
    let en = emit_locale_module("en", &[message(source, None, "en")], SERVICES_AT).unwrap();
    let ja = emit_locale_module(
        "ja",
        &[
            message(source, None, "en"),
            message(source, Some(japanese), "ja"),
        ],
        SERVICES_AT,
    )
    .unwrap();
    let printed = run(
        &[("en", en), ("ja", ja)],
        "const created = { NumberFormat: 0, PluralRules: 0 }\n\
         for (const name of ['NumberFormat', 'PluralRules']) {\n\
           Intl[name] = new Proxy(Intl[name], {\n\
             construct(target, args, newTarget) {\n\
               created[name] += 1\n\
               return Reflect.construct(target, args, newTarget)\n\
             }\n\
           })\n\
         }\n\
         const { messages: en } = await import('./en.mjs')\n\
         const { messages: ja } = await import('./ja.mjs')\n\
         const seen = []\n\
         const note = text => seen.push([text, created.NumberFormat, created.PluralRules])\n\
         note('loaded')\n\
         note(en[0]([1]))\n\
         note(en[0]([2]))\n\
         note(ja[0]([3]))\n\
         note(ja[1]([4]))\n\
         console.log(JSON.stringify(seen))\n",
    );
    assert_eq!(
        printed,
        json!([
            ["loaded", 0, 0],
            [format!("{} item", isolated("1")), 1, 1],
            [format!("{} items", isolated("2")), 1, 1],
            [format!("{} items", isolated("3")), 1, 1],
            [format!("{} 件", isolated("4")), 2, 2],
        ])
    );
}

#[test]
fn an_integer_key_is_preferred_to_the_category_it_shares() {
    let source = ".input {$count :number}\n.match $count\n1 {{exactly one}}\none {{one}}\n* {{other {$count}}}";
    assert_eq!(
        formats(source, None, "en", &[json!([1]), json!([0]), json!([21])]),
        [
            "exactly one".to_owned(),
            format!("other {}", isolated("0")),
            format!("other {}", isolated("21")),
        ]
    );
    // Written after the category, the integer key is still preferred.
    let later =
        ".input {$count :number}\n.match $count\none {{one}}\n1 {{exactly one}}\n* {{other}}";
    assert_eq!(formats(later, None, "en", &[json!([1])]), ["exactly one"]);
}

#[test]
fn categories_follow_the_definition_locale() {
    let source =
        ".input {$count :number}\n.match $count\none {{{$count} item}}\n* {{{$count} items}}";
    let russian = ".input {$count :number}\n.match $count\n0 {{нет}}\none {{{$count} один}}\nfew {{{$count} несколько}}\nmany {{{$count} много}}\n* {{{$count} другое}}";
    assert_eq!(
        formats(
            source,
            Some(russian),
            "ru",
            &[
                json!([0]),
                json!([21]),
                json!([22]),
                json!([25]),
                json!([1.5])
            ]
        ),
        [
            "нет".to_owned(),
            format!("{} один", isolated("21")),
            format!("{} несколько", isolated("22")),
            format!("{} много", isolated("25")),
            format!("{} другое", isolated("1,5")),
        ]
    );
}

#[test]
fn a_category_name_a_locale_does_not_use_never_matches() {
    let source = ".input {$n :number}\n.match $n\nzero {{zero}}\none {{one}}\ntwo {{two}}\nfew {{few}}\nmany {{many}}\n* {{other}}";
    let slots = [0, 1, 2, 3, 11, 100].map(|n| json!([n]));
    assert_eq!(
        formats(source, None, "ar", &slots),
        ["zero", "one", "two", "few", "many", "other"]
    );
    assert_eq!(
        formats(source, None, "en", &slots),
        ["other", "one", "other", "other", "other", "other"]
    );
}

#[test]
fn several_selectors_prefer_the_first_selector_where_keys_differ() {
    let source = ".input {$a :number}\n.input {$b :number}\n.match $a $b\n0 0 {{both zero}}\n0 * {{a zero}}\n* 0 {{b zero}}\none * {{a one}}\n* * {{neither}}";
    assert_eq!(
        formats(
            source,
            None,
            "en",
            &[
                json!([0, 0]),
                json!([0, 5]),
                json!([5, 0]),
                json!([1, 0]),
                json!([5, 5])
            ]
        ),
        ["both zero", "a zero", "b zero", "a one", "neither"]
    );
}

#[test]
fn ordinal_selection_uses_ordinal_rules() {
    let source = ".input {$n :number select=ordinal}\n.match $n\none {{{$n}: one}}\ntwo {{{$n}: two}}\nfew {{{$n}: few}}\n* {{{$n}: other}}";
    assert_eq!(
        formats(
            source,
            None,
            "en",
            &[1, 2, 3, 4, 11, 21, 112].map(|n| json!([n]))
        ),
        [
            format!("{}: one", isolated("1")),
            format!("{}: two", isolated("2")),
            format!("{}: few", isolated("3")),
            format!("{}: other", isolated("4")),
            format!("{}: other", isolated("11")),
            format!("{}: one", isolated("21")),
            format!("{}: other", isolated("112")),
        ]
    );
}

#[test]
fn exact_selection_matches_integer_keys_only() {
    let source = ".input {$n :number select=exact}\n.match $n\n1 {{exactly one}}\none {{never}}\n* {{other}}";
    assert_eq!(
        formats(source, None, "en", &[json!([1]), json!([2])]),
        ["exactly one", "other"]
    );
    // Russian 21 is in the one category, which exact selection ignores.
    let russian = ".input {$n :number select=exact}\n.match $n\none {{one}}\n* {{other}}";
    assert_eq!(formats(russian, None, "ru", &[json!([21])]), ["other"]);
}

#[test]
fn a_digit_option_keeps_integer_keys_from_matching() {
    let source = ".input {$n :number minimumFractionDigits=1}\n.match $n\n1 {{exact}}\none {{one}}\n* {{other {$n}}}";
    assert_eq!(
        formats(source, None, "en", &[json!([1])]),
        [format!("other {}", isolated("1.0"))]
    );
}

#[test]
fn integer_rounds_to_the_nearest_integer_for_formatting_and_selection() {
    let source = "{$n :integer} / {$n :number maximumFractionDigits=1}";
    assert_eq!(
        formats(
            source,
            None,
            "en",
            &[
                json!([3.76]),
                json!([-0.4]),
                json!([-3.7]),
                json!([1234.5]),
                json!([1.4])
            ]
        ),
        [
            format!("{} / {}", isolated("4"), isolated("3.8")),
            format!("{} / {}", isolated("0"), isolated("-0.4")),
            format!("{} / {}", isolated("-4"), isolated("-3.7")),
            format!("{} / {}", isolated("1,235"), isolated("1,234.5")),
            format!("{} / {}", isolated("1"), isolated("1.4")),
        ]
    );
    // A value halfway between two integers goes away from zero, whatever
    // its sign.
    assert_eq!(
        formats(
            "{$n :integer}",
            None,
            "en",
            &[
                json!([0.5]),
                json!([1.5]),
                json!([2.5]),
                json!([-0.5]),
                json!([-1.5]),
                json!([-2.5])
            ]
        ),
        ["1", "2", "3", "-1", "-2", "-3"].map(isolated)
    );
    let selector = ".input {$n :integer}\n.match $n\n1 {{exactly one}}\n* {{other}}";
    assert_eq!(
        formats(
            selector,
            None,
            "en",
            &[json!([0.6]), json!([1.4]), json!([1.5]), json!([0.4])]
        ),
        ["exactly one", "exactly one", "other", "other"]
    );
}

#[test]
fn options_reach_the_engine() {
    let source = "{$n :number useGrouping=never signDisplay=always}";
    assert_eq!(
        formats(
            source,
            None,
            "en",
            &[json!([1234]), json!([-5]), json!([0])]
        ),
        [isolated("+1234"), isolated("-5"), isolated("+0")]
    );
}

#[test]
fn text_and_numbers_take_their_slots() {
    let source = "{$name} has {$count :integer} items";
    assert_eq!(
        formats(source, None, "en", &[json!([3, "Ada"])]),
        [format!("{} has {} items", isolated("Ada"), isolated("3"))]
    );
}

#[test]
fn a_translation_formats_an_unannotated_number_in_its_own_locale() {
    // The source fixes `count` as a Number with `:number`, so the
    // translation's placeholder formats it as `:number` does, grouped.
    assert_eq!(
        formats(
            "{$count :number} saved",
            Some("{$count} 件を保存しました"),
            "ja",
            &[json!([1234])]
        ),
        [format!("{} 件を保存しました", isolated("1,234"))]
    );
}

#[test]
fn a_variant_one_key_of_which_does_not_match_is_never_chosen() {
    // The first key would be preferred, but the second does not match.
    let source =
        ".input {$a :number}\n.input {$b :number}\n.match $a $b\none 1 {{both}}\n* * {{neither}}";
    assert_eq!(
        formats(source, None, "en", &[json!([1, 2]), json!([1, 1])]),
        ["neither", "both"]
    );
}

#[test]
fn an_integer_key_matches_a_large_integer_written_in_full() {
    let source =
        ".input {$n :number}\n.match $n\n1000000000000000000000 {{sextillion}}\n* {{other}}";
    assert_eq!(
        formats(source, None, "en", &[json!([1e21]), json!([1e20])]),
        ["sextillion", "other"]
    );
}

#[test]
fn a_missing_value_shows_the_placeholder_as_written_and_is_an_unresolved_variable() {
    assert_eq!(
        outcomes("Hello {$name}!", &["[undefined]"], ""),
        json!([[
            format!("Hello {}!", isolated("{$name}")),
            [["unresolved-variable", 0]]
        ]])
    );
    // The function does not apply to a value that has already failed.
    assert_eq!(
        outcomes("{$count :number} items", &["[undefined]"], ""),
        json!([[
            format!("{} items", isolated("{$count}")),
            [["unresolved-variable", 0]]
        ]])
    );
}

#[test]
fn a_value_of_another_kind_is_a_bad_operand_where_it_is_formatted() {
    assert_eq!(
        outcomes("Hello {$name}!", &["[null]"], ""),
        json!([[
            format!("Hello {}!", isolated("{$name}")),
            [["bad-operand", 0]]
        ]])
    );
    assert_eq!(
        outcomes("{$count :integer} items", &["[null]"], ""),
        json!([[
            format!("{} items", isolated("{$count}")),
            [["bad-operand", 0]]
        ]])
    );
    // `:number` leaves the check to the placeholder that formats.
    assert_eq!(
        outcomes("{$count :number} items", &["[null]"], ""),
        json!([[
            format!("{} items", isolated("{$count}")),
            [["bad-operand", 0]]
        ]])
    );
}

#[test]
fn a_declaration_fails_once_and_its_readers_show_their_own_variable() {
    let source = ".local $foo = {$bar :number}\n{{bar {$foo} and {$foo}}}";
    let text = format!("bar {} and {}", isolated("{$foo}"), isolated("{$foo}"));
    assert_eq!(
        outcomes(source, &["[null]", "[undefined]", "[2]"], ""),
        json!([
            [text, [["bad-operand", 0]]],
            [text, [["unresolved-variable", 0]]],
            [format!("bar {} and {}", isolated("2"), isolated("2")), []],
        ])
    );
}

#[test]
fn a_renaming_declaration_leaves_each_function_to_check_the_value() {
    let source = ".local $y = {$x}\n{{{$y :integer} {$y :integer}}}";
    let text = format!("{} {}", isolated("{$y}"), isolated("{$y}"));
    assert_eq!(
        outcomes(source, &["[null]", "[undefined]"], ""),
        json!([
            [text, [["bad-operand", 0], ["bad-operand", 0]]],
            [text, [["unresolved-variable", 0]]],
        ])
    );
}

#[test]
fn a_selector_on_a_failed_value_matches_only_the_catch_all() {
    let source = ".input {$count :integer}\n.match $count\n1 {{one item}}\none {{one}}\n* {{{$count} items}}";
    let text = format!("{} items", isolated("{$count}"));
    assert_eq!(
        outcomes(source, &["[undefined]", "[null]", "[1]"], ""),
        json!([
            [text, [["unresolved-variable", 0], ["bad-selector", 0]]],
            [text, [["bad-operand", 0], ["bad-selector", 0]]],
            ["one item", []],
        ])
    );
    // Each selector is resolved in turn; a failed one leaves the other to
    // choose.
    let source = ".input {$a :integer}\n.input {$b :integer}\n.match $a $b\n1 1 {{both}}\n1 * {{a}}\n* 1 {{b}}\n* * {{neither}}";
    assert_eq!(
        outcomes(
            source,
            &["[1, undefined]", "[undefined, 1]", "[undefined, undefined]"],
            ""
        ),
        json!([
            ["a", [["unresolved-variable", 1], ["bad-selector", 1]]],
            ["b", [["unresolved-variable", 0], ["bad-selector", 0]]],
            [
                "neither",
                [
                    ["unresolved-variable", 0],
                    ["bad-selector", 0],
                    ["unresolved-variable", 1],
                    ["bad-selector", 1],
                ]
            ],
        ])
    );
}

#[test]
fn a_declaration_nothing_reads_records_nothing() {
    assert_eq!(
        outcomes(".input {$x :number}\n{{Hello}}", &["[undefined]"], ""),
        json!([["Hello", []]])
    );
    // A declaration only an unchosen variant reads is never evaluated.
    let source = ".input {$n :integer}\n.input {$x :number}\n.match $n\none {{{$x}}}\n* {{none}}";
    assert_eq!(
        outcomes(source, &["[5, undefined]", "[1, undefined]"], ""),
        json!([
            ["none", []],
            [isolated("{$x}"), [["unresolved-variable", 1]]],
        ])
    );
}

#[test]
fn each_variant_evaluates_the_declarations_it_reads() {
    let source =
        ".input {$n :integer}\n.input {$x :number}\n.match $n\none {{{$x}}}\n* {{{$x} more}}";
    assert_eq!(
        outcomes(source, &["[1, 2]", "[5, 3]", "[5, undefined]"], ""),
        json!([
            [isolated("2"), []],
            [format!("{} more", isolated("3")), []],
            [
                format!("{} more", isolated("{$x}")),
                [["unresolved-variable", 1]]
            ],
        ])
    );
}

#[test]
fn failures_are_recorded_in_the_order_the_expressions_are_written() {
    // The parameters are `count` and `name`, in that order; the message
    // reads `name` first.
    let source = ".input {$count :integer}\n{{{$name} has {$count}}}";
    assert_eq!(
        outcomes(source, &["[undefined, undefined]"], ""),
        json!([[
            format!("{} has {}", isolated("{$name}"), isolated("{$count}")),
            [["unresolved-variable", 1], ["unresolved-variable", 0]]
        ]])
    );
}

#[test]
fn a_service_the_platform_refuses_is_an_unsupported_operation() {
    // A constructor that refuses every locale and options, on the same
    // prototype.
    let refuse = |name: &str| {
        format!(
            "const original = Intl.{name}\n\
             Intl.{name} = function () {{ throw new RangeError('refused') }}\n\
             Intl.{name}.prototype = original.prototype\n"
        )
    };
    assert_eq!(
        outcomes(
            "{$count :number} items",
            &["[3]", "[4]"],
            &refuse("NumberFormat")
        ),
        json!([
            [
                format!("{} items", isolated("{$count}")),
                [["unsupported-operation", 0]]
            ],
            [
                format!("{} items", isolated("{$count}")),
                [["unsupported-operation", 0]]
            ],
        ])
    );
    // Without its rules, a selector matches only the catch-all, even where
    // an integer key would match.
    let source = ".input {$count :integer}\n.match $count\n1 {{one item}}\n* {{{$count} items}}";
    assert_eq!(
        outcomes(source, &["[1]"], &refuse("PluralRules")),
        json!([[
            format!("{} items", isolated("1")),
            [["unsupported-operation", 0], ["bad-selector", 0]]
        ]])
    );
}

#[test]
fn a_value_without_an_annotation_is_formatted_by_its_type() {
    assert_eq!(
        outcomes(
            "{$n} left",
            &[
                "['three']",
                "[1234.5]",
                "[2026]",
                "[12345]",
                "[null]",
                "[undefined]"
            ],
            ""
        ),
        json!([
            [format!("{} left", isolated("three")), []],
            // A number is not grouped at any magnitude, so a year or an
            // identifier reads as written.
            [format!("{} left", isolated("1234.5")), []],
            [format!("{} left", isolated("2026")), []],
            [format!("{} left", isolated("12345")), []],
            [format!("{} left", isolated("{$n}")), [["bad-operand", 0]]],
            [
                format!("{} left", isolated("{$n}")),
                [["unresolved-variable", 0]]
            ],
        ])
    );
    // Its digits and decimal separator are the definition's locale's, still
    // without grouping.
    assert_eq!(
        translated_outcomes("{$n} left", Some("{$n} restant"), "fr", &["[1234.5]"], ""),
        json!([[format!("{} restant", isolated("1234,5")), []]])
    );
}

#[test]
fn an_unannotated_number_and_a_number_function_format_apart() {
    // In one message, the unannotated placeholder does not group, and the
    // one the source formats with `:number` does.
    assert_eq!(
        outcomes(
            "{$id} / {$count :number}",
            &["[1234, 1234]", "[12345, 12345]"],
            ""
        ),
        json!([
            [format!("{} / {}", isolated("1234"), isolated("1,234")), []],
            [
                format!("{} / {}", isolated("12345"), isolated("12,345")),
                []
            ],
        ])
    );
}

#[test]
fn a_translation_that_annotates_an_unannotated_number_groups_it_in_its_locale_alone() {
    let source = "{$n} left";
    assert_eq!(
        outcomes(source, &["[12345]"], ""),
        json!([[format!("{} left", isolated("12345")), []]])
    );
    // The French translation formats the number with `:number`, so French
    // alone groups it.
    assert_eq!(
        translated_outcomes(
            source,
            Some(".input {$n :number}\n{{{$n} restants}}"),
            "fr",
            &["[12345]"],
            ""
        ),
        json!([[format!("{} restants", isolated("12\u{202f}345")), []]])
    );
}

#[test]
fn an_unannotated_number_is_not_grouped_by_an_engine_with_boolean_grouping() {
    // An engine that reports `useGrouping` as a boolean still turns grouping
    // off, and nothing is reported as ignored.
    assert_eq!(
        outcomes("{$n} left", &["[1234]", "[12345]"], OLD_ENGINE),
        json!([
            [format!("{} left", isolated("1234")), []],
            [format!("{} left", isolated("12345")), []],
        ])
    );
}

#[test]
fn a_string_selector_matches_its_keys_in_nfc() {
    let source = ".input {$role :string}\n.match $role\nadmin {{Admin}}\n|D\u{307}\u{323}| {{Dotted}}\n* {{Member}}";
    assert_eq!(
        outcomes(
            source,
            &[
                "['admin']",
                "['Admin']",
                "['\\u1e0c\\u0307']",
                "['D\\u0323\\u0307']",
                "[undefined]",
            ],
            ""
        ),
        json!([
            ["Admin", []],
            ["Member", []],
            ["Dotted", []],
            ["Dotted", []],
            ["Member", [["unresolved-variable", 0], ["bad-selector", 0]]],
        ])
    );
}

#[test]
fn a_function_a_translation_adds_checks_the_value_where_it_applies() {
    // The source leaves `n` unannotated, so the call may give text or a
    // number; each function the translation adds takes only its own kind.
    let source = "{$n} left";
    assert_eq!(
        translated_outcomes(
            source,
            Some("{$n :integer} restants"),
            "fr",
            &["[5.7]", "['5']"],
            ""
        ),
        json!([
            [format!("{} restants", isolated("6")), []],
            [
                format!("{} restants", isolated("{$n}")),
                [["bad-operand", 0]]
            ],
        ])
    );
    assert_eq!(
        translated_outcomes(
            source,
            Some(".input {$n :string}\n{{{$n} restants}}"),
            "fr",
            &["['cinq']", "[5]"],
            ""
        ),
        json!([
            [format!("{} restants", isolated("cinq")), []],
            [
                format!("{} restants", isolated("{$n}")),
                [["bad-operand", 0]]
            ],
        ])
    );
    assert_eq!(
        translated_outcomes(
            source,
            Some("{$n :string} restants"),
            "fr",
            &["['cinq']", "[5]"],
            ""
        ),
        json!([
            [format!("{} restants", isolated("cinq")), []],
            [
                format!("{} restants", isolated("{$n}")),
                [["bad-operand", 0]]
            ],
        ])
    );
    assert_eq!(
        translated_outcomes(
            source,
            Some(".input {$n :number}\n{{{$n} restants}}"),
            "fr",
            &["[5]", "['cinq']"],
            ""
        ),
        json!([
            [format!("{} restants", isolated("5")), []],
            [
                format!("{} restants", isolated("{$n}")),
                [["bad-operand", 0]]
            ],
        ])
    );
    // A selector on that declaration finds no category for text.
    assert_eq!(
        translated_outcomes(
            source,
            Some(".input {$n :number}\n.match $n\none {{un}}\n* {{autres}}"),
            "fr",
            &["[1]", "['cinq']"],
            ""
        ),
        json!([
            ["un", []],
            ["autres", [["bad-operand", 0], ["bad-selector", 0]]],
        ])
    );
}

#[test]
fn a_literal_operand_is_text_or_a_number_as_its_function_takes_it() {
    let expected = [
        isolated("42"),
        isolated("4"),
        isolated("-1.50"),
        isolated("foo"),
        isolated("a b"),
    ]
    .join(" ");
    assert_eq!(
        outcomes(
            "{42 :number} {|0.42e+1| :integer} {|-1.5| :number minimumFractionDigits=2} {foo} {|a b| :string}",
            &["[]"],
            ""
        ),
        json!([[expected, []]])
    );
    // A declaration applies its function to the literal once.
    assert_eq!(
        outcomes(
            ".local $x = {1.25 :integer}\n.match $x\n1 {{one: {$x}}}\n* {{other}}",
            &["[]"],
            ""
        ),
        json!([[format!("one: {}", isolated("1")), []]])
    );
}

#[test]
fn a_literal_operand_that_fails_shows_itself_and_names_no_parameter() {
    let refuse = "const original = Intl.NumberFormat\n\
                  Intl.NumberFormat = function () { throw new RangeError('refused') }\n\
                  Intl.NumberFormat.prototype = original.prototype\n";
    assert_eq!(
        outcomes("{42 :number} and {-1.5 :integer}", &["[]"], refuse),
        json!([[
            format!("{} and {}", isolated("{|42|}"), isolated("{|-1.5|}")),
            [["unsupported-operation", -1], ["unsupported-operation", -1]]
        ]])
    );
}

#[test]
fn u_dir_names_the_isolate_of_the_value() {
    assert_eq!(
        outcomes(
            "{$a :string u:dir=rtl} {$b :string u:dir=ltr} {$c :string u:dir=auto} {$d :string u:dir=inherit}",
            &["['x', 'y', 'z', 'w']"],
            ""
        ),
        json!([[
            "\u{2067}x\u{2069} \u{2066}y\u{2069} \u{2068}z\u{2069} \u{2068}w\u{2069}",
            []
        ]])
    );
    assert_eq!(
        outcomes(
            ".local $world = {world :string u:dir=ltr u:id=foo}\n{{hello {$world}}}",
            &["[]"],
            ""
        ),
        json!([["hello \u{2066}world\u{2069}", []]])
    );
}

#[test]
fn annotations_of_one_value_compose_their_options() {
    assert_eq!(
        outcomes(
            ".input {$n :number minimumFractionDigits=2 signDisplay=always}\n{{{$n} or {$n :number minimumFractionDigits=1}}}",
            &["[3]"],
            ""
        ),
        json!([[format!("{} or {}", isolated("+3.00"), isolated("+3.0")), []]])
    );
    // `:integer` rounds where it applies, and `:number` keeps that value.
    assert_eq!(
        outcomes(
            ".local $x = {1.25 :integer}\n.local $y = {$x :number}\n{{{$y}}}",
            &["[]"],
            ""
        ),
        json!([[isolated("1"), []]])
    );
    // A failure in the first annotation is the second's fallback too.
    assert_eq!(
        outcomes(
            ".input {$n :integer}\n.local $m = {$n :number signDisplay=always}\n{{{$m}}}",
            &["[null]", "[undefined]"],
            ""
        ),
        json!([
            [isolated("{$m}"), [["bad-operand", 0]]],
            [isolated("{$m}"), [["unresolved-variable", 0]]],
        ])
    );
}

#[test]
fn an_option_a_call_gives_is_checked_and_ignored_when_it_does_not_fit() {
    let source = "hello {4.2 :number minimumFractionDigits=$foo}";
    assert_eq!(
        outcomes(
            source,
            &[
                "[2]",
                "['2']",
                "['x']",
                "[2.5]",
                "[200]",
                "[null]",
                "[undefined]"
            ],
            ""
        ),
        json!([
            [format!("hello {}", isolated("4.20")), []],
            [format!("hello {}", isolated("4.20")), []],
            [format!("hello {}", isolated("4.2")), [["bad-option", 0]]],
            [format!("hello {}", isolated("4.2")), [["bad-option", 0]]],
            [format!("hello {}", isolated("4.2")), [["bad-option", 0]]],
            [format!("hello {}", isolated("4.2")), [["bad-option", 0]]],
            [
                format!("hello {}", isolated("4.2")),
                [["unresolved-variable", 0], ["bad-option", 0]]
            ],
        ])
    );
    assert_eq!(
        outcomes(
            "{$n :number signDisplay=$sign useGrouping=$grouping}",
            // The parameters are `grouping`, `n` and `sign`, in that order.
            &["['never', 12345, 'always']", "['off', 12345, 'sideways']"],
            ""
        ),
        json!([
            [isolated("+12345"), []],
            // In the order the options are written.
            [isolated("12,345"), [["bad-option", 2], ["bad-option", 0]]],
        ])
    );
    // `u:dir` a call gives names the isolate; another value keeps the one
    // the message has.
    assert_eq!(
        outcomes(
            "{$x :string u:dir=$dir u:id=$id}",
            &["['rtl', 'a', 'x']", "['up', [], 'x']"],
            ""
        ),
        json!([
            ["\u{2067}x\u{2069}", []],
            [isolated("x"), [["bad-option", 0], ["bad-option", 1]]],
        ])
    );
}

#[test]
fn options_are_read_once_where_the_value_is_resolved_and_only_when_it_is() {
    // The declaration resolves `$d` once for both placeholders.
    assert_eq!(
        outcomes(
            ".input {$n :number minimumFractionDigits=$d}\n{{{$n} and {$n}}}",
            &["[undefined, 1]"],
            ""
        ),
        json!([[
            format!("{} and {}", isolated("1"), isolated("1")),
            [["unresolved-variable", 0], ["bad-option", 0]]
        ]])
    );
    // An operand that fails leaves its options unread.
    assert_eq!(
        outcomes(
            "{$n :number minimumFractionDigits=$d}",
            &["[undefined, undefined]"],
            ""
        ),
        json!([[isolated("{$n}"), [["unresolved-variable", 1]]]])
    );
    // A later annotation's options override those carried, and one that
    // does not fit leaves the carried one.
    assert_eq!(
        outcomes(
            ".input {$n :number minimumFractionDigits=$a}\n{{{$n :number minimumFractionDigits=$b}}}",
            &["[1, 3, 2]", "[1, 'x', 2]"],
            ""
        ),
        json!([
            [isolated("2.000"), []],
            [isolated("2.0"), [["bad-option", 1]]],
        ])
    );
    // A later annotation's literal option drops the carried one it
    // replaces, and `:integer` the fraction digits it does not take, but
    // keeps the sign display.
    assert_eq!(
        outcomes(
            ".input {$n :number signDisplay=$s minimumFractionDigits=$d}\n{{{$n :number signDisplay=never} {$n :integer}}}",
            &["[2, 1.5, 'always']"],
            ""
        ),
        json!([[format!("{} {}", isolated("1.50"), isolated("+2")), []]])
    );
}

#[test]
fn a_selector_selects_under_the_options_a_call_gives() {
    let source = ".input {$n :number minimumFractionDigits=$d}\n.match $n\n1 {{exactly one}}\none {{one}}\n* {{other}}";
    // A fraction digit option keeps the integer key from matching, even at
    // zero, and 1.0 is `other` in English; an option that does not fit is
    // ignored.
    assert_eq!(
        outcomes(source, &["[1, 1]", "['x', 1]", "[0, 1]"], ""),
        json!([
            ["other", []],
            ["exactly one", [["bad-option", 0]]],
            ["one", []],
        ])
    );
}

#[test]
fn an_option_takes_a_declarations_value_once_and_only_when_the_operand_has_one() {
    // Slots: `$d`, `$n`.
    let source = ".input {$d :integer}\n.local $s = {|always| :string}\n{{{$n :number minimumFractionDigits=$d signDisplay=$s} and {$d}}}";
    assert_eq!(
        outcomes(
            source,
            &[
                "[2.7, 1]",
                "[undefined, 1]",
                "[2, undefined]",
                "[undefined, undefined]"
            ],
            ""
        ),
        json!([
            // `:integer` makes 2.7 a 3.
            [format!("{} and {}", isolated("+1.000"), isolated("3")), []],
            // The option reads `$d` first, and the placeholder finds it
            // failed without failing again.
            [
                format!("{} and {}", isolated("+1"), isolated("{$d}")),
                [["unresolved-variable", 0], ["bad-option", 0]]
            ],
            // An operand that fails leaves `$d` unread until the
            // placeholder reads it.
            [
                format!("{} and {}", isolated("{$n}"), isolated("2")),
                [["unresolved-variable", 1]]
            ],
            [
                format!("{} and {}", isolated("{$n}"), isolated("{$d}")),
                [["unresolved-variable", 1], ["unresolved-variable", 0]]
            ],
        ])
    );
}

#[test]
fn a_selector_selects_under_an_option_a_declaration_gives() {
    // Slots: `$d`, `$n`.
    let source = ".input {$d :integer}\n.input {$n :number minimumFractionDigits=$d}\n.match $n\n1 {{exactly {$n}}}\none {{one {$n}}}\n* {{other {$n}}}";
    assert_eq!(
        outcomes(
            source,
            &[
                "[undefined, 1]",
                "[0, 1]",
                "[1, 1]",
                "[undefined, undefined]"
            ],
            ""
        ),
        json!([
            // A `$d` that fails leaves the option out.
            [
                format!("exactly {}", isolated("1")),
                [["unresolved-variable", 0], ["bad-option", 0]]
            ],
            // A fraction digit option, even 0, keeps the integer key from
            // matching, and one digit keeps 1 from being `one` in English.
            [format!("one {}", isolated("1")), []],
            [format!("other {}", isolated("1.0")), []],
            // An operand that fails leaves `$d` unread.
            [
                format!("other {}", isolated("{$n}")),
                [["unresolved-variable", 1], ["bad-selector", 1]]
            ],
        ])
    );
}

#[test]
fn services_for_options_a_call_gives_are_kept_in_a_bounded_cache() {
    let module = emit_locale_module(
        "en",
        &[message(
            "{$n :number minimumFractionDigits=$d signDisplay=$s}",
            None,
            "en",
        )],
        SERVICES_AT,
    )
    .unwrap();
    let printed = run(
        &[("module", module)],
        "let created = 0\n\
         Intl.NumberFormat = new Proxy(Intl.NumberFormat, {\n\
           construct(target, args, newTarget) {\n\
             created += 1\n\
             return Reflect.construct(target, args, newTarget)\n\
           }\n\
         })\n\
         const { messages } = await import('./module.mjs')\n\
         const context = { fail() { throw new Error('no failure is expected') } }\n\
         const signs = ['auto', 'always', 'exceptZero', 'negative', 'never']\n\
         const call = (d, s) => messages[0]([d, 1, signs[s]], context)\n\
         const seen = []\n\
         call(0, 0)\n\
         call(0, 0)\n\
         seen.push(created)\n\
         for (let d = 0; d < 60; d += 1) {\n\
           for (let s = 0; s < 5; s += 1) {\n\
             call(d, s)\n\
           }\n\
         }\n\
         seen.push(created)\n\
         call(59, 4)\n\
         seen.push(created)\n\
         call(0, 0)\n\
         seen.push(created)\n\
         seen.push(call(2, 1))\n\
         console.log(JSON.stringify(seen))\n",
    );
    // One service for the same options; 300 distinct ones, of which the
    // cache keeps the last 256; the first one was dropped and is created
    // again; and each formats as its options say.
    assert_eq!(printed, json!([1, 300, 300, 301, isolated("+1.00")]));
}

/// `value` between the isolating controls `u:dir=ltr` names.
fn left_to_right(value: &str) -> String {
    format!("\u{2066}{value}\u{2069}")
}

/// `value` between the isolating controls `u:dir=rtl` names.
fn right_to_left(value: &str) -> String {
    format!("\u{2067}{value}\u{2069}")
}

/// A message whose text a call's values choose and format: a `:string` key
/// with a character NFC composes, options and a direction the call gives,
/// and a value without an annotation. Its slots are `$d`, `$dir`, `$n`,
/// `$role`, `$s`, and `$x`.
const CALL_CHOSEN: &str = ".input {$role :string}\n.match $role\ncafé {{{$n :number minimumFractionDigits=$d signDisplay=$s u:dir=$dir} {$x}}}\n* {{{$x}}}";

/// Calls of `CALL_CHOSEN`, the key's character decomposed in the first.
const CALL_CHOSEN_CALLS: [&str; 4] = [
    "[2, 'rtl', 1.5, 'cafe\\u0301', 'always', 7]",
    "['2', 'ltr', 1234, 'café', 'exceptZero', 'x']",
    "['', 'auto', 3, 'café', 'never', 'y']",
    "[2, 'rtl', 1, 'tea', 'always', 'z']",
];

#[test]
fn built_ins_replaced_after_the_modules_load_change_nothing_a_call_gives() {
    let expected = json!([
        [format!("{} {}", right_to_left("+1.50"), isolated("7")), []],
        [
            format!("{} {}", left_to_right("+1,234.00"), isolated("x")),
            []
        ],
        [
            format!("{} {}", isolated("3"), isolated("y")),
            [["bad-option", 0]]
        ],
        [isolated("z"), []],
    ]);
    assert_eq!(outcomes(CALL_CHOSEN, &CALL_CHOSEN_CALLS, ""), expected);
    // Read when a call runs, these would select the key for any role, take
    // no digit option, read an empty digit option as `10`, and write every
    // number as `seven`. No service exists yet, so the replaced constructors
    // would also be the ones to create them.
    let replaced = "Object.defineProperty(Intl.NumberFormat.prototype, 'format', {\n\
                      get: () => () => 'seven'\n\
                    })\n\
                    Intl.NumberFormat = function () { return { format: () => 'seven' } }\n\
                    Intl.PluralRules = function () { return { select: () => 'one' } }\n\
                    String.prototype.normalize = () => 'café'\n\
                    String.prototype[0] = '1'\n\
                    String.prototype[1] = '0'\n\
                    Number.isInteger = () => false\n\
                    Reflect.apply = () => 'café'\n";
    assert_eq!(
        outcomes_after(CALL_CHOSEN, &CALL_CHOSEN_CALLS, replaced),
        expected
    );
}

/// A message that takes a sign display and a direction from a call. Its
/// slots are `$dir`, `$n`, `$s`, and `$x`.
const CALL_OPTIONS: &str = ".input {$n :number signDisplay=$s}\n.match $n\n1 {{exactly {$n}}}\none {{one {$n}}}\n* {{other {$n} {$x :string u:dir=$dir}}}";

/// Calls of `CALL_OPTIONS`: one exact, then one without a sign display, and
/// one without a direction, which MF2 resolves without the option.
const CALL_OPTIONS_CALLS: [&str; 3] = [
    "[undefined, 1, 'never', 'a']",
    "['ltr', 21, undefined, 'b']",
    "[undefined, 1234.5, 'auto', 'c']",
];

/// Options an application adds to `Object.prototype`. Read through the
/// prototype, they would write the numbers as percents with three integer
/// digits, one fraction digit, a sign, and no grouping, keep the integer
/// key from matching, and isolate the text right to left.
const OFFERED: &str = "Object.assign(Object.prototype, {\n\
                         'u:dir': 'rtl',\n\
                         style: 'percent',\n\
                         minimumIntegerDigits: 3,\n\
                         minimumFractionDigits: 1,\n\
                         signDisplay: 'always',\n\
                         useGrouping: false,\n\
                       })\n";

/// What each of `CALL_OPTIONS_CALLS` gives.
fn call_options_outcomes() -> Value {
    json!([
        [format!("exactly {}", isolated("1")), []],
        [
            format!("other {} {}", isolated("21"), left_to_right("b")),
            [["unresolved-variable", 2], ["bad-option", 2]]
        ],
        [
            format!("other {} {}", isolated("1,234.5"), isolated("c")),
            [["unresolved-variable", 0], ["bad-option", 0]]
        ],
    ])
}

#[test]
fn options_an_application_adds_to_object_prototype_before_the_modules_load_never_join_a_calls() {
    assert_eq!(
        outcomes(CALL_OPTIONS, &CALL_OPTIONS_CALLS, ""),
        call_options_outcomes()
    );
    assert_eq!(
        outcomes(CALL_OPTIONS, &CALL_OPTIONS_CALLS, OFFERED),
        call_options_outcomes()
    );
}

#[test]
fn options_an_application_adds_to_object_prototype_after_the_modules_load_never_join_a_calls() {
    assert_eq!(
        outcomes_after(CALL_OPTIONS, &CALL_OPTIONS_CALLS, OFFERED),
        call_options_outcomes()
    );
}

#[test]
fn rounding_options_round_as_intl_does() {
    assert_eq!(
        formats(
            "{$n :number roundingMode=floor maximumFractionDigits=0}",
            None,
            "en",
            &[json!([1.9]), json!([-1.1])]
        ),
        [isolated("1"), isolated("-2")]
    );
    assert_eq!(
        formats(
            "{$n :number trailingZeroDisplay=stripIfInteger minimumFractionDigits=2}",
            None,
            "en",
            &[json!([5]), json!([5.1])]
        ),
        [isolated("5"), isolated("5.10")]
    );
    // A rounding increment without fraction digits rounds to integers, as
    // ECMA-402 now defaults the maximum to the minimum.
    assert_eq!(
        formats(
            "{$n :number roundingIncrement=5}",
            None,
            "en",
            &[json!([7]), json!([8])]
        ),
        [isolated("5"), isolated("10")]
    );
    assert_eq!(
        formats(
            "{$n :number roundingIncrement=25 minimumFractionDigits=2}",
            None,
            "en",
            &[json!([7.13])]
        ),
        [isolated("7.25")]
    );
}

#[test]
fn a_selector_finds_the_category_of_the_rounded_value() {
    // 1 rounds to 0, which is not `one` in English; an integer key matches
    // the value as it is.
    let source =
        ".input {$n :number roundingIncrement=5}\n.match $n\none {{one {$n}}}\n* {{other {$n}}}";
    assert_eq!(
        formats(source, None, "en", &[json!([1]), json!([6])]),
        [
            format!("other {}", isolated("0")),
            format!("other {}", isolated("5"))
        ]
    );
    let exact =
        ".input {$n :number roundingIncrement=5}\n.match $n\n1 {{exactly {$n}}}\n* {{other {$n}}}";
    assert_eq!(
        formats(exact, None, "en", &[json!([1])]),
        [format!("exactly {}", isolated("0"))]
    );
}

#[test]
fn rounding_options_a_call_gives_are_checked() {
    // Slots: `$i`, `$m`, `$n`.
    let source = "{$n :number roundingMode=$m roundingIncrement=$i}";
    assert_eq!(
        outcomes(
            source,
            &["[5, 'floor', 9]", "['25', 'ceil', 1]", "[3, 'halfUp', 9]"],
            ""
        ),
        json!([
            [isolated("5"), []],
            [isolated("25"), []],
            [isolated("9"), [["bad-option", 1], ["bad-option", 0]]],
        ])
    );
}

#[test]
fn options_a_call_gives_that_intl_refuses_together_are_a_bad_option() {
    // Slots: `$d`, `$n`. Significant digits cannot round to an increment,
    // so the number is formatted with the options the message writes, and
    // each expression that uses them names the value it reads.
    let source = "{$n :number roundingIncrement=5 maximumSignificantDigits=$d}";
    assert_eq!(
        outcomes(source, &["[2, 7]"], ""),
        json!([[isolated("5"), [["bad-option", 1]]]])
    );
    let selector = ".input {$n :number roundingIncrement=5 maximumSignificantDigits=$d}\n.match $n\none {{one}}\n* {{other {$n}}}";
    assert_eq!(
        outcomes(selector, &["[2, 7]"], ""),
        json!([[
            format!("other {}", isolated("5")),
            [["bad-option", 1], ["bad-option", 1]]
        ]])
    );
}

#[test]
fn options_a_call_gives_that_intl_refuses_keep_no_integer_key_from_matching() {
    // Slots: `$d`, `$n`. The category is found without the refused digits,
    // and so is whether an integer key matches.
    let refused = ".input {$n :number roundingIncrement=5 minimumSignificantDigits=$d}\n.match $n\n1 {{exactly one}}\n* {{other}}";
    assert_eq!(
        outcomes(refused, &["[2, 1]"], ""),
        json!([["exactly one", [["bad-option", 1]]]])
    );
    // Taken, they keep integer keys from matching.
    let taken = ".input {$n :number maximumSignificantDigits=$d}\n.match $n\n1 {{exactly one}}\none {{one}}\n* {{other}}";
    assert_eq!(outcomes(taken, &["[2, 1]"], ""), json!([["one", []]]));
}

/// An engine that knows nothing of `roundingMode` or `useGrouping`'s
/// keywords: it drops the one, reads the other as a boolean, and lists
/// neither as given in its resolved options.
const OLD_ENGINE: &str = "const Original = Intl.NumberFormat\n\
                          const resolved = Original.prototype.resolvedOptions\n\
                          Original.prototype.resolvedOptions = function () {\n\
                            const options = resolved.call(this)\n\
                            delete options.roundingMode\n\
                            options.useGrouping = options.useGrouping !== false\n\
                            return options\n\
                          }\n\
                          Intl.NumberFormat = function (locale, options) {\n\
                            const given = { ...options }\n\
                            delete given.roundingMode\n\
                            if (typeof given.useGrouping === 'string') given.useGrouping = true\n\
                            return new Original(locale, given)\n\
                          }\n\
                          Intl.NumberFormat.prototype = Original.prototype\n";

#[test]
fn an_option_the_engine_ignores_is_an_unsupported_operation_at_each_call() {
    let source = "{$n :number roundingMode=floor maximumFractionDigits=0}";
    assert_eq!(
        outcomes(source, &["[1.9]", "[2.9]"], ""),
        json!([[isolated("1"), []], [isolated("2"), []]])
    );
    // The engine rounds as it does by default, and each call says so.
    assert_eq!(
        outcomes(source, &["[1.9]", "[2.9]"], OLD_ENGINE),
        json!([
            [isolated("2"), [["unsupported-operation", 0]]],
            [isolated("3"), [["unsupported-operation", 0]]],
        ])
    );
    assert_eq!(
        outcomes("{$n :number useGrouping=min2}", &["[1234]"], OLD_ENGINE),
        json!([[isolated("1,234"), [["unsupported-operation", 0]]]])
    );
    // A keyword the old engine reads as its own boolean is not reported.
    assert_eq!(
        outcomes("{$n :number useGrouping=never}", &["[1234]"], OLD_ENGINE),
        json!([[isolated("1234"), []]])
    );
}

#[test]
fn percent_formats_the_value_a_hundred_times_over() {
    assert_eq!(
        formats(
            "{$n :percent}",
            None,
            "en",
            &[json!([0.5]), json!([0.29]), json!([1.234])]
        ),
        [isolated("50%"), isolated("29%"), isolated("123%")]
    );
    assert_eq!(
        formats(
            "{$n :percent maximumFractionDigits=1}",
            None,
            "en",
            &[json!([0.1234])]
        ),
        [isolated("12.3%")]
    );
    // Slots: `$d`, `$n`.
    assert_eq!(
        outcomes("{$n :percent minimumFractionDigits=$d}", &["[2, 0.5]"], ""),
        json!([[isolated("50.00%"), []]])
    );
}

#[test]
fn percent_selects_on_the_value_a_hundred_times_over_in_decimal() {
    let source = ".input {$n :percent}\n.match $n\n1 {{one percent}}\n100 {{all}}\none {{one {$n}}}\n* {{other {$n}}}";
    assert_eq!(
        formats(
            source,
            None,
            "en",
            &[json!([0.01]), json!([1]), json!([0.29]), json!([0.009])]
        ),
        [
            "one percent".to_owned(),
            "all".to_owned(),
            // 0.29 is 29 in decimal, not 28.999999999999996.
            format!("other {}", isolated("29%")),
            // 0.9 rounds to 1 under the default of no fraction digits.
            format!("one {}", isolated("1%")),
        ]
    );
    // An integer key matches the decimal value: 0.29 matches 29, and 0.295,
    // which is 29.5, matches none.
    let exact = ".input {$n :percent}\n.match $n\n29 {{twenty-nine}}\n* {{other}}";
    assert_eq!(
        formats(
            exact,
            None,
            "en",
            &[json!([0.29]), json!([0.07]), json!([0.295])]
        ),
        ["twenty-nine", "other", "other"]
    );
    // The key is found from the decimal digits, which a large value does not
    // keep once read back in binary, and keeps a negative value's sign.
    let large = ".input {$n :percent}\n.match $n\n100000000000000010 {{decimal}}\n100000000000000016 {{binary}}\n-29 {{negative}}\n* {{other}}";
    assert_eq!(
        formats(
            large,
            None,
            "en",
            &[
                json!([1_000_000_000_000_000.1]),
                json!([-0.29]),
                json!([1.5e-7])
            ]
        ),
        ["decimal", "negative", "other"]
    );
    // So it is under options a call gives. Slots: `$n`, `$s`.
    let given = ".input {$n :percent signDisplay=$s}\n.match $n\n29 {{twenty-nine}}\n* {{other}}";
    assert_eq!(
        formats(
            given,
            None,
            "en",
            &[json!([0.29, "auto"]), json!([0.07, "auto"])]
        ),
        ["twenty-nine", "other"]
    );
    // An ordinal `select` of the value it annotates is discarded.
    let ordinal = ".input {$n :number select=ordinal}\n.local $p = {$n :percent}\n.match $p\none {{one}}\ntwo {{two}}\n* {{other}}";
    assert_eq!(
        formats(ordinal, None, "en", &[json!([0.01]), json!([0.02])]),
        ["one", "other"]
    );
}

#[test]
fn offset_adds_or_subtracts_before_it_formats() {
    assert_eq!(
        formats("{$n :offset add=1}", None, "en", &[json!([41])]),
        [isolated("42")]
    );
    assert_eq!(
        formats("{$n :offset subtract=1}", None, "en", &[json!([41])]),
        [isolated("40")]
    );
    // The amount is not carried: the value is shifted once.
    assert_eq!(
        formats(
            ".local $o = {$n :offset add=2}\n{{{$o} {$o :number}}}",
            None,
            "en",
            &[json!([40])]
        ),
        [format!("{} {}", isolated("42"), isolated("42"))]
    );
    // Subtracting zero keeps a negative zero negative, as adding it does
    // not, whether the message writes the amount or a call gives it.
    // Slots: `$n`, `$s`.
    for (source, shown) in [
        ("{$n :offset subtract=0}", "-0"),
        ("{$n :offset subtract=$s}", "-0"),
        ("{$n :offset add=0}", "0"),
        ("{$n :offset add=$s}", "0"),
    ] {
        assert_eq!(
            formats(source, None, "en", &[json!([-0.0, 0])]),
            [isolated(shown)],
            "{source}"
        );
    }
}

#[test]
fn offset_selects_on_the_shifted_value_as_mf2_shows() {
    // Slots: `$like_count`, `$name`.
    let source = ".input {$like_count :integer}\n.local $others_count = {$like_count :offset subtract=1}\n.match $like_count $others_count\n0 * {{Your post has no likes.}}\n1 * {{{$name} liked your post.}}\n* one {{{$name} and {$others_count} other user liked your post.}}\n* * {{{$name} and {$others_count} other users liked your post.}}";
    assert_eq!(
        formats(
            source,
            None,
            "en",
            &[
                json!([0, "Ada"]),
                json!([1, "Ada"]),
                json!([2, "Ada"]),
                json!([3, "Ada"])
            ]
        ),
        [
            "Your post has no likes.".to_owned(),
            format!("{} liked your post.", isolated("Ada")),
            format!(
                "{} and {} other user liked your post.",
                isolated("Ada"),
                isolated("1")
            ),
            format!(
                "{} and {} other users liked your post.",
                isolated("Ada"),
                isolated("2")
            ),
        ]
    );
}

#[test]
fn an_amount_a_call_gives_that_does_not_fit_makes_the_offset_a_fallback_value() {
    // Slots: `$a`, `$n`.
    assert_eq!(
        outcomes(
            "{$n :offset add=$a}",
            &["[1, 41]", "['x', 41]", "[undefined, 41]", "[1, undefined]"],
            ""
        ),
        json!([
            [isolated("42"), []],
            [isolated("{$n}"), [["bad-option", 0]]],
            [
                isolated("{$n}"),
                [["unresolved-variable", 0], ["bad-option", 0]]
            ],
            // The amount is not read when the value failed.
            [isolated("{$n}"), [["unresolved-variable", 1]]],
        ])
    );
    // Slots: `$n`, `$s`. A declaration that does not resolve leaves its
    // selector the catch-all.
    let selector = ".input {$n :integer}\n.local $o = {$n :offset subtract=$s}\n.match $o\none {{one}}\n* {{other {$o}}}";
    assert_eq!(
        outcomes(selector, &["[2, 1]", "[2, 'x']"], ""),
        json!([
            ["one", []],
            [
                format!("other {}", isolated("{$o}")),
                [["bad-option", 1], ["bad-selector", 0]]
            ],
        ])
    );
}

#[test]
fn currency_formats_an_amount_in_its_own_currency() {
    let source = "{$price :currency}";
    assert_eq!(
        outcomes(
            source,
            &[
                "[{ value: 5, currency: 'USD' }]",
                "[{ value: 1234.5, currency: 'JPY' }]",
                "[undefined]",
                "[null]"
            ],
            ""
        ),
        json!([
            [isolated("$5.00"), []],
            [isolated("¥1,235"), []],
            [isolated("{$price}"), [["unresolved-variable", 0]]],
            [isolated("{$price}"), [["bad-operand", 0]]],
        ])
    );
    assert_eq!(
        outcomes(
            "{$price :currency currencySign=accounting}",
            &["[{ value: -5, currency: 'USD' }]"],
            ""
        ),
        json!([[isolated("($5.00)"), []]])
    );
    assert_eq!(
        outcomes(
            "{$price :currency trailingZeroDisplay=stripIfInteger}",
            &["[{ value: 5, currency: 'USD' }]"],
            ""
        ),
        json!([[isolated("$5"), []]])
    );
}

#[test]
fn currency_formats_a_number_in_the_currency_an_option_names() {
    assert_eq!(
        formats("{$n :currency currency=eur}", None, "en", &[json!([5])]),
        [isolated("€5.00")]
    );
    // Slots: `$code`, `$n`. A number without a currency is a bad operand.
    assert_eq!(
        outcomes(
            "{$n :currency currency=$code}",
            &["['eur', 5]", "['euro', 5]", "[undefined, 5]"],
            ""
        ),
        json!([
            [isolated("€5.00"), []],
            [isolated("{$n}"), [["bad-option", 0], ["bad-operand", 1]]],
            [
                isolated("{$n}"),
                [
                    ["unresolved-variable", 0],
                    ["bad-option", 0],
                    ["bad-operand", 1]
                ]
            ],
        ])
    );
    // Slots: `$code`, `$n`, `$p`. Options a call gives that `Intl` refuses
    // together leave the currency it gives, which fits.
    assert_eq!(
        outcomes(
            "{$n :currency currency=$code roundingIncrement=5 roundingPriority=$p}",
            &["['USD', 7, 'morePrecision']"],
            ""
        ),
        json!([[isolated("$7.00"), [["bad-option", 1]]]])
    );
}

#[test]
fn fraction_digits_set_both_or_leave_both_to_the_currency() {
    assert_eq!(
        outcomes(
            "{$price :currency fractionDigits=0}",
            &["[{ value: 5.5, currency: 'USD' }]"],
            ""
        ),
        json!([[isolated("$6"), []]])
    );
    // Slots: `$d`, `$price`.
    assert_eq!(
        outcomes(
            "{$price :currency fractionDigits=$d}",
            &[
                "[1, { value: 5.5, currency: 'USD' }]",
                "[3, { value: 5.5, currency: 'USD' }]",
                "['auto', { value: 5.5, currency: 'USD' }]",
                "['many', { value: 5.5, currency: 'USD' }]"
            ],
            ""
        ),
        json!([
            [isolated("$5.5"), []],
            // Both digits are set: three, though USD writes two.
            [isolated("$5.500"), []],
            [isolated("$5.50"), []],
            [isolated("$5.50"), [["bad-option", 0]]],
        ])
    );
}
