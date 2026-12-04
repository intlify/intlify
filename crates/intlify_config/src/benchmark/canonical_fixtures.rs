// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! The canonical fixture of each measurement schema companion.
//!
//! One document per companion, committed beside its schema: the Run Plan, the
//! identity input of the first planned case, the Evidence Set, the Run
//! Evaluation, and the structured report of one memory smoke run in which
//! fixed values replace every observation. The build observation, the host
//! view, each instance identity, the producing tool's revision, and every
//! observed peak are fixed. A memory run reads no clock, and none of its
//! records carries a creation time. Each document is what that run produced,
//! byte for byte, so its schema admits it and it decodes and encodes back to
//! the same bytes.
//!
//! A change to what the run produces makes the committed documents stale. The
//! ignored writer regenerates them:
//!
//! ```text
//! cargo test -p intlify_config --features benchmark --lib write_canonical_fixtures -- --ignored
//! ```

use std::path::PathBuf;

use intlify_measurement::acquisition::host::HostView;
use intlify_measurement::decode;
use intlify_measurement::plan::case_identity_input;
use serde_json::{json, Value};

use super::build::{BuildObservation, ObservedBuild};
use super::cases::registry::Registry;
use super::context::CaptureContext;
use super::instrument::tests::{report, ScriptedObserver, DESCRIPTION};
use super::run::{PreparedRun, RecordedRun};
use super::shared::identity::{IdentityFailure, InstanceSource, VersionedIdentity};
use super::shared::measurement::{Evaluation, Evidence, Outcome, Report};
use super::shared::pipeline::{produce_from, validate_records, Artifacts};
use super::shared::plan::{case_identity, CaseProjection, RunPlanRecord};
use super::shared::record::producing_tool;

/// The version a fixed-value run names wherever an ordinary run names one it
/// was built or ran with: this package's, the compiler's, and the kernel's.
const REVISION: &str = "0.0.0";

/// The peak every interval of a fixed-value run reports.
const PEAK_BYTES: u64 = 4096;

const RUN_PLAN: &str = "measurement-run-plan-v0.json";
const CASE_IDENTITY: &str = "measurement-case-identity-v0.json";
const EVIDENCE_SET: &str = "measurement-evidence-set-v0.json";
const RUN_EVALUATION: &str = "measurement-run-evaluation-v0.json";
const STRUCTURED_REPORT: &str = "measurement-structured-report-v0.json";

fn directory() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("schema")
        .join("fixtures")
}

fn committed(name: &str) -> Vec<u8> {
    std::fs::read(directory().join(name))
        .unwrap_or_else(|error| panic!("{name}: {error}; write it with the ignored writer"))
}

/// The instance values of a fixed-value run: its `n`th is `n`, big-endian in
/// the last eight of its 32 bytes.
struct Ordinals(u64);

impl InstanceSource for Ordinals {
    fn draw(&mut self) -> Result<[u8; 32], IdentityFailure> {
        self.0 += 1;
        let mut value = [0; 32];
        value[24..].copy_from_slice(&self.0.to_be_bytes());
        Ok(value)
    }
}

/// The spelling of the `n`th value [`Ordinals`] draws.
fn ordinal(n: u64) -> String {
    format!("{}{n:016x}", "0".repeat(48))
}

/// A build observation whose every field is fixed: no source tree, lock file,
/// compiler, or Cargo invocation is read.
fn build() -> ObservedBuild {
    let document: BuildObservation = serde_json::from_value(json!({
        "codec": "intlify-config-build-observation/0",
        "package": {"identity": "intlify_config", "revision": REVISION},
        "source": {"state": "observed", "value": {
            "algorithm": "blake3-256",
            "framing": "intlify-config-build-source/0",
            "digest": "11".repeat(32),
            "files": "1",
            "bytes": "1",
        }},
        "dependencyLock": {"state": "observed", "value": {
            "algorithm": "blake3-256",
            "representation": "complete-lock-file-octets",
            "digest": "22".repeat(32),
            "bytes": "1",
        }},
        "compiler": {"state": "observed", "value": {
            "identity": "rustc",
            "release": REVISION,
            "commit": null,
            "llvm": REVISION,
        }},
        "cargoInputs": {
            "profile": {"state": "observed", "value": "release"},
            "optimization": {"state": "observed", "value": "3"},
            "debugSetting": {"state": "observed", "value": "false"},
            "target": {"state": "observed", "value": "x86_64-unknown-linux-gnu"},
            "features": ["benchmark"],
            "additionalFlagsPresent": false,
            "compilerWrapperPresent": false,
            "workspaceCompilerWrapperPresent": false,
        },
        "effectiveConfiguration": {
            "state": "unavailable",
            "reason": "effective-invocation-not-attested",
        },
        "executable": {"state": "unavailable", "reason": "executed-image-not-attested"},
        "execution": {"debugAssertions": false, "pointerWidthBits": "64"},
    }))
    .unwrap();
    ObservedBuild::fixed(document).unwrap()
}

/// A host view whose every field is fixed: neither the kernel, the compiled
/// target, nor the standard library is asked.
fn host() -> HostView {
    serde_json::from_value(json!({
        "libraryTarget": {
            "os": {"state": "observed", "value": "linux"},
            "architecture": {"state": "observed", "value": "x86_64"},
        },
        "kernelView": {"state": "observed", "value": {
            "provider": "rustix",
            "providerRevision": REVISION,
            "method": "uname-controlled-kernel-view",
            "family": {"state": "observed", "value": "linux"},
            "machine": {"state": "observed", "value": "x86_64"},
            "release": {"state": "observed", "value": REVISION},
        }},
        "availableParallelismHint": {"state": "observed", "value": {
            "method": "rust-std-available-parallelism",
            "count": "1",
        }},
    }))
    .unwrap()
}

/// This owner's producing tool, at the fixed revision.
fn tool() -> VersionedIdentity {
    VersionedIdentity::new(producing_tool().identity().as_str(), REVISION).unwrap()
}

/// One fixed-value memory smoke run and the records it produced.
fn fixed_run() -> (RecordedRun, Artifacts) {
    let registry = Registry::load().unwrap();
    let observer = ScriptedObserver::new([report(PEAK_BYTES, 64)]);
    let context =
        CaptureContext::fixed_memory(&registry, build(), host(), Box::new(observer), DESCRIPTION)
            .unwrap();
    // One source for the whole run, so no value it issues repeats.
    let mut source = Ordinals(0);
    let run = PreparedRun::fixed(&registry, context, &mut source, tool())
        .unwrap()
        .collect()
        .unwrap();
    let artifacts = produce_from(&run, &mut source).unwrap();
    (run, artifacts)
}

/// The fixture of each companion, as a run produced it.
fn documents(run: &RecordedRun, artifacts: &Artifacts) -> [(&'static str, Vec<u8>); 5] {
    let first = &run.common_plan().projections()[0];
    [
        (RUN_PLAN, artifacts.run_plan.clone()),
        (
            CASE_IDENTITY,
            serde_json::to_vec(&case_identity_input(first).unwrap()).unwrap(),
        ),
        (EVIDENCE_SET, artifacts.evidence.clone().unwrap()),
        (RUN_EVALUATION, artifacts.evaluation.clone()),
        (STRUCTURED_REPORT, artifacts.report.clone()),
    ]
}

/// Decode a record fixture as its companion's type, check the record's own
/// integrity digest, and encode it again.
macro_rules! reencoded {
    ($record:ty, $value:expr) => {{
        let record: $record = decode::typed($value).unwrap();
        assert!(record.verify_integrity().unwrap());
        serde_json::to_vec(&record).unwrap()
    }};
}

#[test]
#[ignore = "writes the canonical fixtures; review the change before committing it"]
fn write_canonical_fixtures() {
    let (run, artifacts) = fixed_run();
    std::fs::create_dir_all(directory()).unwrap();
    for (name, bytes) in documents(&run, &artifacts) {
        std::fs::write(directory().join(name), bytes).unwrap();
    }
}

#[test]
fn the_committed_fixtures_are_what_a_fixed_value_run_produces() {
    let (run, artifacts) = fixed_run();
    for (name, bytes) in documents(&run, &artifacts) {
        // A stale document is not printed: it can be a megabyte long.
        assert!(
            committed(name) == bytes,
            "{name} is stale; rewrite it with the ignored writer"
        );
    }
    // The run admits the committed records as its own, with every planned
    // case measured.
    let owner = run.encode().unwrap();
    let records = [RUN_PLAN, EVIDENCE_SET, RUN_EVALUATION, STRUCTURED_REPORT].map(committed);
    let records = records.iter().map(Vec::as_slice).collect::<Vec<_>>();
    let admitted = validate_records(&run, &[&owner], &records, &artifacts.report_identity).unwrap();
    assert_eq!(admitted.outcome, Outcome::Complete);
    assert_eq!(
        (
            admitted.planned_cases,
            admitted.measured_cases,
            admitted.non_measured_cases
        ),
        (73, 73, 0)
    );
}

#[test]
fn each_fixture_is_admitted_by_its_schema_and_decodes_and_encodes_to_its_own_bytes() {
    for (name, schema) in [
        (
            RUN_PLAN,
            include_str!("../../schema/measurement-run-plan-v0.schema.json"),
        ),
        (
            CASE_IDENTITY,
            include_str!("../../schema/measurement-case-identity-v0.schema.json"),
        ),
        (
            EVIDENCE_SET,
            include_str!("../../schema/measurement-evidence-set-v0.schema.json"),
        ),
        (
            RUN_EVALUATION,
            include_str!("../../schema/measurement-run-evaluation-v0.schema.json"),
        ),
        (
            STRUCTURED_REPORT,
            include_str!("../../schema/measurement-structured-report-v0.schema.json"),
        ),
    ] {
        let bytes = committed(name);
        let value = decode::value(&bytes, true).unwrap();
        let schema: Value = serde_json::from_str(schema).unwrap();
        let oracle = jsonschema::draft7::new(&schema).unwrap();
        let issues = oracle
            .iter_errors(&value)
            .map(|error| error.to_string())
            .collect::<Vec<_>>();
        assert!(issues.is_empty(), "{name}: {issues:?}");
        let encoded = match name {
            RUN_PLAN => reencoded!(RunPlanRecord, value),
            // The identity input is written, never read back: what a reader
            // decodes is the projection inside it.
            CASE_IDENTITY => {
                let projection: CaseProjection =
                    decode::typed(value["projection"].clone()).unwrap();
                serde_json::to_vec(&case_identity_input(&projection).unwrap()).unwrap()
            }
            EVIDENCE_SET => reencoded!(Evidence, value),
            RUN_EVALUATION => reencoded!(Evaluation, value),
            _ => reencoded!(Report, value),
        };
        assert!(
            encoded == bytes,
            "{name} does not encode back to its own bytes"
        );
    }
    // The identity input is the preimage of the first case the Plan inventories.
    let plan: RunPlanRecord =
        decode::typed(decode::value(&committed(RUN_PLAN), true).unwrap()).unwrap();
    let input = decode::value(&committed(CASE_IDENTITY), true).unwrap();
    let projection: CaseProjection = decode::typed(input["projection"].clone()).unwrap();
    assert_eq!(
        case_identity(&projection).unwrap(),
        plan.body.case_inventory[0].case_identity
    );
}

#[test]
fn every_identity_revision_and_peak_in_the_fixtures_is_a_fixed_value() {
    let read = |name| decode::value(&committed(name), true).unwrap();
    let (plan, evidence) = (read(RUN_PLAN), read(EVIDENCE_SET));
    let (evaluation, report) = (read(RUN_EVALUATION), read(STRUCTURED_REPORT));
    // The values are drawn in a fixed order: the run's nonce, the runner's,
    // the Plan's, and the measurement run's identities, the owner result's,
    // then those of the records the pipeline seals.
    for (identity, drawn) in [
        (&plan["body"]["runnerInstanceIdentity"], 2),
        (&plan["envelope"]["recordIdentity"], 3),
        (&plan["body"]["measurementRun"], 4),
        (&evidence["body"]["ownerResult"]["resultIdentity"], 5),
        (&evidence["envelope"]["recordIdentity"], 6),
        (&evaluation["envelope"]["recordIdentity"], 7),
        (&report["envelope"]["recordIdentity"], 8),
    ] {
        assert_eq!(identity["value"], ordinal(drawn));
    }
    for record in [&plan, &evidence, &evaluation, &report] {
        assert_eq!(
            record["envelope"]["producingTool"],
            serde_json::to_value(tool()).unwrap()
        );
        assert!(record["envelope"].get("creationContext").is_none());
    }
    assert_eq!(
        evidence["body"]["build"]["implementation"],
        json!({"identity": "intlify_config", "revision": REVISION})
    );
    let cases = evidence["body"]["cases"].as_array().unwrap();
    assert_eq!(cases.len(), 73);
    for case in cases {
        for sample in case["samples"].as_array().unwrap() {
            assert_eq!(sample["aggregateQuantity"], PEAK_BYTES.to_string());
        }
    }
}
