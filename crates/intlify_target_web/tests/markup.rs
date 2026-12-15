// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! Markup in the text output of generated locale modules, run in Node
//! beside the services module: a message's markup shows nothing, while its
//! variable options resolve as MF2 resolves markup, failing alike.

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
