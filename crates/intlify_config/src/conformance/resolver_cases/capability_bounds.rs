// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! The Resolver Cases of the `artifactAdmission` bounds under the
//! capability. Before any policy is admitted, the capability's
//! `policyComparable` values are the sole authority over the submitted
//! collection and the selected declaration's references (D15:1912). Each
//! bound has a case one below what the storefront counts and one at it, set
//! in the selected policy and the capability alike (D15:3411);
//! `maxSingleReferenceCanonicalBytes`, which bounds each policy reference and
//! each Target Profile reference, has a first-over case for each kind.
//!
//! A collection bound past its limit holds the metadata scan back, and with
//! it the bootstrap and every recheck, so its case reports its one check.
//! The bootstrap waits only on the `resourceLimits` reference's own bytes:
//! past a reference bound for any other reference, the policy is admitted at
//! the same value and rechecks every reference, so the case reports the
//! bound's check under the capability and its recheck (D15:1912).

use crate::artifacts::envelope::{envelope_of, ArtifactKind, Declaration, FormalMember};
use crate::construction::resolver::ConstructedResolver;
use crate::references::{PolicyReference, TargetProfileReference};
use crate::resolver::limits::Group;

use super::{bound_at, reference_value, tuple_of, Case, Side, Storefront, SELECTED, TARGETS};

/// A Target Profile identity whose reference is longer than every policy
/// reference the storefront declares.
const LONG_BROWSER: &str = "storefront-browser-hydration-client";

/// What the storefront submits and its selected declaration references, as
/// the `artifactAdmission` bounds count them: occurrences, and canonical
/// bytes of each artifact and each reference.
pub(super) struct Counts {
    pub(super) artifacts: u64,
    pub(super) policy_artifacts: u64,
    pub(super) target_profile_artifacts: u64,
    pub(super) references: u64,
    pub(super) largest_artifact: u64,
    pub(super) artifact_bytes: u64,
    pub(super) largest_policy_reference: u64,
    pub(super) largest_target_profile_reference: u64,
    pub(super) reference_bytes: u64,
}

/// `items` as a count.
fn count(items: usize) -> u64 {
    u64::try_from(items).expect("a storefront's count fits u64")
}

impl Counts {
    pub(super) fn of(storefront: &Storefront) -> Self {
        let members: Vec<FormalMember> = storefront
            .members
            .iter()
            .map(|member| FormalMember::new(member.clone()).expect("a member is formal"))
            .collect();
        let declared = |policy: bool| {
            count(
                members
                    .iter()
                    .filter(|member| {
                        matches!(member.declaration(), Declaration::Admitted(kind) if kind.is_policy() == policy)
                    })
                    .count(),
            )
        };
        let app = &storefront.config["profiles"][SELECTED];
        let policies: Vec<u64> = app["policies"]
            .as_object()
            .expect("the declaration names its policies")
            .values()
            .filter(|reference| !reference.is_null())
            .map(|reference| {
                serde_json::from_value::<PolicyReference>(reference.clone())
                    .expect("a policy reference reads")
                    .canonical_bytes()
            })
            .collect();
        let targets: Vec<u64> = app["targetProfiles"]
            .as_object()
            .expect("the declaration names its targets")
            .values()
            .map(|target| {
                serde_json::from_value::<TargetProfileReference>(target["profile"].clone())
                    .expect("a Target Profile reference reads")
                    .canonical_bytes()
            })
            .collect();
        let bytes: Vec<u64> = members.iter().map(FormalMember::canonical_bytes).collect();
        Self {
            artifacts: count(members.len()),
            policy_artifacts: declared(true),
            target_profile_artifacts: declared(false),
            references: count(policies.len() + targets.len()),
            largest_artifact: bytes.iter().copied().max().expect("a member is submitted"),
            artifact_bytes: bytes.iter().sum(),
            largest_policy_reference: policies.iter().copied().max().expect("a policy"),
            largest_target_profile_reference: targets.iter().copied().max().expect("a target"),
            reference_bytes: policies.iter().chain(&targets).sum(),
        }
    }
}

/// Rename the browser's Target Profile to `LONG_BROWSER`, so the browser's
/// reference is the longest the declaration holds.
pub(super) fn long_browser(storefront: &mut Storefront) {
    let (target, identity, _) = TARGETS[0];
    let member = storefront
        .members
        .iter_mut()
        .find(|member| member["body"]["identity"] == identity)
        .expect("the storefront submits the browser's Target Profile");
    let content = member["body"]["content"].clone();
    *member = envelope_of(ArtifactKind::TargetProfile, LONG_BROWSER, "1", content);
    let reference = reference_value(&tuple_of(member));
    storefront.config["profiles"][SELECTED]["targetProfiles"][target]["profile"] = reference;
}

/// One case: its ID, the bound it sets, its limit from what the storefront
/// counts, the checks its outcomes report, and whether the browser's Target
/// Profile has the long identity.
type Bounded = (
    &'static str,
    &'static str,
    fn(&Counts) -> u64,
    &'static [&'static str],
    bool,
);

/// The cases of the `artifactAdmission` bounds, each a first-over case and
/// an exact-bound case of its bound.
static BOUNDED: [Bounded; 17] = [
    (
        "015-capability-artifacts-exceeded",
        "maxArtifacts",
        |counts| counts.artifacts - 1,
        &["resource-policy.artifacts.within-capability"],
        false,
    ),
    (
        "015-capability-artifacts-at-bound",
        "maxArtifacts",
        |counts| counts.artifacts,
        &[],
        false,
    ),
    (
        "015-capability-policy-artifacts-exceeded",
        "maxPolicyArtifacts",
        |counts| counts.policy_artifacts - 1,
        &["resource-policy.policy-artifacts.within-capability"],
        false,
    ),
    (
        "015-capability-policy-artifacts-at-bound",
        "maxPolicyArtifacts",
        |counts| counts.policy_artifacts,
        &[],
        false,
    ),
    (
        "015-capability-target-profile-artifacts-exceeded",
        "maxTargetProfileArtifacts",
        |counts| counts.target_profile_artifacts - 1,
        &["resource-policy.target-profile-artifacts.within-capability"],
        false,
    ),
    (
        "015-capability-target-profile-artifacts-at-bound",
        "maxTargetProfileArtifacts",
        |counts| counts.target_profile_artifacts,
        &[],
        false,
    ),
    (
        "015-capability-references-exceeded",
        "maxArtifactReferences",
        |counts| counts.references - 1,
        &[
            "resource-policy.references.within-bound",
            "resource-policy.references.within-capability",
        ],
        false,
    ),
    (
        "015-capability-references-at-bound",
        "maxArtifactReferences",
        |counts| counts.references,
        &[],
        false,
    ),
    (
        "015-capability-artifact-exceeded",
        "maxSingleArtifactCanonicalBytes",
        |counts| counts.largest_artifact - 1,
        &["resource-policy.artifact.within-capability"],
        false,
    ),
    (
        "015-capability-artifact-at-bound",
        "maxSingleArtifactCanonicalBytes",
        |counts| counts.largest_artifact,
        &[],
        false,
    ),
    (
        "015-capability-artifact-bytes-exceeded",
        "maxTotalArtifactCanonicalBytes",
        |counts| counts.artifact_bytes - 1,
        &["resource-policy.artifact-bytes.within-capability"],
        false,
    ),
    (
        "015-capability-artifact-bytes-at-bound",
        "maxTotalArtifactCanonicalBytes",
        |counts| counts.artifact_bytes,
        &[],
        false,
    ),
    (
        "015-capability-policy-reference-exceeded",
        "maxSingleReferenceCanonicalBytes",
        |counts| counts.largest_policy_reference - 1,
        &[
            "resource-policy.policy-reference.within-bound",
            "resource-policy.policy-reference.within-capability",
        ],
        false,
    ),
    (
        "015-capability-target-profile-reference-exceeded",
        "maxSingleReferenceCanonicalBytes",
        |counts| counts.largest_target_profile_reference - 1,
        &[
            "resource-policy.target-profile-reference.within-bound",
            "resource-policy.target-profile-reference.within-capability",
        ],
        true,
    ),
    (
        "015-capability-reference-at-bound",
        "maxSingleReferenceCanonicalBytes",
        |counts| {
            counts
                .largest_policy_reference
                .max(counts.largest_target_profile_reference)
        },
        &[],
        false,
    ),
    (
        "015-capability-reference-bytes-exceeded",
        "maxTotalReferenceCanonicalBytes",
        |counts| counts.reference_bytes - 1,
        &[
            "resource-policy.reference-bytes.within-bound",
            "resource-policy.reference-bytes.within-capability",
        ],
        false,
    ),
    (
        "015-capability-reference-bytes-at-bound",
        "maxTotalReferenceCanonicalBytes",
        |counts| counts.reference_bytes,
        &[],
        false,
    ),
];

/// The storefront with the bound `name` at `value`, set in the selected
/// policy and the capability's `policyComparable` mirror alike, and with the
/// long browser identity when `long`.
fn bounded(name: &str, value: u64, long: bool) -> Storefront {
    let mut storefront = Storefront::at(bound_at(Group::ArtifactAdmission, name, value));
    if long {
        long_browser(&mut storefront);
    }
    storefront
}

/// The limit a case sets: what `limit` takes from the counts of the
/// storefront `build` makes with the bound at that very limit. The selected
/// policy's section spells each bound in decimal, so the policy's own bytes,
/// which the artifact bounds count, depend on how many digits the limit has;
/// the limit is found once those digits stop changing.
pub(super) fn settled(limit: fn(&Counts) -> u64, build: impl Fn(u64) -> Storefront) -> u64 {
    let mut value = limit(&Counts::of(&build(1)));
    for _ in 0..4 {
        let next = limit(&Counts::of(&build(value)));
        if next == value {
            return value;
        }
        value = next;
    }
    panic!("a limit settles within four counts");
}

/// The limit a case of the bound `name` sets, in the selected policy and the
/// capability alike.
fn limit_of(name: &str, limit: fn(&Counts) -> u64, long: bool) -> u64 {
    settled(limit, |value| bounded(name, value, long))
}

/// The `artifactAdmission` cases on the resolver `constructed`, each bound
/// set in the selected policy and the capability's `policyComparable` mirror
/// alike. A case that reports a recheck also shows the policy rechecking
/// every protected input (Decision 015-054).
pub(super) fn cases(constructed: &ConstructedResolver) -> Vec<Case> {
    BOUNDED
        .iter()
        .map(|&(id, name, limit, checks, long)| {
            let storefront = bounded(name, limit_of(name, limit, long), long);
            let decisions: &[&str] = if checks.len() > 1 {
                &["015-050", "015-054", "015-119"]
            } else {
                &["015-050", "015-119"]
            };
            Case {
                id,
                common: storefront.common(constructed),
                file: Side::Paired(storefront.file()),
                programmatic: Side::Paired(storefront.programmatic()),
                decisions,
                checks,
                relations: Vec::new(),
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::super::tests::{findings, run_of};
    use super::*;

    /// The policy reference a first-over case lets past the bound is longer
    /// than every Target Profile reference, and the long browser's reference
    /// longer than every policy reference, so each reference bound's case
    /// lets only its own kind past it.
    #[test]
    fn each_reference_case_lets_only_its_kind_past_the_bound() {
        let name = "maxSingleReferenceCanonicalBytes";
        let plain = Counts::of(&bounded(name, 1, false));
        assert!(plain.largest_policy_reference > plain.largest_target_profile_reference);
        let long = Counts::of(&bounded(name, 1, true));
        assert!(long.largest_target_profile_reference > long.largest_policy_reference);
        assert_eq!(
            long.largest_policy_reference,
            plain.largest_policy_reference
        );
    }

    /// Each first-over case is refused for its bound one past the limit,
    /// under the capability and, for a reference bound, under the admitted
    /// policy too; each exact-bound case is checked (D15:1912, 3411). Every
    /// count is exact but one artifact's bytes: its key stands for every
    /// body that shares it, so past the bound it reports the first-over
    /// witness, at least one past the limit (D15:2204).
    #[test]
    fn each_capability_case_reports_its_bound_one_past_the_limit() {
        for &(id, name, limit, checks, long) in &BOUNDED {
            let limit = limit_of(name, limit, long);
            let (_, done) = run_of(id);
            assert_eq!(done.len(), 2, "{id}");
            for (side, done) in done {
                let reported = findings(&done.outcome);
                let mut named: Vec<&str> = reported
                    .iter()
                    .filter_map(|finding| finding["key"]["check"].as_str())
                    .collect();
                named.sort_unstable();
                assert_eq!(named, checks, "{id}/{side}");
                let outcome = if checks.is_empty() {
                    "checked"
                } else {
                    "blocked"
                };
                assert_eq!(done.outcome["outcome"], outcome, "{id}/{side}");
                for finding in reported {
                    let details = &finding["details"];
                    assert_eq!(details["resourceGroup"], "artifactAdmission", "{id}");
                    assert_eq!(details["bound"], name, "{id}");
                    assert_eq!(details["limit"], limit.to_string(), "{id}");
                    assert_eq!(details["actual"], (limit + 1).to_string(), "{id}");
                    let relation = if name == "maxSingleArtifactCanonicalBytes" {
                        "at-least"
                    } else {
                        "exact"
                    };
                    assert_eq!(details["actualRelation"], relation, "{id}");
                }
            }
        }
    }
}
