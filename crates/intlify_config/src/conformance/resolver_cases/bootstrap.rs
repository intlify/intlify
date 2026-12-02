// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! The Resolver Cases of the Bootstrap Resource Policy Candidate Admission,
//! each check of the selected `resourceLimits` reference in its order: the
//! metadata scan, candidate selection, the chosen candidate's envelope
//! depth, decoded allocation, and validation work, its body admission, and
//! the comparison with the capability (D15:1694-1711).
//!
//! Each `bootstrapOnly.artifactBootstrap` bound has a case one below what
//! the bootstrap counts and one at it, set in the capability alone (D15:3413,
//! Decision 015-164), past the bound with its root-scoped at-least witness
//! (Decision 015-061). Candidate selection has a case for each reason it
//! rejects the reference with: the reference's own kind and specification
//! revision, a conflicting or duplicate member in its group, and each
//! mismatch tier down to no related candidate (Decisions 015-103, 015-111).
//! Body admission has a case for each of its four reasons, and the
//! comparison one for a policy that needs more than the capability allows
//! (D15:1776). Every case changes the configuration or the common inputs
//! both entries share, so each is paired.

use serde_json::{json, Value};

use crate::artifacts::envelope::{envelope_of, sealed, ArtifactKind, FormalMember};
use crate::construction::resolver::ConstructedResolver;
use crate::resolver::bootstrap::work::{
    decoded_allocation_bytes, envelope_depth, metadata_scan_units, validation_work_units, WorkBound,
};
use crate::resolver::limits::{Group, SECTION};

use super::{bound_at, limits, tuple_of, Case, Side, Storefront, LIMITS, RECORDS, SELECTED};

/// Each `artifactBootstrap` bound's cases: the bound, the first-over and
/// exact-bound cases' IDs, and the check the first-over case is refused for.
type Work = (
    WorkBound,
    &'static str,
    &'static str,
    &'static [&'static str],
);

/// The `artifactBootstrap` cases, in 015's order of the checks.
static WORK: [Work; 4] = [
    (
        WorkBound::MetadataScan,
        "015-bootstrap-metadata-scan-exceeded",
        "015-bootstrap-metadata-scan-at-bound",
        &["resource-policy.resource-limits.within-metadata-scan"],
    ),
    (
        WorkBound::EnvelopeDepth,
        "015-bootstrap-envelope-depth-exceeded",
        "015-bootstrap-envelope-depth-at-bound",
        &["resource-policy.resource-limits.within-envelope-depth"],
    ),
    (
        WorkBound::DecodedAllocation,
        "015-bootstrap-decoded-allocation-exceeded",
        "015-bootstrap-decoded-allocation-at-bound",
        &["resource-policy.resource-limits.within-decoded-allocation"],
    ),
    (
        WorkBound::ValidationWork,
        "015-bootstrap-validation-work-exceeded",
        "015-bootstrap-validation-work-at-bound",
        &["resource-policy.resource-limits.within-validation-work"],
    ),
];

/// What the bootstrap counts of the storefront under `bound`: the metadata
/// scan reads every member's tuple fields, and the other three measure the
/// selected policy, the chosen candidate (D15:1852).
fn work_count(storefront: &Storefront, bound: WorkBound) -> u64 {
    let selected = &storefront.members[0];
    let content = selected["body"]["content"]
        .as_object()
        .expect("the selected policy has its content");
    match bound {
        WorkBound::MetadataScan => {
            let members: Vec<FormalMember> = storefront
                .members
                .iter()
                .map(|member| FormalMember::new(member.clone()).expect("a member is formal"))
                .collect();
            metadata_scan_units(&members)
        }
        WorkBound::EnvelopeDepth => envelope_depth(selected),
        WorkBound::DecodedAllocation => decoded_allocation_bytes(content),
        WorkBound::ValidationWork => validation_work_units(content),
    }
}

/// The selected declaration's `resourceLimits` reference.
fn reference(storefront: &mut Storefront) -> &mut Value {
    &mut storefront.config["profiles"][SELECTED]["policies"]["resourceLimits"]
}

/// A Resource Limit Policy of the selected one's kind, identity, and
/// revisions whose body differs: its shared diagnostic domain has one record
/// less room.
fn other_policy() -> Value {
    let section = bound_at(Group::DiagnosticsShared, "maxRecords", RECORDS - 1).section();
    envelope_of(
        ArtifactKind::ResourceLimitPolicy,
        LIMITS,
        "1",
        json!({ SECTION: section }),
    )
}

/// The storefront whose selected policy holds `content` instead, which its
/// reference and the Verification Input's pin follow.
fn holding(storefront: &mut Storefront, content: Value) {
    storefront.members[0] = envelope_of(ArtifactKind::ResourceLimitPolicy, LIMITS, "1", content);
    storefront.pin_policy();
}

/// How a case changes the storefront.
type Change = fn(&mut Storefront);

/// One case of candidate selection or body admission: its ID, the check it
/// is refused for, the Finding code and reason it shows, the decisions it
/// shows, and how it changes the storefront.
type Refused = (
    &'static str,
    &'static str,
    &'static str,
    &'static str,
    &'static [&'static str],
    Change,
);

const CANDIDATE: &str = "resource-policy.resource-limits.bootstrap-candidate";
const BODY: &str = "resource-policy.resource-limits.candidate-body";
const REFERENCE: &str = "project-profile-artifact-reference-not-admitted";
const COLLECTION: &str = "project-profile-artifact-collection-not-admitted";
const POLICY: &str = "project-profile-resource-policy-not-admitted";

/// The cases candidate selection and body admission refuse, in the order of
/// 015's closed decision (D15:1694-1711).
static REFUSED: [Refused; 14] = [
    (
        "015-bootstrap-role-kind-mismatch",
        CANDIDATE,
        REFERENCE,
        "role-kind-mismatch",
        &["015-054", "015-103", "015-111", "015-136"],
        |storefront| reference(storefront)["kind"] = json!("trust-policy"),
    ),
    (
        "015-bootstrap-specification-revision-unsupported",
        CANDIDATE,
        REFERENCE,
        "specification-revision-unsupported",
        &["015-054", "015-103", "015-111"],
        |storefront| reference(storefront)["specificationRevision"] = json!("1"),
    ),
    (
        "015-bootstrap-conflicting-content",
        CANDIDATE,
        COLLECTION,
        "conflicting-content",
        &["015-054", "015-088", "015-103", "015-111"],
        |storefront| storefront.members.push(other_policy()),
    ),
    (
        "015-bootstrap-duplicate-envelope",
        CANDIDATE,
        COLLECTION,
        "duplicate-envelope",
        &["015-054", "015-088", "015-103", "015-111"],
        |storefront| {
            let duplicate = storefront.members[0].clone();
            storefront.members.push(duplicate);
        },
    ),
    (
        "015-bootstrap-digest-mismatch",
        CANDIDATE,
        REFERENCE,
        "digest-mismatch",
        &["015-054", "015-103", "015-111"],
        |storefront| {
            let digest = tuple_of(&other_policy()).semantic_digest;
            reference(storefront)["semanticDigest"] = json!(digest.as_str());
        },
    ),
    (
        "015-bootstrap-specification-revision-mismatch",
        CANDIDATE,
        REFERENCE,
        "specification-revision-mismatch",
        &["015-054", "015-103", "015-111", "015-163"],
        |storefront| {
            let mut member = storefront.members[0].clone();
            member["specification"]["revision"] = json!("1");
            storefront.members[0] = sealed(member);
        },
    ),
    (
        "015-bootstrap-revision-mismatch",
        CANDIDATE,
        REFERENCE,
        "revision-mismatch",
        &["015-054", "015-103", "015-111"],
        |storefront| reference(storefront)["revision"] = json!("2"),
    ),
    (
        "015-bootstrap-kind-mismatch",
        CANDIDATE,
        REFERENCE,
        "kind-mismatch",
        &["015-054", "015-103", "015-111"],
        |storefront| reference(storefront)["identity"] = json!("storefront-trust"),
    ),
    (
        "015-bootstrap-identity-mismatch",
        CANDIDATE,
        REFERENCE,
        "identity-mismatch",
        &["015-054", "015-103", "015-111"],
        |storefront| reference(storefront)["identity"] = json!("storefront-other"),
    ),
    (
        "015-bootstrap-not-found",
        CANDIDATE,
        REFERENCE,
        "not-found",
        &["015-054", "015-103", "015-111"],
        |storefront| {
            storefront.members.remove(0);
        },
    ),
    (
        "015-bootstrap-body-integrity-invalid",
        BODY,
        POLICY,
        "body-integrity-invalid",
        &["015-103", "015-111", "015-118", "015-120"],
        |storefront| {
            let pinned = tuple_of(&other_policy());
            storefront.pin(&pinned);
        },
    ),
    (
        "015-bootstrap-body-schema-invalid",
        BODY,
        POLICY,
        "body-schema-invalid",
        &["015-103", "015-111", "015-118"],
        |storefront| holding(storefront, json!({ "extra": true })),
    ),
    (
        "015-bootstrap-resolution-missing",
        BODY,
        POLICY,
        "project-profile-resolution-missing",
        &["015-041", "015-103", "015-111"],
        |storefront| holding(storefront, json!({})),
    ),
    (
        "015-bootstrap-resolution-invalid",
        BODY,
        POLICY,
        "project-profile-resolution-invalid",
        &["015-041", "015-103", "015-111"],
        |storefront| holding(storefront, json!({ SECTION: {} })),
    ),
];

/// The comparison's case: a policy that needs one more artifact than the
/// capability's `policyComparable` allows.
const INCOMPATIBLE: &str = "015-bootstrap-capability-incompatible";

/// A paired case of `storefront`.
fn paired(
    constructed: &ConstructedResolver,
    id: &'static str,
    storefront: &Storefront,
    decisions: &'static [&'static str],
    checks: &'static [&'static str],
) -> Case {
    Case {
        id,
        common: storefront.common(constructed),
        file: Side::Paired(storefront.file()),
        programmatic: Side::Paired(storefront.programmatic()),
        decisions,
        checks,
        relations: Vec::new(),
    }
}

/// The bootstrap cases on the resolver `constructed`.
pub(super) fn cases(constructed: &ConstructedResolver) -> Vec<Case> {
    let mut cases = Vec::new();
    for &(bound, exceeded, at_bound, checks) in &WORK {
        let count = work_count(&Storefront::new(), bound);
        let name = bound.id().name;
        for (id, limit, checks) in [(exceeded, count - 1, checks), (at_bound, count, &[][..])] {
            let storefront = Storefront::new().with_bootstrap("artifactBootstrap", name, limit);
            cases.push(paired(
                constructed,
                id,
                &storefront,
                &["015-061", "015-145", "015-164"],
                checks,
            ));
        }
    }
    for (id, check, _, _, decisions, change) in &REFUSED {
        let mut storefront = Storefront::new();
        change(&mut storefront);
        cases.push(paired(
            constructed,
            id,
            &storefront,
            decisions,
            std::slice::from_ref(check),
        ));
    }
    let needs_more = bound_at(Group::ArtifactAdmission, "maxArtifacts", RECORDS + 1);
    cases.push(paired(
        constructed,
        INCOMPATIBLE,
        &Storefront::split(&needs_more, limits()),
        &["015-101", "015-110"],
        &["resource-policy.resource-limits.compatible"],
    ));
    cases
}

#[cfg(test)]
mod tests {
    use super::super::tests::{findings, run_of};
    use super::*;

    /// The checks a case's outcome on `side` reports, and the outcome.
    fn reported(outcome: &Value) -> Vec<&str> {
        findings(outcome)
            .into_iter()
            .filter_map(|finding| finding["key"]["check"].as_str())
            .collect()
    }

    /// Each work bound's first-over case is refused for its bound one past
    /// the limit, counted exactly before the work it protects, and its
    /// exact-bound case is checked (D15:1852, 3413).
    #[test]
    fn each_work_case_reports_its_bound_one_past_the_limit() {
        for &(bound, exceeded, at_bound, checks) in &WORK {
            let count = work_count(&Storefront::new(), bound);
            let (_, done) = run_of(exceeded);
            for (side, done) in done {
                assert_eq!(reported(&done.outcome), checks, "{exceeded}/{side}");
                let finding = findings(&done.outcome)[0];
                assert_eq!(
                    finding["key"]["code"], "project-profile-bootstrap-limit-exceeded",
                    "{exceeded}"
                );
                let details = &finding["details"];
                let path = format!("bootstrapOnly.artifactBootstrap.{}", bound.id().name);
                assert_eq!(details["bound"], path.as_str(), "{exceeded}");
                assert_eq!(details["limit"], (count - 1).to_string(), "{exceeded}");
                assert_eq!(details["actual"], count.to_string(), "{exceeded}");
                assert_eq!(details["actualRelation"], "exact", "{exceeded}");
            }
            let (_, done) = run_of(at_bound);
            for (side, done) in done {
                assert_eq!(done.outcome["outcome"], "checked", "{at_bound}/{side}");
            }
        }
    }

    /// Each case candidate selection or body admission refuses reports its
    /// one check with the code and reason of its step of 015's closed
    /// decision, on both sides (D15:1694-1711, Decision 015-111).
    #[test]
    fn each_refused_case_shows_its_code_and_reason() {
        for &(id, check, code, reason, _, _) in &REFUSED {
            let (_, done) = run_of(id);
            assert_eq!(done.len(), 2, "{id}");
            for (side, done) in done {
                assert_eq!(done.outcome["outcome"], "blocked", "{id}/{side}");
                assert_eq!(reported(&done.outcome), [check], "{id}/{side}");
                let key = &findings(&done.outcome)[0]["key"];
                assert_eq!(key["code"], code, "{id}/{side}");
                assert_eq!(key["reason"], reason, "{id}/{side}");
            }
        }
    }

    /// A policy that needs one artifact more than the capability's
    /// `policyComparable` allows is admitted and then refused as
    /// incompatible, beside the bound it needs more of (D15:1776).
    #[test]
    fn a_policy_needing_more_than_the_capability_is_incompatible() {
        let (_, done) = run_of(INCOMPATIBLE);
        for (side, done) in done {
            assert_eq!(
                reported(&done.outcome),
                ["resource-policy.resource-limits.compatible"],
                "{side}"
            );
            let details = &findings(&done.outcome)[0]["details"];
            assert_eq!(details["resourceGroup"], "artifactAdmission", "{side}");
            assert_eq!(details["bound"], "maxArtifacts", "{side}");
            assert_eq!(details["required"], (RECORDS + 1).to_string(), "{side}");
            assert_eq!(details["available"], RECORDS.to_string(), "{side}");
        }
    }
}
