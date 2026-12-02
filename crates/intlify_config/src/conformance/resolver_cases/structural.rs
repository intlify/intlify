// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! The Resolver Cases of structural admission: for each check of Phase 2
//! that can report a Finding, the storefront with one spoiled value the
//! check refuses, and for the analysis's one bound, a case one below what
//! the storefront counts and one at it (D15:3413). Structural admission
//! reads the materialized value, so both entries spell each case and reach
//! one Materialized Resolution Input Set (D15:3238).
//!
//! Configuration Schema Selection refuses a root that is not an object, a
//! missing, non-string, or unsupported `schemaVersion` before anything else
//! is analyzed (D15:2131). Each scope level, the root, the selected profile,
//! the `browser` target, and the `web` group, then has a required member
//! removed, `requestedLocales` or `members` of another type or empty, and a
//! member no schema declares; and each identity map gains an entry whose
//! key lacks the identifier syntax (D15:2174, 2185).

use serde_json::{json, Value};

use crate::construction::resolver::ConstructedResolver;
use crate::resolver::limits::Group;

use super::super::resolution::resolved;
use super::{bound_at, data_bodies, identity, Case, Side, Storefront, SELECTED};

/// The bound of the schema-guided analysis the capability's
/// `policyComparable` sets before any Policy (D15:1888).
const UNITS: &str = "maxStructuralAnalysisUnits";

/// The check that measures the analysis against that bound.
const WITHIN: &str = "structural.analysis.within-capability";

/// A change to the storefront's configuration.
type Spoil = fn(&mut Value);

/// Each case of a structural check: its ID, the check, the decisions it
/// shows, and how it spoils the storefront's configuration.
static SPOILED: [(&str, &str, &[&str], Spoil); 23] = [
    (
        "015-structural-root-not-object",
        "structural.schema-selection.object-root",
        &["015-004", "015-039", "015-108"],
        |config| *config = json!([]),
    ),
    (
        "015-structural-schema-version-missing",
        "structural.schema-selection.present-schema-version",
        &["015-004", "015-008", "015-039", "015-108"],
        |config| remove(config, "schemaVersion"),
    ),
    (
        "015-structural-schema-version-not-string",
        "structural.schema-selection.string-schema-version",
        &["015-004", "015-008", "015-039", "015-108"],
        |config| config["schemaVersion"] = json!(0),
    ),
    (
        "015-structural-schema-version-unsupported",
        "structural.schema-selection.supported-schema-version",
        &["015-004", "015-008", "015-039", "015-108"],
        |config| config["schemaVersion"] = json!("1"),
    ),
    (
        "015-structural-root-field-missing",
        "structural.root.required-field",
        &["015-004", "015-151"],
        |config| remove(config, "profiles"),
    ),
    (
        "015-structural-root-field-type",
        "structural.root.field-type",
        &["015-004", "015-151"],
        |config| config["$schema"] = json!(1),
    ),
    (
        "015-structural-root-field-value",
        "structural.root.field-value",
        &["015-004", "015-137", "015-151"],
        |config| config["profiles"] = json!({}),
    ),
    (
        "015-structural-root-field-unknown",
        "structural.root.known-field",
        &["015-004", "015-009", "015-151"],
        |config| config["extra"] = json!(true),
    ),
    (
        "015-structural-profile-key-invalid",
        "structural.profile-key.field-value",
        &["015-151", "015-155", "015-184"],
        |config| duplicate(&mut config["profiles"], SELECTED),
    ),
    (
        "015-structural-profile-field-missing",
        "structural.profile.required-field",
        &["015-151", "015-155"],
        |config| remove(profile(config), "projectId"),
    ),
    (
        "015-structural-profile-field-type",
        "structural.profile.field-type",
        &["015-151", "015-155"],
        |config| profile(config)["requestedLocales"] = json!("ja"),
    ),
    (
        "015-structural-profile-field-value",
        "structural.profile.field-value",
        &["015-137", "015-151", "015-155"],
        |config| profile(config)["requestedLocales"] = json!([]),
    ),
    (
        "015-structural-profile-field-unknown",
        "structural.profile.known-field",
        &["015-009", "015-151", "015-155"],
        |config| profile(config)["extra"] = json!(true),
    ),
    (
        "015-structural-target-key-invalid",
        "structural.target-key.field-value",
        &["015-151", "015-155", "015-184"],
        |config| duplicate(&mut profile(config)["targetProfiles"], "browser"),
    ),
    (
        "015-structural-target-field-missing",
        "structural.target.required-field",
        &["015-151", "015-155"],
        |config| remove(target(config), "requestedLocales"),
    ),
    (
        "015-structural-target-field-type",
        "structural.target.field-type",
        &["015-151", "015-155"],
        |config| target(config)["requestedLocales"] = json!("ja"),
    ),
    (
        "015-structural-target-field-value",
        "structural.target.field-value",
        &["015-137", "015-151", "015-155"],
        |config| target(config)["requestedLocales"] = json!([]),
    ),
    (
        "015-structural-target-field-unknown",
        "structural.target.known-field",
        &["015-009", "015-151", "015-155"],
        |config| target(config)["extra"] = json!(true),
    ),
    (
        "015-structural-group-key-invalid",
        "structural.group-key.field-value",
        &["015-151", "015-155", "015-184"],
        |config| duplicate(&mut profile(config)["deploymentGroups"], "web"),
    ),
    (
        "015-structural-group-field-missing",
        "structural.group.required-field",
        &["015-151", "015-155"],
        |config| remove(group(config), "members"),
    ),
    (
        "015-structural-group-field-type",
        "structural.group.field-type",
        &["015-151", "015-155"],
        |config| group(config)["members"] = json!("browser"),
    ),
    (
        "015-structural-group-field-value",
        "structural.group.field-value",
        &["015-137", "015-151", "015-155"],
        |config| group(config)["members"] = json!([]),
    ),
    (
        "015-structural-group-field-unknown",
        "structural.group.known-field",
        &["015-009", "015-151", "015-155"],
        |config| group(config)["extra"] = json!(true),
    ),
];

/// The configuration without its member `name`.
fn remove(object: &mut Value, name: &str) {
    object
        .as_object_mut()
        .and_then(|members| members.remove(name))
        .expect("the configuration has the member");
}

/// The map with a copy of its entry `key` under a key that lacks the
/// identifier syntax. Structural admission still evaluates the fields of an
/// entry whose key fails, and the copy's are admitted, so only the key
/// fails (D15:2185).
fn duplicate(map: &mut Value, key: &str) {
    let entry = map[key].clone();
    assert!(entry.is_object(), "the map has the entry {key}");
    map["Bad Key"] = entry;
}

/// The selected profile's declaration.
fn profile(config: &mut Value) -> &mut Value {
    &mut config["profiles"][SELECTED]
}

/// The selected profile's `browser` target.
fn target(config: &mut Value) -> &mut Value {
    &mut profile(config)["targetProfiles"]["browser"]
}

/// The selected profile's `web` group.
fn group(config: &mut Value) -> &mut Value {
    &mut profile(config)["deploymentGroups"]["web"]
}

/// The units the storefront's schema-guided analysis counts: what the check
/// reports past a limit of one, since the analysis counts every applicable
/// evaluation before it compares the count with the bound (D15:1888).
pub(super) fn analysis_units(constructed: &ConstructedResolver) -> u64 {
    let probe = Storefront::at(bound_at(Group::ConfigurationInput, UNITS, 1));
    let outcome = resolved(
        &probe.common(constructed),
        &probe.file(),
        &data_bodies(),
        constructed,
        &identity(constructed),
    )
    .expect("the probe runs")
    .outcome;
    outcome["resolutionEvidence"]["shared"]["findings"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|row| &row["record"])
        .find(|record| record["key"]["check"] == WITHIN)
        .and_then(|record| record["details"]["actual"].as_str())
        .and_then(|actual| actual.parse().ok())
        .expect("the probe reports the analysis's count")
}

/// The structural cases on the resolver `constructed`: each spoiled
/// configuration, paired, and the analysis bound one below the storefront's
/// count and at it, set in the selected policy and the capability's
/// `policyComparable` mirror alike, where the pre-policy check reads it.
pub(super) fn cases(constructed: &ConstructedResolver) -> Vec<Case> {
    let mut cases = Vec::new();
    for (id, check, decisions, spoil) in &SPOILED {
        let mut storefront = Storefront::new();
        spoil(&mut storefront.config);
        cases.push(Case {
            id,
            common: storefront.common(constructed),
            file: Side::Paired(storefront.file()),
            programmatic: Side::Paired(storefront.programmatic()),
            decisions,
            checks: std::slice::from_ref(check),
            relations: Vec::new(),
        });
    }
    let count = analysis_units(constructed);
    for (id, limit, checks) in [
        (
            "015-structural-analysis-units-exceeded",
            count - 1,
            &[WITHIN][..],
        ),
        ("015-structural-analysis-units-at-bound", count, &[][..]),
    ] {
        let bounded = Storefront::at(bound_at(Group::ConfigurationInput, UNITS, limit));
        cases.push(Case {
            id,
            common: bounded.common(constructed),
            file: Side::Paired(bounded.file()),
            programmatic: Side::Paired(bounded.programmatic()),
            decisions: &["015-039", "015-119"],
            checks,
            relations: Vec::new(),
        });
    }
    cases
}

#[cfg(test)]
mod tests {
    use super::super::tests::{findings, run_of};
    use super::*;
    use crate::construction::resolver::committed;

    /// Each spoiled configuration is refused for the one check its ID names,
    /// on both sides, with Shared evidence; the analysis's first-over case
    /// reports its bound one below the count it measures exactly, and its
    /// exact-bound case is checked (D15:1888, 3413).
    #[test]
    fn each_structural_case_is_refused_for_its_check() {
        for (id, check, _, _) in &SPOILED {
            let (_, done) = run_of(id);
            assert_eq!(done.len(), 2, "{id}");
            for (side, done) in done {
                assert_eq!(done.outcome["outcome"], "blocked", "{id}/{side}");
                assert!(
                    !done.outcome["resolutionEvidence"]["shared"].is_null(),
                    "{id}/{side}"
                );
                let checks: Vec<&Value> = findings(&done.outcome)
                    .into_iter()
                    .map(|finding| &finding["key"]["check"])
                    .collect();
                assert_eq!(checks, [*check], "{id}/{side}");
            }
        }
        let count = analysis_units(committed());
        let (_, done) = run_of("015-structural-analysis-units-exceeded");
        for (side, done) in done {
            let finding = findings(&done.outcome)[0];
            assert_eq!(finding["key"]["check"], WITHIN, "{side}");
            let details = &finding["details"];
            assert_eq!(details["resourceGroup"], "configurationInput", "{side}");
            assert_eq!(details["bound"], UNITS, "{side}");
            assert_eq!(details["limit"], (count - 1).to_string(), "{side}");
            assert_eq!(details["actual"], count.to_string(), "{side}");
            assert_eq!(details["actualRelation"], "exact", "{side}");
        }
        let (_, done) = run_of("015-structural-analysis-units-at-bound");
        for (side, done) in done {
            assert_eq!(done.outcome["outcome"], "checked", "{side}");
        }
    }
}
