// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! The Resolver Cases of the admitted policy's rechecks. Once the selected
//! Resource Limit Policy is admitted and compatible with the capability, it
//! is the final authority: it rechecks what entry admission, structural
//! analysis, and profile selection measured under the capability's
//! `policyComparable`, and every `artifactAdmission` bound (D15:1677, 1912;
//! Decision 015-054). Each recheck has a case whose policy alone sets the
//! bound one below what the storefront counts, the capability keeping the
//! scenario's room (D15:3406); the cases that set a bound in the policy and
//! the capability alike at the count are its exact-bound cases.
//!
//! A declared Profile ID and a string selector are rechecked independently,
//! but the selector names a declaration, so past the bound for the selector
//! the selected declaration's key is past it too, and that case reports
//! both (D15:1887). `maxProfiles` needs one declaration, so its case adds a
//! second and lets the policy allow one.

use serde_json::{json, Value};

use crate::construction::resolver::ConstructedResolver;
use crate::input_limits::ValueCounts;
use crate::resolver::limits::Group;

use super::capability_bounds::{long_browser, settled, Counts};
use super::selection::{declare_second, selecting};
use super::structural::analysis_units;
use super::{bound_at, counts, limits, Case, Side, Storefront, SELECTED};

/// What the storefront's configuration measures under the capability.
struct Measures {
    value: ValueCounts,
    units: u64,
}

/// How a recheck's case shapes the storefront around its bound.
#[derive(Clone, Copy)]
enum Shape {
    /// The storefront as it is.
    Plain,
    /// A second declaration, `admin`, besides the selected `app`.
    Second,
    /// No selector: one declaration needs none.
    Unselected,
}

/// The bytes of the selected Profile ID, which the selector names.
fn selected_bytes() -> u64 {
    u64::try_from(SELECTED.len()).expect("a Profile ID's length fits u64")
}

/// One recheck of a `configurationInput` bound: its case's ID, the bound,
/// the checks its outcomes report, the policy's limit from what the
/// configuration measures, and the storefront's shape.
type Configured = (
    &'static str,
    &'static str,
    &'static [&'static str],
    fn(&Measures) -> u64,
    Shape,
);

/// The `configurationInput` rechecks, in 015's order of the bounds.
static CONFIGURED: [Configured; 9] = [
    (
        "015-recheck-root-nodes-exceeded",
        "maxNodes",
        &["resource-policy.root-nodes.within-bound"],
        |measures| measures.value.nodes - 1,
        Shape::Plain,
    ),
    (
        "015-recheck-root-depth-exceeded",
        "maxDepth",
        &["resource-policy.root-depth.within-bound"],
        |measures| measures.value.depth - 1,
        Shape::Plain,
    ),
    (
        "015-recheck-root-collection-entries-exceeded",
        "maxCollectionEntries",
        &["resource-policy.root-collection-entries.within-bound"],
        |measures| measures.value.collection_entries - 1,
        Shape::Plain,
    ),
    (
        "015-recheck-root-string-bytes-exceeded",
        "maxTotalStringBytes",
        &["resource-policy.root-string-bytes.within-bound"],
        |measures| measures.value.total_string_bytes - 1,
        Shape::Plain,
    ),
    (
        "015-recheck-root-longest-string-exceeded",
        "maxSingleStringBytes",
        &["resource-policy.root-longest-string.within-bound"],
        |measures| measures.value.single_string_bytes - 1,
        Shape::Plain,
    ),
    (
        "015-recheck-profiles-exceeded",
        "maxProfiles",
        &["resource-policy.profiles.within-bound"],
        |_| 1,
        Shape::Second,
    ),
    (
        "015-recheck-profile-id-exceeded",
        "maxProfileIdBytes",
        &["resource-policy.profile-id.within-bound"],
        |_| selected_bytes() - 1,
        Shape::Unselected,
    ),
    (
        "015-recheck-selector-exceeded",
        "maxProfileIdBytes",
        &[
            "resource-policy.profile-id.within-bound",
            "resource-policy.selector.within-bound",
        ],
        |_| selected_bytes() - 1,
        Shape::Plain,
    ),
    (
        "015-recheck-structural-analysis-exceeded",
        "maxStructuralAnalysisUnits",
        &["resource-policy.structural-analysis.within-bound"],
        |measures| measures.units - 1,
        Shape::Plain,
    ),
];

/// One recheck of an `artifactAdmission` bound: its case's ID, the bound,
/// the check its outcomes report, the policy's limit from what the
/// storefront counts, and whether the browser's Target Profile has the long
/// identity.
type Admitted = (
    &'static str,
    &'static str,
    &'static [&'static str],
    fn(&Counts) -> u64,
    bool,
);

/// The `artifactAdmission` rechecks, in 015's order of the bounds.
static ADMITTED: [Admitted; 9] = [
    (
        "015-recheck-artifacts-exceeded",
        "maxArtifacts",
        &["resource-policy.artifacts.within-bound"],
        |counts| counts.artifacts - 1,
        false,
    ),
    (
        "015-recheck-policy-artifacts-exceeded",
        "maxPolicyArtifacts",
        &["resource-policy.policy-artifacts.within-bound"],
        |counts| counts.policy_artifacts - 1,
        false,
    ),
    (
        "015-recheck-target-profile-artifacts-exceeded",
        "maxTargetProfileArtifacts",
        &["resource-policy.target-profile-artifacts.within-bound"],
        |counts| counts.target_profile_artifacts - 1,
        false,
    ),
    (
        "015-recheck-references-exceeded",
        "maxArtifactReferences",
        &["resource-policy.references.within-bound"],
        |counts| counts.references - 1,
        false,
    ),
    (
        "015-recheck-artifact-exceeded",
        "maxSingleArtifactCanonicalBytes",
        &["resource-policy.artifact.within-bound"],
        |counts| counts.largest_artifact - 1,
        false,
    ),
    (
        "015-recheck-artifact-bytes-exceeded",
        "maxTotalArtifactCanonicalBytes",
        &["resource-policy.artifact-bytes.within-bound"],
        |counts| counts.artifact_bytes - 1,
        false,
    ),
    (
        "015-recheck-policy-reference-exceeded",
        "maxSingleReferenceCanonicalBytes",
        &["resource-policy.policy-reference.within-bound"],
        |counts| counts.largest_policy_reference - 1,
        false,
    ),
    (
        "015-recheck-target-profile-reference-exceeded",
        "maxSingleReferenceCanonicalBytes",
        &["resource-policy.target-profile-reference.within-bound"],
        |counts| counts.largest_target_profile_reference - 1,
        true,
    ),
    (
        "015-recheck-reference-bytes-exceeded",
        "maxTotalReferenceCanonicalBytes",
        &["resource-policy.reference-bytes.within-bound"],
        |counts| counts.reference_bytes - 1,
        false,
    ),
];

/// The storefront whose selected policy alone sets the bound `name` of
/// `group` to `value`, the capability keeping the scenario's room.
fn rechecked(group: Group, name: &str, value: u64) -> Storefront {
    Storefront::split(&bound_at(group, name, value), limits())
}

/// The storefront whose policy alone sets the `artifactAdmission` bound
/// `name` to `value`, with the long browser identity when `long`.
fn admitted(name: &str, value: u64, long: bool) -> Storefront {
    let mut storefront = rechecked(Group::ArtifactAdmission, name, value);
    if long {
        long_browser(&mut storefront);
    }
    storefront
}

/// The limit an `artifactAdmission` recheck's case sets in its policy.
fn admitted_limit(name: &str, limit: fn(&Counts) -> u64, long: bool) -> u64 {
    settled(limit, |value| admitted(name, value, long))
}

/// What the storefront's configuration measures, which no policy changes.
fn measures(constructed: &ConstructedResolver) -> Measures {
    Measures {
        value: counts(&Storefront::new().bytes()).value,
        units: analysis_units(constructed),
    }
}

/// A paired case of `storefront`, its entries' selectors reported as
/// `selector` when given.
fn paired(
    constructed: &ConstructedResolver,
    id: &'static str,
    storefront: &Storefront,
    selector: Option<&Value>,
    checks: &'static [&'static str],
) -> Case {
    let entry = |entry: Value| match selector {
        Some(report) => selecting(entry, report),
        None => entry,
    };
    let decisions: &[&str] = if checks.iter().any(|check| check.contains("selector")) {
        &["015-050", "015-054", "015-091"]
    } else {
        &["015-050", "015-054"]
    };
    Case {
        id,
        common: storefront.common(constructed),
        file: Side::Paired(entry(storefront.file())),
        programmatic: Side::Paired(entry(storefront.programmatic())),
        decisions,
        checks,
        relations: Vec::new(),
    }
}

/// The recheck cases on the resolver `constructed`.
pub(super) fn cases(constructed: &ConstructedResolver) -> Vec<Case> {
    let measured = measures(constructed);
    let absent = json!({ "report": "absent" });
    let mut cases = Vec::new();
    for &(id, name, checks, limit, shape) in &CONFIGURED {
        let mut storefront = rechecked(Group::ConfigurationInput, name, limit(&measured));
        if let Shape::Second = shape {
            declare_second(&mut storefront);
        }
        let selector = matches!(shape, Shape::Unselected).then_some(&absent);
        cases.push(paired(constructed, id, &storefront, selector, checks));
    }
    for &(id, name, checks, limit, long) in &ADMITTED {
        let storefront = admitted(name, admitted_limit(name, limit, long), long);
        cases.push(paired(constructed, id, &storefront, None, checks));
    }
    cases
}

#[cfg(test)]
mod tests {
    use super::super::tests::{findings, run_of};
    use super::*;
    use crate::construction::resolver::committed;

    /// What a recheck past its bound reports of the count: exact, but where
    /// one key stands for several values, the first-over witness, at least
    /// one past the limit: one artifact's bodies, the materialized root's
    /// strings under its longest, and the selector (D15:2204).
    fn relation(check: &str) -> &'static str {
        match check {
            "resource-policy.artifact.within-bound"
            | "resource-policy.root-longest-string.within-bound"
            | "resource-policy.selector.within-bound" => "at-least",
            _ => "exact",
        }
    }

    /// Each recheck's case is refused by the admitted policy alone, for its
    /// bound one past the policy's limit; the capability's room lets every
    /// check under `policyComparable` hold, so no Finding of theirs appears
    /// (D15:1677, 1912, 3406).
    #[test]
    fn each_recheck_case_is_refused_under_the_policy_alone() {
        let measured = measures(committed());
        let configured = CONFIGURED.iter().map(|&(id, name, checks, limit, _)| {
            (id, "configurationInput", name, checks, limit(&measured))
        });
        let admitted = ADMITTED.iter().map(|&(id, name, checks, limit, long)| {
            let limit = admitted_limit(name, limit, long);
            (id, "artifactAdmission", name, checks, limit)
        });
        for (id, group, name, checks, limit) in configured.chain(admitted) {
            let (_, done) = run_of(id);
            assert_eq!(done.len(), 2, "{id}");
            for (side, done) in done {
                assert_eq!(done.outcome["outcome"], "blocked", "{id}/{side}");
                let reported = findings(&done.outcome);
                let mut named: Vec<&str> = reported
                    .iter()
                    .filter_map(|finding| finding["key"]["check"].as_str())
                    .collect();
                named.sort_unstable();
                assert_eq!(named, checks, "{id}/{side}");
                for finding in reported {
                    let check = finding["key"]["check"].as_str().unwrap_or_default();
                    let details = &finding["details"];
                    assert_eq!(details["resourceGroup"], group, "{id}");
                    assert_eq!(details["bound"], name, "{id}");
                    assert_eq!(details["limit"], limit.to_string(), "{id}");
                    assert_eq!(details["actual"], (limit + 1).to_string(), "{id}");
                    assert_eq!(details["actualRelation"], relation(check), "{id}");
                }
            }
        }
    }
}
