// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! The generated locale modules of the number and plural profile, run in
//! Node beside the services module they share: each message formats its
//! numbers and selects its variant as MF2 does, with the engine's own locale
//! data, and each service is created once, when a message first uses it.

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
            "import {{ messages }} from './module.mjs'\n{after_load}\nconst calls = {}\nconsole.log(JSON.stringify(calls.map(slots => messages[0](slots))))\n",
            Value::from(slots.to_vec())
        ),
    );
    serde_json::from_value(printed).unwrap()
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
    let slots = [json!([1.5]), json!([21]), json!([-0.5])];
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
                    Math.trunc = () => 7\n\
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
fn integer_truncates_toward_zero_for_formatting_and_selection() {
    let source = "{$n :integer} / {$n :number maximumFractionDigits=1}";
    assert_eq!(
        formats(
            source,
            None,
            "en",
            &[json!([3.76]), json!([-0.4]), json!([-3.7]), json!([1234.5])]
        ),
        [
            format!("{} / {}", isolated("3"), isolated("3.8")),
            format!("{} / {}", isolated("0"), isolated("-0.4")),
            format!("{} / {}", isolated("-3"), isolated("-3.7")),
            format!("{} / {}", isolated("1,234"), isolated("1,234.5")),
        ]
    );
    let selector = ".input {$n :integer}\n.match $n\n1 {{exactly one}}\n* {{other}}";
    assert_eq!(
        formats(selector, None, "en", &[json!([1.5]), json!([2.9])]),
        ["exactly one", "other"]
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
