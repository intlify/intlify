// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! The Resolver Cases of artifact reference resolution, Phase 9, which
//! admits the complete artifact collection into a duplicate-free set and
//! only then resolves each Policy and Target Profile reference exactly
//! (D15:2138).
//!
//! Each check has a case of each reason it reports. The collection gains a
//! Trust Policy no one references whose body 017 does not admit, a Glossary
//! Set under a schema revision 017 does not register, the trust policy
//! again, or a Glossary Set with the storefront's tuple but other content
//! (D15:1733, Decisions 015-040, 015-159, 015-177). The trust policy's
//! reference finds no candidate once the collection drops the trust policy,
//! finds a Glossary Set where the trust policy was, names another identity,
//! revision, or digest, asks for specification revision `"1"`, or names the
//! Glossary Set, a kind the trust role does not take (D15:1646, Decision
//! 015-136). The browser's Target Profile reference does likewise but for
//! its role's kind, which the configuration schema closes to
//! `target-profile`, so structural admission refuses any other and the
//! reference never reaches `role-kind-mismatch` (D15:2364); with the
//! server's Target Profile in the collection, a candidate of the same kind,
//! the reference finds no candidate only once both are gone, and both
//! targets' references report it. No reference reports
//! `specification-revision-mismatch`, which only the bootstrap reports
//! (D15:1735).
//!
//! Each case changes the collection or the selected declaration's
//! references, which both entries share or spell, so each is paired.

use serde_json::{json, Value};

use crate::artifacts::content::sample;
use crate::artifacts::envelope::{envelope_of, sealed, ArtifactKind};
use crate::construction::resolver::ConstructedResolver;

use super::{paired, reference_value, tuple_of, Case, Storefront, SELECTED};

/// The storefront's members a case changes or references: its trust
/// policy, its Glossary Set, and its browser's and server's Target
/// Profiles.
const TRUST: &str = "storefront-trust";
const GLOSSARY: &str = "storefront-glossary";
const BROWSER: &str = "storefront-browser";
const SERVER: &str = "storefront-server";

/// How a case changes the storefront.
type Change = fn(&mut Storefront);

/// Where the storefront's collection holds the member `identity`.
fn held(storefront: &Storefront, identity: &str) -> usize {
    storefront
        .members
        .iter()
        .position(|member| tuple_of(member).identity.as_str() == identity)
        .expect("the storefront holds the member")
}

/// Drop the member `identity` from the storefront's collection.
fn drop_member(storefront: &mut Storefront, identity: &str) {
    let at = held(storefront, identity);
    storefront.members.remove(at);
}

/// Put a Glossary Set with the identity `identity` where the collection
/// holds that member.
fn misfile(storefront: &mut Storefront, identity: &str) {
    let at = held(storefront, identity);
    storefront.members[at] = envelope_of(
        ArtifactKind::GlossarySet,
        identity,
        "1",
        sample(ArtifactKind::GlossarySet),
    );
}

/// The reference to the storefront's Glossary Set.
fn glossary(storefront: &Storefront) -> Value {
    reference_value(&tuple_of(&storefront.members[held(storefront, GLOSSARY)]))
}

/// The trust policy's reference in the selected declaration.
fn trust(storefront: &mut Storefront) -> &mut Value {
    &mut storefront.config["profiles"][SELECTED]["policies"]["trust"]
}

/// The browser's Target Profile reference in the selected declaration.
fn browser(storefront: &mut Storefront) -> &mut Value {
    &mut storefront.config["profiles"][SELECTED]["targetProfiles"]["browser"]["profile"]
}

/// A semantic digest no member has.
fn other_digest() -> Value {
    json!(format!("sha256:{}", "0".repeat(64)))
}

/// One case: its ID, the check its outcomes report, the decisions it shows,
/// and the change.
type Changed = (&'static str, &'static str, &'static [&'static str], Change);

/// The cases of each Phase 9 check, one of each reason, in the order of
/// their checks.
static CHANGED: [Changed; 17] = [
    (
        "015-artifact-member-envelope-invalid",
        "artifact.member.admissible",
        &["015-040"],
        |storefront| {
            let member = envelope_of(
                ArtifactKind::TrustPolicy,
                "storefront-unreferenced",
                "1",
                json!({ "authority": "untrusted" }),
            );
            storefront.members.push(member);
        },
    ),
    (
        "015-artifact-member-kind-unsupported",
        "artifact.member.admissible",
        &["015-040"],
        |storefront| {
            let mut member = envelope_of(
                ArtifactKind::GlossarySet,
                "storefront-unreferenced",
                "1",
                sample(ArtifactKind::GlossarySet),
            );
            member["schemaRevision"] = json!("1");
            storefront.members.push(sealed(member));
        },
    ),
    (
        "015-artifact-member-duplicate-envelope",
        "artifact.member.single-occurrence",
        &["015-040", "015-177"],
        |storefront| {
            let trust = storefront.members[held(storefront, TRUST)].clone();
            storefront.members.push(trust);
        },
    ),
    (
        "015-artifact-conflict-group-conflicting-content",
        "artifact.conflict-group.consistent-content",
        &["015-040", "015-159"],
        |storefront| {
            let member = envelope_of(
                ArtifactKind::GlossarySet,
                GLOSSARY,
                "1",
                json!({ "terms": [] }),
            );
            storefront.members.push(member);
        },
    ),
    (
        "015-artifact-policy-reference-not-found",
        "artifact.policy-reference.resolved",
        &["015-032", "015-136"],
        |storefront| drop_member(storefront, TRUST),
    ),
    (
        "015-artifact-policy-reference-kind-mismatch",
        "artifact.policy-reference.resolved",
        &["015-032", "015-136"],
        |storefront| misfile(storefront, TRUST),
    ),
    (
        "015-artifact-policy-reference-identity-mismatch",
        "artifact.policy-reference.resolved",
        &["015-032", "015-136"],
        |storefront| trust(storefront)["identity"] = json!("storefront-other"),
    ),
    (
        "015-artifact-policy-reference-revision-mismatch",
        "artifact.policy-reference.resolved",
        &["015-032", "015-136"],
        |storefront| trust(storefront)["revision"] = json!("2"),
    ),
    (
        "015-artifact-policy-reference-specification-revision-unsupported",
        "artifact.policy-reference.resolved",
        &["015-032", "015-136"],
        |storefront| trust(storefront)["specificationRevision"] = json!("1"),
    ),
    (
        "015-artifact-policy-reference-role-kind-mismatch",
        "artifact.policy-reference.resolved",
        &["015-032", "015-136"],
        |storefront| *trust(storefront) = glossary(storefront),
    ),
    (
        "015-artifact-policy-reference-digest-mismatch",
        "artifact.policy-reference.resolved",
        &["015-032", "015-136"],
        |storefront| trust(storefront)["semanticDigest"] = other_digest(),
    ),
    (
        "015-artifact-target-profile-reference-not-found",
        "artifact.target-profile-reference.resolved",
        &["015-136"],
        |storefront| {
            drop_member(storefront, BROWSER);
            drop_member(storefront, SERVER);
        },
    ),
    (
        "015-artifact-target-profile-reference-kind-mismatch",
        "artifact.target-profile-reference.resolved",
        &["015-136"],
        |storefront| misfile(storefront, BROWSER),
    ),
    (
        "015-artifact-target-profile-reference-identity-mismatch",
        "artifact.target-profile-reference.resolved",
        &["015-136"],
        |storefront| browser(storefront)["identity"] = json!("storefront-other"),
    ),
    (
        "015-artifact-target-profile-reference-revision-mismatch",
        "artifact.target-profile-reference.resolved",
        &["015-136"],
        |storefront| browser(storefront)["revision"] = json!("2"),
    ),
    (
        "015-artifact-target-profile-reference-specification-revision-unsupported",
        "artifact.target-profile-reference.resolved",
        &["015-136"],
        |storefront| browser(storefront)["specificationRevision"] = json!("1"),
    ),
    (
        "015-artifact-target-profile-reference-digest-mismatch",
        "artifact.target-profile-reference.resolved",
        &["015-136"],
        |storefront| browser(storefront)["semanticDigest"] = other_digest(),
    ),
];

/// The artifact reference cases on the resolver `constructed`: each
/// check's refusals.
pub(super) fn cases(constructed: &ConstructedResolver) -> Vec<Case> {
    CHANGED
        .iter()
        .map(|(id, check, decisions, change)| {
            let mut storefront = Storefront::new();
            change(&mut storefront);
            paired(
                constructed,
                id,
                &storefront,
                decisions,
                std::slice::from_ref(check),
            )
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::super::tests::{findings, run_of};
    use super::*;

    /// Each case's refusal, in the order of [`CHANGED`]: its ID, its
    /// Findings' code and reason, and how many it reports, one but for the
    /// Target Profile reference that finds no candidate, which both
    /// targets report.
    static REFUSALS: [(&str, &str, &str, usize); 17] = [
        (
            "015-artifact-member-envelope-invalid",
            "project-profile-artifact-collection-not-admitted",
            "envelope-invalid",
            1,
        ),
        (
            "015-artifact-member-kind-unsupported",
            "project-profile-artifact-collection-not-admitted",
            "kind-unsupported",
            1,
        ),
        (
            "015-artifact-member-duplicate-envelope",
            "project-profile-artifact-collection-not-admitted",
            "duplicate-envelope",
            1,
        ),
        (
            "015-artifact-conflict-group-conflicting-content",
            "project-profile-artifact-collection-not-admitted",
            "conflicting-content",
            1,
        ),
        (
            "015-artifact-policy-reference-not-found",
            "project-profile-artifact-reference-not-admitted",
            "not-found",
            1,
        ),
        (
            "015-artifact-policy-reference-kind-mismatch",
            "project-profile-artifact-reference-not-admitted",
            "kind-mismatch",
            1,
        ),
        (
            "015-artifact-policy-reference-identity-mismatch",
            "project-profile-artifact-reference-not-admitted",
            "identity-mismatch",
            1,
        ),
        (
            "015-artifact-policy-reference-revision-mismatch",
            "project-profile-artifact-reference-not-admitted",
            "revision-mismatch",
            1,
        ),
        (
            "015-artifact-policy-reference-specification-revision-unsupported",
            "project-profile-artifact-reference-not-admitted",
            "specification-revision-unsupported",
            1,
        ),
        (
            "015-artifact-policy-reference-role-kind-mismatch",
            "project-profile-artifact-reference-not-admitted",
            "role-kind-mismatch",
            1,
        ),
        (
            "015-artifact-policy-reference-digest-mismatch",
            "project-profile-artifact-reference-not-admitted",
            "digest-mismatch",
            1,
        ),
        (
            "015-artifact-target-profile-reference-not-found",
            "project-profile-artifact-reference-not-admitted",
            "not-found",
            2,
        ),
        (
            "015-artifact-target-profile-reference-kind-mismatch",
            "project-profile-artifact-reference-not-admitted",
            "kind-mismatch",
            1,
        ),
        (
            "015-artifact-target-profile-reference-identity-mismatch",
            "project-profile-artifact-reference-not-admitted",
            "identity-mismatch",
            1,
        ),
        (
            "015-artifact-target-profile-reference-revision-mismatch",
            "project-profile-artifact-reference-not-admitted",
            "revision-mismatch",
            1,
        ),
        (
            "015-artifact-target-profile-reference-specification-revision-unsupported",
            "project-profile-artifact-reference-not-admitted",
            "specification-revision-unsupported",
            1,
        ),
        (
            "015-artifact-target-profile-reference-digest-mismatch",
            "project-profile-artifact-reference-not-admitted",
            "digest-mismatch",
            1,
        ),
    ];

    /// Each case is blocked on both sides by its check alone, with the code
    /// and reason of its change (D15:1646, 1733, 2337, Decision 015-136).
    #[test]
    fn each_case_is_refused_with_its_reason() {
        for ((id, check, _, _), (refused, code, reason, count)) in CHANGED.iter().zip(&REFUSALS) {
            assert_eq!(id, refused);
            let (_, done) = run_of(id);
            assert_eq!(done.len(), 2, "{id}");
            for (side, done) in done {
                assert_eq!(done.outcome["outcome"], "blocked", "{id}/{side}");
                let reported = findings(&done.outcome);
                assert_eq!(reported.len(), *count, "{id}/{side}");
                for finding in reported {
                    assert_eq!(finding["key"]["check"], *check, "{id}/{side}");
                    assert_eq!(finding["key"]["code"], *code, "{id}/{side}");
                    assert_eq!(finding["details"]["reason"], *reason, "{id}/{side}");
                }
            }
        }
    }
}
