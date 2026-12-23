// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! The generated locale modules of `:date`, `:time`, and `:datetime`, run in
//! Node beside the services module: an instant is shown in its time zone, a
//! floating value with its own fields, and a floating value shown with a
//! time zone is placed at that zone's wall-clock time. Each test writes what
//! it expects with the same `Intl`, as the engine's data decides the
//! characters.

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
/// with `call(slots, timeZone)` giving the text and the failures, as
/// `[type, slot]`, of a call in a format context of that time zone, and
/// `en(options, ms)` how `Intl` writes `ms` in English.
fn checked(source: &str, check: &str) -> Value {
    let module =
        emit_locale_module("en", &[message(source, None, "en")], "./services.mjs").unwrap();
    run(
        &[("module", module)],
        &format!(
            "const {{ messages }} = await import('./module.mjs')\n\
             const call = (slots, timeZone) => {{\n\
               const failures = []\n\
               const text = messages[0](slots, {{ fail: (type, slot) => failures.push([type, slot]), timeZone }})\n\
               return [text, failures]\n\
             }}\n\
             const en = (options, ms) => new Intl.DateTimeFormat('en', options).format(ms)\n\
             const instant = ms => ({{ __proto__: null, kind: 0, ms, zone: undefined }})\n\
             const floating = (kind, ms) => ({{ __proto__: null, kind, ms, zone: undefined }})\n\
             {check}\n"
        ),
    )
}

/// `value` between the isolating controls.
fn isolated(value: &str) -> String {
    format!("\u{2068}{value}\u{2069}")
}

#[test]
fn an_instant_is_shown_in_the_format_contexts_time_zone() {
    let printed = checked(
        "{$at :datetime}",
        "const ms = Date.UTC(2026, 11, 14, 3, 4, 5)\n\
         const options = zone => ({ year: 'numeric', month: 'short', day: 'numeric', hour: 'numeric', minute: 'numeric', timeZone: zone })\n\
         console.log(JSON.stringify([\n\
           [call([instant(ms)], 'Asia/Tokyo'), en(options('Asia/Tokyo'), ms)],\n\
           [call([instant(ms)], 'America/Los_Angeles'), en(options('America/Los_Angeles'), ms)],\n\
         ]))",
    );
    for pair in printed.as_array().unwrap() {
        assert_eq!(pair[0], json!([isolated(pair[1].as_str().unwrap()), []]));
    }
    assert_ne!(printed[0][1], printed[1][1]);
}

#[test]
fn a_floating_value_shows_its_own_fields_in_any_time_zone() {
    let printed = checked(
        "{$due :datetime}",
        "const ms = Date.UTC(2026, 11, 14, 9, 30)\n\
         const shown = en({ year: 'numeric', month: 'short', day: 'numeric', hour: 'numeric', minute: 'numeric', timeZone: 'UTC' }, ms)\n\
         console.log(JSON.stringify([call([floating(1, ms)], 'Asia/Tokyo'), call([floating(1, ms)], 'America/Los_Angeles'), shown]))",
    );
    let shown = isolated(printed[2].as_str().unwrap());
    assert_eq!(printed[0], json!([shown, []]));
    assert_eq!(printed[1], json!([shown, []]));
}

#[test]
fn a_date_shows_midnight_where_a_time_is_shown_and_a_time_has_no_date() {
    let printed = checked(
        "{$value :datetime}",
        "const date = Date.UTC(2026, 11, 14)\n\
         console.log(JSON.stringify([\n\
           call([floating(2, date)], 'Asia/Tokyo'),\n\
           en({ year: 'numeric', month: 'short', day: 'numeric', hour: 'numeric', minute: 'numeric', timeZone: 'UTC' }, date),\n\
           call([floating(3, Date.UTC(1970, 0, 1, 9))], 'UTC'),\n\
         ]))",
    );
    assert_eq!(
        printed[0],
        json!([isolated(printed[1].as_str().unwrap()), []])
    );
    assert_eq!(
        printed[2],
        json!([isolated("{$value}"), [["bad-operand", 0]]])
    );
}

#[test]
fn input_is_an_instants_own_time_zone_and_a_bad_operand_for_a_floating_value() {
    let printed = checked(
        "{$at :time timeZone=input}",
        "const ms = Date.UTC(2026, 11, 14, 3, 4, 5)\n\
         const zoned = { __proto__: null, kind: 0, ms, zone: '+09:00' }\n\
         console.log(JSON.stringify([\n\
           call([zoned], 'UTC'),\n\
           en({ hour: 'numeric', minute: 'numeric', timeZone: '+09:00' }, ms),\n\
           call([floating(1, ms)], 'Asia/Tokyo'),\n\
           en({ hour: 'numeric', minute: 'numeric', timeZone: 'UTC' }, ms),\n\
         ]))",
    );
    assert_eq!(
        printed[0],
        json!([isolated(printed[1].as_str().unwrap()), []])
    );
    // The floating value still formats, as MF2 specifies.
    assert_eq!(
        printed[2],
        json!([isolated(printed[3].as_str().unwrap()), [["bad-operand", 0]]])
    );
}

#[test]
fn a_floating_value_shown_with_a_time_zone_is_placed_at_its_wall_clock() {
    // 02:30 does not exist in Los Angeles on 2026-03-08: it moves to 03:30
    // PDT; 01:30 on 2026-11-01 happens twice: it takes the earlier, PDT;
    // and 05:00 on 2026-03-08, after the change, reads with the offset
    // after it.
    let printed = checked(
        "{$at :time timeZoneStyle=short}",
        "const options = { hour: 'numeric', minute: 'numeric', timeZoneName: 'short', timeZone: 'America/Los_Angeles' }\n\
         const skipped = Date.UTC(2026, 2, 8, 2, 30)\n\
         const repeated = Date.UTC(2026, 10, 1, 1, 30)\n\
         console.log(JSON.stringify([\n\
           call([floating(1, skipped)], 'America/Los_Angeles'),\n\
           en(options, Date.UTC(2026, 2, 8, 10, 30)),\n\
           call([floating(1, repeated)], 'America/Los_Angeles'),\n\
           en(options, Date.UTC(2026, 10, 1, 8, 30)),\n\
           call([floating(1, Date.UTC(2026, 2, 8, 5))], 'America/Los_Angeles'),\n\
           en(options, Date.UTC(2026, 2, 8, 12)),\n\
         ]))",
    );
    assert_eq!(
        printed[0],
        json!([isolated(printed[1].as_str().unwrap()), []])
    );
    assert_eq!(
        printed[2],
        json!([isolated(printed[3].as_str().unwrap()), []])
    );
    assert_eq!(
        printed[4],
        json!([isolated(printed[5].as_str().unwrap()), []])
    );
    assert!(printed[1].as_str().unwrap().contains("3:30"));
    assert!(printed[3].as_str().unwrap().contains("PDT"));
    assert!(printed[5].as_str().unwrap().starts_with("5:00"));
}

#[test]
fn a_floating_value_is_placed_in_a_time_zone_a_call_gives() {
    // Slots: `$at`, `$zone`.
    let printed = checked(
        "{$at :time timeZone=$zone timeZoneStyle=short}",
        "const options = { hour: 'numeric', minute: 'numeric', timeZoneName: 'short', timeZone: 'America/New_York' }\n\
         console.log(JSON.stringify([\n\
           call([floating(1, Date.UTC(2026, 11, 24, 9, 30)), 'America/New_York'], 'UTC'),\n\
           en(options, Date.UTC(2026, 11, 24, 14, 30)),\n\
         ]))",
    );
    assert_eq!(
        printed[0],
        json!([isolated(printed[1].as_str().unwrap()), []])
    );
    assert!(printed[1].as_str().unwrap().starts_with("9:30"));
}

#[test]
fn a_time_zone_a_call_gives_is_known_once_a_floating_value_was_placed_in_it() {
    // Slots: `$at`, `$sent`, `$zone`.
    let printed = checked(
        "{$at :time timeZone=|America/New_York| timeZoneStyle=short} {$sent :time timeZone=$zone}",
        "const at = floating(1, Date.UTC(2026, 11, 24, 9, 30))\n\
         const sent = instant(Date.UTC(2026, 11, 24, 14, 30))\n\
         const options = zone => ({ hour: 'numeric', minute: 'numeric', timeZone: zone })\n\
         const placed = en({ ...options('America/New_York'), timeZoneName: 'short' }, sent.ms)\n\
         console.log(JSON.stringify([\n\
           call([at, sent, 'UTC'], 'UTC'),\n\
           [placed, en(options('UTC'), sent.ms)],\n\
           call([at, sent, 'America/New_York'], 'UTC'),\n\
           [placed, en(options('America/New_York'), sent.ms)],\n\
         ]))",
    );
    for pair in printed.as_array().unwrap().chunks(2) {
        let text = |index: usize| isolated(pair[1][index].as_str().unwrap());
        assert_eq!(pair[0], json!([format!("{} {}", text(0), text(1)), []]));
    }
    assert_ne!(printed[1], printed[3]);
}

#[test]
fn override_options_a_call_gives_are_checked() {
    // Slots: `$at`, `$h`, `$zone`.
    let printed = checked(
        "{$at :time timeZone=$zone hour12=$h}",
        "const ms = Date.UTC(2026, 11, 14, 15, 4)\n\
         console.log(JSON.stringify([\n\
           call([instant(ms), 'false', 'Asia/Tokyo'], 'UTC'),\n\
           en({ hour: 'numeric', minute: 'numeric', hour12: false, timeZone: 'Asia/Tokyo' }, ms),\n\
           call([instant(ms), 'maybe', 'Mars/Olympus'], 'UTC'),\n\
           en({ hour: 'numeric', minute: 'numeric', timeZone: 'UTC' }, ms),\n\
         ]))",
    );
    assert_eq!(
        printed[0],
        json!([isolated(printed[1].as_str().unwrap()), []])
    );
    // Mars/Olympus is no time zone the service knows, and `maybe` no
    // hour12: each is a bad option where it is read, in the order they are
    // written, and the expression formats in the context's time zone
    // without them.
    assert_eq!(
        printed[2],
        json!([
            isolated(printed[3].as_str().unwrap()),
            [["bad-option", 2], ["bad-option", 1]]
        ])
    );
}

#[test]
fn a_declaration_resolves_input_on_a_floating_value_once() {
    // Slots: `$at`, `$z`. The floating value shows its own fields wherever
    // it is read; the declaration reports `input` on it once, whether its
    // readers set it aside or keep it.
    let check = "const ms = Date.UTC(2026, 11, 14, 9, 30)\n\
                 console.log(JSON.stringify([\n\
                   call([floating(1, ms), 'input'], 'Asia/Tokyo'),\n\
                   en({ hour: 'numeric', minute: 'numeric', timeZone: 'UTC' }, ms),\n\
                 ]))";
    for source in [
        ".local $d = {$at :datetime timeZone=input}\n{{{$d :time timeZone=UTC}}}",
        ".local $d = {$at :datetime timeZone=$z}\n{{{$d :time timeZone=UTC}}}",
    ] {
        let printed = checked(source, check);
        assert_eq!(
            printed[0],
            json!([isolated(printed[1].as_str().unwrap()), [["bad-operand", 0]]]),
            "{source}"
        );
    }
    let printed = checked(
        ".local $d = {$at :datetime timeZone=input}\n{{{$d :time} {$d :time}}}",
        check,
    );
    let time = isolated(printed[1].as_str().unwrap());
    assert_eq!(
        printed[0],
        json!([format!("{time} {time}"), [["bad-operand", 0]]])
    );
    // A declaration that annotates it again carries `input` on, and the
    // value it reads was reported already.
    let printed = checked(
        ".local $d = {$at :datetime timeZone=input}\n.local $e = {$d :time}\n{{{$e}}}",
        check,
    );
    assert_eq!(
        printed[0],
        json!([isolated(printed[1].as_str().unwrap()), [["bad-operand", 0]]])
    );
}

#[test]
fn a_time_zone_a_call_gives_that_no_service_knows_leaves_the_one_resolved_before() {
    // Slots: `$at`, `$base`, `$override`.
    let printed = checked(
        ".local $d = {$at :time timeZone=$base}\n{{{$d :time timeZone=$override}}}",
        "const ms = Date.UTC(2026, 11, 14, 15, 4)\n\
         console.log(JSON.stringify([\n\
           call([instant(ms), 'Asia/Tokyo', 'Mars/Olympus'], 'UTC'),\n\
           en({ hour: 'numeric', minute: 'numeric', timeZone: 'Asia/Tokyo' }, ms),\n\
         ]))",
    );
    assert_eq!(
        printed[0],
        json!([isolated(printed[1].as_str().unwrap()), [["bad-option", 2]]])
    );
}

#[test]
fn a_literal_operand_and_the_shape_options_format_as_mf2_maps_them() {
    let printed = checked(
        "{|2026-12-14| :date fields=month-day-weekday length=long}",
        "console.log(JSON.stringify([\n\
           call([], 'Asia/Tokyo'),\n\
           en({ month: 'long', day: 'numeric', weekday: 'long', timeZone: 'UTC' }, Date.UTC(2026, 11, 14)),\n\
         ]))",
    );
    assert_eq!(
        printed[0],
        json!([isolated(printed[1].as_str().unwrap()), []])
    );
}

#[test]
fn a_value_that_is_not_a_date_or_a_time_is_a_bad_operand_and_a_missing_one_unresolved() {
    let printed = checked(
        "{$at :date}",
        "console.log(JSON.stringify([call([null], 'UTC'), call([undefined], 'UTC')]))",
    );
    assert_eq!(
        printed,
        json!([
            [isolated("{$at}"), [["bad-operand", 0]]],
            [isolated("{$at}"), [["unresolved-variable", 0]]]
        ])
    );
    // So it is through a declaration, which reports no more of it.
    let printed = checked(
        ".local $d = {$at :date}\n{{{$d :date}}}",
        "console.log(JSON.stringify([call([null], 'UTC'), call([undefined], 'UTC')]))",
    );
    assert_eq!(
        printed,
        json!([
            [isolated("{$d}"), [["bad-operand", 0]]],
            [isolated("{$d}"), [["unresolved-variable", 0]]]
        ])
    );
}

#[test]
fn the_options_map_to_intl_as_mf2_describes_them() {
    let cases = [
        (
            "{$at :date fields=year-month-day length=short}",
            "{ year: 'numeric', month: 'numeric', day: 'numeric' }",
        ),
        (
            "{$at :date}",
            "{ year: 'numeric', month: 'short', day: 'numeric' }",
        ),
        (
            "{$at :date fields=month-day-weekday length=medium}",
            "{ month: 'short', day: 'numeric', weekday: 'short' }",
        ),
        (
            "{$at :date fields=day-weekday length=long}",
            "{ day: 'numeric', weekday: 'long' }",
        ),
        ("{$at :time}", "{ hour: 'numeric', minute: 'numeric' }"),
        (
            "{$at :time precision=second timeZoneStyle=long}",
            "{ hour: 'numeric', minute: 'numeric', second: 'numeric', timeZoneName: 'long' }",
        ),
        (
            "{$at :datetime dateFields=year-month-day dateLength=long timePrecision=hour hour12=false}",
            "{ year: 'numeric', month: 'long', day: 'numeric', hour: 'numeric', hour12: false }",
        ),
    ];
    for (source, options) in cases {
        let printed = checked(
            source,
            &format!(
                "const ms = Date.UTC(2026, 11, 14, 15, 4, 5)\n\
                 console.log(JSON.stringify([call([instant(ms)], 'Asia/Tokyo'), en({{ ...{options}, timeZone: 'Asia/Tokyo' }}, ms)]))"
            ),
        );
        assert_eq!(
            printed[0],
            json!([isolated(printed[1].as_str().unwrap()), []]),
            "{source}"
        );
    }
}

#[test]
fn a_declaration_checks_its_value_and_carries_its_time_zone() {
    let printed = checked(
        ".local $d = {$at :datetime timeZone=|Asia/Tokyo|}\n{{{$d :time}}}",
        "const ms = Date.UTC(2026, 11, 14, 15, 4, 5)\n\
         console.log(JSON.stringify([\n\
           call([instant(ms)], 'UTC'),\n\
           en({ hour: 'numeric', minute: 'numeric', timeZone: 'Asia/Tokyo' }, ms),\n\
           call([null], 'UTC'),\n\
         ]))",
    );
    assert_eq!(
        printed[0],
        json!([isolated(printed[1].as_str().unwrap()), []])
    );
    assert_eq!(printed[2], json!([isolated("{$d}"), [["bad-operand", 0]]]));
}

#[test]
fn a_declaration_that_fails_is_reported_once_however_often_it_is_read() {
    let printed = checked(
        ".local $d = {$at :date}\n{{{$d} and {$d :date length=long}}}",
        "console.log(JSON.stringify(call([null], 'UTC')))",
    );
    assert_eq!(
        printed,
        json!([
            format!("{} and {}", isolated("{$d}"), isolated("{$d}")),
            [["bad-operand", 0]]
        ])
    );
}

#[test]
fn a_call_gives_a_calendar_and_hour12_as_text() {
    // Slots: `$at`, `$c`, `$h`.
    let printed = checked(
        "{$at :datetime calendar=$c hour12=$h}",
        "const ms = Date.UTC(2026, 11, 14, 15, 4)\n\
         const options = extra => ({ year: 'numeric', month: 'short', day: 'numeric', hour: 'numeric', minute: 'numeric', timeZone: 'UTC', ...extra })\n\
         console.log(JSON.stringify([\n\
           call([instant(ms), 'IslamicC', 'true'], 'UTC'),\n\
           en(options({ calendar: 'islamic-civil', hour12: true }), ms),\n\
           call([instant(ms), 'ab', 'TRUE'], 'UTC'),\n\
           en(options({}), ms),\n\
           call([instant(ms), 'unheard', 'false'], 'UTC'),\n\
           en(options({ hour12: false }), ms),\n\
         ]))",
    );
    assert_eq!(
        printed[0],
        json!([isolated(printed[1].as_str().unwrap()), []])
    );
    // `ab` is no calendar identifier, and `TRUE` no hour12: both are bad
    // options of the variables that give them, and the expression formats
    // without them.
    assert_eq!(
        printed[2],
        json!([
            isolated(printed[3].as_str().unwrap()),
            [["bad-option", 1], ["bad-option", 2]]
        ])
    );
    // A well-formed calendar the engine does not know is ignored, which is
    // reported.
    assert_eq!(
        printed[4],
        json!([
            isolated(printed[5].as_str().unwrap()),
            [["unsupported-operation", 0]]
        ])
    );
}

#[test]
fn a_time_zone_with_a_comma_or_an_equals_sign_is_a_bad_option() {
    // Slots: `$at`, `$zone`.
    let printed = checked(
        "{$at :time timeZone=$zone}",
        "const ms = Date.UTC(2026, 11, 14, 15, 4)\n\
         console.log(JSON.stringify([\n\
           call([instant(ms), 'UTC,calendar=japanese'], 'Asia/Tokyo'),\n\
           call([instant(ms), 'UTC=x'], 'Asia/Tokyo'),\n\
           en({ hour: 'numeric', minute: 'numeric', timeZone: 'Asia/Tokyo' }, ms),\n\
         ]))",
    );
    let shown = json!([isolated(printed[2].as_str().unwrap()), [["bad-option", 1]]]);
    assert_eq!(printed[0], shown);
    assert_eq!(printed[1], shown);
}

#[test]
fn a_time_alone_has_no_date_and_no_time_zone_to_show() {
    for source in [
        "{$at :date}",
        "{$at :datetime}",
        "{$at :time timeZoneStyle=short}",
    ] {
        let printed = checked(
            source,
            "console.log(JSON.stringify(call([floating(3, Date.UTC(1970, 0, 1, 9))], 'UTC')))",
        );
        assert_eq!(
            printed,
            json!([isolated("{$at}"), [["bad-operand", 0]]]),
            "{source}"
        );
    }
    // A declaration of those functions finds the same, and its readers
    // show their own fallback values; one that shows a time alone takes it.
    let time = "console.log(JSON.stringify(call([floating(3, Date.UTC(1970, 0, 1, 9))], 'UTC')))";
    for source in [
        ".local $d = {$at :date}\n{{{$d :time}}}",
        ".local $d = {$at :datetime}\n{{{$d :time}}}",
        ".local $d = {$at :time timeZoneStyle=short}\n{{{$d :time}}}",
    ] {
        assert_eq!(
            checked(source, time),
            json!([isolated("{$d}"), [["bad-operand", 0]]]),
            "{source}"
        );
    }
    let printed = checked(
        ".local $d = {$at :time}\n{{{$d :time}}}",
        "const ms = Date.UTC(1970, 0, 1, 9)\n\
         console.log(JSON.stringify([\n\
           call([floating(3, ms)], 'UTC'),\n\
           en({ hour: 'numeric', minute: 'numeric', timeZone: 'UTC' }, ms),\n\
         ]))",
    );
    assert_eq!(
        printed[0],
        json!([isolated(printed[1].as_str().unwrap()), []])
    );
}

#[test]
fn a_value_beyond_what_intl_formats_is_an_unsupported_operation() {
    for source in ["{$at :datetime}", "{$at :time timeZoneStyle=short}"] {
        let printed = checked(
            source,
            "console.log(JSON.stringify(call([floating(1, 8640000000000000 + 3600000)], 'UTC')))",
        );
        assert_eq!(
            printed,
            json!([isolated("{$at}"), [["unsupported-operation", 0]]]),
            "{source}"
        );
    }
}

#[test]
fn a_module_imports_the_placement_only_where_it_shows_a_time_zone() {
    let emitted = |source: &str| {
        emit_locale_module("en", &[message(source, None, "en")], "./services.mjs").unwrap()
    };
    let plain = emitted("{$at :date} {$at :time}");
    assert!(plain.contains("import { dateTimeFormats } from \"./services.mjs\"\n"));
    assert!(!plain.contains("placedIn"));
    let styled = emitted("{$at :time timeZoneStyle=short}");
    assert!(styled.contains("import { dateTimeFormats, placedIn } from \"./services.mjs\"\n"));
}

#[test]
fn a_literal_calendar_reaches_the_format() {
    let printed = checked(
        "{$at :date calendar=japanese}",
        "const ms = Date.UTC(2026, 11, 14)\n\
         console.log(JSON.stringify([\n\
           call([instant(ms)], 'UTC'),\n\
           en({ year: 'numeric', month: 'short', day: 'numeric', calendar: 'japanese', timeZone: 'UTC' }, ms),\n\
         ]))",
    );
    assert_eq!(
        printed[0],
        json!([isolated(printed[1].as_str().unwrap()), []])
    );
}

#[test]
fn input_takes_a_literals_offset_and_a_dates_utc() {
    let literal = checked(
        "{|2026-12-14T09:30:00+09:00| :time timeZone=input}",
        "console.log(JSON.stringify([\n\
           call([], 'America/Los_Angeles'),\n\
           en({ hour: 'numeric', minute: 'numeric', timeZone: '+09:00' }, Date.UTC(2026, 11, 14, 0, 30)),\n\
         ]))",
    );
    assert_eq!(
        literal[0],
        json!([isolated(literal[1].as_str().unwrap()), []])
    );
    // A `Date` carries no time zone of its own, so it is read in UTC.
    let date = checked(
        "{$at :time timeZone=input}",
        "const ms = Date.UTC(2026, 11, 14, 3, 4)\n\
         console.log(JSON.stringify([\n\
           call([instant(ms)], 'Asia/Tokyo'),\n\
           en({ hour: 'numeric', minute: 'numeric', timeZone: 'UTC' }, ms),\n\
         ]))",
    );
    assert_eq!(date[0], json!([isolated(date[1].as_str().unwrap()), []]));
}

#[test]
fn a_literal_time_zone_sets_aside_the_one_a_declaration_resolved() {
    // Slots: `$at`, `$zone`.
    let printed = checked(
        ".local $d = {$at :time timeZone=$zone}\n{{{$d :time timeZone=UTC}}}",
        "const ms = Date.UTC(2026, 11, 14, 3, 4)\n\
         console.log(JSON.stringify([\n\
           call([instant(ms), 'Asia/Tokyo'], 'America/Los_Angeles'),\n\
           en({ hour: 'numeric', minute: 'numeric', timeZone: 'UTC' }, ms),\n\
         ]))",
    );
    assert_eq!(
        printed[0],
        json!([isolated(printed[1].as_str().unwrap()), []])
    );
}

#[test]
fn placing_reads_an_offset_to_the_second() {
    // Tokyo kept its mean solar time, nine hours, 18 minutes, and 59
    // seconds ahead of UTC, until 1888.
    let printed = checked(
        "{$at :time precision=second timeZoneStyle=long}",
        "const wall = new Date(0)\n\
         wall.setUTCFullYear(1880, 0, 1)\n\
         const placed = wall.getTime() - (9 * 3600 + 18 * 60 + 59) * 1000\n\
         console.log(JSON.stringify([\n\
           call([floating(1, wall.getTime())], 'Asia/Tokyo'),\n\
           en({ hour: 'numeric', minute: 'numeric', second: 'numeric', timeZoneName: 'long', timeZone: 'Asia/Tokyo' }, placed),\n\
         ]))",
    );
    assert_eq!(
        printed[0],
        json!([isolated(printed[1].as_str().unwrap()), []])
    );
    assert!(printed[1].as_str().unwrap().contains("12:00:00"));
}

#[test]
fn placing_near_the_end_of_what_a_date_holds_probes_within_it() {
    // The last hour a Date holds, on Kiritimati's wall clock 14 hours ahead
    // of UTC: the day after it is beyond any Date.
    let printed = checked(
        "{$at :time timeZoneStyle=short}",
        "const wall = 8.64e15 - 3600000\n\
         console.log(JSON.stringify([\n\
           call([floating(1, wall)], 'Pacific/Kiritimati'),\n\
           en({ hour: 'numeric', minute: 'numeric', timeZoneName: 'short', timeZone: 'Pacific/Kiritimati' }, wall - 14 * 3600000),\n\
         ]))",
    );
    assert_eq!(
        printed[0],
        json!([isolated(printed[1].as_str().unwrap()), []])
    );
    // And the first hour it holds, where the day before is beyond any Date.
    let printed = checked(
        "{$at :time timeZoneStyle=short}",
        "const wall = -8.64e15 + 3600000\n\
         console.log(JSON.stringify([\n\
           call([floating(1, wall)], 'UTC'),\n\
           en({ hour: 'numeric', minute: 'numeric', timeZoneName: 'short', timeZone: 'UTC' }, wall),\n\
         ]))",
    );
    assert_eq!(
        printed[0],
        json!([isolated(printed[1].as_str().unwrap()), []])
    );
}

#[test]
fn placing_finds_a_skip_far_from_utc_by_the_offsets_a_day_apart() {
    // Lord Howe Island moves from 10:30 to 11 hours ahead of UTC at 02:00
    // on 2026-10-04, so 02:15 is skipped and moves forward to 02:45.
    let printed = checked(
        "{$at :time timeZoneStyle=long}",
        "console.log(JSON.stringify([\n\
           call([floating(1, Date.UTC(2026, 9, 4, 2, 15))], 'Australia/Lord_Howe'),\n\
           en({ hour: 'numeric', minute: 'numeric', timeZoneName: 'long', timeZone: 'Australia/Lord_Howe' }, Date.UTC(2026, 9, 3, 15, 45)),\n\
         ]))",
    );
    assert_eq!(
        printed[0],
        json!([isolated(printed[1].as_str().unwrap()), []])
    );
    assert!(printed[1].as_str().unwrap().contains("2:45"));
}
