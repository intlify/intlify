// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! The Resolver Cases of the selected policy's bootstrap beside other
//! declarations and members, of its body's bound values, and of the
//! collection's members and a reference's revision label.
//!
//! The bootstrap reads only the selected declaration's reference: another
//! declaration's reference to the submitted policy admits nothing. A
//! duplicate of an invalid selected policy is a duplicate before its body is
//! read, and two candidates of one mismatch tier are both related Evidence in
//! their order, whatever order the collection submits them in. The metadata
//! scan stops at a member's first absent tuple field, and its bound counts
//! what it read; the validation work of a body without the section is
//! counted before the body is admitted.
//!
//! A bound of the selected policy's section that is no canonical decimal
//! string within the range, or that is missing, leaves the policy not
//! admitted, and no default stands in for it; a bound past the capability's
//! is incompatible, and the largest representable bound is admitted.
//!
//! The collection's members of an unknown kind, of no envelope, and with
//! another content under a tuple are each refused, whatever order they are
//! submitted in, and no reference is resolved before the collection is
//! admitted. A reference whose revision is a label binds the member of that
//! revision and no newer one, and without it finds no candidate.
//!
//! Each case changes the configuration both entries spell or the common
//! inputs both share, so each is paired.

use serde_json::{json, Value};

use crate::artifacts::content::sample;
use crate::artifacts::envelope::{envelope_of, sealed, ArtifactKind, FormalMember};
use crate::construction::resolver::ConstructedResolver;
use crate::resolver::bootstrap::work::{metadata_scan_units, validation_work_units};
use crate::resolver::limits::{Group, SECTION};

use super::super::case::RelationKind::{InvocationNotStale, MaterializedInputEqual};
use super::bootstrap::holding;
use super::references::held;
use super::relations::{related, OTHER_PROFILE};
use super::selection::declare_second;
use super::{
    bound_at, limits, paired, reference_value, tuple_of, Case, Storefront, LIMITS, SELECTED,
    STOREFRONT,
};

/// The selected declaration's reference at the slot `slot`.
fn policy<'a>(storefront: &'a mut Storefront, slot: &str) -> &'a mut Value {
    &mut storefront.config["profiles"][SELECTED]["policies"][slot]
}

/// The selected policy's content.
fn content(storefront: &Storefront) -> Value {
    storefront.members[0]["body"]["content"].clone()
}

/// The storefront whose selected declaration references a policy no member
/// is, beside a second declaration that references the submitted one.
fn other_declaration_policy() -> Storefront {
    let mut storefront = Storefront::new();
    declare_second(&mut storefront);
    policy(&mut storefront, "resourceLimits")["identity"] = json!("storefront-unsubmitted");
    storefront
}

/// The storefront whose selected policy, with a body no section admits, is
/// submitted twice.
fn duplicate_invalid() -> Storefront {
    let mut storefront = Storefront::new();
    holding(&mut storefront, json!({ "extra": true }));
    let duplicate = storefront.members[0].clone();
    storefront.members.push(duplicate);
    storefront
}

/// The storefront without its selected policy but with two of its identity
/// under other revisions, one mismatch tier's two candidates, in the order
/// `reversed` gives the collection.
fn tier_candidates(reversed: bool) -> Storefront {
    let mut storefront = Storefront::new();
    let content = content(&storefront);
    storefront.members[0] = envelope_of(
        ArtifactKind::ResourceLimitPolicy,
        LIMITS,
        "2",
        content.clone(),
    );
    storefront.members.insert(
        1,
        envelope_of(ArtifactKind::ResourceLimitPolicy, LIMITS, "3", content),
    );
    if reversed {
        storefront.members.reverse();
    }
    storefront
}

/// The tier's case and its reordering.
pub(super) const TIER: (&str, &str) = (
    "015-bootstrap-tier-candidates",
    "015-bootstrap-tier-candidates-reordered",
);

/// A member whose tuple stops at its second field: a kind and no
/// specification.
fn early_stop() -> Value {
    json!({ "kind": "trust-policy" })
}

/// What the metadata scan reads of `members`.
fn scanned(members: &[Value]) -> u64 {
    let members = members
        .iter()
        .map(|member| FormalMember::new(member.clone()).expect("a member is formal"))
        .collect::<Vec<_>>();
    metadata_scan_units(&members)
}

/// The storefront with the member that stops the scan early, whose
/// capability sets the scan's bound to what it reads when `exact`, and one
/// less otherwise.
fn scan_stop(exact: bool) -> Storefront {
    let mut members = Storefront::new().members;
    members.push(early_stop());
    let count = scanned(&members);
    let limit = if exact { count } else { count - 1 };
    let mut storefront =
        Storefront::new().with_bootstrap("artifactBootstrap", "maxMetadataScanUnits", limit);
    storefront.members.push(early_stop());
    storefront
}

/// The storefront whose selected policy has no section, whose capability
/// sets the validation work's bound to what the body costs when `exact`,
/// and one less otherwise.
fn without_section(exact: bool) -> Storefront {
    let empty = serde_json::Map::new();
    let count = validation_work_units(&empty);
    let limit = if exact { count } else { count - 1 };
    let mut storefront =
        Storefront::new().with_bootstrap("artifactBootstrap", "maxValidationWorkUnits", limit);
    holding(&mut storefront, json!({}));
    storefront
}

/// How a case writes the selected policy's `maxRequestedLocales`.
type Spoil = fn(&mut Value);

/// The cases of a `maxRequestedLocales` the selected policy's body cannot
/// hold: a leading zero, zero, the unrepresentable maximum, the bound left
/// out, and an exponent. A bound written as a JSON number has no canonical
/// framing, so the collection's boundary refuses its member before any
/// invocation.
static REQUESTED_SET_BOUNDS: [(&str, Spoil); 5] = [
    ("015-bootstrap-requested-set-bound-leading-zero", |bound| {
        *bound = json!("01");
    }),
    ("015-bootstrap-requested-set-bound-zero", |bound| {
        *bound = json!("0");
    }),
    (
        "015-bootstrap-requested-set-bound-unrepresentable",
        |bound| *bound = json!(u64::MAX.to_string()),
    ),
    ("015-bootstrap-requested-set-bound-missing", |bound| {
        *bound = Value::Null;
    }),
    ("015-bootstrap-requested-set-bound-exponent", |bound| {
        *bound = json!("1e3");
    }),
];

/// The storefront whose selected policy writes `maxRequestedLocales` as
/// `spoil` leaves it, the member removed when it leaves `null`.
fn requested_set_bound(spoil: Spoil) -> Storefront {
    let mut storefront = Storefront::new();
    let mut content = content(&storefront);
    let group = &mut content[SECTION]["localeResolution"];
    spoil(&mut group["maxRequestedLocales"]);
    if group["maxRequestedLocales"].is_null() {
        group
            .as_object_mut()
            .and_then(|bounds| bounds.remove("maxRequestedLocales"))
            .expect("the section has the bound");
    }
    holding(&mut storefront, content);
    storefront
}

/// The bound a case changes.
const REQUESTED_SET: &str = "maxRequestedLocales";

/// The storefront whose selected policy needs one more requested locale
/// than the capability allows.
fn above_capability() -> Storefront {
    let capability = limits();
    let allowed = capability
        .bounds()
        .into_iter()
        .find(|(id, _)| id.group == Group::LocaleResolution && id.name == REQUESTED_SET)
        .map(|(_, value)| value.get())
        .expect("the limits set the bound");
    let policy = bound_at(Group::LocaleResolution, REQUESTED_SET, allowed + 1);
    Storefront::split(&policy, capability)
}

/// The largest bound a policy and a capability can admit, one below the
/// largest representable count.
const LARGEST: u64 = u64::MAX - 1;

/// The identities of the storefront's members a case changes.
const TRUST: &str = "storefront-trust";
const GLOSSARY: &str = "storefront-glossary";
const BROWSER: &str = "storefront-browser";

/// The storefront whose collection gains members of an unknown kind, of no
/// envelope, and with the Glossary Set's tuple over other content, whose
/// trust policy declares another specification revision, and whose
/// browser's Target Profile names a specification its body does not admit,
/// in the order `reversed` gives the collection.
fn invalid_forms(reversed: bool) -> Storefront {
    let mut storefront = Storefront::new();
    let mut unknown = storefront.members[held(&storefront, GLOSSARY)].clone();
    unknown["kind"] = json!("x-unknown");
    let mut conflicting = storefront.members[held(&storefront, GLOSSARY)].clone();
    conflicting["body"]["content"] = json!({ "extra": true });
    storefront
        .members
        .extend([unknown, json!(["not", "an", "envelope"]), conflicting]);
    let at = held(&storefront, TRUST);
    let mut trust = storefront.members[at].clone();
    trust["specification"]["revision"] = json!("1");
    let trust = sealed(trust);
    *policy(&mut storefront, "trust") = reference_value(&tuple_of(&trust));
    storefront.members[at] = trust;
    let mut content = storefront.members[held(&storefront, BROWSER)]["body"]["content"].clone();
    content["specification"] = json!({ "identity": "intlify-target-profile", "revision": "0" });
    let browser = envelope_of(ArtifactKind::TargetProfile, BROWSER, "1", content);
    storefront.replace("/targetProfiles/browser/profile", browser);
    if reversed {
        storefront.members.reverse();
    }
    storefront
}

/// The invalid forms' case and its reordering.
pub(super) const FORMS: (&str, &str) = (
    "015-artifact-members-invalid-forms",
    "015-artifact-members-invalid-forms-reordered",
);

/// The trust policy's label revision.
const LATEST: &str = "latest";

/// The storefront whose trust policy's reference names the revision
/// `latest`, beside which the collection holds a revision `2`, newer by its
/// number; without the `latest` revision when `only_newer`.
fn revision_label(only_newer: bool) -> Storefront {
    let mut storefront = Storefront::new();
    let at = held(&storefront, TRUST);
    let kind = ArtifactKind::TrustPolicy;
    let latest = envelope_of(kind, TRUST, LATEST, sample(kind));
    *policy(&mut storefront, "trust") = reference_value(&tuple_of(&latest));
    let newer = envelope_of(kind, TRUST, "2", sample(kind));
    if only_newer {
        storefront.members[at] = newer;
    } else {
        storefront.members[at] = latest;
        storefront.members.insert(at + 1, newer);
    }
    storefront
}

/// The revision label's case.
const LABEL: &str = "015-reference-revision-label";

/// The checks of candidate selection and body admission.
const CANDIDATE: &str = "resource-policy.resource-limits.bootstrap-candidate";
const BODY: &str = "resource-policy.resource-limits.candidate-body";

/// The check that admits each member of the collection, and the checks the
/// invalid forms report.
const ADMISSIBLE: &str = "artifact.member.admissible";
const MEMBERS: &[&str] = &["artifact.conflict-group.consistent-content", ADMISSIBLE];

/// The cases of this module on the resolver `constructed`.
pub(super) fn cases(constructed: &ConstructedResolver) -> Vec<Case> {
    let mut cases = vec![
        paired(
            constructed,
            "015-bootstrap-other-declaration-policy",
            &other_declaration_policy(),
            &[CANDIDATE],
        ),
        paired(
            constructed,
            "015-bootstrap-duplicate-invalid-envelope",
            &duplicate_invalid(),
            &[CANDIDATE],
        ),
        paired(constructed, TIER.0, &tier_candidates(false), &[CANDIDATE]),
        Case {
            relations: related(
                TIER.0,
                &[(None, &[InvocationNotStale, MaterializedInputEqual])],
            ),
            ..paired(constructed, TIER.1, &tier_candidates(true), &[CANDIDATE])
        },
        paired(
            constructed,
            "015-bootstrap-metadata-scan-stop-at-bound",
            &scan_stop(true),
            &[ADMISSIBLE],
        ),
        paired(
            constructed,
            "015-bootstrap-metadata-scan-stop-exceeded",
            &scan_stop(false),
            &["resource-policy.resource-limits.within-metadata-scan"],
        ),
        paired(
            constructed,
            "015-bootstrap-validation-work-without-section-at-bound",
            &without_section(true),
            &[BODY],
        ),
        paired(
            constructed,
            "015-bootstrap-validation-work-without-section-exceeded",
            &without_section(false),
            &["resource-policy.resource-limits.within-validation-work"],
        ),
    ];
    for (id, spoil) in &REQUESTED_SET_BOUNDS {
        cases.push(paired(
            constructed,
            id,
            &requested_set_bound(*spoil),
            &[BODY],
        ));
    }
    cases.push(paired(
        constructed,
        "015-bootstrap-requested-set-bound-above-capability",
        &above_capability(),
        &["resource-policy.resource-limits.compatible"],
    ));
    cases.push(paired(
        constructed,
        "015-bootstrap-bound-largest-admitted",
        &Storefront::at(bound_at(Group::ConfigurationInput, "maxNodes", LARGEST)),
        &[],
    ));
    cases.push(paired(constructed, FORMS.0, &invalid_forms(false), MEMBERS));
    cases.push(Case {
        relations: related(
            FORMS.0,
            &[(None, &[InvocationNotStale, MaterializedInputEqual])],
        ),
        ..paired(constructed, FORMS.1, &invalid_forms(true), MEMBERS)
    });
    cases.push(Case {
        relations: related(STOREFRONT, &[(Some("requiredPolicies"), OTHER_PROFILE)]),
        ..paired(constructed, LABEL, &revision_label(false), &[])
    });
    cases.push(paired(
        constructed,
        "015-reference-revision-label-newer-only",
        &revision_label(true),
        &["artifact.policy-reference.resolved"],
    ));
    cases
}

#[cfg(test)]
mod tests {
    use super::super::tests::{findings, run_of};
    use super::*;

    /// The outcome the `side` entry of the case `id` expects.
    fn outcome(id: &str, side: &str) -> &'static Value {
        let (_, done) = run_of(id);
        let (_, done) = done.iter().find(|(own, _)| *own == side).unwrap();
        &done.outcome
    }

    /// The one Finding of the case `id` on `side`: its check, code, and
    /// reason.
    fn refusal(id: &str, side: &str) -> (Value, Value, Value) {
        let reported = findings(outcome(id, side));
        assert_eq!(reported.len(), 1, "{id}/{side}");
        let key = &reported[0]["key"];
        (
            key["check"].clone(),
            key["code"].clone(),
            key["reason"].clone(),
        )
    }

    /// The state of each unit of `check` in the case `id` on `side`.
    fn states(id: &str, side: &str, check: &str) -> Vec<Value> {
        outcome(id, side)["resolutionEvidence"]["shared"]["evaluationStatus"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|row| row["owner"]["check"] == check)
            .map(|row| row["record"]["state"].clone())
            .collect()
    }

    /// The bootstrap reads only the selected declaration's reference, which
    /// names no member, so the other declaration's policy is never admitted;
    /// an invalid policy submitted twice is a duplicate before its body is
    /// read; and one tier's two candidates give its reason, whatever order
    /// the collection submits them in.
    #[test]
    fn candidate_selection_reads_the_selected_reference_alone() {
        for side in ["file", "programmatic"] {
            for (id, code, reason) in [
                (
                    "015-bootstrap-other-declaration-policy",
                    "project-profile-artifact-reference-not-admitted",
                    "identity-mismatch",
                ),
                (
                    "015-bootstrap-duplicate-invalid-envelope",
                    "project-profile-artifact-collection-not-admitted",
                    "duplicate-envelope",
                ),
                (
                    TIER.0,
                    "project-profile-artifact-reference-not-admitted",
                    "revision-mismatch",
                ),
            ] {
                assert_eq!(
                    refusal(id, side),
                    (json!(CANDIDATE), json!(code), json!(reason)),
                    "{id}/{side}"
                );
                assert_eq!(
                    states(id, side, BODY),
                    [json!("not-evaluated")],
                    "{id}/{side}"
                );
            }
            assert_eq!(outcome(TIER.1, side), outcome(TIER.0, side), "{side}");
        }
        let (own, other) = (tier_candidates(true), tier_candidates(false));
        let mut members = own.members.clone();
        members.reverse();
        assert_eq!(members, other.members);
        let revisions = other.members[..2]
            .iter()
            .map(|member| tuple_of(member).revision.as_str().to_owned())
            .collect::<Vec<_>>();
        assert_eq!(revisions, ["2", "3"]);
    }

    /// The metadata scan reads a member's tuple fields up to its first
    /// absent one, so at the count it admits the collection's scan and a
    /// later check refuses the member, and one below refuses before any
    /// candidate is selected.
    #[test]
    fn the_metadata_scan_counts_what_it_reads_before_a_member_stops() {
        let members = Storefront::new().members;
        let full = scanned(&members);
        assert_eq!(scanned(&[early_stop()]), 2);
        let mut stopped = members.clone();
        stopped.push(early_stop());
        let count = scanned(&stopped);
        assert_eq!(count, full + 2);
        for side in ["file", "programmatic"] {
            let (check, _, reason) = refusal("015-bootstrap-metadata-scan-stop-at-bound", side);
            assert_eq!(check, "artifact.member.admissible", "{side}");
            assert_eq!(reason, "envelope-invalid", "{side}");
            let over = findings(outcome("015-bootstrap-metadata-scan-stop-exceeded", side))[0];
            assert_eq!(over["details"]["limit"], (count - 1).to_string());
            assert_eq!(over["details"]["actual"], count.to_string());
            assert_eq!(
                states("015-bootstrap-metadata-scan-stop-exceeded", side, CANDIDATE),
                [json!("not-evaluated")]
            );
        }
    }

    /// A body without the section costs its validation work before it is
    /// admitted: at the count it reaches body admission, which finds the
    /// section missing, and one below it is refused first.
    #[test]
    fn a_body_without_its_section_is_measured_before_admission() {
        let count = validation_work_units(&serde_json::Map::new());
        for side in ["file", "programmatic"] {
            assert_eq!(
                refusal(
                    "015-bootstrap-validation-work-without-section-at-bound",
                    side
                ),
                (
                    json!(BODY),
                    json!("project-profile-resource-policy-not-admitted"),
                    json!("project-profile-resolution-missing")
                ),
                "{side}"
            );
            let over = findings(outcome(
                "015-bootstrap-validation-work-without-section-exceeded",
                side,
            ))[0];
            assert_eq!(over["details"]["limit"], (count - 1).to_string());
            assert_eq!(over["details"]["actual"], count.to_string());
        }
    }

    /// Each bound the section cannot hold leaves the policy not admitted as
    /// an invalid section, with no default in its place; a bound past the
    /// capability's is incompatible, and the largest is admitted.
    #[test]
    fn a_bound_is_admitted_only_as_a_canonical_count_within_the_capability() {
        for side in ["file", "programmatic"] {
            for (id, _) in &REQUESTED_SET_BOUNDS {
                assert_eq!(
                    refusal(id, side),
                    (
                        json!(BODY),
                        json!("project-profile-resource-policy-not-admitted"),
                        json!("project-profile-resolution-invalid")
                    ),
                    "{id}/{side}"
                );
            }
            let incompatible = findings(outcome(
                "015-bootstrap-requested-set-bound-above-capability",
                side,
            ))[0];
            assert_eq!(incompatible["details"]["bound"], REQUESTED_SET);
            assert_eq!(
                outcome("015-bootstrap-bound-largest-admitted", side)["outcome"],
                "checked"
            );
        }
        let bound = |storefront: &Storefront| {
            storefront.members[0]["body"]["content"][SECTION]["localeResolution"]
                .get(REQUESTED_SET)
                .cloned()
        };
        let written = REQUESTED_SET_BOUNDS
            .iter()
            .map(|(_, spoil)| bound(&requested_set_bound(*spoil)))
            .collect::<Vec<_>>();
        assert_eq!(
            written,
            [
                Some(json!("01")),
                Some(json!("0")),
                Some(json!(u64::MAX.to_string())),
                None,
                Some(json!("1e3")),
            ]
        );
        let storefront = requested_set_bound(REQUESTED_SET_BOUNDS[0].1);
        assert_eq!(
            storefront.config["profiles"][SELECTED]["policies"]["resourceLimits"],
            reference_value(&tuple_of(&storefront.members[0]))
        );
    }

    /// The collection's invalid forms are each refused, whatever order the
    /// collection submits them in, and no reference is resolved before the
    /// collection is admitted.
    #[test]
    fn the_collection_s_invalid_forms_are_each_refused() {
        let (forms, reordered) = FORMS;
        for side in ["file", "programmatic"] {
            let outcome = outcome(forms, side);
            let mut reasons = findings(outcome)
                .into_iter()
                .map(|finding| finding["key"]["reason"].as_str().unwrap().to_owned())
                .collect::<Vec<_>>();
            reasons.sort_unstable();
            reasons.dedup();
            assert_eq!(
                reasons,
                [
                    "conflicting-content",
                    "envelope-invalid",
                    "kind-unsupported"
                ],
                "{side}"
            );
            for check in [
                "artifact.policy-reference.resolved",
                "artifact.target-profile-reference.resolved",
            ] {
                assert!(states(forms, side, check)
                    .iter()
                    .all(|state| state == "not-evaluated"));
            }
            assert_eq!(
                self::outcome(reordered, side)["resolutionEvidence"]["shared"],
                outcome["resolutionEvidence"]["shared"]
            );
        }
        let (own, other) = (invalid_forms(true), invalid_forms(false));
        let mut members = own.members.clone();
        members.reverse();
        assert_eq!(members, other.members);
        assert_eq!(other.members.len(), Storefront::new().members.len() + 3);
    }

    /// A reference whose revision is a label binds the member of that
    /// revision and not the newer one, and finds no candidate without it.
    #[test]
    fn a_revision_label_binds_its_own_member() {
        for side in ["file", "programmatic"] {
            let trusts = outcome(LABEL, side)["resolvedProfileArtifactBindings"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|row| row["key"]["identity"] == TRUST)
                .map(|row| row["key"]["revision"].clone())
                .collect::<Vec<_>>();
            assert_eq!(trusts, [json!(LATEST)], "{side}");
            let (_, _, reason) = refusal("015-reference-revision-label-newer-only", side);
            assert_eq!(reason, "revision-mismatch", "{side}");
        }
        let revisions = |storefront: &Storefront| {
            storefront
                .members
                .iter()
                .filter(|member| tuple_of(member).identity.as_str() == TRUST)
                .map(|member| tuple_of(member).revision.as_str().to_owned())
                .collect::<Vec<_>>()
        };
        assert_eq!(revisions(&revision_label(false)), [LATEST, "2"]);
        assert_eq!(revisions(&revision_label(true)), ["2"]);
    }

    /// The bootstrap bound `name` of the namespace `group` the capability of
    /// the case `id` sets.
    fn bootstrap_bound(id: &str, group: &str, name: &str) -> u64 {
        use crate::resolver::origin::SafeOriginKind;
        let (case, _) = run_of(id);
        case.common[SafeOriginKind::ImplementationCapability.id()]["input"]["json"]["bootstrapOnly"]
            [group][name]
            .as_str()
            .unwrap()
            .parse()
            .unwrap()
    }

    /// Each at-bound case sets its bound to what the bootstrap counts, and
    /// each exceeded case one below.
    #[test]
    fn each_bootstrap_work_case_sits_at_its_count() {
        let mut stopped = Storefront::new().members;
        stopped.push(early_stop());
        let scan = scanned(&stopped);
        let work = validation_work_units(&serde_json::Map::new());
        for (id, name, limit) in [
            (
                "015-bootstrap-metadata-scan-stop-at-bound",
                "maxMetadataScanUnits",
                scan,
            ),
            (
                "015-bootstrap-metadata-scan-stop-exceeded",
                "maxMetadataScanUnits",
                scan - 1,
            ),
            (
                "015-bootstrap-validation-work-without-section-at-bound",
                "maxValidationWorkUnits",
                work,
            ),
            (
                "015-bootstrap-validation-work-without-section-exceeded",
                "maxValidationWorkUnits",
                work - 1,
            ),
        ] {
            assert_eq!(
                bootstrap_bound(id, "artifactBootstrap", name),
                limit,
                "{id}"
            );
        }
    }

    /// The other declaration's case adds a second declaration that
    /// references the submitted policy, which the selected one does not.
    #[test]
    fn the_other_declaration_references_the_submitted_policy() {
        let storefront = other_declaration_policy();
        let profiles = storefront.config["profiles"].as_object().unwrap();
        assert_eq!(profiles.len(), 2);
        let submitted = reference_value(&tuple_of(&storefront.members[0]));
        let referencing = profiles
            .values()
            .filter(|declaration| declaration["policies"]["resourceLimits"] == submitted)
            .count();
        assert_eq!(referencing, 1);
        assert_ne!(
            policy(&mut other_declaration_policy(), "resourceLimits").clone(),
            submitted
        );
    }

    /// The duplicated policy is the invalid one: its body has no section.
    #[test]
    fn the_duplicate_is_of_an_invalid_policy() {
        let storefront = duplicate_invalid();
        let (first, second) = (&storefront.members[0], storefront.members.last().unwrap());
        assert_eq!(first, second);
        assert!(first["body"]["content"].get(SECTION).is_none());
    }

    /// The policy that needs more than the capability needs one requested
    /// locale more than it allows.
    #[test]
    fn the_incompatible_policy_needs_one_more() {
        for side in ["file", "programmatic"] {
            let details = &findings(outcome(
                "015-bootstrap-requested-set-bound-above-capability",
                side,
            ))[0]["details"];
            let number = |name: &str| details[name].as_str().unwrap().parse::<u64>().unwrap();
            assert_eq!(number("required"), number("available") + 1, "{side}");
        }
    }

    /// The largest bound admitted is the largest a bound can be: one more is
    /// no bound.
    #[test]
    fn the_largest_admitted_bound_is_the_largest_bound() {
        use crate::input_limits::{Bound, BoundFailure};
        assert!(Bound::admit(LARGEST).is_ok());
        assert_eq!(
            Bound::admit(LARGEST + 1),
            Err(BoundFailure::Unrepresentable)
        );
    }

    /// Each invalid form is a Finding of its own: the member of no envelope,
    /// the trust policy of another specification revision, and the Target
    /// Profile of a specification its body does not admit are each an
    /// invalid envelope.
    #[test]
    fn each_invalid_form_is_a_finding_of_its_own() {
        for side in ["file", "programmatic"] {
            let mut reasons = std::collections::BTreeMap::new();
            for finding in findings(outcome(FORMS.0, side)) {
                *reasons
                    .entry(finding["key"]["reason"].as_str().unwrap().to_owned())
                    .or_insert(0) += 1;
            }
            assert_eq!(
                reasons,
                [
                    ("conflicting-content".to_owned(), 1),
                    ("envelope-invalid".to_owned(), 4),
                    ("kind-unsupported".to_owned(), 1),
                ]
                .into_iter()
                .collect(),
                "{side}"
            );
        }
    }

    /// The case of the invalid forms keeps the storefront's members first,
    /// in their order.
    #[test]
    fn the_invalid_forms_keep_the_storefront_s_order() {
        let storefront = Storefront::new();
        let forms = invalid_forms(false);
        let kept = storefront.members.len();
        let identities = |members: &[Value]| {
            members
                .iter()
                .map(|member| member["body"]["identity"].clone())
                .collect::<Vec<_>>()
        };
        assert_eq!(
            identities(&forms.members[..kept]),
            identities(&storefront.members)
        );
    }
}
