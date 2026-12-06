// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! The traceability report: one record for each subject the suite traces,
//! generated from the suite this crate writes and the registries it builds.
//!
//! A record holds the subject's kind and ID, its classes, its verification
//! status, the reason, the verification owner, and the evidence. `mapped`
//! records name at least one case, vector, obligation, or check as
//! evidence; `not-applicable` records are the inactive conditional
//! obligations, with the obligation's reason; and `owned-elsewhere` records
//! are the Handoff Vectors, which their owners verify.
//!
//! The subjects are the suite's own: the checks of the Check Registry, the
//! construction rules and reasons, the input admission rules and boundary
//! kinds, the Safe Origin Kinds, the Finding codes and reasons, the
//! registry members, and the suite's cases, vectors, obligations, and
//! relations. Each is traced through what the suite holds: a manifest's
//! `traceability` names a rule or a check, a case expects a Finding, a
//! fixture holds an origin, or a case declares a relation. A case is
//! traced through its own manifest, which the Suite Index lists and the
//! harness runs.
//!
//! The benchmark's active phase/cost pairs and the cases of its Workload
//! Profile are subjects too, read from the benchmark's traceability document,
//! which the measurement support writes and commits beside the report. Each
//! is `implementation-validation`, mapped by the tests and commands the
//! document names for it, which never count as a resolver pass.
//!
//! The report is committed beside the suite and outside the Suite Index
//! closure, and the suite generator's `--check` compares it with what this
//! module writes. A subject without a record is listed among the report's
//! gaps instead, and the summary counts both for each kind. The report of
//! the revision-"0" suite has no gap, which this module's tests and the
//! independent checker both require.

use std::collections::{BTreeMap, BTreeSet};

use serde::Deserialize;
use serde_json::{json, Value};

use crate::construction::failure::PRECEDENCE;
use crate::construction::generate;
use crate::construction::registry::check::CheckRegistry;
use crate::construction::registry::RegistryRole;
use crate::resolver::evaluation::Code;
use crate::resolver::origin::SafeOriginKind;

use super::case::BOUNDARIES;
use super::index::SuiteFile;

/// Where the report is written below the suite root.
pub const PATH: &str = "traceability-v0.json";

/// The kinds of subject, in the report's order, with the benchmark's two
/// last.
const KINDS: [&str; 15] = [
    "check",
    "construction-rule",
    "input-admission-rule",
    "construction-reason",
    "boundary-kind",
    "safe-origin-kind",
    "finding-code",
    "finding-reason",
    "registry-member",
    "case",
    "handoff-vector",
    "conditional-obligation",
    "relation",
    "benchmark-pair",
    "benchmark-case",
];

/// The verifier this crate is.
const SELF: &str = "intlify_config";

/// The class of a subject that an implementation test or command verifies.
const IMPLEMENTATION: &str = "implementation-validation";

/// The benchmark's traceability document, as committed beside the report.
/// The measurement support writes it, and its tests compare it with the
/// benchmark they verify.
const BENCHMARK: &[u8] = include_bytes!("../../conformance/benchmark-traceability-v0.json");

/// A record or a gap for one subject.
struct Traced {
    kind: &'static str,
    id: String,
    record: Option<Value>,
}

/// A `mapped` record, or a gap without evidence.
fn mapped(kind: &'static str, id: String, classes: &[&str], evidence: BTreeSet<String>) -> Traced {
    let record = (!evidence.is_empty()).then(|| {
        json!({
            "subject": { "kind": kind, "id": id },
            "classes": classes,
            "verificationStatus": "mapped",
            "reason": null,
            "verificationOwner": SELF,
            "evidence": evidence.into_iter().collect::<Vec<_>>(),
        })
    });
    Traced { kind, id, record }
}

/// The Finding codes a Resolver Case's expected outcome fixtures expect,
/// each with its reason when it has one.
type Expected = BTreeSet<(String, Option<String>)>;

/// The paths of `manifest`'s expected outcome fixtures, one for each entry
/// that has one.
fn outcome_paths(manifest: &Value) -> impl Iterator<Item = &str> {
    manifest["entries"]
        .as_object()
        .into_iter()
        .flat_map(|entries| entries.values())
        .filter_map(|entry| entry["expectedOutcomeFixture"]["path"].as_str())
}

/// The suite's manifests as this crate writes them, each with its kind's
/// array and its parsed body, and every other file's bytes by path.
struct Suite {
    manifests: Vec<(&'static str, Value)>,
    files: BTreeMap<String, Vec<u8>>,
}

/// The Suite Index's manifest arrays with the class of each.
const ARRAYS: [(&str, &str); 5] = [
    ("resolverConstructionCases", "resolver-construction"),
    ("resolverInputAdmissionCases", "resolver-input-admission"),
    ("resolverCases", "resolver"),
    ("handoffVectors", "handoff-vector"),
    ("conditionalObligations", "conditional-obligation"),
];

impl Suite {
    fn read(files: &[SuiteFile]) -> Result<Self, serde_json::Error> {
        let files = files
            .iter()
            .map(|file| (file.path.clone(), file.bytes.clone()))
            .collect::<BTreeMap<_, _>>();
        let index: Value = serde_json::from_slice(&files[super::index::PATH])?;
        let mut manifests = Vec::new();
        for (array, _) in ARRAYS {
            for entry in index[array].as_array().into_iter().flatten() {
                let path = entry["path"].as_str().unwrap_or_default();
                manifests.push((array, serde_json::from_slice(&files[path])?));
            }
        }
        Ok(Self { manifests, files })
    }

    /// The manifests of one array.
    fn of<'a>(&'a self, array: &'a str) -> impl Iterator<Item = &'a Value> {
        self.manifests
            .iter()
            .filter(move |(of, _)| *of == array)
            .map(|(_, manifest)| manifest)
    }

    /// The IDs of the manifests whose `traceability` lists `id` under
    /// `member`.
    fn tracing(&self, member: &str, id: &str) -> BTreeSet<String> {
        self.manifests
            .iter()
            .filter(|(_, manifest)| {
                manifest["traceability"][member]
                    .as_array()
                    .is_some_and(|ids| ids.iter().any(|named| named == id))
            })
            .map(|(_, manifest)| manifest["id"].as_str().unwrap_or_default().to_owned())
            .collect()
    }

    /// What each Resolver Case's expected outcome fixtures expect, by the
    /// case's ID. Each fixture is parsed once here.
    fn expected(&self) -> Result<BTreeMap<String, Expected>, serde_json::Error> {
        let mut expected = BTreeMap::new();
        for manifest in self.of("resolverCases") {
            let mut findings = Expected::new();
            for path in outcome_paths(manifest) {
                let outcome: Value = serde_json::from_slice(&self.files[path])?;
                findings_in(&outcome, &mut findings);
            }
            expected.insert(
                manifest["id"].as_str().unwrap_or_default().to_owned(),
                findings,
            );
        }
        Ok(expected)
    }

    /// The bytes of every fixture a Resolver Case or admission case
    /// references, with the case's ID.
    fn fixtures(&self) -> Vec<(String, &[u8])> {
        let mut found = Vec::new();
        for (array, manifest) in &self.manifests {
            if *array != "resolverCases" && *array != "resolverInputAdmissionCases" {
                continue;
            }
            let id = manifest["id"].as_str().unwrap_or_default();
            let mut paths = Vec::new();
            paths_in(manifest, &mut paths);
            for path in paths {
                if let Some(bytes) = self.files.get(&path) {
                    found.push((id.to_owned(), bytes.as_slice()));
                }
            }
        }
        found
    }
}

/// Every `path` member's string value at any depth of `value`.
fn paths_in(value: &Value, paths: &mut Vec<String>) {
    match value {
        Value::Object(members) => {
            for (name, member) in members {
                match member.as_str() {
                    Some(path) if name == "path" => paths.push(path.to_owned()),
                    _ => paths_in(member, paths),
                }
            }
        }
        Value::Array(items) => items.iter().for_each(|item| paths_in(item, paths)),
        _ => {}
    }
}

/// Every object at any depth of `value` that has a `code`, as (code,
/// reason) with the reason when it has one.
fn findings_in(value: &Value, found: &mut BTreeSet<(String, Option<String>)>) {
    match value {
        Value::Object(members) => {
            if let Some(code) = members.get("code").and_then(Value::as_str) {
                let reason = members.get("reason").and_then(Value::as_str);
                found.insert((code.to_owned(), reason.map(str::to_owned)));
            }
            members
                .values()
                .for_each(|member| findings_in(member, found));
        }
        Value::Array(items) => items.iter().for_each(|item| findings_in(item, found)),
        _ => {}
    }
}

/// The report for the suite `files` this crate writes and the benchmark's
/// traceability document committed beside it.
///
/// # Errors
///
/// Returns the failure to parse a file of the suite, which this crate
/// writes, or the benchmark's document, or to serialize the report.
pub fn report(files: &[SuiteFile]) -> Result<SuiteFile, serde_json::Error> {
    let suite = Suite::read(files)?;
    let expected = suite.expected()?;
    let mut traced = Vec::new();
    checks(&suite, &mut traced);
    construction(&suite, &mut traced)?;
    admission(&suite, &mut traced);
    origins(&suite, &mut traced);
    findings(&expected, &mut traced);
    registry(&suite, &mut traced);
    manifests(&suite, &mut traced);
    relations(&suite, &mut traced);
    benchmark(BENCHMARK, &mut traced)?;
    written(traced)
}

/// The report's file: the summary of each kind, the records, and the gaps,
/// each subject in kind order, then by the byte order of its ID.
fn written(mut traced: Vec<Traced>) -> Result<SuiteFile, serde_json::Error> {
    let rank = |kind: &str| {
        KINDS
            .iter()
            .position(|of| *of == kind)
            .unwrap_or(KINDS.len())
    };
    traced.sort_by(|a, b| {
        rank(a.kind)
            .cmp(&rank(b.kind))
            .then_with(|| a.id.as_bytes().cmp(b.id.as_bytes()))
    });
    let summary = KINDS
        .iter()
        .map(|kind| {
            let of = traced
                .iter()
                .filter(|subject| subject.kind == *kind)
                .collect::<Vec<_>>();
            let status = |status: &str| {
                of.iter()
                    .filter(|subject| {
                        subject
                            .record
                            .as_ref()
                            .is_some_and(|record| record["verificationStatus"] == status)
                    })
                    .count()
            };
            json!({
                "kind": kind,
                "inventoried": true,
                "subjects": of.len(),
                "mapped": status("mapped"),
                "notApplicable": status("not-applicable"),
                "ownedElsewhere": status("owned-elsewhere"),
                "gaps": of.iter().filter(|subject| subject.record.is_none()).count(),
            })
        })
        .collect::<Vec<_>>();
    let gaps = traced
        .iter()
        .filter(|subject| subject.record.is_none())
        .map(|subject| json!({ "kind": subject.kind, "id": subject.id }))
        .collect::<Vec<_>>();
    let records = traced
        .into_iter()
        .filter_map(|subject| subject.record)
        .collect::<Vec<_>>();
    Ok(SuiteFile {
        path: PATH.to_owned(),
        bytes: generate::write(&json!({
            "reportRevision": "0",
            "suiteRevision": super::case::REVISION,
            "summary": summary,
            "records": records,
            "gaps": gaps,
        }))?,
    })
}

/// Checks, through the Check Registry.
fn checks(suite: &Suite, traced: &mut Vec<Traced>) {
    for row in CheckRegistry::revision_zero().rows {
        let evidence = suite.tracing("checkIds", &row.check_id);
        traced.push(mapped("check", row.check_id, &["resolver"], evidence));
    }
}

/// Construction rules and reasons, from the construction precedence.
fn construction(suite: &Suite, traced: &mut Vec<Traced>) -> Result<(), serde_json::Error> {
    let mut reasons = BTreeSet::new();
    for row in PRECEDENCE {
        let rule = super::construction_cases::rule(row)?;
        traced.push(mapped(
            "construction-rule",
            rule.clone(),
            &["resolver-construction"],
            suite.tracing("ruleIds", &rule),
        ));
        reasons.insert(
            serde_json::to_value(row.reason)?
                .as_str()
                .unwrap_or_default()
                .to_owned(),
        );
    }
    for reason in reasons {
        let evidence = suite
            .of("resolverConstructionCases")
            .filter(|manifest| manifest["expected"]["failureReason"] == reason.as_str())
            .map(|manifest| manifest["id"].as_str().unwrap_or_default().to_owned())
            .collect();
        traced.push(mapped(
            "construction-reason",
            reason,
            &["resolver-construction"],
            evidence,
        ));
    }
    Ok(())
}

/// Input admission rules and boundary kinds, from the boundary table; a
/// kind is covered by an accepted case and a rejected one.
fn admission(suite: &Suite, traced: &mut Vec<Traced>) {
    for (kind, kind_reasons) in BOUNDARIES {
        for reason in kind_reasons {
            let rule = super::admission_cases::rule(kind, reason);
            traced.push(mapped(
                "input-admission-rule",
                rule.clone(),
                &["resolver-input-admission"],
                suite.tracing("ruleIds", &rule),
            ));
        }
        let cases = suite
            .of("resolverInputAdmissionCases")
            .filter(|manifest| manifest["boundaryKind"] == kind)
            .collect::<Vec<_>>();
        // A kind is covered by an accepted case and a rejected one.
        let accepted = cases
            .iter()
            .any(|manifest| manifest["expected"]["admitted"] == true);
        let rejected = cases
            .iter()
            .any(|manifest| manifest["expected"]["admitted"] == false);
        let evidence = if accepted && rejected {
            cases
                .iter()
                .map(|manifest| manifest["id"].as_str().unwrap_or_default().to_owned())
                .collect()
        } else {
            BTreeSet::new()
        };
        traced.push(mapped(
            "boundary-kind",
            (*kind).to_owned(),
            &["resolver-input-admission"],
            evidence,
        ));
    }
}

/// Safe Origin Kinds, by the cases whose fixtures carry one where an
/// origin is held: an `origin`, `candidate`, or `slot` value, a value of an
/// `origins` object, or a member's name. A selector value or an artifact
/// kind spelled like one is not an origin.
fn origins(suite: &Suite, traced: &mut Vec<Traced>) {
    let fixtures = suite
        .fixtures()
        .into_iter()
        .map(|(id, bytes)| {
            let mut held = BTreeSet::new();
            if let Ok(value) = serde_json::from_slice::<Value>(bytes) {
                origins_in(&value, &mut held);
            }
            (id, held)
        })
        .collect::<Vec<_>>();
    for kind in SafeOriginKind::ALL {
        let evidence = fixtures
            .iter()
            .filter(|(_, held)| held.contains(kind.id()))
            .map(|(id, _)| id.clone())
            .collect();
        traced.push(mapped(
            "safe-origin-kind",
            kind.id().to_owned(),
            &["resolver"],
            evidence,
        ));
    }
}

/// Finding codes and reasons, by the Resolver Cases whose outcomes,
/// `expected`, expect them.
fn findings(expected: &BTreeMap<String, Expected>, traced: &mut Vec<Traced>) {
    let mut cases = BTreeMap::<(String, Option<String>), BTreeSet<String>>::new();
    for (id, of) in expected {
        for finding in of {
            cases.entry(finding.clone()).or_default().insert(id.clone());
        }
    }
    for code in Code::ALL {
        let evidence = cases
            .iter()
            .filter(|((found, _), _)| found == code.as_str())
            .flat_map(|(_, cases)| cases.iter().cloned())
            .collect();
        traced.push(mapped(
            "finding-code",
            code.as_str().to_owned(),
            &["resolver"],
            evidence,
        ));
        for reason in code.reasons() {
            let key = (code.as_str().to_owned(), Some(reason.as_str().to_owned()));
            traced.push(mapped(
                "finding-reason",
                format!("{}/{}", code.as_str(), reason.as_str()),
                &["resolver"],
                cases.get(&key).cloned().unwrap_or_default(),
            ));
        }
    }
}

/// Registry members, by the construction cases that construct with them.
fn registry(suite: &Suite, traced: &mut Vec<Traced>) {
    let constructing = suite
        .of("resolverConstructionCases")
        .filter(|manifest| manifest["expected"]["constructed"] == true)
        .map(|manifest| manifest["id"].as_str().unwrap_or_default().to_owned())
        .collect::<BTreeSet<_>>();
    for role in RegistryRole::ALL {
        traced.push(mapped(
            "registry-member",
            role.name().to_owned(),
            &["resolver-construction"],
            constructing.clone(),
        ));
    }
}

/// Cases, each through its own manifest and the checks it names; vectors,
/// which their owners verify; and obligations, not applicable while
/// inactive.
fn manifests(suite: &Suite, traced: &mut Vec<Traced>) {
    for (array, manifest) in &suite.manifests {
        let id = manifest["id"].as_str().unwrap_or_default().to_owned();
        match *array {
            "handoffVectors" => traced.push(Traced {
                kind: "handoff-vector",
                id: id.clone(),
                record: Some(json!({
                    "subject": { "kind": "handoff-vector", "id": id },
                    "classes": ["handoff-vector"],
                    "verificationStatus": "owned-elsewhere",
                    "reason": "verified-by-owner",
                    "verificationOwner": manifest["verificationOwner"],
                    "evidence": [id],
                })),
            }),
            "conditionalObligations" => {
                let inactive = manifest["activationState"] == "inactive";
                traced.push(Traced {
                    kind: "conditional-obligation",
                    id: id.clone(),
                    record: inactive.then(|| {
                        json!({
                            "subject": { "kind": "conditional-obligation", "id": id },
                            "classes": ["conditional-obligation"],
                            "verificationStatus": "not-applicable",
                            "reason": manifest["notApplicableReason"],
                            "verificationOwner": manifest["verificationOwner"],
                            "evidence": [id],
                        })
                    }),
                });
            }
            _ => {
                // A case is traced through its own manifest, which the Suite
                // Index lists and the harness runs, and through the checks
                // it names.
                let mut evidence = BTreeSet::from([id.clone()]);
                for check in manifest["traceability"]["checkIds"]
                    .as_array()
                    .into_iter()
                    .flatten()
                {
                    evidence.insert(check.as_str().unwrap_or_default().to_owned());
                }
                traced.push(mapped("case", id, &[class_of(array)], evidence));
            }
        }
    }
}

/// Relations, each traced by the case that declares it.
fn relations(suite: &Suite, traced: &mut Vec<Traced>) {
    let mut declared = BTreeSet::new();
    for manifest in suite.of("resolverCases") {
        let id = manifest["id"].as_str().unwrap_or_default();
        for relation in manifest["relations"].as_array().into_iter().flatten() {
            let subject = format!(
                "{id}/{}/{}",
                relation["kind"].as_str().unwrap_or_default(),
                relation["case"].as_str().unwrap_or_default()
            );
            // A repeated row is one subject.
            if declared.insert(subject.clone()) {
                traced.push(mapped(
                    "relation",
                    subject,
                    &["resolver"],
                    BTreeSet::from([id.to_owned()]),
                ));
            }
        }
    }
}

/// The benchmark's traceability document: each active phase/cost pair with
/// the boundaries that measure it, and each case of the Workload Profile with
/// the pairs that measure it, each with the tests and commands that verify
/// it.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Benchmark {
    revision: String,
    pairs: Vec<BenchmarkPair>,
    cases: Vec<BenchmarkCase>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct BenchmarkPair {
    id: String,
    boundaries: Vec<String>,
    evidence: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct BenchmarkCase {
    id: String,
    pairs: Vec<String>,
    evidence: Vec<String>,
}

/// Benchmark pairs and cases, read from the benchmark's traceability
/// document `bytes`, each mapped by the tests and commands it names.
///
/// # Errors
///
/// Returns the failure to read `bytes` as a revision-`"0"` document: a
/// member out of its form, a pair or a case listed twice, a pair that no
/// boundary measures or that measures no case, a case that no listed pair
/// measures, or evidence that repeats an item or is out of byte order.
fn benchmark(bytes: &[u8], traced: &mut Vec<Traced>) -> Result<(), serde_json::Error> {
    let refused = |message: String| <serde_json::Error as serde::de::Error>::custom(message);
    let document: Benchmark = serde_json::from_slice(bytes)?;
    if document.revision != "0" {
        let revision = document.revision;
        return Err(refused(format!(
            "the benchmark's document is of revision {revision:?}, not \"0\""
        )));
    }
    let mut listed = BTreeSet::new();
    if let Some(pair) = document
        .pairs
        .iter()
        .find(|pair| !listed.insert(pair.id.as_str()))
    {
        return Err(refused(format!(
            "the benchmark pair {} is listed twice",
            pair.id
        )));
    }
    let mut named = BTreeSet::new();
    if let Some(case) = document
        .cases
        .iter()
        .find(|case| !named.insert(case.id.as_str()))
    {
        return Err(refused(format!(
            "the benchmark case {} is listed twice",
            case.id
        )));
    }
    if let Some(pair) = document
        .pairs
        .iter()
        .find(|pair| pair.boundaries.is_empty())
    {
        return Err(refused(format!(
            "no boundary measures the benchmark pair {}",
            pair.id
        )));
    }
    if let Some(case) = document.cases.iter().find(|case| {
        case.pairs.is_empty() || !case.pairs.iter().all(|pair| listed.contains(pair.as_str()))
    }) {
        return Err(refused(format!(
            "no listed pair measures the benchmark case {}",
            case.id
        )));
    }
    let measuring: BTreeSet<&str> = document
        .cases
        .iter()
        .flat_map(|case| case.pairs.iter().map(String::as_str))
        .collect();
    if let Some(pair) = document
        .pairs
        .iter()
        .find(|pair| !measuring.contains(pair.id.as_str()))
    {
        return Err(refused(format!(
            "the benchmark pair {} measures no case",
            pair.id
        )));
    }
    if let Some(id) = document
        .pairs
        .iter()
        .map(|pair| (&pair.id, &pair.evidence))
        .chain(document.cases.iter().map(|case| (&case.id, &case.evidence)))
        .find_map(|(id, evidence)| (!ascending(evidence)).then_some(id))
    {
        return Err(refused(format!(
            "the evidence of the benchmark subject {id} repeats an item or is out of byte order"
        )));
    }
    for pair in document.pairs {
        traced.push(mapped(
            "benchmark-pair",
            pair.id,
            &[IMPLEMENTATION],
            pair.evidence.into_iter().collect(),
        ));
    }
    for case in document.cases {
        traced.push(mapped(
            "benchmark-case",
            case.id,
            &[IMPLEMENTATION],
            case.evidence.into_iter().collect(),
        ));
    }
    Ok(())
}

/// Whether each item of `evidence` follows the one before it in unsigned
/// byte order, so that none repeats. No evidence is a gap, not a refusal.
fn ascending(evidence: &[String]) -> bool {
    evidence.windows(2).all(|pair| pair[0] < pair[1])
}

/// The class of the subjects a manifest array holds.
fn class_of(array: &str) -> &'static str {
    ARRAYS
        .iter()
        .find(|(of, _)| *of == array)
        .map_or("resolver", |(_, class)| class)
}

/// Every string at an origin-bearing position of `value`: the value of an
/// `origin`, `candidate`, or `slot` member, each value of an `origins`
/// object, and each member's name.
fn origins_in(value: &Value, held: &mut BTreeSet<String>) {
    match value {
        Value::Object(members) => {
            for (name, member) in members {
                held.insert(name.clone());
                match (name.as_str(), member) {
                    ("origin" | "candidate" | "slot", Value::String(origin)) => {
                        held.insert(origin.clone());
                    }
                    ("origins", Value::Object(slots)) => {
                        held.extend(slots.values().filter_map(Value::as_str).map(str::to_owned));
                    }
                    _ => origins_in(member, held),
                }
            }
        }
        Value::Array(items) => items.iter().for_each(|item| origins_in(item, held)),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The report this crate writes.
    fn bytes() -> &'static [u8] {
        static REPORT: std::sync::OnceLock<Vec<u8>> = std::sync::OnceLock::new();
        REPORT.get_or_init(|| {
            let files = super::super::index::written::suite();
            report(files).unwrap().bytes
        })
    }

    /// The report this crate writes, parsed.
    fn written() -> Value {
        serde_json::from_slice(bytes()).unwrap()
    }

    #[test]
    fn the_committed_report_is_the_one_this_crate_writes() {
        assert!(
            include_bytes!("../../conformance/traceability-v0.json") == bytes(),
            "rerun generate_conformance_suite --write"
        );
    }

    /// The report is zero-gap: each subject of each of its kinds has its
    /// record, so no kind counts a gap and the report lists none.
    #[test]
    fn the_report_is_zero_gap() {
        let report = written();
        assert_eq!(report["gaps"], json!([]));
        let summary = report["summary"].as_array().unwrap();
        assert_eq!(
            summary
                .iter()
                .map(|row| row["kind"].as_str().unwrap())
                .collect::<Vec<_>>(),
            KINDS
        );
        for row in summary {
            assert_eq!(row["inventoried"], true, "{}", row["kind"]);
            assert_eq!(row["gaps"], 0, "{}", row["kind"]);
            let recorded: u64 = ["mapped", "notApplicable", "ownedElsewhere"]
                .iter()
                .map(|status| row[*status].as_u64().unwrap())
                .sum();
            assert_eq!(row["subjects"], recorded, "{}", row["kind"]);
        }
    }

    /// A suite of these manifests and files alone.
    fn suite_of(manifests: Vec<(&'static str, Value)>, files: &[(&str, &str)]) -> Suite {
        Suite {
            manifests,
            files: files
                .iter()
                .map(|(path, text)| ((*path).to_owned(), text.as_bytes().to_vec()))
                .collect(),
        }
    }

    #[test]
    fn a_boundary_kind_needs_an_admitted_and_a_rejected_case() {
        let (kind, _) = BOUNDARIES[0];
        let case = |id: &str, admitted: bool| {
            (
                "resolverInputAdmissionCases",
                json!({ "id": id, "boundaryKind": kind, "expected": { "admitted": admitted } }),
            )
        };
        let traced_kind = |manifests| {
            let mut traced = Vec::new();
            admission(&suite_of(manifests, &[]), &mut traced);
            traced
                .into_iter()
                .find(|subject| subject.kind == "boundary-kind" && subject.id == kind)
                .unwrap()
                .record
        };
        assert!(traced_kind(vec![case("only-rejected", false)]).is_none());
        assert!(traced_kind(vec![case("only-admitted", true)]).is_none());
        let both = traced_kind(vec![case("admitted", true), case("rejected", false)]).unwrap();
        assert_eq!(both["evidence"], json!(["admitted", "rejected"]));
    }

    #[test]
    fn a_safe_origin_kind_is_found_only_where_an_origin_is_held() {
        let kind = SafeOriginKind::ALL[0].id();
        let traced_kind = |text: String| {
            let manifests = vec![(
                "resolverCases",
                json!({ "id": "case", "fixture": { "path": "fixture.json" } }),
            )];
            let mut traced = Vec::new();
            origins(
                &suite_of(manifests, &[("fixture.json", &text)]),
                &mut traced,
            );
            traced
                .into_iter()
                .find(|subject| subject.kind == "safe-origin-kind" && subject.id == kind)
                .unwrap()
                .record
        };
        // A longer string, a selector value, or an artifact kind spelled
        // like the kind is no origin.
        for text in [
            format!("{{\"origin\":\"not-{kind}\"}}"),
            format!("{{\"selector\":\"{kind}\"}}"),
            format!("{{\"kind\":\"{kind}\"}}"),
        ] {
            assert!(traced_kind(text.clone()).is_none(), "{text}");
        }
        for text in [
            format!("{{\"origin\":\"{kind}\"}}"),
            format!("{{\"candidate\":\"{kind}\"}}"),
            format!("{{\"slot\":\"{kind}\"}}"),
            format!("{{\"origins\":{{\"entry-source\":\"{kind}\"}}}}"),
            format!("{{\"{kind}\":{{}}}}"),
        ] {
            assert!(traced_kind(text.clone()).is_some(), "{text}");
        }
    }

    #[test]
    fn a_case_is_traced_through_its_manifest_and_the_checks_it_names() {
        let case = |id: &str, checks: Value| {
            (
                "resolverCases",
                json!({ "id": id, "traceability": { "ruleIds": [], "checkIds": checks } }),
            )
        };
        let mut traced = Vec::new();
        manifests(
            &suite_of(
                vec![case("bare", json!([])), case("named", json!(["check"]))],
                &[],
            ),
            &mut traced,
        );
        let record = |id: &str| {
            traced
                .iter()
                .find(|subject| subject.kind == "case" && subject.id == id)
                .unwrap()
                .record
                .clone()
                .unwrap()
        };
        assert_eq!(record("bare")["evidence"], json!(["bare"]));
        assert_eq!(record("named")["evidence"], json!(["check", "named"]));
    }

    #[test]
    fn each_case_takes_the_class_of_its_manifest_kind() {
        let case = |array: &'static str, id: &str| {
            (
                array,
                json!({ "id": id, "traceability": { "ruleIds": [], "checkIds": [] } }),
            )
        };
        let mut traced = Vec::new();
        manifests(
            &suite_of(
                vec![
                    case("resolverConstructionCases", "constructing"),
                    case("resolverInputAdmissionCases", "admitting"),
                    case("resolverCases", "resolving"),
                ],
                &[],
            ),
            &mut traced,
        );
        let classes = |id: &str| {
            traced
                .iter()
                .find(|subject| subject.kind == "case" && subject.id == id)
                .unwrap()
                .record
                .clone()
                .unwrap()["classes"]
                .clone()
        };
        assert_eq!(classes("constructing"), json!(["resolver-construction"]));
        assert_eq!(classes("admitting"), json!(["resolver-input-admission"]));
        assert_eq!(classes("resolving"), json!(["resolver"]));
    }

    #[test]
    fn a_repeated_relation_row_is_one_subject() {
        let relation = json!({ "kind": "profile-equal", "case": "other" });
        let manifests = vec![(
            "resolverCases",
            json!({ "id": "case", "relations": [relation.clone(), relation] }),
        )];
        let mut traced = Vec::new();
        relations(&suite_of(manifests, &[]), &mut traced);
        let relations = traced
            .iter()
            .filter(|subject| subject.kind == "relation")
            .count();
        assert_eq!(relations, 1);
    }

    #[test]
    fn every_subject_has_one_record_or_one_gap_and_each_record_has_its_form() {
        let report = &written();
        let records = report["records"].as_array().unwrap();
        let gaps = report["gaps"].as_array().unwrap();
        let mut seen = BTreeSet::new();
        for record in records {
            let subject = &record["subject"];
            assert!(seen.insert((
                subject["kind"].clone().to_string(),
                subject["id"].to_string()
            )));
            let evidence = record["evidence"].as_array().unwrap();
            assert!(!evidence.is_empty(), "{subject}");
            assert!(
                !record["classes"].as_array().unwrap().is_empty(),
                "{subject}"
            );
            // Only a benchmark subject is an implementation's to verify, and
            // nothing else verifies it.
            let benchmark = matches!(
                subject["kind"].as_str(),
                Some("benchmark-pair" | "benchmark-case")
            );
            let implementation = record["classes"]
                .as_array()
                .unwrap()
                .contains(&json!(IMPLEMENTATION));
            assert_eq!(implementation, benchmark, "{subject}");
            if benchmark {
                assert_eq!(record["classes"], json!([IMPLEMENTATION]), "{subject}");
            }
            match record["verificationStatus"].as_str().unwrap() {
                "mapped" => {
                    assert!(record["reason"].is_null());
                    assert_eq!(record["verificationOwner"], SELF);
                }
                "not-applicable" => {
                    assert_eq!(subject["kind"], "conditional-obligation", "{subject}");
                }
                "owned-elsewhere" => {
                    assert_eq!(record["reason"], "verified-by-owner");
                    assert_ne!(record["verificationOwner"], SELF);
                }
                other => panic!("{other}"),
            }
        }
        for gap in gaps {
            assert!(seen.insert((gap["kind"].clone().to_string(), gap["id"].to_string())));
        }
        // The summary counts each kind's records and gaps.
        let summary = report["summary"].as_array().unwrap();
        assert_eq!(
            summary
                .iter()
                .map(|row| row["kind"].clone())
                .collect::<Vec<_>>(),
            KINDS.map(|kind| json!(kind))
        );
        for row in summary {
            let kind = &row["kind"];
            assert_eq!(row["inventoried"], true, "{kind}");
            let records = records
                .iter()
                .filter(|record| record["subject"]["kind"] == *kind)
                .count();
            let gaps = gaps.iter().filter(|gap| gap["kind"] == *kind).count();
            assert_eq!(row["subjects"], json!(records + gaps), "{kind}");
            assert_eq!(row["gaps"], json!(gaps), "{kind}");
        }
    }

    #[test]
    fn the_suite_s_own_subjects_are_traced_by_its_manifests() {
        let report = &written();
        let summary = |kind: &str| {
            report["summary"]
                .as_array()
                .unwrap()
                .iter()
                .find(|row| row["kind"] == kind)
                .unwrap()
                .clone()
        };
        // Every vector is its owner's, and every obligation is inactive.
        assert_eq!(summary("handoff-vector")["ownedElsewhere"], 104);
        assert_eq!(summary("conditional-obligation")["notApplicable"], 21);
        // Every subject has its record.
        for kind in KINDS {
            assert_eq!(summary(kind)["gaps"], 0, "{kind}");
        }
        assert_eq!(summary("case")["subjects"], 689);
        assert_eq!(summary("relation")["subjects"], 166);
        assert_eq!(summary("construction-rule")["subjects"], 43);
        assert_eq!(summary("construction-reason")["subjects"], 38);
        assert_eq!(summary("boundary-kind")["subjects"], 13);
        assert_eq!(summary("input-admission-rule")["subjects"], 78);
        assert_eq!(summary("check")["subjects"], 191);
        assert_eq!(summary("finding-code")["subjects"], 48);
        assert_eq!(summary("finding-reason")["subjects"], 66);
    }

    #[test]
    fn the_benchmark_s_pairs_and_cases_are_mapped_by_its_document() {
        let report = &written();
        let document: Value = serde_json::from_slice(BENCHMARK).unwrap();
        for (kind, rows, count) in [
            ("benchmark-pair", &document["pairs"], 22),
            ("benchmark-case", &document["cases"], 572),
        ] {
            let rows = rows.as_array().unwrap();
            assert_eq!(rows.len(), count, "{kind}");
            let records: BTreeMap<&str, &Value> = report["records"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|record| record["subject"]["kind"] == kind)
                .map(|record| (record["subject"]["id"].as_str().unwrap(), record))
                .collect();
            assert_eq!(records.len(), count, "{kind}");
            // Each subject's record holds the evidence the document gives it.
            for row in rows {
                let record = records[row["id"].as_str().unwrap()];
                assert_eq!(record["classes"], json!([IMPLEMENTATION]));
                assert_eq!(record["verificationStatus"], "mapped");
                assert_eq!(record["reason"], Value::Null);
                assert_eq!(record["verificationOwner"], SELF);
                assert_eq!(record["evidence"], row["evidence"], "{}", row["id"]);
            }
            let summary = report["summary"]
                .as_array()
                .unwrap()
                .iter()
                .find(|row| row["kind"] == kind)
                .unwrap();
            assert_eq!(summary["subjects"], count, "{kind}");
            assert_eq!(summary["mapped"], count, "{kind}");
            assert_eq!(summary["gaps"], 0, "{kind}");
        }
    }

    /// The benchmark subjects a document of these pairs and cases gives.
    fn benchmark_of(document: &Value) -> Result<Vec<Traced>, serde_json::Error> {
        let mut traced = Vec::new();
        benchmark(&serde_json::to_vec(document).unwrap(), &mut traced)?;
        Ok(traced)
    }

    #[test]
    fn a_benchmark_subject_without_evidence_is_a_gap() {
        let document = json!({
            "revision": "0",
            "pairs": [
                { "id": "phase/cost", "boundaries": ["boundary/0"], "evidence": ["test"] },
                { "id": "phase/other", "boundaries": ["other/0"], "evidence": [] },
            ],
            "cases": [
                { "id": "operation/recipe", "pairs": ["phase/cost"], "evidence": ["command", "test"] },
                { "id": "operation/other", "pairs": ["phase/other"], "evidence": [] },
            ],
        });
        let traced = benchmark_of(&document).unwrap();
        let found = |kind: &str, id: &str| {
            traced
                .iter()
                .find(|subject| subject.kind == kind && subject.id == id)
                .unwrap()
                .record
                .clone()
        };
        assert_eq!(
            found("benchmark-pair", "phase/cost").unwrap()["evidence"],
            json!(["test"])
        );
        assert_eq!(
            found("benchmark-case", "operation/recipe").unwrap()["evidence"],
            json!(["command", "test"])
        );
        assert!(found("benchmark-pair", "phase/other").is_none());
        assert!(found("benchmark-case", "operation/other").is_none());
    }

    #[test]
    fn a_benchmark_document_out_of_its_form_is_refused() {
        let document = json!({
            "revision": "0",
            "pairs": [{ "id": "phase/cost", "boundaries": ["boundary/0"], "evidence": ["test"] }],
            "cases": [{ "id": "operation/recipe", "pairs": ["phase/cost"], "evidence": ["test"] }],
        });
        assert_eq!(benchmark_of(&document).unwrap().len(), 2);
        for (pointer, value) in [
            ("/revision", json!("1")),
            ("/extra", json!(true)),
            ("/pairs/0/extra", json!(true)),
            ("/pairs/0/boundaries", json!([])),
            ("/cases/0/pairs", json!([])),
            ("/cases/0/pairs", json!(["phase/unlisted"])),
            ("/cases/0/evidence", json!("test")),
            ("/cases/0/extra", json!(true)),
            ("/cases/0/pairs", json!(["phase/cost", "phase/unlisted"])),
            ("/pairs/0/evidence", json!(["test", "test"])),
            ("/pairs/0/evidence", json!(["test", "command"])),
            ("/cases/0/evidence", json!(["test", "test"])),
            ("/cases/0/evidence", json!(["test", "command"])),
        ] {
            let mut changed = document.clone();
            let (parent, name) = pointer.rsplit_once('/').unwrap();
            changed.pointer_mut(parent).unwrap()[name] = value;
            assert!(benchmark_of(&changed).is_err(), "{pointer}");
        }
    }

    /// A document lists each pair and each case once, and each pair
    /// measures a case: one the generator would write twice, or with no case
    /// behind it, is refused rather than written.
    #[test]
    fn a_benchmark_subject_listed_twice_or_measuring_nothing_is_refused() {
        let pair =
            |id: &str| json!({ "id": id, "boundaries": ["boundary/0"], "evidence": ["test"] });
        let case =
            |id: &str, pairs: &[&str]| json!({ "id": id, "pairs": pairs, "evidence": ["test"] });
        let document = |pairs: Vec<Value>, cases: Vec<Value>| json!({ "revision": "0", "pairs": pairs, "cases": cases });
        let refusal = |document: &Value| {
            benchmark_of(document)
                .err()
                .expect("the document is refused")
                .to_string()
        };
        // A pair and a case may share an ID.
        let shared = document(
            vec![pair("phase/cost")],
            vec![case("phase/cost", &["phase/cost"])],
        );
        assert_eq!(benchmark_of(&shared).unwrap().len(), 2);
        assert!(refusal(&document(
            vec![pair("phase/cost"), pair("phase/cost")],
            vec![case("operation/recipe", &["phase/cost"])],
        ))
        .contains("the benchmark pair phase/cost is listed twice"));
        assert!(refusal(&document(
            vec![pair("phase/cost")],
            vec![
                case("operation/recipe", &["phase/cost"]),
                case("operation/recipe", &["phase/cost"]),
            ],
        ))
        .contains("the benchmark case operation/recipe is listed twice"));
        assert!(refusal(&document(
            vec![pair("phase/cost"), pair("phase/other")],
            vec![case("operation/recipe", &["phase/cost"])],
        ))
        .contains("the benchmark pair phase/other measures no case"));
        assert!(refusal(&document(
            vec![pair("phase/cost")],
            vec![json!({ "id": "operation/recipe", "pairs": ["phase/cost"], "evidence": ["b", "a"] })],
        ))
        .contains("the evidence of the benchmark subject operation/recipe repeats an item or is out of byte order"));
        assert!(ascending(&[]));
        assert!(ascending(&["a".to_owned(), "b".to_owned()]));
        assert!(!ascending(&["a".to_owned(), "a".to_owned()]));
        assert!(!ascending(&["b".to_owned(), "a".to_owned()]));
    }
}
