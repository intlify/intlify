// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! The harness of a Resolver Case's entries.
//!
//! An entry submits the case's common input and its own entry admission
//! input as one Resolver Invocation Input Set, each slot's input in its
//! boundary fixture's form. The harness admits the set against
//! the resolver the named construction case built, resolves it, and writes
//! the outcome in the expected-outcome form: each
//! projection's records in their canonical order with their owners, the
//! terminal Finding and the Entry reserve's cause last without one, and the
//! binding keys in the order of their canonical bytes. A set the boundaries
//! do not admit as the fixtures give it, or a locator candidate that is not
//! in its canonical form, makes the case invalid rather than an expectation.
//!
//! The harness also checks what an outcome holds beyond its form:
//! every ordinary record's owner is one its check's Check Registry
//! row permits, no projection lists one Finding Key twice, and when both
//! domains are complete the Coverage Decision Evidence covers each Basis
//! exactly. Two paired entries carry one Resolver Construction Identity,
//! and two that reach equal Materialized Resolution Input Sets share their
//! Shared projection and Shared terminal state and, when both bundles are
//! complete, their outcome, profile view, and bindings.
//!
//! An entry whose invocation materialized a value also replays its
//! Materialized Resolution Input Set under the same resolver. The replay
//! must give the entry's Resolver Construction Identity and the Shared
//! projection and Shared terminal state of its expected outcome, a profile
//! view and bindings exactly when that Shared result admits them, equal to
//! the expected ones for a checked outcome. The same set replayed under
//! another construction's identity must be refused as construction
//! staleness.

use std::collections::BTreeMap;
use std::sync::Arc;

use serde_json::{json, Map, Value};

use crate::boundary::invocation::{EntryInputs, InvocationInputs, SubmittedInvocation};
use crate::boundary::locator::Locator;
use crate::boundary::text::TextInput;
use crate::construction::flow;
use crate::construction::identity::{self, ConstructionIdentity};
use crate::construction::registry::check::{kind_id, CheckRegistry, CheckRow, RecordKind};
use crate::construction::resolver::ConstructedResolver;
use crate::construction::root::ConstructionRoot;
use crate::locale::icu4x::Icu4xData;
use crate::resolver::invocation::{OutcomeStorage, Resolver};
use crate::resolver::materialized::MaterializedInputs;
use crate::resolver::outcome::{Checked, Outcome};
use crate::resolver::replay::{ConstructionStale, ReplayStorage};
use crate::resolver::resolution_evidence::Projection;
use crate::resolver::staleness::{self, Retained, Staleness};

use super::admission::{verification_assertion, with_common, with_entry};
use super::case::RelationKind;
use super::fixture::Bodies;

/// The arrays of the Shared projection, each with the record kind it lists,
/// in their order.
pub(super) const SHARED: [(&str, RecordKind); 5] = [
    ("findings", RecordKind::SharedFinding),
    ("evaluationStatus", RecordKind::SharedEvaluationStatus),
    ("coverageDecisionBases", RecordKind::CoverageDecisionBasis),
    ("semanticDependencies", RecordKind::SemanticDependency),
    (
        "materializedDependencies",
        RecordKind::MaterializedDependency,
    ),
];

/// The arrays of the Entry projection, each with the record kind it lists,
/// in their order.
pub(super) const ENTRY: [(&str, RecordKind); 7] = [
    ("findings", RecordKind::EntryFinding),
    ("evaluationStatus", RecordKind::EntryEvaluationStatus),
    ("occurrences", RecordKind::FindingOccurrence),
    (
        "coverageDecisionEvidence",
        RecordKind::CoverageDecisionEvidence,
    ),
    ("evidenceIndex", RecordKind::EvidenceIndex),
    ("entryDependencies", RecordKind::EntryDependency),
    (
        "sharedUnavailabilityCauses",
        RecordKind::SharedUnavailabilityCause,
    ),
];

/// What one entry of a Resolver Case resolves to: the outcome in the
/// expected-outcome form, its Materialized Resolution Input Set once Phase 1
/// materialized a value, what replaying that set gave when the entry was
/// [`resolved_and_replayed`], in the form [`replayed`] writes, and the
/// Resolver Invocation Input Set the boundaries admitted, which staleness
/// compares.
pub(crate) struct Resolved {
    pub(crate) outcome: Value,
    pub(crate) materialized: Option<MaterializedInputs<Icu4xData>>,
    pub(crate) replay: Option<Value>,
    pub(crate) inputs: InvocationInputs<Icu4xData>,
}

/// Why an entry of a Resolver Case cannot run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Unrunnable {
    /// The boundaries do not admit the set as the fixtures give it: a
    /// candidate that is not its slot's ID, or an input its boundary refuses.
    NotAdmitted,
    /// A locator candidate is not in its canonical form, so its boundary
    /// admits it as absence.
    LocatorNotCanonical,
    /// A phase found a resolver bug.
    Resolver,
}

/// Admit one entry: the common input fixture `common` and the entry
/// admission input fixture `entry`, submitted with the identity reference
/// `reference` to the resolver `constructed`; then `f`
/// with the resolver and the admitted set.
fn admitted<T>(
    common: &Value,
    entry: &Value,
    bodies: &Bodies,
    constructed: &ConstructedResolver,
    reference: &str,
    f: impl FnOnce(&Resolver<'_>, InvocationInputs<Icu4xData>) -> Result<T, Unrunnable>,
) -> Result<T, Unrunnable> {
    let root = ConstructionRoot::built_in().expect("the built-in construction root verifies");
    let resolver = Resolver::new(constructed, root);
    let assertion = verification_assertion(&common["assertion"]);
    with_common(common, bodies, |submitted_common, _| {
        with_entry(entry, bodies, |submitted_entry| {
            let submitted = SubmittedInvocation {
                construction_identity: Some(TextInput::Text(reference)),
                common: submitted_common,
                entry: submitted_entry,
            };
            let inputs = resolver
                .admit(submitted, &assertion)
                .map_err(|_| Unrunnable::NotAdmitted)?;
            if !canonical(entry, &inputs) {
                return Err(Unrunnable::LocatorNotCanonical);
            }
            f(&resolver, inputs)
        })
    })
}

/// Whether one entry's set is one the boundaries admit as its fixtures give
/// it, which the runner checks when it lists the case.
///
/// # Errors
///
/// Returns why the entry cannot run.
pub(crate) fn admissible(
    common: &Value,
    entry: &Value,
    bodies: &Bodies,
    constructed: &ConstructedResolver,
    reference: &str,
) -> Result<(), Unrunnable> {
    admitted(common, entry, bodies, constructed, reference, |_, _| Ok(()))
}

/// Resolve one entry, admitted as [`admissible`] admits it.
///
/// # Errors
///
/// Returns why the entry cannot run.
pub(crate) fn resolved(
    common: &Value,
    entry: &Value,
    bodies: &Bodies,
    constructed: &ConstructedResolver,
    reference: &str,
) -> Result<Resolved, Unrunnable> {
    resolve(common, entry, bodies, (constructed, reference), None)
}

/// Resolve one entry as [`resolved`] does, and replay its Materialized
/// Resolution Input Set, once Phase 1 materialized one, under the resolver
/// and under `other`, another construction's identity.
///
/// # Errors
///
/// Returns why the entry cannot run.
pub(crate) fn resolved_and_replayed(
    common: &Value,
    entry: &Value,
    bodies: &Bodies,
    (constructed, reference): (&ConstructedResolver, &str),
    other: ConstructionIdentity,
) -> Result<Resolved, Unrunnable> {
    resolve(common, entry, bodies, (constructed, reference), Some(other))
}

/// Resolve one entry, admitted as [`admissible`] admits it, and replay its
/// set when `other` names another construction's identity.
fn resolve(
    common: &Value,
    entry: &Value,
    bodies: &Bodies,
    (constructed, reference): (&ConstructedResolver, &str),
    other: Option<ConstructionIdentity>,
) -> Result<Resolved, Unrunnable> {
    admitted(
        common,
        entry,
        bodies,
        constructed,
        reference,
        |resolver, inputs| {
            let (outcome, materialized) = {
                let mut storage = OutcomeStorage::default();
                let resolution = resolver
                    .resolve(&inputs, &mut storage)
                    .map_err(|_| Unrunnable::Resolver)?;
                (view(&resolution.outcome), resolution.materialized)
            };
            let replay = materialized
                .as_ref()
                .zip(other)
                .map(|(set, other)| replayed(resolver, set, &inputs, other));
            Ok(Resolved {
                outcome,
                materialized,
                replay,
                inputs,
            })
        },
    )
}

/// An identity that is not `constructed`'s: the identity of its
/// construction with the Registry Package's declared revision changed.
///
/// # Panics
///
/// Panics when `constructed`'s own input does not construct, which only a
/// defect of construction makes.
pub(crate) fn other_construction(constructed: &ConstructedResolver) -> ConstructionIdentity {
    let root = ConstructionRoot::built_in().expect("the built-in construction root verifies");
    let mut admitted =
        flow::construct(root, constructed.input()).expect("a resolver's own input constructs");
    admitted
        .registry_package
        .declared
        .revision
        .push_str(".other");
    identity::derive(root, &admitted)
}

/// What replaying `set`, the Materialized Resolution Input Set of `inputs`,
/// gives: under `resolver`, its Resolver Construction Identity, Shared
/// projection, Shared terminal state, and profile view and bindings, each
/// null without one, or `construction-stale` when the resolver refuses the
/// set; and under `other`, `construction-stale` when the resolver refuses
/// the set again with that identity and `replayed` when it does not. A
/// replay that a resolver bug stops is a `resolver-defect`.
fn replayed(
    resolver: &Resolver<'_>,
    set: &MaterializedInputs<Icu4xData>,
    inputs: &InvocationInputs<Icu4xData>,
    other: ConstructionIdentity,
) -> Value {
    let replay = {
        let mut storage = ReplayStorage::default();
        match resolver.replay(set, &mut storage) {
            Ok(Ok(replay)) => {
                let profile = replay.profile.as_ref();
                json!({
                    "resolverConstructionIdentity": replay.identity.text(),
                    "shared": projection(&replay.shared, &SHARED),
                    "sharedTerminalStates": replay
                        .shared
                        .terminal
                        .iter()
                        .map(|terminal| terminal.state.clone())
                        .collect::<Vec<_>>(),
                    "profile": profile.map_or(Value::Null, |checked| {
                        serde_json::to_value(&checked.profile).expect("a profile view serializes")
                    }),
                    "resolvedProfileArtifactBindings": profile.map_or(Value::Null, bindings),
                })
            }
            Ok(Err(ConstructionStale)) => json!("construction-stale"),
            Err(_) => json!("resolver-defect"),
        }
    };
    let stale = MaterializedInputs::new(
        other,
        set.value().clone(),
        set.selector().clone(),
        Arc::clone(&inputs.common),
    );
    let under_other = {
        let mut storage = ReplayStorage::default();
        match resolver.replay(&stale, &mut storage) {
            Ok(Ok(_)) => "replayed",
            Ok(Err(ConstructionStale)) => "construction-stale",
            Err(_) => "resolver-defect",
        }
    };
    json!({ "replay": replay, "otherConstruction": under_other })
}

/// Whether each locator candidate of `entry` is admitted as it is given, and
/// each locator absent where the fixture gives none: the entry's own, and a
/// programmatic entry's call-site sidecar's.
fn canonical(entry: &Value, inputs: &InvocationInputs<Icu4xData>) -> bool {
    let same = |input: &Value, admitted: Option<&Locator>| {
        let candidate = input.get("locator").map(|candidate| {
            let mut view = Map::new();
            view.insert(
                candidate["variant"].as_str().unwrap_or_default().to_owned(),
                candidate["payload"].clone(),
            );
            Value::Object(view)
        });
        candidate == admitted.map(Locator::view)
    };
    let slots = entry.as_object().into_iter().flatten();
    let input = slots
        .filter(|(_, slot)| slot["input"].get("identity").is_some())
        .map(|(_, slot)| &slot["input"])
        .next()
        .unwrap_or(&Value::Null);
    match &inputs.entry {
        EntryInputs::File(file) => same(input, file.locator.as_ref()),
        EntryInputs::Programmatic(programmatic) => {
            same(input, programmatic.locator.as_ref())
                && match (&input.get("callSite"), &programmatic.call_site) {
                    (Some(sidecar), Some(admitted)) => same(sidecar, admitted.locator()),
                    _ => true,
                }
        }
    }
}

/// `outcome` in the expected-outcome form.
pub(crate) fn view(outcome: &Outcome<'_, '_>) -> Value {
    let evidence = &outcome.evidence;
    let checked = outcome.checked.as_ref();
    let causes = projection(&evidence.entry, &ENTRY)["sharedUnavailabilityCauses"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|row| row["record"]["cause"].clone())
        .collect::<Vec<_>>();
    json!({
        "outcome": if checked.is_some() { "checked" } else { "blocked" },
        "resolverConstructionIdentity": outcome.identity.text(),
        "profile": checked.map_or(Value::Null, |checked| {
            serde_json::to_value(&checked.profile).expect("a profile view serializes")
        }),
        "resolvedProfileArtifactBindings": checked.map_or(Value::Null, bindings),
        "resolutionEvidence": {
            "complete": evidence.complete(),
            "terminalStates": evidence
                .terminal_states()
                .map(|terminal| terminal.state.clone())
                .collect::<Vec<_>>(),
            "shared": evidence
                .shared
                .as_ref()
                .map_or(Value::Null, |shared| projection(shared, &SHARED)),
            "sharedUnavailableCauseKeys": causes,
            "entry": projection(&evidence.entry, &ENTRY),
        },
    })
}

/// One row per exact binding key, `{ "key": <exact reference> }`, in the
/// order of the keys' canonical bytes.
fn bindings(checked: &Checked<'_, '_>) -> Value {
    let mut keys = checked
        .bindings
        .iter()
        .map(|(tuple, _)| {
            let key = json!({
                "kind": tuple.kind.spelling(),
                "identity": tuple.identity.as_str(),
                "revision": tuple.revision.as_str(),
                "specificationRevision": tuple.specification_revision.as_str(),
                "semanticDigest": tuple.semantic_digest.as_str(),
            });
            let bytes =
                intlify_shared_json::encoding::encode(&key).expect("an exact reference encodes");
            (bytes, key)
        })
        .collect::<Vec<_>>();
    keys.sort_by(|(left, _), (right, _)| left.cmp(right));
    Value::Array(
        keys.into_iter()
            .map(|(_, key)| json!({ "key": key }))
            .collect(),
    )
}

/// `projection`'s records, array by array of `arrays`, each a row of its
/// owner and its view; an exhausted domain's terminal Finding last in its
/// `findings`, and the Entry reserve's cause last in its causes, neither
/// with an owner.
fn projection(projection: &Projection<'_>, arrays: &[(&str, RecordKind)]) -> Value {
    let mut view = Map::new();
    for (name, kind) in arrays {
        let mut rows = projection
            .records
            .iter()
            .filter(|(_, retained)| retained.kind == *kind)
            .map(|(_, retained)| json!({ "owner": retained.owner, "record": retained.view }))
            .collect::<Vec<_>>();
        if let Some(terminal) = &projection.terminal {
            match *name {
                "findings" => rows.push(json!({ "owner": null, "record": terminal.finding })),
                "sharedUnavailabilityCauses" => {
                    if let Some(cause) = &terminal.cause {
                        rows.push(json!({ "owner": null, "record": cause }));
                    }
                }
                _ => {}
            }
        }
        view.insert((*name).to_owned(), Value::Array(rows));
    }
    Value::Object(view)
}

/// What `outcome`, in the expected-outcome form, breaks of what the harness
/// checks beyond its form: each violation, in the order
/// found.
pub(crate) fn duties(outcome: &Value) -> Vec<String> {
    let mut violations = Vec::new();
    let registry = CheckRegistry::revision_zero();
    let rows: BTreeMap<&str, &CheckRow> = registry
        .rows
        .iter()
        .map(|row| (row.check_id.as_str(), row))
        .collect();
    // The owner is a unit of its check's row: the row's phase and subject
    // kind, and a row that may own the record's kind.
    let permitted = |owner: &Value, kind: RecordKind| {
        rows.get(owner["check"].as_str().unwrap_or_default())
            .is_some_and(|row| {
                owner["phase"] == row.phase_id.id()
                    && owner["subjectKind"] == kind_id(row.subject_kind)
                    && row.possible_evidence_record_kinds.contains(&kind)
            })
    };
    let evidence = &outcome["resolutionEvidence"];
    for (domain, arrays) in [("shared", &SHARED[..]), ("entry", &ENTRY[..])] {
        let Some(projection) = evidence[domain].as_object() else {
            continue;
        };
        for (name, kind) in arrays {
            let rows = projection[*name].as_array().into_iter().flatten();
            for row in rows.filter(|row| !row["owner"].is_null()) {
                if !permitted(&row["owner"], *kind) {
                    let check = row["owner"]["check"].as_str().unwrap_or_default();
                    violations.push(format!("{domain}.{name}: {check} owns no {}", kind.id()));
                }
            }
        }
        let mut keys = Vec::new();
        for row in projection["findings"].as_array().into_iter().flatten() {
            let key = &row["record"]["key"];
            if keys.contains(&key) {
                violations.push(format!("{domain}.findings: a Finding Key listed twice"));
            }
            keys.push(key);
        }
    }
    if evidence["complete"] == true {
        violations.extend(cover(evidence));
    }
    violations
}

/// Where the Coverage Decision Evidence does not cover the Bases exactly:
/// one mapping for each `default` Basis, one per matched rule domain for each
/// `rule` Basis, and none besides.
fn cover(evidence: &Value) -> Vec<String> {
    let records = |projection: &Value, name: &str| -> Vec<Value> {
        projection[name]
            .as_array()
            .into_iter()
            .flatten()
            .map(|row| row["record"].clone())
            .collect()
    };
    let bases = records(&evidence["shared"], "coverageDecisionBases");
    let mut mappings = records(&evidence["entry"], "coverageDecisionEvidence");
    let mut violations = Vec::new();
    for basis in &bases {
        let sources = match basis["decision"].as_str() {
            Some("default") => vec![json!("default")],
            _ => basis["domains"].as_array().cloned().unwrap_or_default(),
        };
        for source in sources {
            let found = mappings.iter().position(|mapping| {
                mapping["cell"] == basis["cell"] && mapping["source"] == source
            });
            match found {
                Some(index) => {
                    mappings.remove(index);
                }
                None => {
                    violations.push(format!("no Evidence maps {} from {source}", basis["cell"]));
                }
            }
        }
    }
    violations.extend(
        mappings
            .iter()
            .map(|mapping| format!("an extra or orphan mapping of {}", mapping["cell"])),
    );
    violations
}

/// The replay outcome of an entry whose expected outcome is `expected` and
/// whose replays gave `replayed`: what it expects, then what the replays
/// did. Under the entry's resolver, the replay gives the expected outcome's
/// Resolver Construction Identity, Shared projection, and Shared terminal
/// state, and a profile view exactly when that Shared result admits one;
/// for a checked outcome, also its profile view and bindings. Under another
/// construction's identity, the resolver refuses the set as construction
/// staleness.
pub(crate) fn replay_outcome(expected: &Value, replayed: &Value) -> (Value, Value) {
    let terminal = shared_terminal(expected);
    let shared = &expected["resolutionEvidence"]["shared"];
    let mut wants = json!({
        "resolverConstructionIdentity": expected["resolverConstructionIdentity"],
        "shared": shared,
        "sharedTerminalStates": terminal,
        "profileAdmitted": admits(shared, &terminal),
    });
    let replay = replayed["replay"].as_object();
    let mut did = replay.map_or_else(
        || replayed["replay"].clone(),
        |replay| {
            json!({
                "resolverConstructionIdentity": replay["resolverConstructionIdentity"],
                "shared": replay["shared"],
                "sharedTerminalStates": replay["sharedTerminalStates"],
                "profileAdmitted": !replay["profile"].is_null(),
            })
        },
    );
    if expected["outcome"] == "checked" {
        for member in ["profile", "resolvedProfileArtifactBindings"] {
            wants[member] = expected[member].clone();
            if let Some(replay) = replay {
                did[member] = replay[member].clone();
            }
        }
    }
    (
        json!({ "replay": wants, "otherConstruction": "construction-stale" }),
        json!({ "replay": did, "otherConstruction": replayed["otherConstruction"] }),
    )
}

/// The Shared terminal states of `outcome`, in the expected-outcome form.
fn shared_terminal(outcome: &Value) -> Vec<Value> {
    outcome["resolutionEvidence"]["terminalStates"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|state| state["domain"] == "shared")
        .cloned()
        .collect()
}

/// Whether the Shared result `shared`, with the Shared terminal states
/// `terminal`, admits a profile view and bindings: the Shared domain is
/// complete, every check it lists is evaluated, and none of its Findings
/// blocks.
fn admits(shared: &Value, terminal: &[Value]) -> bool {
    let rows = |name: &str| shared[name].as_array().into_iter().flatten();
    shared.is_object()
        && terminal.is_empty()
        && rows("evaluationStatus").all(|row| row["record"]["state"] == "evaluated")
        && rows("findings").all(|row| row["record"]["blocking"] != true)
}

/// Whether paired entries' outcomes agree where 015 makes them agree: the
/// Resolver Construction Identity always, and once both reached equal
/// Materialized Resolution Input Sets (`materialized`), the Shared projection
/// and the Shared terminal state, and when both bundles are complete, the
/// outcome, the profile view, and the bindings.
pub(crate) fn paired(file: &Value, programmatic: &Value, materialized: bool) -> bool {
    fn evidence(outcome: &Value) -> &Value {
        &outcome["resolutionEvidence"]
    }
    let shared = evidence(file)["shared"] == evidence(programmatic)["shared"]
        && shared_terminal(file) == shared_terminal(programmatic);
    let complete = evidence(file)["complete"] == true && evidence(programmatic)["complete"] == true;
    let identity =
        file["resolverConstructionIdentity"] == programmatic["resolverConstructionIdentity"];
    identity
        && (!materialized || shared)
        && (!materialized
            || !complete
            || ["outcome", "profile", "resolvedProfileArtifactBindings"]
                .iter()
                .all(|member| file[*member] == programmatic[*member]))
}

/// Whether `later` stands in the relation `kind` to `earlier`, two entries
/// of one side of two cases on the resolver `constructed`: the
/// profile views of two checked outcomes equal or not, the later invocation
/// fresh or invocation-stale against the earlier one, and two Materialized
/// Resolution Input Sets equal or not.
pub(crate) fn related(
    kind: RelationKind,
    earlier: &Resolved,
    later: &Resolved,
    constructed: &ConstructedResolver,
) -> bool {
    fn profile(resolved: &Resolved) -> Option<&Value> {
        (resolved.outcome["outcome"] == "checked").then_some(&resolved.outcome["profile"])
    }
    fn retained<'a>(
        constructed: &'a ConstructedResolver,
        resolved: &'a Resolved,
    ) -> Retained<'a, Icu4xData> {
        Retained {
            construction: constructed.context(),
            invocation: &resolved.inputs,
        }
    }
    let profiles = (profile(earlier), profile(later));
    let staleness = || {
        let root = ConstructionRoot::built_in().expect("the built-in construction root verifies");
        staleness::compare(
            root,
            &retained(constructed, earlier),
            &retained(constructed, later),
        )
    };
    let materialized = (earlier.materialized.as_ref(), later.materialized.as_ref());
    match kind {
        RelationKind::ProfileEqual => matches!(profiles, (Some(a), Some(b)) if a == b),
        RelationKind::ProfileChanged => matches!(profiles, (Some(a), Some(b)) if a != b),
        RelationKind::InvocationStale => staleness() == Staleness::InvocationStale,
        RelationKind::InvocationNotStale => staleness() == Staleness::Fresh,
        RelationKind::MaterializedInputEqual => {
            matches!(materialized, (Some(a), Some(b)) if a == b)
        }
        RelationKind::MaterializedInputChanged => {
            matches!(materialized, (Some(a), Some(b)) if a != b)
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn empty() -> Value {
        json!({
            "resolutionEvidence": {
                "complete": true,
                "terminalStates": [],
                "shared": {
                    "findings": [],
                    "evaluationStatus": [],
                    "coverageDecisionBases": [],
                    "semanticDependencies": [],
                    "materializedDependencies": []
                },
                "sharedUnavailableCauseKeys": [],
                "entry": {
                    "findings": [],
                    "evaluationStatus": [],
                    "occurrences": [],
                    "coverageDecisionEvidence": [],
                    "evidenceIndex": [],
                    "entryDependencies": [],
                    "sharedUnavailabilityCauses": []
                }
            }
        })
    }

    /// A record's owner must be one its check's Check Registry row permits
    /// to own the record's kind, and a reserved row has no owner to check.
    #[test]
    fn an_owner_its_check_does_not_permit_is_a_violation() {
        let registry = CheckRegistry::revision_zero();
        let status = RecordKind::SharedEvaluationStatus;
        let owning = registry
            .rows
            .iter()
            .find(|row| row.possible_evidence_record_kinds.contains(&status))
            .unwrap();
        let other = registry
            .rows
            .iter()
            .find(|row| {
                !row.possible_evidence_record_kinds.contains(&status)
                    && row.phase_id != owning.phase_id
                    && row.subject_kind != owning.subject_kind
            })
            .unwrap();
        let owner = json!({
            "phase": owning.phase_id.id(),
            "subjectKind": kind_id(owning.subject_kind),
            "subject": { "token": "t" },
            "check": owning.check_id,
        });
        let with = |owner: &Value| {
            let mut outcome = empty();
            outcome["resolutionEvidence"]["shared"]["evaluationStatus"] =
                json!([{ "owner": owner, "record": {} }]);
            outcome["resolutionEvidence"]["shared"]["findings"] =
                json!([{ "owner": null, "record": { "key": 1 } }]);
            duties(&outcome)
        };
        assert!(with(&owner).is_empty());
        let changed = [
            ("check", json!(other.check_id)),
            ("phase", json!(other.phase_id.id())),
            ("subjectKind", json!(kind_id(other.subject_kind))),
        ];
        for (member, value) in changed {
            let mut wrong = owner.clone();
            wrong[member] = value;
            assert_eq!(with(&wrong).len(), 1, "{member}");
        }
    }

    /// A projection lists each Finding Key once.
    #[test]
    fn a_finding_key_listed_twice_is_a_violation() {
        let mut outcome = empty();
        let row = json!({ "owner": null, "record": { "key": { "code": "c" } } });
        outcome["resolutionEvidence"]["entry"]["findings"] = json!([row.clone()]);
        assert!(duties(&outcome).is_empty());
        outcome["resolutionEvidence"]["entry"]["findings"] = json!([row.clone(), row]);
        assert_eq!(duties(&outcome).len(), 1);
    }

    /// Each `default` Basis has one mapping, each `rule` Basis one per
    /// matched domain, and no mapping is left over; an incomplete bundle is
    /// not checked.
    #[test]
    fn the_decision_evidence_covers_the_bases_exactly() {
        let cell = json!({ "locale": "en", "surfaceClass": "nav" });
        let domain = json!({ "locales": ["en"], "surfaceClasses": ["nav"] });
        let mapping =
            |source: &Value| json!({ "owner": null, "record": { "cell": cell, "source": source } });
        let mut outcome = empty();
        outcome["resolutionEvidence"]["shared"]["coverageDecisionBases"] = json!([
            { "owner": null, "record": { "cell": cell, "decision": "default", "domains": [] } },
            { "owner": null, "record": { "cell": cell, "decision": "rule", "domains": [domain] } }
        ]);
        let entry = &mut outcome["resolutionEvidence"]["entry"]["coverageDecisionEvidence"];
        *entry = json!([mapping(&json!("default")), mapping(&domain)]);
        assert!(cover(&outcome["resolutionEvidence"]).is_empty());
        outcome["resolutionEvidence"]["entry"]["coverageDecisionEvidence"] =
            json!([mapping(&json!("default"))]);
        assert_eq!(cover(&outcome["resolutionEvidence"]).len(), 1);
        outcome["resolutionEvidence"]["entry"]["coverageDecisionEvidence"] = json!([
            mapping(&json!("default")),
            mapping(&domain),
            mapping(&domain)
        ]);
        assert_eq!(cover(&outcome["resolutionEvidence"]).len(), 1);
        outcome["resolutionEvidence"]["complete"] = json!(false);
        outcome["resolutionEvidence"]["entry"]["coverageDecisionEvidence"] = json!([]);
        assert!(duties(&outcome)
            .iter()
            .all(|violation| !violation.contains("maps")));
    }

    /// An entry runs only on inputs its boundaries admit as its fixtures give
    /// them: a refused input or a candidate of another slot is not admitted,
    /// and a locator, the entry's own or its call-site sidecar's, that its
    /// boundary admits as absence is not canonical; an absent locator is
    /// absent.
    #[test]
    fn an_entry_runs_on_inputs_admitted_as_given_only() {
        use crate::boundary::source::call_site_source_revision;
        use crate::conformance::resolver_cases::{data_files, Storefront};
        use crate::construction::resolver::committed;
        use crate::resolver::evidence_source::hex;
        let constructed = committed();
        let reference = constructed
            .identity(ConstructionRoot::built_in().unwrap())
            .text();
        let storefront = Storefront::new();
        let common = storefront.common(constructed);
        let bodies: Bodies = data_files()
            .into_iter()
            .map(|(path, bytes)| (path, bytes.to_vec()))
            .collect();
        let admit = |common: &Value, entry: &Value| {
            admissible(common, entry, &bodies, constructed, &reference)
        };
        assert_eq!(admit(&common, &storefront.file()), Ok(()));
        let mut locator = storefront.file();
        locator["configuration-file"]["input"]["locator"]["payload"] =
            json!("./intlify.config.json");
        assert_eq!(
            admit(&common, &locator),
            Err(Unrunnable::LocatorNotCanonical)
        );
        let mut absent = storefront.file();
        absent["configuration-file"]["input"]
            .as_object_mut()
            .unwrap()
            .remove("locator");
        assert_eq!(admit(&common, &absent), Ok(()));
        let mut identity = storefront.programmatic();
        identity["configuration-programmatic"]["input"]
            .as_object_mut()
            .unwrap()
            .remove("identity");
        assert_eq!(admit(&common, &identity), Err(Unrunnable::NotAdmitted));
        let mut candidate = common.clone();
        candidate["implementation-capability"]["candidate"] =
            json!("intent-surface-class-vocabulary");
        assert_eq!(
            admit(&candidate, &storefront.file()),
            Err(Unrunnable::NotAdmitted)
        );
        let source = b"defineConfig({})\n";
        let sidecar = |payload: &str| {
            json!({
                "identity": "intlify-call-site.v0:storefront/app.ts",
                "nonSecret": false,
                "revision": call_site_source_revision(source),
                "locator": { "variant": "safe-label", "payload": payload, "nonSecret": true },
                "source": { "bytes": hex(source) },
                "mappings": [{ "path": [], "role": "node", "span": { "start": 0, "end": 16 } }],
            })
        };
        let mut call_site = storefront.programmatic();
        call_site["configuration-programmatic"]["input"]["callSite"] = sidecar("app.ts");
        assert_eq!(admit(&common, &call_site), Ok(()));
        call_site["configuration-programmatic"]["input"]["callSite"] = sidecar("");
        assert_eq!(
            admit(&common, &call_site),
            Err(Unrunnable::LocatorNotCanonical)
        );
    }

    /// Paired entries that reached equal sets share the Shared projection
    /// and Shared terminal state, and when both bundles are complete their
    /// outcome and profile; their Entry projections may differ. Entries
    /// that did not reach equal sets share only the construction identity.
    #[test]
    fn paired_entries_share_what_015_makes_entry_independent() {
        let file = json!({
            "outcome": "checked",
            "resolverConstructionIdentity": "rci0_a",
            "profile": { "a": 1 },
            "resolvedProfileArtifactBindings": [],
            "resolutionEvidence": {
                "complete": true,
                "terminalStates": [],
                "shared": { "findings": [] },
                "entry": { "findings": [1] }
            }
        });
        let mut programmatic = file.clone();
        programmatic["resolutionEvidence"]["entry"] = json!({ "findings": [2] });
        assert!(paired(&file, &programmatic, true));
        let mut other = programmatic.clone();
        other["resolutionEvidence"]["shared"] = json!({ "findings": [3] });
        assert!(!paired(&file, &other, true));
        assert!(paired(&file, &other, false));
        let mut profile = programmatic.clone();
        profile["profile"] = json!({ "a": 2 });
        assert!(!paired(&file, &profile, true));
        assert!(paired(&file, &profile, false));
        profile["resolutionEvidence"]["complete"] = json!(false);
        assert!(paired(&file, &profile, true));
        let mut terminal = programmatic.clone();
        terminal["resolutionEvidence"]["terminalStates"] = json!([{ "domain": "shared" }]);
        assert!(!paired(&file, &terminal, true));
        let mut identity = programmatic;
        identity["resolverConstructionIdentity"] = json!("rci0_b");
        assert!(!paired(&file, &identity, true));
        assert!(!paired(&file, &identity, false));
    }

    /// A Shared result admits a profile view and bindings only when it is
    /// present and complete, every check it lists is evaluated, and no
    /// Finding of it blocks; a Finding that does not block admits them.
    #[test]
    fn a_shared_result_admits_a_profile_when_complete_evaluated_and_unblocked() {
        let status = |state: &str| json!({ "owner": null, "record": { "state": state } });
        let finding = |blocking: bool| json!({ "owner": null, "record": { "blocking": blocking } });
        let shared = |statuses: Vec<Value>, findings: Vec<Value>| json!({ "findings": findings, "evaluationStatus": statuses });
        let complete = shared(vec![status("evaluated")], vec![finding(false)]);
        assert!(admits(&complete, &[]));
        assert!(!admits(&Value::Null, &[]));
        assert!(!admits(&complete, &[json!({ "domain": "shared" })]));
        let unevaluated = shared(vec![status("evaluated"), status("not-evaluated")], vec![]);
        assert!(!admits(&unevaluated, &[]));
        let blocking = shared(
            vec![status("evaluated")],
            vec![finding(false), finding(true)],
        );
        assert!(!admits(&blocking, &[]));
    }

    /// An expected outcome as the harness writes it, `checked` or not, with
    /// one Shared status and the Shared `findings`.
    fn expected_outcome(checked: bool, findings: &Value) -> Value {
        json!({
            "outcome": if checked { "checked" } else { "blocked" },
            "resolverConstructionIdentity": "rci0_a",
            "profile": if checked { json!({ "a": 1 }) } else { Value::Null },
            "resolvedProfileArtifactBindings": if checked { json!([{ "key": 1 }]) } else { Value::Null },
            "resolutionEvidence": {
                "complete": checked,
                "terminalStates": if checked { json!([]) } else { json!([{ "domain": "entry" }]) },
                "shared": {
                    "findings": findings,
                    "evaluationStatus": [{ "owner": null, "record": { "state": "evaluated" } }]
                },
                "entry": { "findings": [] }
            }
        })
    }

    /// What replays give that reproduce `expected`'s Shared result, the
    /// profile view `profile` and its bindings beside it.
    fn replaying(expected: &Value, profile: &Value) -> Value {
        json!({
            "replay": {
                "resolverConstructionIdentity": expected["resolverConstructionIdentity"],
                "shared": expected["resolutionEvidence"]["shared"],
                "sharedTerminalStates": [],
                "profile": profile,
                "resolvedProfileArtifactBindings":
                    if profile.is_null() { Value::Null } else { json!([{ "key": 1 }]) },
            },
            "otherConstruction": "construction-stale",
        })
    }

    /// A replay passes only when it gives the expected outcome's identity,
    /// Shared projection, and Shared terminal state, a profile view exactly
    /// when that Shared result admits one, for a checked outcome the
    /// expected profile view and bindings, and the set under another
    /// construction is refused as construction staleness. A blocked
    /// outcome whose Shared result admits a profile, which only an Entry
    /// Finding or bound blocked, leaves the profile's value unchecked.
    #[test]
    fn a_replay_passes_only_where_it_gives_what_its_expected_outcome_makes_it() {
        let passes = |expected: &Value, replayed: &Value| {
            let (wants, did) = replay_outcome(expected, replayed);
            wants == did
        };
        let checked = expected_outcome(true, &json!([]));
        let profile = checked["profile"].clone();
        let replayed = replaying(&checked, &profile);
        assert!(passes(&checked, &replayed));
        let changes: [(&str, Value); 6] = [
            ("/replay/resolverConstructionIdentity", json!("rci0_b")),
            (
                "/replay/shared/findings",
                json!([{ "owner": null, "record": {} }]),
            ),
            (
                "/replay/sharedTerminalStates",
                json!([{ "domain": "shared" }]),
            ),
            ("/replay/profile", json!({ "a": 2 })),
            ("/replay/resolvedProfileArtifactBindings", json!([])),
            ("/otherConstruction", json!("replayed")),
        ];
        for (pointer, value) in changes {
            let mut changed = replayed.clone();
            *changed.pointer_mut(pointer).unwrap() = value;
            assert!(!passes(&checked, &changed), "{pointer}");
        }
        assert!(!passes(&checked, &replaying(&checked, &Value::Null)));
        for stopped in ["construction-stale", "resolver-defect"] {
            let mut changed = replayed.clone();
            changed["replay"] = json!(stopped);
            assert!(!passes(&checked, &changed), "{stopped}");
            let mut changed = replayed.clone();
            changed["otherConstruction"] = json!(stopped);
            assert_eq!(passes(&checked, &changed), stopped == "construction-stale");
        }
        let refused = expected_outcome(
            false,
            &json!([{ "owner": null, "record": { "blocking": true } }]),
        );
        assert!(passes(&refused, &replaying(&refused, &Value::Null)));
        assert!(!passes(&refused, &replaying(&refused, &profile)));
        let entry_only = expected_outcome(false, &json!([]));
        assert!(passes(
            &entry_only,
            &replaying(&entry_only, &json!({ "b": 3 }))
        ));
        assert!(!passes(&entry_only, &replaying(&entry_only, &Value::Null)));
    }

    /// An entry that materializes replays its set under its resolver to its
    /// own identity, Shared result, and profile, and under another
    /// construction's identity, which is not the resolver's, the resolver
    /// refuses the set; an entry resolved without the replay has the same
    /// outcome and no replay.
    #[test]
    fn an_entry_replays_its_set_and_another_construction_refuses_it() {
        use crate::conformance::resolver_cases::{data_files, Storefront};
        use crate::construction::resolver::committed;
        let constructed = committed();
        let root = ConstructionRoot::built_in().unwrap();
        let reference = constructed.identity(root).text();
        let other = other_construction(constructed);
        assert_ne!(other, constructed.identity(root));
        let storefront = Storefront::new();
        let common = storefront.common(constructed);
        let bodies: Bodies = data_files()
            .into_iter()
            .map(|(path, bytes)| (path, bytes.to_vec()))
            .collect();
        for entry in [storefront.file(), storefront.programmatic()] {
            let at = (constructed, reference.as_str());
            let replayed = resolved_and_replayed(&common, &entry, &bodies, at, other).unwrap();
            let replay = replayed.replay.as_ref().unwrap();
            assert_eq!(replay["otherConstruction"], "construction-stale");
            assert_eq!(replay["replay"]["resolverConstructionIdentity"], reference);
            let (expected, actual) = replay_outcome(&replayed.outcome, replay);
            assert_eq!(expected, actual);
            assert_eq!(actual["replay"]["profileAdmitted"], true);
            let resolved = resolved(&common, &entry, &bodies, constructed, &reference).unwrap();
            assert!(resolved.replay.is_none());
            assert_eq!(resolved.outcome, replayed.outcome);
        }
    }
}
