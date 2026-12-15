// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! The Unicode `MessageFormat` Working Group's test corpus, vendored beside
//! the parser, run through what an Intlify build and its runtime do with a
//! message: analyze it, prepare it under the execution profile, generate
//! its locale module, and format it in Node with the package's binding.
//!
//! Every test is accounted for in one of four ways:
//!
//! - It runs. The recovering entry has to give the expected text, without
//!   the isolating controls when the test asks for no bidi isolation, and
//!   the expected failures, in order, or those [`DIVERGENT`] gives; the
//!   strict entry has to throw the first of them, or give the same text
//!   when none is expected. The test's values are passed by the names an
//!   analysis gives them, without bidi marks and in NFC, and a name of the
//!   message the test gives no value is passed as `undefined`, which is how
//!   a call gives a name without a value. A test that expects parts also
//!   has its message's parts function, as a use that assembles it into DOM
//!   nodes would, whose parts have to be the expected ones, as [`compared`]
//!   reads both, with the same failures, and whose text is joined from
//!   them.
//! - The build stops, as the test expects a failure the message text fixes.
//! - It needs something the profile does not take yet: the build stops for
//!   it, or [`LATER`] names it. Such tests are counted by what they need,
//!   and each later increment takes some.
//! - It is not run, with the reason in [`NOT_RUN`] or a rule below.
//!
//! The counts of each are pinned, so taking or leaving a test is a change
//! this test shows.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use intlify_authoring::{
    analyze_message, markup_names, AnalysisWorkspace, AuthoringLimits, ByteRange, IntegrityDigest,
    MessageInput, MessageProjection, Occurrence, OccurrenceRole, OwnerIdentity, OwnerKind,
    SourceSnapshot, VersionedIdentity,
};
use intlify_execution::{prepare, source_kinds, Unsupported};
use intlify_shared_json::encoding::digest_bytes;
use intlify_target_web::{emit_locale_module, emit_services_module, LocaleMessage};
use serde_json::Value;

/// The failures a test expects that the message text fixes: syntax and data
/// model errors, and a function no implementation has.
const STATIC: [&str; 8] = [
    "syntax-error",
    "variant-key-mismatch",
    "missing-fallback-variant",
    "missing-selector-annotation",
    "duplicate-declaration",
    "duplicate-option-name",
    "duplicate-variant",
    "unknown-function",
];

/// The functions the corpus defines for its own tests, which no message
/// outside it uses.
const TEST_FUNCTIONS: [&str; 3] = [":test:function", ":test:select", ":test:format"];

/// Why a test that expects a number without isolation is not run: under
/// the default bidi strategy, an implementation that knows a formatted
/// number reads left to right in a left-to-right message may leave it
/// unisolated, but Intlify does not determine directionality, and isolates
/// every placeholder whose `u:dir` names no direction with FSI.
const UNKNOWN_DIRECTION: &str =
    "expects a number left unisolated, whose direction Intlify does not determine";

/// Tests not run, by file and position, with why.
const NOT_RUN: &[(&str, &str)] = &[
    ("bidi.json#16", UNKNOWN_DIRECTION),
    ("bidi.json#19", UNKNOWN_DIRECTION),
    ("bidi.json#20", UNKNOWN_DIRECTION),
    (
        "bidi.json#13",
        "the analysis keeps a bidi mark right after an unquoted key in the key, which MF2's syntax puts in the whitespace",
    ),
    (
        "functions/offset.json#9",
        "expects an option the function does not take to be ignored, which the profile refuses when the message is built",
    ),
];

/// Tests that build but format as they expect only once a later increment
/// lands, by file and position, with what they need.
const LATER: &[(&str, &str)] = &[];

/// Tests run whose failures Intlify reports differently from what the
/// corpus expects: the failures it reports, and why.
const DIVERGENT: &[(&str, &[&str], &str)] = &[
    (
        "fallback.json#3",
        &["unresolved-variable"],
        "the specification resolves an expression whose operand is a fallback value to a fallback value without calling the function (formatting.md, Function Resolution, step 1); the corpus also expects the bad operand the reference implementation reports when it calls `:number` with that value",
    ),
    (
        "functions/string.json#3",
        &["unresolved-variable", "bad-selector"],
        "the specification does not call `:string` with a fallback value, and a selector whose value is a fallback value emits a bad selector (errors.md, Error Handling); the reference implementation formats the fallback value as text and selects on it",
    ),
];

/// How many of the tests that run have their parts compared.
const PARTS_COMPARED: usize = 17;

/// How many tests each way accounts for.
const COUNTS: &[(&str, usize)] = &[
    ("runs", 198),
    ("runs, reporting failures as the specification says", 2),
    ("the build stops, as expected", 231),
    ("not run: the corpus's test functions", 25),
    (
        "not run: expects a number left unisolated, whose direction Intlify does not determine",
        3,
    ),
    (
        "not run: the analysis keeps a bidi mark right after an unquoted key in the key, which MF2's syntax puts in the whitespace",
        1,
    ),
    (
        "not run: expects an option the function does not take to be ignored, which the profile refuses when the message is built",
        1,
    ),
];

/// One test of the corpus.
struct Case {
    /// The file, below the corpus root, and the test's position in it.
    id: String,
    src: String,
    locale: String,
    params: BTreeMap<String, Value>,
    exp: Option<String>,
    errors: Vec<String>,
    /// Whether the expected text has its placeholders isolated.
    isolated: bool,
    /// The expected parts, when the test gives them.
    parts: Option<Vec<Value>>,
}

/// Why a build stops.
#[derive(Debug)]
enum Stop {
    /// The analysis blocks the message.
    Analysis,
    /// The message is outside the profile.
    Unsupported(Unsupported),
    /// The engine's `Intl` does not accept the locale.
    Locale,
}

fn corpus_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../ox_mf2_parser/fixtures/spec/message-format-wg/tests")
}

fn files(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            files(&path, out);
        } else if path
            .extension()
            .is_some_and(|extension| extension == "json")
        {
            out.push(path);
        }
    }
}

/// Every test of the corpus, in file and position order.
fn cases() -> Vec<Case> {
    let root = corpus_root();
    let mut paths = Vec::new();
    files(&root, &mut paths);
    paths.sort();
    let mut out = Vec::new();
    for path in paths {
        let suite: Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        let file = path
            .strip_prefix(&root)
            .unwrap()
            .to_string_lossy()
            .replace('\\', "/");
        let defaults = &suite["defaultTestProperties"];
        for (position, test) in suite["tests"].as_array().unwrap().iter().enumerate() {
            let property = |name: &str| test.get(name).or_else(|| defaults.get(name));
            let params = property("params")
                .and_then(Value::as_array)
                .map(|params| {
                    params
                        .iter()
                        .map(|param| {
                            (
                                param["name"].as_str().unwrap().to_owned(),
                                param["value"].clone(),
                            )
                        })
                        .collect()
                })
                .unwrap_or_default();
            out.push(Case {
                id: format!("{file}#{position}"),
                src: test["src"].as_str().unwrap().to_owned(),
                locale: property("locale")
                    .and_then(Value::as_str)
                    .unwrap_or("en-US")
                    .to_owned(),
                params,
                exp: property("exp").and_then(Value::as_str).map(str::to_owned),
                errors: property("expErrors")
                    .and_then(Value::as_array)
                    .map(|errors| {
                        errors
                            .iter()
                            .map(|error| error["type"].as_str().unwrap().to_owned())
                            .collect()
                    })
                    .unwrap_or_default(),
                isolated: property("bidiIsolation").and_then(Value::as_str) == Some("default"),
                parts: test.get("expParts").and_then(Value::as_array).cloned(),
            });
        }
    }
    out
}

/// The projection of `mf2` and its canonical parameter names, or `None`
/// when the analysis blocks it.
fn analyzed(mf2: &str) -> Option<(MessageProjection, Vec<String>)> {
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
    .ok()?;
    if analysis.is_blocked() {
        return None;
    }
    let facts = analysis.facts()?;
    Some((facts.message().clone(), facts.parameters().to_vec()))
}

/// The locale module of `case`'s message and its parameter names, or why
/// the build stops.
fn build(case: &Case) -> Result<(String, Vec<String>), Stop> {
    let (message, parameters) = analyzed(&case.src).ok_or(Stop::Analysis)?;
    let kinds = source_kinds(&message, &parameters).map_err(Stop::Unsupported)?;
    let prepared = prepare(&message, &parameters, &kinds).map_err(Stop::Unsupported)?;
    let module = emit_locale_module(
        &case.locale,
        &[LocaleMessage {
            prepared,
            parameters: parameters.clone(),
            locale: case.locale.clone(),
            text: true,
            markup: case.parts.as_ref().map(|_| {
                markup_names(&message)
                    .into_iter()
                    .map(str::to_owned)
                    .collect()
            }),
        }],
        "./services.mjs",
    )
    .map_err(|_| Stop::Locale)?;
    Ok((module, parameters))
}

/// What a message outside the profile needs that a later increment adds, or
/// `None` when the message text itself fails.
fn later(reason: &Unsupported) -> Option<&'static str> {
    match reason {
        Unsupported::Function(name) => match name.as_str() {
            "string" => Some("later: :string"),
            _ => None,
        },
        Unsupported::Option { option, .. } if option.starts_with("u:") => Some("later: u: options"),
        _ => None,
    }
}

/// What each module formats to, run in one Node process beside the
/// services module and the package's binding: the recovering entry's text
/// and failures, and the strict entry's text or failure. Each module comes
/// with its message's parameter names and the test's values by name.
fn run(modules: &[(String, Vec<String>, Value)]) -> Vec<Value> {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("services.mjs"), emit_services_module()).unwrap();
    let binding =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../packages/intlify/src/binding.ts");
    fs::copy(&binding, dir.path().join("binding.mts")).unwrap();
    let mut calls = String::new();
    for (index, (module, names, given)) in modules.iter().enumerate() {
        fs::write(dir.path().join(format!("m{index}.mjs")), module).unwrap();
        let _ = writeln!(
            calls,
            "  ['./m{index}.mjs', {}, {given}],",
            Value::from(names.clone())
        );
    }
    let script = format!(
        "import {{ bindingFor, MessageError, slotValues }} from './binding.mts'\n\
         const cook = name => name.replace(/[\\u061c\\u200e\\u200f\\u2066-\\u2069]/gu, '').normalize('NFC')\n\
         const calls = [\n{calls}]\n\
         const results = []\n\
         for (const [file, names, given] of calls) {{\n\
           const values = new Map(Object.entries(given).map(([name, value]) => [cook(name), value]))\n\
           const parameters = Object.fromEntries(names.map(name => [name, values.get(name)]))\n\
           const module = await import(file)\n\
           const failures = []\n\
           let text = null\n\
           try {{\n\
             const report = bindingFor(module, {{ errors: 'report', onError: error => failures.push(error.type) }}, 'UTC')\n\
             text = report.format(report.handles[0], 0, parameters)\n\
           }} catch (error) {{\n\
             failures.push(`thrown: ${{error}}`)\n\
           }}\n\
           let strict\n\
           try {{\n\
             const binding = bindingFor(module, {{ errors: 'throw', onError: () => {{}} }}, 'UTC')\n\
             strict = {{ text: binding.format(binding.handles[0], 0, parameters) }}\n\
           }} catch (error) {{\n\
             strict = error instanceof MessageError ? {{ error: error.type }} : {{ thrown: String(error) }}\n\
           }}\n\
           let parts = null\n\
           const partsFailures = []\n\
           if (module.parts) {{\n\
             const slots = slotValues(module.parameters[0], module.kinds[0], parameters, 0)\n\
             parts = module.parts[0](slots, {{ fail: type => partsFailures.push(type), timeZone: 'UTC' }})\n\
           }}\n\
           results.push({{ text, failures, strict, parts, partsFailures }})\n\
         }}\n\
         console.log(JSON.stringify(results))\n"
    );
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

/// Parts as both sides are compared: the text between two markup joined
/// into one string, since the corpus lists isolating characters and a
/// number's digits as parts of their own, and each markup as its form, its
/// name, and its options by name. `u:id` is left out, as Intlify leaves it
/// out of markup, and a value's `dir`, `id`, and `locale` are not compared,
/// since parts carry a value as its text. Either side's isolating controls
/// are dropped where the test asks for no bidi isolation.
fn compared(parts: &[Value], isolated: bool) -> Vec<Value> {
    let mut out: Vec<Value> = Vec::new();
    let mut text = String::new();
    let push_text = |text: &mut String, out: &mut Vec<Value>| {
        if !text.is_empty() {
            let joined = if isolated {
                text.clone()
            } else {
                unisolated(text)
            };
            out.push(Value::from(joined));
            text.clear();
        }
    };
    for part in parts {
        match part {
            // Intlify's string, or its markup as `[form, name, options]`.
            Value::String(value) => text.push_str(value),
            Value::Array(markup) => {
                push_text(&mut text, &mut out);
                let kind = ["open", "close", "standalone"][markup[0].as_u64().unwrap() as usize];
                let mut options = serde_json::Map::new();
                if let Some(pairs) = markup.get(2).and_then(Value::as_array) {
                    for pair in pairs.chunks(2) {
                        if !pair[1].is_null() {
                            options.insert(pair[0].as_str().unwrap().to_owned(), pair[1].clone());
                        }
                    }
                }
                out.push(serde_json::json!([kind, markup[1], options]));
            }
            // The corpus's parts.
            Value::Object(object) => match object["type"].as_str().unwrap() {
                "markup" => {
                    push_text(&mut text, &mut out);
                    let options = object
                        .get("options")
                        .cloned()
                        .unwrap_or_else(|| Value::Object(serde_json::Map::new()));
                    out.push(serde_json::json!([object["kind"], object["name"], options]));
                }
                "fallback" => {
                    let _ = write!(text, "{{{}}}", object["source"].as_str().unwrap());
                }
                _ => match object.get("parts").and_then(Value::as_array) {
                    Some(inner) => {
                        for inner in inner {
                            text.push_str(inner["value"].as_str().unwrap());
                        }
                    }
                    None => text.push_str(object["value"].as_str().unwrap()),
                },
            },
            other => panic!("not a part: {other}"),
        }
    }
    push_text(&mut text, &mut out);
    out
}

/// `text` without the isolating controls.
fn unisolated(text: &str) -> String {
    text.chars()
        .filter(|character| !matches!(character, '\u{2066}'..='\u{2069}'))
        .collect()
}

#[test]
fn the_working_group_corpus_formats_as_it_expects_or_is_accounted_for() {
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    let mut count = |way: &str| *counts.entry(way.to_owned()).or_default() += 1;
    let mut problems = Vec::new();
    let mut runnable = Vec::new();
    let all = cases();
    for case in &all {
        if TEST_FUNCTIONS
            .iter()
            .any(|function| case.src.contains(function))
        {
            count("not run: the corpus's test functions");
            continue;
        }
        if let Some((_, reason)) = NOT_RUN.iter().find(|(id, _)| *id == case.id) {
            count(&format!("not run: {reason}"));
            continue;
        }
        if let Some((_, needs)) = LATER.iter().find(|(id, _)| *id == case.id) {
            count(needs);
            continue;
        }
        let expects_static = case
            .errors
            .iter()
            .any(|error| STATIC.contains(&error.as_str()));
        match build(case) {
            Err(stop) => {
                let needs = match &stop {
                    Stop::Unsupported(reason) => later(reason),
                    Stop::Analysis | Stop::Locale => None,
                };
                match needs {
                    _ if expects_static => count("the build stops, as expected"),
                    Some(needs) => count(needs),
                    None if !case.errors.is_empty() => count("the build stops, as expected"),
                    None => problems.push(format!(
                        "{}: the build stops ({stop:?}) where {:?} formats",
                        case.id, case.src
                    )),
                }
            }
            Ok(_) if expects_static => problems.push(format!(
                "{}: {:?} builds, but the corpus expects {:?}",
                case.id, case.src, case.errors
            )),
            Ok((module, parameters)) => {
                let given = Value::Object(
                    case.params
                        .iter()
                        .map(|(name, value)| (name.clone(), value.clone()))
                        .collect(),
                );
                runnable.push((case, (module, parameters, given)));
            }
        }
    }
    let modules: Vec<(String, Vec<String>, Value)> =
        runnable.iter().map(|(_, module)| module.clone()).collect();
    let results = run(&modules);
    let mut compared_parts = 0;
    for ((case, _), result) in runnable.iter().zip(&results) {
        let divergent = DIVERGENT.iter().find(|(id, _, _)| *id == case.id);
        let errors: Vec<String> = match divergent {
            Some((_, errors, _)) => errors.iter().map(|error| (*error).to_owned()).collect(),
            None => case.errors.clone(),
        };
        count(if divergent.is_some() {
            "runs, reporting failures as the specification says"
        } else {
            "runs"
        });
        let text = result["text"].as_str();
        if let (Some(expected), Some(text)) = (&case.exp, text) {
            let text = if case.isolated {
                text.to_owned()
            } else {
                unisolated(text)
            };
            if &text != expected {
                problems.push(format!(
                    "{}: {:?} formats to {text:?}, not {expected:?}",
                    case.id, case.src
                ));
            }
        }
        let failures: Vec<String> =
            serde_json::from_value(result["failures"].clone()).unwrap_or_default();
        if failures != errors {
            problems.push(format!(
                "{}: {:?} reports {failures:?}, not {errors:?}",
                case.id, case.src
            ));
        }
        if let Some(expected) = &case.parts {
            compared_parts += 1;
            let parts = result["parts"].as_array().cloned().unwrap_or_default();
            if compared(&parts, case.isolated) != compared(expected, case.isolated) {
                problems.push(format!(
                    "{}: {:?} gives the parts {parts:?}, not {expected:?}",
                    case.id, case.src
                ));
            }
            let joined: String = parts.iter().filter_map(Value::as_str).collect();
            if text != Some(joined.as_str()) {
                problems.push(format!(
                    "{}: {:?} formats to {text:?}, not the text of its parts",
                    case.id, case.src
                ));
            }
            if result["partsFailures"] != result["failures"] {
                problems.push(format!(
                    "{}: {:?} reports {} in parts, not {}",
                    case.id, case.src, result["partsFailures"], result["failures"]
                ));
            }
        }
        let strict = &result["strict"];
        let strict_fits = match errors.first() {
            Some(first) => strict["error"].as_str() == Some(first.as_str()),
            None => strict["text"].as_str() == text,
        };
        if !strict_fits {
            problems.push(format!(
                "{}: {:?} under the strict entry gives {strict}",
                case.id, case.src
            ));
        }
    }
    for (id, _) in NOT_RUN.iter().chain(LATER) {
        assert!(all.iter().any(|case| case.id == *id), "{id} is no test");
    }
    for (id, _, _) in DIVERGENT {
        assert!(
            runnable.iter().any(|(case, _)| case.id == *id),
            "{id} does not run"
        );
    }
    let mut table = String::new();
    for (way, count) in &counts {
        let _ = writeln!(table, "  {count:4}  {way}");
    }
    assert!(problems.is_empty(), "{}\n{table}", problems.join("\n"));
    assert_eq!(compared_parts, PARTS_COMPARED);
    let expected: BTreeMap<String, usize> = COUNTS
        .iter()
        .map(|(way, count)| ((*way).to_owned(), *count))
        .collect();
    assert_eq!(counts, expected, "\n{table}");
    assert_eq!(counts.values().sum::<usize>(), all.len());
}
