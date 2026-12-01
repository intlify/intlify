// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! The traceability report: one record for each subject the suite traces,
//! generated from the suite this crate writes, the registries, the ID
//! inventories of design 015, and the implementation evidence list
//! (D15:3402-3457).
//!
//! A record follows 015's form: the subject's kind and ID, its classes, its
//! verification status, the reason, the verification owner, and the
//! evidence, and a decision's record also names the decision's class
//! (D15:3424-3449). `mapped` records name at least one case, vector,
//! obligation, check, or implementation test or command as evidence;
//! `not-applicable` records are inactive conditional obligations and the
//! Coverage inventory items their rows name, with the obligation's reason;
//! `owned-elsewhere` records are the Handoff Vectors, which their owners
//! verify (D15:3314), and the decisions and Coverage inventory items that
//! only one other owner's manifests name. A Coverage inventory subject is
//! an item, or the part of an item with several owners that the obligation
//! table or a manifest's `traceability.coverageItemIds` names; the
//! generator refuses an entry 015 does not let a manifest name (D15:3378,
//! 3457). The implementation evidence list gives a decision or a Coverage
//! inventory subject the tests and commands that verify it, evidence of
//! the `implementation-validation` class; the generator refuses a list
//! that names a test or script the repository does not define, or a
//! subject 015 does not let it name.
//!
//! A resolver-semantic decision that this suite verifies is mapped only when
//! a positive case names it, a Resolver Case with a `checked` entry, an
//! accepted admission case, or a successful construction case, and, unless
//! 015's table of decisions without a meaningful rejection or suppression
//! lists it, a negative case names it too: a Resolver Case with a `blocked`
//! entry, a rejected admission case, or a failed construction case. Any
//! case that names a decision the table lists is a positive case of it, and
//! a Handoff Vector or an obligation is no case (D15:3409, 3457).
//!
//! The report is committed beside the suite and outside the Suite Index
//! closure, and the suite generator's `--check` compares it with what this
//! module writes (D15:3422). Until every subject is mapped, a subject
//! without a record that follows those rules is listed among the report's
//! gaps instead, and the summary counts both for each kind; the suite is
//! sufficient only when no gap is left (D15:3420, 3457). The Workload
//! Profile's benchmark cases and phase/cost pairs are not inventoried yet:
//! the summary says so rather than counting them.
//!
//! This revision maps a subject only where the suite or the list says so
//! mechanically: a manifest's `traceability` names it, a case expects it, a
//! relation's class is it, an obligation's row names it, or the
//! implementation evidence list gives it a test or command. Mapping the
//! rest is later work.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{json, Value};

use crate::construction::failure::PRECEDENCE;
use crate::construction::generate;
use crate::construction::registry::check::CheckRegistry;
use crate::construction::registry::RegistryRole;
use crate::resolver::evaluation::Code;
use crate::resolver::origin::SafeOriginKind;

use super::case::BOUNDARIES;
use super::implementation_evidence::{self, Record};
use super::index::SuiteFile;

/// Where the report is written below the suite root.
pub const PATH: &str = "traceability-v0.json";

/// The kinds of subject, in the order 015 lists them (D15:3438), with the
/// two benchmark kinds, which are not inventoried yet, last.
const KINDS: [&str; 17] = [
    "decision",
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
    "coverage-item",
    "benchmark-pair",
    "benchmark-case",
];

/// The kinds whose subjects are not inventoried yet.
const NOT_INVENTORIED: [&str; 2] = ["benchmark-pair", "benchmark-case"];

/// The verifier this crate is.
const SELF: &str = "intlify_config";

/// The heading of 015's table of the resolver-semantic decisions without a
/// meaningful rejection or suppression.
const WITHOUT_REJECTION: &str = "### Decisions without a meaningful rejection or suppression";

/// The ID inventories of design 015 the report traces: every Accepted
/// Decision with its class, every Coverage inventory item, each obligation
/// row's Coverage inventory subjects, items or parts, and the decisions the
/// table of decisions without a meaningful rejection or suppression lists.
#[derive(Debug)]
pub(crate) struct Inventory {
    decisions: Vec<(String, &'static str)>,
    items: Vec<String>,
    named: BTreeMap<String, Vec<String>>,
    without_rejection: BTreeSet<String>,
}

/// The ID that starts `text` when it is `015-` and three digits.
fn decision_at(text: &str) -> Option<&str> {
    let id = text.get(..7)?;
    (id.starts_with("015-") && id[4..].bytes().all(|byte| byte.is_ascii_digit())).then_some(id)
}

/// Every Coverage inventory reference in `text`, `015-COV-NNN` with its
/// `/<owner>` part when it has one, in order.
fn coverage_references(text: &str) -> Vec<String> {
    let mut found = Vec::new();
    for (at, _) in text.match_indices("015-COV-") {
        let rest = &text[at..];
        let digits = rest[8..].bytes().take_while(u8::is_ascii_digit).count();
        if digits != 3 {
            continue;
        }
        let mut end = 11;
        if rest.as_bytes().get(11) == Some(&b'/') {
            let part = rest[12..]
                .bytes()
                .take_while(|byte| byte.is_ascii_alphanumeric() || *byte == b'-')
                .count();
            if part > 0 {
                end = 12 + part;
            }
        }
        found.push(rest[..end].to_owned());
    }
    found
}

impl Inventory {
    /// Read the inventories from the text of design 015: the Decision Log's
    /// rows, the decision-class table, the Coverage inventory's items, the
    /// conditional obligation table's rows, and the rows of the table of
    /// decisions without a meaningful rejection or suppression, whose IDs
    /// are in backticks so that no row reads as the Decision Log's.
    pub(crate) fn read(design: &str) -> Self {
        let mut classes = BTreeMap::new();
        let mut decisions = Vec::new();
        let mut items = Vec::new();
        let mut named = BTreeMap::new();
        let mut without_rejection = BTreeSet::new();
        let mut in_table = false;
        for line in design.lines() {
            if line.starts_with('#') {
                in_table = line == WITHOUT_REJECTION;
            }
            if let Some(id) = line.strip_prefix("| `").and_then(decision_at) {
                if in_table && line[3 + id.len()..].starts_with("` |") {
                    without_rejection.insert(id.to_owned());
                }
            }
            for class in ["implementation-measurement", "non-resolver"] {
                if let Some(rest) = line.strip_prefix(&format!("| {class} | ")) {
                    for id in rest.trim_end_matches(" |").split(", ") {
                        classes.insert(id.to_owned(), class);
                    }
                }
            }
            if let Some(id) = line.strip_prefix("| ").and_then(decision_at) {
                if line[2 + id.len()..].starts_with(" |") {
                    decisions.push(id.to_owned());
                }
            }
            if let Some(rest) = line.strip_prefix("- `015-COV-") {
                if rest.len() > 4 && rest.as_bytes()[3] == b'`' {
                    items.push(format!("015-COV-{}", &rest[..3]));
                }
            }
            if let Some(rest) = line.strip_prefix("| `015-") {
                let id = rest.split('`').next().unwrap_or_default();
                if ["XV-", "AD-", "HV-"]
                    .iter()
                    .any(|prefix| id.starts_with(prefix))
                {
                    named.insert(format!("015-{id}"), coverage_references(line));
                }
            }
        }
        let decisions = decisions
            .into_iter()
            .map(|id| {
                let class = classes.get(&id).copied().unwrap_or("resolver-semantic");
                (id, class)
            })
            .collect();
        Self {
            decisions,
            items,
            named,
            without_rejection,
        }
    }

    /// The parts of items, `015-COV-NNN/<owner>`, that the obligation table
    /// or a manifest of `suite` names.
    fn parts(&self, suite: &Suite) -> BTreeSet<String> {
        self.named
            .values()
            .flatten()
            .cloned()
            .chain(
                suite
                    .manifests
                    .iter()
                    .flat_map(|(_, manifest)| coverage_named(manifest).map(str::to_owned)),
            )
            .filter(|reference| reference.contains('/'))
            .collect()
    }

    /// The Coverage inventory subjects of `suite`: each item, or the parts
    /// that the obligation table or a manifest names in its place.
    fn subjects(&self, suite: &Suite) -> Vec<String> {
        split(&self.items, &self.parts(suite))
    }
}

/// Each of `items`, or in its place the ones of `parts` that are its parts.
fn split(items: &[String], parts: &BTreeSet<String>) -> Vec<String> {
    let mut subjects = Vec::new();
    for item in items {
        let of = parts
            .iter()
            .filter(|part| part.starts_with(&format!("{item}/")))
            .cloned()
            .collect::<Vec<_>>();
        if of.is_empty() {
            subjects.push(item.clone());
        } else {
            subjects.extend(of);
        }
    }
    subjects
}

/// The Coverage inventory references `manifest`'s `traceability` names.
fn coverage_named(manifest: &Value) -> impl Iterator<Item = &str> {
    manifest["traceability"]["coverageItemIds"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
}

/// The verification owner of `manifest`: its `verificationOwner`, or this
/// crate's for a manifest without one.
fn owner_of(manifest: &Value) -> &str {
    manifest["verificationOwner"].as_str().unwrap_or(SELF)
}

/// What the manifests of `suite` name in `traceability.coverageItemIds`
/// that 015 does not let them name (D15:3378, 3457): an entry that is no
/// inventory item's ID, a part of an owner other than the manifest's, an
/// item whose parts the obligation table or a manifest names, and an
/// obligation's entries other than exactly its row's. Empty when there is
/// none.
fn coverage_refused(suite: &Suite, inventory: &Inventory) -> Vec<String> {
    let parts = inventory.parts(suite);
    let mut refused = Vec::new();
    for (array, manifest) in &suite.manifests {
        let id = manifest["id"].as_str().unwrap_or_default();
        let named = coverage_named(manifest).collect::<Vec<_>>();
        if *array == "conditionalObligations" {
            let row = inventory
                .named
                .get(id)
                .map(|row| row.iter().map(String::as_str).collect::<Vec<_>>())
                .unwrap_or_default();
            if named != row {
                refused.push(format!("{id} does not name exactly its row's items"));
            }
        }
        for reference in named {
            let (item, owner) = reference
                .split_once('/')
                .map_or((reference, None), |(item, owner)| (item, Some(owner)));
            if !inventory.items.iter().any(|of| of == item) {
                refused.push(format!(
                    "{id} names {reference}, which is no inventory item"
                ));
            } else if let Some(owner) = owner {
                if owner != owner_of(manifest) {
                    refused.push(format!("{id} names {reference}, a part of another owner"));
                }
            } else if parts
                .iter()
                .any(|part| part.starts_with(&format!("{item}/")))
            {
                refused.push(format!(
                    "{id} names {reference}, whose parts are traced instead"
                ));
            }
        }
    }
    refused
}

/// What the implementation evidence list `records` names that 015 does
/// not let it name: no Accepted Decision; a resolver-semantic decision,
/// which its positive and negative cases verify, never a test (D15:3409,
/// 3457); no Coverage inventory subject, such as an item traced by its
/// parts; and a subject an inactive obligation's row names, which is not
/// applicable (D15:3441). Empty when there is none.
fn evidence_refused(records: &[Record], suite: &Suite, inventory: &Inventory) -> Vec<String> {
    let subjects = inventory.subjects(suite);
    let mut refused = Vec::new();
    for record in records {
        let id = record.id.as_str();
        let why = if record.kind == "decision" {
            match inventory.decisions.iter().find(|(of, _)| of == id) {
                None => Some("no Accepted Decision of design 015"),
                Some((_, "resolver-semantic")) => Some("resolver-semantic, which its cases verify"),
                Some(_) => None,
            }
        } else if !subjects.iter().any(|of| of == id) {
            Some("no Coverage inventory subject")
        } else if inactive(suite, inventory, id).is_some() {
            Some("not applicable while an inactive obligation's row names it")
        } else {
            None
        };
        if let Some(why) = why {
            refused.push(format!("{}/{id} is {why}", record.kind));
        }
    }
    refused
}

/// The tests and commands the implementation evidence list `records` gives
/// the subject of `kind` and `id`, when it gives any.
fn listed(records: &[Record], kind: &str, id: &str) -> Option<BTreeSet<String>> {
    records
        .iter()
        .find(|record| record.kind == kind && record.id == id)
        .map(|record| record.evidence().collect())
}

/// The inactive obligation whose row names the Coverage inventory
/// `subject`, which makes the subject not applicable, when there is one.
fn inactive<'a>(suite: &'a Suite, inventory: &Inventory, subject: &str) -> Option<&'a Value> {
    let (row, _) = inventory
        .named
        .iter()
        .find(|(_, named)| named.iter().any(|of| of == subject))?;
    suite
        .of("conditionalObligations")
        .find(|manifest| manifest["id"] == row.as_str())
        .filter(|obligation| obligation["activationState"] == "inactive")
}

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

/// What a case is to the decisions it names (D15:3457).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Polarity {
    /// A Resolver Case with an entry whose expected outcome is `checked`,
    /// an accepted admission case, or a successful construction case.
    positive: bool,
    /// A Resolver Case with a `blocked` entry, a rejected admission case, or
    /// a failed construction case.
    negative: bool,
}

/// What the expected outcome fixtures of one Resolver Case hold.
#[derive(Debug, Default)]
struct Expected {
    /// Whether an entry's expected outcome is `checked`, and whether one's
    /// is `blocked`.
    polarity: Polarity,
    /// The Finding codes they expect, each with its reason when it has one.
    findings: BTreeSet<(String, Option<String>)>,
}

/// What `manifest` of `array` is to the decisions it names (D15:3457): a
/// Resolver Case by what `expected` holds of its outcomes, an admission
/// case by whether it is accepted, and a construction case by whether it
/// succeeds. A Handoff Vector or an obligation is no case.
fn polarity(
    array: &str,
    manifest: &Value,
    expected: &BTreeMap<String, Expected>,
) -> Option<Polarity> {
    let succeeding = |flag: &Value| Polarity {
        positive: *flag == true,
        negative: *flag == false,
    };
    match array {
        "resolverCases" => Some(
            expected
                .get(manifest["id"].as_str().unwrap_or_default())
                .map(|of| of.polarity)
                .unwrap_or_default(),
        ),
        "resolverInputAdmissionCases" => Some(succeeding(&manifest["expected"]["admitted"])),
        "resolverConstructionCases" => Some(succeeding(&manifest["expected"]["constructed"])),
        _ => None,
    }
}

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

    /// What each Resolver Case's expected outcome fixtures hold, by the
    /// case's ID. Each fixture is parsed once here, for the decisions and
    /// for the Findings.
    fn expected(&self) -> Result<BTreeMap<String, Expected>, serde_json::Error> {
        let mut expected = BTreeMap::new();
        for manifest in self.of("resolverCases") {
            let mut of = Expected::default();
            for path in outcome_paths(manifest) {
                let outcome: Value = serde_json::from_slice(&self.files[path])?;
                of.polarity.positive |= outcome["outcome"] == "checked";
                of.polarity.negative |= outcome["outcome"] == "blocked";
                findings_in(&outcome, &mut of.findings);
            }
            expected.insert(manifest["id"].as_str().unwrap_or_default().to_owned(), of);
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

/// Why the report was not written.
#[derive(Debug)]
pub enum ReportError {
    /// A file of the suite, which this crate writes, did not parse, or the
    /// report did not serialize.
    Json(serde_json::Error),
    /// Each way the implementation evidence list departs from its form or
    /// names a test, script, or subject it may not name.
    Evidence(Vec<String>),
}

impl std::fmt::Display for ReportError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Json(error) => error.fmt(formatter),
            Self::Evidence(wrong) => write!(
                formatter,
                "the implementation evidence list is refused: {}",
                wrong.join("; ")
            ),
        }
    }
}

impl std::error::Error for ReportError {}

impl From<serde_json::Error> for ReportError {
    fn from(error: serde_json::Error) -> Self {
        Self::Json(error)
    }
}

/// The report for the suite `files` this crate writes, the text of design
/// 015, and the implementation evidence list `evidence`, whose tests and
/// scripts `repository` finds: it gives the text of a file of this
/// repository by its repository-relative path.
///
/// # Errors
///
/// Returns the failure to parse a file of the suite, which this crate
/// writes, or to serialize the report, and each way the implementation
/// evidence list departs from its form, names a test or script the
/// repository does not define, or names a subject 015 does not let it name.
///
/// # Panics
///
/// Panics when a manifest's `traceability.coverageItemIds` names what 015
/// does not let it name (D15:3378, 3457), so the generator writes no such
/// suite.
pub fn report(
    files: &[SuiteFile],
    design: &str,
    evidence: &str,
    repository: &dyn Fn(&str) -> Option<String>,
) -> Result<SuiteFile, ReportError> {
    let suite = Suite::read(files)?;
    let inventory = Inventory::read(design);
    let refused = coverage_refused(&suite, &inventory);
    assert!(refused.is_empty(), "{}", refused.join("; "));
    let records = implementation_evidence::read(evidence).map_err(ReportError::Evidence)?;
    let mut wrong = implementation_evidence::undefined(&records, repository);
    wrong.extend(evidence_refused(&records, &suite, &inventory));
    if !wrong.is_empty() {
        return Err(ReportError::Evidence(wrong));
    }
    let expected = suite.expected()?;
    let mut traced = Vec::new();
    decisions(&suite, &inventory, &records, &expected, &mut traced);
    checks(&suite, &mut traced);
    construction(&suite, &mut traced)?;
    admission(&suite, &mut traced);
    origins(&suite, &mut traced);
    findings(&expected, &mut traced);
    registry(&suite, &mut traced);
    manifests(&suite, &mut traced);
    relations(&suite, &inventory, &records, &mut traced);
    written(traced).map_err(ReportError::Json)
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
            if NOT_INVENTORIED.contains(kind) {
                return json!({ "kind": kind, "inventoried": false });
            }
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

/// Accepted Decisions, traced by every manifest that names them and the
/// tests and commands the implementation evidence list `records` gives
/// them: mapped when this suite verifies one of those manifests or the list
/// gives evidence, owned elsewhere when the manifests all belong to one
/// other owner, such as a decision only that owner's Handoff Vectors name,
/// and a gap when several other owners share them, until the decision's
/// owner is settled. A resolver-semantic decision that this suite verifies
/// is a gap, too, until a positive case names it and, unless 015's table of
/// decisions without a meaningful rejection or suppression lists it, a
/// negative case names it as well; any case naming a listed decision is a
/// positive case of it (D15:3409, 3457). `expected` holds what each
/// Resolver Case's outcomes are.
fn decisions(
    suite: &Suite,
    inventory: &Inventory,
    records: &[Record],
    expected: &BTreeMap<String, Expected>,
    traced: &mut Vec<Traced>,
) {
    for (id, class) in &inventory.decisions {
        let naming = suite
            .manifests
            .iter()
            .filter(|(_, manifest)| subject_named(manifest, "decisionIds", id))
            .collect::<Vec<_>>();
        let mut classes = naming
            .iter()
            .map(|(array, _)| class_of(array))
            .collect::<BTreeSet<_>>();
        let mut evidence = naming
            .iter()
            .map(|(_, manifest)| manifest["id"].as_str().unwrap_or_default().to_owned())
            .collect::<BTreeSet<_>>();
        let mut owners = naming
            .iter()
            .map(|(_, manifest)| owner_of(manifest))
            .collect::<BTreeSet<_>>();
        if let Some(listed) = listed(records, "decision", id) {
            evidence.extend(listed);
            classes.insert("implementation-validation");
            owners.insert(SELF);
        }
        let owner = if owners.contains(SELF) {
            Some(SELF)
        } else if owners.len() == 1 {
            owners.first().copied()
        } else {
            None
        };
        let cases = naming
            .iter()
            .filter_map(|(array, manifest)| polarity(array, manifest, expected))
            .collect::<Vec<_>>();
        let verified = if inventory.without_rejection.contains(id) {
            !cases.is_empty()
        } else {
            cases.iter().any(|case| case.positive) && cases.iter().any(|case| case.negative)
        };
        let owner =
            owner.filter(|owner| verified || *owner != SELF || *class != "resolver-semantic");
        let record = owner.map(|owner| {
            let elsewhere = owner != SELF;
            json!({
                "subject": { "kind": "decision", "id": id },
                "classes": classes,
                "verificationStatus": if elsewhere { "owned-elsewhere" } else { "mapped" },
                "reason": if elsewhere { json!("verified-by-owner") } else { Value::Null },
                "verificationOwner": owner,
                "evidence": evidence,
                "decisionClass": class,
            })
        });
        traced.push(Traced {
            kind: "decision",
            id: id.clone(),
            record,
        });
    }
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
        for finding in &of.findings {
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

/// Cases, by what their traceability names; vectors, which their owners
/// verify; and obligations, not applicable while inactive.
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
                // A case traces something when its traceability names a
                // decision, rule, check, or Coverage inventory item. Its
                // evidence is the case itself and the checks it names,
                // references 015 permits.
                let traces = ["decisionIds", "ruleIds", "checkIds", "coverageItemIds"]
                    .iter()
                    .any(|member| {
                        manifest["traceability"][*member]
                            .as_array()
                            .is_some_and(|named| !named.is_empty())
                    });
                let mut evidence = BTreeSet::new();
                if traces {
                    evidence.insert(id.clone());
                    for check in manifest["traceability"]["checkIds"]
                        .as_array()
                        .into_iter()
                        .flatten()
                    {
                        evidence.insert(check.as_str().unwrap_or_default().to_owned());
                    }
                }
                traced.push(mapped("case", id, &[class_of(array)], evidence));
            }
        }
    }
}

/// Relations, each traced by the case that declares it, and the Coverage
/// inventory subjects: not applicable where an inactive obligation's row
/// names them, and otherwise traced through the manifests that name them,
/// the relations whose class they are, and the implementation evidence list
/// `records`.
fn relations(suite: &Suite, inventory: &Inventory, records: &[Record], traced: &mut Vec<Traced>) {
    let mut covered = BTreeMap::<String, BTreeSet<String>>::new();
    let mut declared = BTreeSet::new();
    for manifest in suite.of("resolverCases") {
        let id = manifest["id"].as_str().unwrap_or_default();
        for relation in manifest["relations"].as_array().into_iter().flatten() {
            let subject = format!(
                "{id}/{}/{}",
                relation["kind"].as_str().unwrap_or_default(),
                relation["case"].as_str().unwrap_or_default()
            );
            // A repeated row is one subject; each row still covers its class.
            if declared.insert(subject.clone()) {
                traced.push(mapped(
                    "relation",
                    subject,
                    &["resolver"],
                    BTreeSet::from([id.to_owned()]),
                ));
            }
            if let Some(class) = relation["class"].as_str() {
                covered
                    .entry(class.to_owned())
                    .or_default()
                    .insert(id.to_owned());
            }
        }
    }
    for subject in inventory.subjects(suite) {
        let record = match inactive(suite, inventory, &subject) {
            Some(obligation) => Some(json!({
                "subject": { "kind": "coverage-item", "id": subject },
                "classes": ["conditional-obligation"],
                "verificationStatus": "not-applicable",
                "reason": obligation["notApplicableReason"],
                "verificationOwner": obligation["verificationOwner"],
                "evidence": [obligation["id"]],
            })),
            None => covered_record(
                suite,
                &subject,
                covered.get(&subject),
                listed(records, "coverage-item", &subject),
            ),
        };
        traced.push(Traced {
            kind: "coverage-item",
            id: subject,
            record,
        });
    }
}

/// The record of the Coverage inventory `subject` that no inactive
/// obligation names (D15:3457): mapped when this crate verifies a manifest
/// that names it or a relation whose class it is, one of the cases
/// `related`, or when the implementation evidence list gives it the tests
/// and commands `listed`; owned elsewhere when the manifests naming it are
/// one other owner's; and none, a gap, otherwise.
fn covered_record(
    suite: &Suite,
    subject: &str,
    related: Option<&BTreeSet<String>>,
    listed: Option<BTreeSet<String>>,
) -> Option<Value> {
    let naming = suite
        .manifests
        .iter()
        .filter(|(array, manifest)| {
            *array != "conditionalObligations"
                && coverage_named(manifest).any(|named| named == subject)
        })
        .collect::<Vec<_>>();
    let mut evidence = naming
        .iter()
        .map(|(_, manifest)| manifest["id"].as_str().unwrap_or_default().to_owned())
        .collect::<BTreeSet<_>>();
    let mut classes = naming
        .iter()
        .map(|(array, _)| class_of(array))
        .collect::<BTreeSet<_>>();
    let mut owners = naming
        .iter()
        .map(|(_, manifest)| owner_of(manifest))
        .collect::<BTreeSet<_>>();
    if let Some(cases) = related {
        evidence.extend(cases.iter().cloned());
        classes.insert("resolver");
        owners.insert(SELF);
    }
    if let Some(listed) = listed {
        evidence.extend(listed);
        classes.insert("implementation-validation");
        owners.insert(SELF);
    }
    let owner = if owners.contains(SELF) {
        SELF
    } else if owners.len() == 1 {
        owners.first().copied()?
    } else {
        return None;
    };
    let elsewhere = owner != SELF;
    Some(json!({
        "subject": { "kind": "coverage-item", "id": subject },
        "classes": classes,
        "verificationStatus": if elsewhere { "owned-elsewhere" } else { "mapped" },
        "reason": if elsewhere { json!("verified-by-owner") } else { Value::Null },
        "verificationOwner": owner,
        "evidence": evidence,
    }))
}

/// Whether `manifest`'s `traceability` lists `id` under `member`.
fn subject_named(manifest: &Value, member: &str, id: &str) -> bool {
    manifest["traceability"][member]
        .as_array()
        .is_some_and(|ids| ids.iter().any(|named| named == id))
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

    /// The text of design 015 in this repository.
    fn design() -> String {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../design/015-intlify-project-profile-and-locale-policy-design.md");
        std::fs::read_to_string(path).unwrap()
    }

    /// A file of this repository by its repository-relative path.
    fn repository(path: &str) -> Option<String> {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        std::fs::read_to_string(root.join(path)).ok()
    }

    /// The implementation evidence list this crate commits.
    const EVIDENCE: &str = include_str!("../../conformance/implementation-evidence-v0.json");

    /// A list without records.
    const NO_EVIDENCE: &str = "{\"listRevision\": \"0\", \"records\": []}";

    /// The report this crate writes.
    fn bytes() -> &'static [u8] {
        static REPORT: std::sync::OnceLock<Vec<u8>> = std::sync::OnceLock::new();
        REPORT.get_or_init(|| {
            let files = super::super::index::written::suite();
            report(files, &design(), EVIDENCE, &repository)
                .unwrap()
                .bytes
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
    fn a_decision_is_owned_where_the_manifests_naming_it_are() {
        let manifest = |id: &str, owner: &str| {
            (
                "handoffVectors",
                json!({ "id": id, "verificationOwner": owner, "traceability": { "decisionIds": ["015-001"] } }),
            )
        };
        // A decision of another class, which no positive or negative case
        // has to name.
        let inventory = Inventory::read("| 015-001 | A decision |\n| non-resolver | 015-001 |");
        let record = |manifests| {
            let mut traced = Vec::new();
            decisions(
                &suite_of(manifests, &[]),
                &inventory,
                &[],
                &BTreeMap::new(),
                &mut traced,
            );
            traced.pop().unwrap().record
        };
        let one = record(vec![manifest("a", "020"), manifest("b", "020")]).unwrap();
        assert_eq!(one["verificationStatus"], "owned-elsewhere");
        assert_eq!(one["verificationOwner"], "020");
        assert_eq!(one["reason"], "verified-by-owner");
        // Several other owners leave the decision's owner unsettled.
        assert!(record(vec![manifest("a", "020"), manifest("b", "027")]).is_none());
        let local = record(vec![manifest("a", "020"), manifest("b", SELF)]).unwrap();
        assert_eq!(local["verificationStatus"], "mapped");
        assert_eq!(local["verificationOwner"], SELF);
        assert!(record(Vec::new()).is_none());
    }

    #[test]
    fn the_inventory_reads_the_rows_of_the_table_of_decisions_without_a_rejection() {
        let inventory = Inventory::read(concat!(
            "| `015-001` | Before the table |\n",
            "### Decisions without a meaningful rejection or suppression\n\n",
            "| Decision | What it fixes |\n| --- | --- |\n",
            "| `015-002` | A form |\n| `015-0031` | No ID |\n",
            "#### A table below it\n\n| `015-004` | After the table |",
        ));
        assert_eq!(
            inventory.without_rejection,
            BTreeSet::from(["015-002".to_owned()])
        );
    }

    #[test]
    fn a_case_is_positive_or_negative_by_its_outcome() {
        let entry = |path: &str| json!({ "expectedOutcomeFixture": { "path": path } });
        let suite = suite_of(
            vec![
                (
                    "resolverCases",
                    json!({
                        "id": "both",
                        "entries": {
                            "a": entry("checked.json"),
                            "b": entry("blocked.json"),
                            "c": { "unpaired": "raw-json-syntax" },
                        },
                    }),
                ),
                (
                    "resolverCases",
                    json!({ "id": "checked", "entries": { "a": entry("checked.json") } }),
                ),
                (
                    "resolverCases",
                    json!({ "id": "unpaired", "entries": { "a": { "unpaired": "raw-json-syntax" } } }),
                ),
            ],
            &[
                ("checked.json", "{\"outcome\": \"checked\"}"),
                (
                    "blocked.json",
                    "{\"outcome\": \"blocked\", \"findings\": [{\"code\": \"c\", \"reason\": \"r\"}]}",
                ),
            ],
        );
        let expected = suite.expected().unwrap();
        let of = |array: &str, manifest: Value| polarity(array, &manifest, &expected);
        let is = |positive: bool, negative: bool| Some(Polarity { positive, negative });
        assert_eq!(of("resolverCases", json!({ "id": "both" })), is(true, true));
        assert_eq!(
            of("resolverCases", json!({ "id": "checked" })),
            is(true, false)
        );
        assert_eq!(
            of("resolverCases", json!({ "id": "unpaired" })),
            is(false, false)
        );
        assert_eq!(
            expected["both"].findings,
            BTreeSet::from([("c".to_owned(), Some("r".to_owned()))])
        );
        for (array, member) in [
            ("resolverInputAdmissionCases", "admitted"),
            ("resolverConstructionCases", "constructed"),
        ] {
            let case = |flag: bool| json!({ "expected": { member: flag } });
            assert_eq!(of(array, case(true)), is(true, false), "{array}");
            assert_eq!(of(array, case(false)), is(false, true), "{array}");
        }
        assert_eq!(of("handoffVectors", json!({})), None);
        assert_eq!(of("conditionalObligations", json!({})), None);
    }

    #[test]
    fn a_resolver_semantic_decision_needs_a_positive_and_a_negative_case() {
        let inventory = Inventory::read(concat!(
            "| 015-001 | Not listed |\n| 015-002 | Listed |\n| 015-003 | Another class |\n",
            "| non-resolver | 015-003 |\n",
            "### Decisions without a meaningful rejection or suppression\n\n",
            "| `015-002` | A form |",
        ));
        let files = [
            ("checked.json", "{\"outcome\": \"checked\"}"),
            ("blocked.json", "{\"outcome\": \"blocked\"}"),
        ];
        let named = |array: &'static str, id: &str, member: Value, decision: &str| {
            let mut manifest = json!({ "id": id, "traceability": { "decisionIds": [decision] } });
            for (name, value) in member.as_object().unwrap() {
                manifest[name.as_str()] = value.clone();
            }
            (array, manifest)
        };
        let resolver = |id: &str, path: &str, decision: &str| {
            let entries =
                json!({ "entries": { "a": { "expectedOutcomeFixture": { "path": path } } } });
            named("resolverCases", id, entries, decision)
        };
        let admission = |id: &str, admitted: bool, decision: &str| {
            let expected = json!({ "expected": { "admitted": admitted } });
            named("resolverInputAdmissionCases", id, expected, decision)
        };
        let construction = |id: &str, constructed: bool, decision: &str| {
            let expected = json!({ "expected": { "constructed": constructed } });
            named("resolverConstructionCases", id, expected, decision)
        };
        let vector = |id: &str, owner: &str, decision: &str| {
            named(
                "handoffVectors",
                id,
                json!({ "verificationOwner": owner }),
                decision,
            )
        };
        let status = |manifests: Vec<(&'static str, Value)>, decision: &str| {
            let suite = suite_of(manifests, &files);
            let mut traced = Vec::new();
            decisions(
                &suite,
                &inventory,
                &[],
                &suite.expected().unwrap(),
                &mut traced,
            );
            traced
                .into_iter()
                .find(|subject| subject.id == decision)
                .unwrap()
                .record
                .map(|record| record["verificationStatus"].clone())
        };
        let mapped = Some(json!("mapped"));
        // A decision the table does not list needs a positive and a
        // negative case, of any kinds.
        for one in [
            resolver("c", "checked.json", "015-001"),
            resolver("b", "blocked.json", "015-001"),
            admission("a", true, "015-001"),
            construction("f", false, "015-001"),
        ] {
            assert_eq!(status(vec![one.clone()], "015-001"), None, "{one:?}");
        }
        for pair in [
            [
                resolver("c", "checked.json", "015-001"),
                resolver("b", "blocked.json", "015-001"),
            ],
            [
                admission("a", true, "015-001"),
                construction("f", false, "015-001"),
            ],
            [
                construction("s", true, "015-001"),
                admission("r", false, "015-001"),
            ],
        ] {
            assert_eq!(status(pair.to_vec(), "015-001"), mapped, "{pair:?}");
        }
        // A vector is no case.
        let negative = resolver("b", "blocked.json", "015-001");
        assert_eq!(
            status(vec![vector("v", SELF, "015-001"), negative], "015-001"),
            None
        );
        // Any case names a listed decision positively; a vector does not.
        assert_eq!(
            status(vec![resolver("b", "blocked.json", "015-002")], "015-002"),
            mapped
        );
        assert_eq!(status(vec![vector("v", SELF, "015-002")], "015-002"), None);
        // A decision of another class, and one another owner verifies, are
        // not asked for cases.
        assert_eq!(
            status(vec![vector("v", SELF, "015-003")], "015-003"),
            mapped
        );
        assert_eq!(
            status(vec![vector("v", "020", "015-001")], "015-001"),
            Some(json!("owned-elsewhere"))
        );
    }

    #[test]
    fn a_case_is_traced_only_when_its_traceability_names_something() {
        let case = |id: &str, checks: Value| {
            (
                "resolverCases",
                json!({ "id": id, "traceability": { "decisionIds": [], "ruleIds": [], "checkIds": checks } }),
            )
        };
        let mut traced = Vec::new();
        manifests(
            &suite_of(
                vec![
                    case("empty", json!([])),
                    case("named", json!(["check"])),
                    (
                        "resolverCases",
                        json!({
                            "id": "covering",
                            "traceability": {
                                "decisionIds": [],
                                "ruleIds": [],
                                "checkIds": [],
                                "coverageItemIds": ["015-COV-001"],
                            },
                        }),
                    ),
                ],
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
        };
        assert!(record("empty").is_none());
        assert_eq!(
            record("named").unwrap()["evidence"],
            json!(["check", "named"])
        );
        assert_eq!(record("covering").unwrap()["evidence"], json!(["covering"]));
    }

    #[test]
    #[should_panic(expected = "015-a names 015-COV-999, which is no inventory item")]
    fn the_report_refuses_a_manifest_naming_what_015_does_not_let_it_name() {
        let manifest = json!({
            "id": "015-a",
            "traceability": { "coverageItemIds": ["015-COV-999"] },
        });
        let index = json!({ "resolverCases": [{ "id": "015-a", "path": "cases/a.json" }] });
        let files = [
            SuiteFile {
                path: crate::conformance::index::PATH.to_owned(),
                bytes: serde_json::to_vec(&index).unwrap(),
            },
            SuiteFile {
                path: "cases/a.json".to_owned(),
                bytes: serde_json::to_vec(&manifest).unwrap(),
            },
        ];
        let _ = report(&files, "- `015-COV-001` an item", NO_EVIDENCE, &|_| None);
    }

    #[test]
    fn a_repeated_relation_row_is_one_subject() {
        let relation = json!({ "kind": "profile-equal", "case": "other", "class": "015-COV-114" });
        let manifests = vec![(
            "resolverCases",
            json!({ "id": "case", "relations": [relation.clone(), relation] }),
        )];
        let inventory = Inventory::read("- `015-COV-114` an item");
        let mut traced = Vec::new();
        relations(&suite_of(manifests, &[]), &inventory, &[], &mut traced);
        let relations = traced
            .iter()
            .filter(|subject| subject.kind == "relation")
            .count();
        assert_eq!(relations, 1);
        let item = traced
            .iter()
            .find(|subject| subject.kind == "coverage-item")
            .unwrap();
        assert!(item.record.is_some());
    }

    #[test]
    fn the_inventories_hold_every_decision_and_coverage_item_of_015() {
        let inventory = Inventory::read(&design());
        assert_eq!(inventory.decisions.len(), 222);
        let classes = inventory.decisions.iter().fold(
            BTreeMap::<&str, usize>::new(),
            |mut counts, (_, class)| {
                *counts.entry(class).or_default() += 1;
                counts
            },
        );
        assert_eq!(
            classes,
            BTreeMap::from([
                ("implementation-measurement", 6),
                ("non-resolver", 23),
                ("resolver-semantic", 193),
            ])
        );
        assert_eq!(inventory.without_rejection.len(), 45);
        for id in &inventory.without_rejection {
            assert!(
                inventory
                    .decisions
                    .iter()
                    .any(|(of, class)| of == id && *class == "resolver-semantic"),
                "{id}"
            );
        }
        // 347 items, 18 of them split into the 43 parts the obligation
        // table names, when no manifest names a part.
        let coverage = inventory.subjects(&suite_of(Vec::new(), &[]));
        let parts = coverage.iter().filter(|id| id.contains('/')).count();
        assert_eq!(parts, 43);
        assert_eq!(inventory.items.len(), 347);
        assert_eq!(coverage.len(), 347 - 18 + 43);
        assert_eq!(inventory.named.len(), 19);
        assert_eq!(
            coverage_references("`015-COV-219/020`, `015-COV-231`, 015-COV-12"),
            ["015-COV-219/020", "015-COV-231"]
        );
    }

    #[test]
    fn a_coverage_item_is_traced_through_the_manifests_naming_it() {
        let inventory = Inventory::read(concat!(
            "- `015-COV-001` one\n- `015-COV-002` two\n",
            "- `015-COV-003` three\n- `015-COV-004` four",
        ));
        let named = |id: &str, owner: Option<&str>, items: &[&str]| {
            let mut manifest = json!({ "id": id, "traceability": { "coverageItemIds": items } });
            if let Some(owner) = owner {
                manifest["verificationOwner"] = json!(owner);
            }
            manifest
        };
        let suite = suite_of(
            vec![
                ("resolverCases", named("015-a", None, &["015-COV-001"])),
                (
                    "handoffVectors",
                    named("015-v", Some("020"), &["015-COV-001", "015-COV-002/020"]),
                ),
                (
                    "handoffVectors",
                    named("015-w", Some("024"), &["015-COV-003"]),
                ),
                (
                    "handoffVectors",
                    named("015-x", Some("025"), &["015-COV-003"]),
                ),
            ],
            &[],
        );
        assert!(coverage_refused(&suite, &inventory).is_empty());
        // A part a manifest names stands for its item.
        assert_eq!(
            inventory.subjects(&suite),
            [
                "015-COV-001",
                "015-COV-002/020",
                "015-COV-003",
                "015-COV-004"
            ]
        );
        let record = |subject: &str| covered_record(&suite, subject, None, None);
        // This crate verifies a case naming the item.
        let one = record("015-COV-001").unwrap();
        assert_eq!(one["verificationStatus"], "mapped");
        assert_eq!(one["reason"], Value::Null);
        assert_eq!(one["verificationOwner"], SELF);
        assert_eq!(one["classes"], json!(["handoff-vector", "resolver"]));
        assert_eq!(one["evidence"], json!(["015-a", "015-v"]));
        // One other owner's vector alone names the part.
        let part = record("015-COV-002/020").unwrap();
        assert_eq!(part["verificationStatus"], "owned-elsewhere");
        assert_eq!(part["reason"], "verified-by-owner");
        assert_eq!(part["verificationOwner"], "020");
        assert_eq!(part["classes"], json!(["handoff-vector"]));
        assert_eq!(part["evidence"], json!(["015-v"]));
        // Two other owners share an item, and nothing names the last.
        assert!(record("015-COV-003").is_none());
        assert!(record("015-COV-004").is_none());
        // An obligation naming an item is no evidence that anyone
        // verifies it.
        let waiting = suite_of(
            vec![(
                "conditionalObligations",
                named("015-HV-001", Some("027"), &["015-COV-004"]),
            )],
            &[],
        );
        assert!(covered_record(&waiting, "015-COV-004", None, None).is_none());
        // A relation's class maps the item it is.
        let related = BTreeSet::from(["015-b".to_owned()]);
        let by_relation = covered_record(&suite, "015-COV-004", Some(&related), None).unwrap();
        assert_eq!(by_relation["verificationStatus"], "mapped");
        assert_eq!(by_relation["classes"], json!(["resolver"]));
        assert_eq!(by_relation["evidence"], json!(["015-b"]));
    }

    #[test]
    fn a_manifest_names_only_what_015_lets_it_name() {
        let inventory = Inventory::read(concat!(
            "- `015-COV-001` one\n- `015-COV-002` two\n",
            "| `015-HV-003` | form | declared | none | `016` | Vectors (`015-COV-002/016`) |",
        ));
        let named = |array: &'static str, id: &str, owner: &str, items: &[&str]| {
            (
                array,
                json!({
                    "id": id,
                    "verificationOwner": owner,
                    "traceability": { "coverageItemIds": items },
                }),
            )
        };
        let refused = |manifests: Vec<(&'static str, Value)>| {
            coverage_refused(&suite_of(manifests, &[]), &inventory)
        };
        assert!(refused(vec![
            named(
                "conditionalObligations",
                "015-HV-003",
                "016",
                &["015-COV-002/016"]
            ),
            named("resolverCases", "015-a", SELF, &["015-COV-001"]),
        ])
        .is_empty());
        for (manifest, why) in [
            (
                named("conditionalObligations", "015-HV-003", "016", &[]),
                "does not name exactly its row's items",
            ),
            (
                named(
                    "conditionalObligations",
                    "015-HV-003",
                    "016",
                    &["015-COV-002/016", "015-COV-001"],
                ),
                "does not name exactly its row's items",
            ),
            (
                named("resolverCases", "015-a", SELF, &["015-COV-009"]),
                "which is no inventory item",
            ),
            (
                named("handoffVectors", "015-v", "020", &["015-COV-001/024"]),
                "a part of another owner",
            ),
            (
                named("resolverCases", "015-a", SELF, &["015-COV-002"]),
                "whose parts are traced instead",
            ),
        ] {
            let refused = refused(vec![manifest]);
            assert!(
                refused.len() == 1 && refused[0].contains(why),
                "{why}: {refused:?}"
            );
        }
    }

    #[test]
    fn the_list_gives_a_subject_its_tests_and_commands() {
        let inventory = Inventory::read(concat!(
            "| 015-001 | A decision |\n| 015-002 | Another |\n",
            "| non-resolver | 015-002 |\n- `015-COV-001` one\n",
        ));
        let vector = json!({
            "id": "015-v",
            "verificationOwner": "020",
            "traceability": { "decisionIds": ["015-002"], "coverageItemIds": ["015-COV-001"] },
        });
        let suite = suite_of(vec![("handoffVectors", vector)], &[]);
        let record = |kind: &str, id: &str| Record {
            kind: kind.to_owned(),
            id: id.to_owned(),
            tests: vec![("intlify_config".to_owned(), "m::tests::t".to_owned())],
            commands: vec!["c:check".to_owned()],
        };
        let records = [
            record("decision", "015-002"),
            record("coverage-item", "015-COV-001"),
        ];
        assert!(evidence_refused(&records, &suite, &inventory).is_empty());
        let decision = |records: &[Record]| {
            let mut traced = Vec::new();
            decisions(&suite, &inventory, records, &BTreeMap::new(), &mut traced);
            traced.pop().unwrap().record.unwrap()
        };
        let item = |records: &[Record]| {
            covered_record(
                &suite,
                "015-COV-001",
                None,
                listed(records, "coverage-item", "015-COV-001"),
            )
            .unwrap()
        };
        // The list's evidence maps what another owner's vector names.
        let evidence = json!(["015-v", "intlify_config::m::tests::t", "vp run c:check"]);
        let classes = json!(["handoff-vector", "implementation-validation"]);
        for traced in [decision(&records), item(&records)] {
            assert_eq!(traced["verificationStatus"], "mapped");
            assert_eq!(traced["reason"], Value::Null);
            assert_eq!(traced["verificationOwner"], SELF);
            assert_eq!(traced["classes"], classes);
            assert_eq!(traced["evidence"], evidence);
        }
        // Without it, the vector's owner verifies both.
        for traced in [decision(&[]), item(&[])] {
            assert_eq!(traced["verificationStatus"], "owned-elsewhere");
            assert_eq!(traced["verificationOwner"], "020");
            assert_eq!(traced["classes"], json!(["handoff-vector"]));
        }
    }

    #[test]
    fn the_list_names_only_what_015_lets_it_name() {
        let inventory = Inventory::read(concat!(
            "| 015-001 | A decision |\n| 015-002 | Another |\n",
            "| implementation-measurement | 015-002 |\n",
            "- `015-COV-001` one\n- `015-COV-002` two\n- `015-COV-003` three\n",
            "| `015-HV-003` | form | declared | none | `016` | Vectors (`015-COV-002/016`) |\n",
            "| `015-HV-004` | form | declared | none | `019` | Vectors (`015-COV-003`) |",
        ));
        let suite = suite_of(
            vec![
                (
                    "conditionalObligations",
                    json!({ "id": "015-HV-003", "activationState": "active" }),
                ),
                (
                    "conditionalObligations",
                    json!({ "id": "015-HV-004", "activationState": "inactive" }),
                ),
            ],
            &[],
        );
        let refused = |kind: &str, id: &str| {
            let record = Record {
                kind: kind.to_owned(),
                id: id.to_owned(),
                tests: Vec::new(),
                commands: vec!["c".to_owned()],
            };
            evidence_refused(&[record], &suite, &inventory)
        };
        assert!(refused("decision", "015-002").is_empty());
        assert!(refused("coverage-item", "015-COV-001").is_empty());
        // An active obligation's row leaves its part to be verified.
        assert!(refused("coverage-item", "015-COV-002/016").is_empty());
        assert_eq!(
            refused("decision", "015-003"),
            ["decision/015-003 is no Accepted Decision of design 015"]
        );
        assert_eq!(
            refused("decision", "015-001"),
            ["decision/015-001 is resolver-semantic, which its cases verify"]
        );
        for id in ["015-COV-002", "015-COV-002/020", "015-COV-004"] {
            assert_eq!(
                refused("coverage-item", id),
                [format!(
                    "coverage-item/{id} is no Coverage inventory subject"
                )]
            );
        }
        assert_eq!(
            refused("coverage-item", "015-COV-003"),
            ["coverage-item/015-COV-003 is not applicable while an inactive obligation's row names it"]
        );
    }

    #[test]
    fn the_report_refuses_a_list_015_does_not_let_name() {
        let files = [SuiteFile {
            path: crate::conformance::index::PATH.to_owned(),
            bytes: b"{}".to_vec(),
        }];
        let refusal = |design: &str, list: &str| match report(&files, design, list, &|_| None) {
            Err(ReportError::Evidence(wrong)) => wrong,
            other => panic!("{other:?}"),
        };
        let list = concat!(
            "{\"listRevision\": \"0\", \"records\": [{\"subject\": ",
            "{\"kind\": \"decision\", \"id\": \"015-001\"}, \"tests\": [], \"commands\": [\"c\"]}]}",
        );
        assert_eq!(
            refusal("| 015-001 | A decision |", list),
            [
                "decision/015-001 names the script c, which the repository does not define",
                "decision/015-001 is resolver-semantic, which its cases verify",
            ]
        );
        assert_eq!(
            refusal("", "{}"),
            [format!(
                "{} is not exactly listRevision \"0\" and an array of records",
                implementation_evidence::PATH
            )]
        );
    }

    #[test]
    fn each_obligation_names_the_items_its_row_names() {
        let inventory = Inventory::read(&design());
        for (row, named) in &inventory.named {
            let named = named.iter().map(String::as_str).collect::<Vec<_>>();
            assert_eq!(crate::conformance::coverage_items::of(row), named, "{row}");
        }
    }

    #[test]
    fn every_subject_has_one_record_or_one_gap_and_each_record_follows_015() {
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
            match record["verificationStatus"].as_str().unwrap() {
                "mapped" => {
                    assert!(record["reason"].is_null());
                    assert_eq!(record["verificationOwner"], SELF);
                }
                "not-applicable" => assert!(
                    ["conditional-obligation", "coverage-item"]
                        .contains(&subject["kind"].as_str().unwrap()),
                    "{subject}"
                ),
                "owned-elsewhere" => {
                    assert_eq!(record["reason"], "verified-by-owner");
                    assert_ne!(record["verificationOwner"], SELF);
                }
                other => panic!("{other}"),
            }
            assert_eq!(
                record.get("decisionClass").is_some(),
                subject["kind"] == "decision"
            );
        }
        for gap in gaps {
            assert!(seen.insert((gap["kind"].clone().to_string(), gap["id"].to_string())));
        }
        // The summary counts each kind's records and gaps.
        for row in report["summary"].as_array().unwrap() {
            let kind = &row["kind"];
            if row["inventoried"] == false {
                assert!(records
                    .iter()
                    .all(|record| record["subject"]["kind"] != *kind));
                continue;
            }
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
    fn every_decision_a_case_names_has_the_cases_015_asks_for() {
        let report = &written();
        let suite = Suite::read(super::super::index::written::suite()).unwrap();
        let mapped = report["records"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|record| {
                record["subject"]["kind"] == "decision" && record["verificationStatus"] == "mapped"
            })
            .map(|record| record["subject"]["id"].as_str().unwrap())
            .collect::<BTreeSet<_>>();
        for (array, manifest) in &suite.manifests {
            // A vector or an obligation is no case.
            if ["handoffVectors", "conditionalObligations"].contains(array) {
                continue;
            }
            for id in manifest["traceability"]["decisionIds"]
                .as_array()
                .into_iter()
                .flatten()
            {
                let id = id.as_str().unwrap();
                assert!(mapped.contains(id), "{} names {id}", manifest["id"]);
            }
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
        // Every vector is its owner's, every obligation is inactive, and so
        // is every Coverage inventory subject an obligation's row names.
        assert_eq!(summary("handoff-vector")["ownedElsewhere"], 87);
        assert_eq!(summary("conditional-obligation")["notApplicable"], 19);
        assert_eq!(summary("coverage-item")["notApplicable"], 58);
        // Every construction rule and reason, boundary kind, and admission
        // rule has its case.
        for kind in [
            "construction-rule",
            "construction-reason",
            "boundary-kind",
            "input-admission-rule",
            "registry-member",
            "relation",
        ] {
            assert_eq!(summary(kind)["gaps"], 0, "{kind}");
        }
        // Every decision a case names has the cases 015 asks for.
        assert_eq!(summary("decision")["mapped"], 118);
        assert_eq!(summary("decision")["gaps"], 101);
        assert_eq!(summary("construction-rule")["subjects"], 43);
        assert_eq!(summary("construction-reason")["subjects"], 38);
        assert_eq!(summary("boundary-kind")["subjects"], 13);
        assert_eq!(summary("input-admission-rule")["subjects"], 78);
        assert_eq!(summary("check")["subjects"], 191);
        assert_eq!(summary("finding-code")["subjects"], 48);
        assert_eq!(summary("finding-reason")["subjects"], 66);
    }
}
