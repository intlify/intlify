// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! Finite Phase 4 inputs: the minimal configuration, whose `resourceLimits`
//! names a fixture-owned Resource Limit Policy, and the members submitted
//! with it. A reference's semantic digest is computed from the envelope it
//! names, never written by hand.

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::artifacts::envelope::{envelope_of, sealed, ArtifactKind, ExactTuple, FormalMember};
use crate::boundary::capability::ImplementationCapability;
use crate::input_limits::Bound;
use crate::profile_fixtures::minimal_config;
use crate::resolver::bootstrap::work::WorkBound;
use crate::resolver::capability::ArtifactBootstrapLimits;
use crate::resolver::limits::{
    fixture_limits, ArtifactAdmissionLimits, BoundId, ConfigurationInputLimits, Group,
    ResolutionLimits, SECTION,
};

use super::prepare::fixture_capacity;
use super::LimitKind;

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, schemars::JsonSchema,
)]
#[serde(rename_all = "kebab-case")]
pub(in crate::benchmark) enum ResourcePolicyRecipe {
    PolicyOnly,
    Mixed,
    MixedReordered,
    ManyArtifacts,
    RepeatedBodies,
    RoleKindMismatch,
    SpecificationRevisionUnsupported,
    ConflictingContent,
    DuplicateEnvelope,
    BodyIntegrityInvalid,
    BodySchemaInvalid,
    SectionMissing,
    SectionInvalid,
    DigestMismatch,
    SpecificationRevisionMismatch,
    RevisionMismatch,
    KindMismatch,
    IdentityMismatch,
    NotFound,
    CapabilityIncompatible,
    // The selected policy alone, with a second declaration beside the
    // selected one: the only recipe with more than one declaration, which a
    // `maxProfiles` edge needs.
    TwoProfiles,
}

/// A configuration and the members submitted with it, in submission order.
pub(in crate::benchmark) struct PolicyFixture {
    pub(in crate::benchmark) config: Value,
    pub(in crate::benchmark) members: Vec<Value>,
}

/// The selected policy's name. Every other member is named apart from it
/// unless a recipe shares its name on purpose.
const IDENTITY: &str = "storefront-limits";

/// The number of Target Profile members `ManyArtifacts` submits besides the
/// selected policy, and of copies `RepeatedBodies` submits of one.
const SCALE: usize = 63;
const REPEATS: usize = 32;

impl ResourcePolicyRecipe {
    pub(super) const ALL: [Self; 20] = [
        Self::PolicyOnly,
        Self::Mixed,
        Self::MixedReordered,
        Self::ManyArtifacts,
        Self::RepeatedBodies,
        Self::RoleKindMismatch,
        Self::SpecificationRevisionUnsupported,
        Self::ConflictingContent,
        Self::DuplicateEnvelope,
        Self::BodyIntegrityInvalid,
        Self::BodySchemaInvalid,
        Self::SectionMissing,
        Self::SectionInvalid,
        Self::DigestMismatch,
        Self::SpecificationRevisionMismatch,
        Self::RevisionMismatch,
        Self::KindMismatch,
        Self::IdentityMismatch,
        Self::NotFound,
        Self::CapabilityIncompatible,
    ];

    /// Whether Phase 4 confirms the policy under the default bounds.
    pub(in crate::benchmark) const fn confirms(self) -> bool {
        matches!(
            self,
            Self::PolicyOnly
                | Self::Mixed
                | Self::MixedReordered
                | Self::ManyArtifacts
                | Self::RepeatedBodies
                | Self::TwoProfiles
        )
    }

    /// The fixture whose selected policy sets `policy`. The capability is
    /// separate: only `CapabilityIncompatible` writes a policy that needs more
    /// than `policy`, one more `maxArtifacts`.
    pub(in crate::benchmark) fn fixture(self, policy: &ResolutionLimits) -> PolicyFixture {
        let mut limits = policy.clone();
        if self == Self::CapabilityIncompatible {
            limits.artifact_admission.max_artifacts =
                Bound::new(policy.artifact_admission.max_artifacts.get() + 1)
                    .expect("a finite fixture bound");
        }
        let chosen = selected_policy(&limits);
        let mut reference = reference_value(&tuple_of(&chosen));
        let members = match self {
            Self::PolicyOnly | Self::CapabilityIncompatible | Self::TwoProfiles => vec![chosen],
            Self::Mixed => mixed(chosen),
            Self::MixedReordered => mixed(chosen).into_iter().rev().collect(),
            Self::ManyArtifacts => std::iter::once(chosen)
                .chain((0..SCALE).map(|index| target(&format!("storefront-target-{index:02}"))))
                .collect(),
            Self::RepeatedBodies => std::iter::once(chosen)
                .chain(std::iter::repeat_n(target("storefront-web"), REPEATS))
                .collect(),
            Self::RoleKindMismatch => {
                reference["kind"] = json!("trust-policy");
                vec![chosen]
            }
            Self::SpecificationRevisionUnsupported => {
                reference["specificationRevision"] = json!("1");
                vec![chosen]
            }
            Self::ConflictingContent => {
                let other =
                    policy_member(IDENTITY, "1", json!({ SECTION: other_section(&limits) }));
                vec![chosen, other]
            }
            Self::DuplicateEnvelope => vec![chosen.clone(), chosen],
            Self::BodyIntegrityInvalid => {
                let mut tampered = chosen;
                tampered["integrityDigest"] = json!(format!("sha256:{}", "0".repeat(64)));
                vec![tampered]
            }
            Self::BodySchemaInvalid | Self::SectionMissing | Self::SectionInvalid => {
                let content = match self {
                    Self::BodySchemaInvalid => json!({ SECTION: "not-an-object" }),
                    Self::SectionMissing => json!({}),
                    _ => {
                        let mut section = limits.section();
                        section["artifactAdmission"]["maxArtifacts"] = json!("0");
                        json!({ SECTION: section })
                    }
                };
                let named = policy_member(IDENTITY, "1", content);
                reference = reference_value(&tuple_of(&named));
                vec![named]
            }
            Self::DigestMismatch => {
                vec![policy_member(
                    IDENTITY,
                    "1",
                    json!({ SECTION: other_section(&limits) }),
                )]
            }
            Self::SpecificationRevisionMismatch => {
                let mut member = chosen;
                member["specification"]["revision"] = json!("1");
                vec![sealed(member)]
            }
            Self::RevisionMismatch => vec![policy_member(
                IDENTITY,
                "2",
                json!({ SECTION: limits.section() }),
            )],
            Self::KindMismatch => vec![envelope_of(
                ArtifactKind::TrustPolicy,
                IDENTITY,
                "1",
                json!({}),
            )],
            Self::IdentityMismatch => vec![policy_member(
                "storefront-other-limits",
                "1",
                json!({ SECTION: limits.section() }),
            )],
            Self::NotFound => vec![target("storefront-web")],
        };
        let mut config = minimal_config();
        config["profiles"]["app"]["policies"]["resourceLimits"] = reference;
        if self == Self::TwoProfiles {
            config["profiles"]["app-1"] = config["profiles"]["app"].clone();
        }
        PolicyFixture { config, members }
    }
}

/// Each Phase 4 bound whose edges the first Phase 4 rows leave out, and the
/// recipe whose count of it is at least 2, authority by authority and each
/// in its table's order: the capability's `artifactAdmission` bounds, its
/// `artifactBootstrap` bounds, and the admitted policy's rechecks of the
/// `configurationInput` and `artifactAdmission` bounds. Each count is the
/// recipe's own: `Mixed`'s two Policy kinds and its three members' bytes,
/// `ManyArtifacts`' 63 Target Profiles, `TwoProfiles`' two declarations, and
/// otherwise the selected policy's or its configuration's.
pub(in crate::benchmark) const EDGES: [(LimitKind, ResourcePolicyRecipe); 25] = {
    use LimitKind as K;
    use ResourcePolicyRecipe as R;
    [
        (K::BootstrapPolicyArtifacts, R::Mixed),
        (K::BootstrapTargetProfileArtifacts, R::ManyArtifacts),
        (K::BootstrapArtifactReferences, R::PolicyOnly),
        (K::BootstrapSingleArtifactCanonicalBytes, R::Mixed),
        (K::BootstrapTotalArtifactCanonicalBytes, R::Mixed),
        (K::BootstrapSingleReferenceCanonicalBytes, R::PolicyOnly),
        (K::BootstrapTotalReferenceCanonicalBytes, R::PolicyOnly),
        (K::ArtifactBootstrapEnvelopeDepth, R::PolicyOnly),
        (K::ArtifactBootstrapDecodedAllocationBytes, R::PolicyOnly),
        (K::ArtifactBootstrapMetadataScanUnits, R::PolicyOnly),
        (K::ArtifactBootstrapValidationWorkUnits, R::PolicyOnly),
        (K::RecheckNodes, R::PolicyOnly),
        (K::RecheckDepth, R::PolicyOnly),
        (K::RecheckCollectionEntries, R::PolicyOnly),
        (K::RecheckTotalStringBytes, R::PolicyOnly),
        (K::RecheckSingleStringBytes, R::PolicyOnly),
        (K::RecheckProfiles, R::TwoProfiles),
        (K::RecheckStructuralUnits, R::PolicyOnly),
        (K::RecheckPolicyArtifacts, R::Mixed),
        (K::RecheckTargetProfileArtifacts, R::ManyArtifacts),
        (K::RecheckArtifactReferences, R::PolicyOnly),
        (K::RecheckSingleArtifactCanonicalBytes, R::Mixed),
        (K::RecheckTotalArtifactCanonicalBytes, R::Mixed),
        (K::RecheckSingleReferenceCanonicalBytes, R::PolicyOnly),
        (K::RecheckTotalReferenceCanonicalBytes, R::PolicyOnly),
    ]
};

/// Where a Phase 4 edge's bound is: one of the capability's `artifactAdmission`
/// bounds, which Phase 4 counts before any policy is admitted and a
/// compatible policy needs no more of, so the selected policy sets the same
/// value; one of its `artifactBootstrap` bounds, which no policy has; or one
/// the admitted policy rechecks under, the capability keeping its capacity.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::benchmark) enum PolicyBound {
    Capability(BoundId),
    Bootstrap(WorkBound),
    Recheck(BoundId),
}

impl PolicyBound {
    /// The bound a Phase 4 `kind` names.
    pub(in crate::benchmark) const fn of(kind: LimitKind) -> Option<Self> {
        use LimitKind as K;

        const fn artifact(name: &'static str) -> BoundId {
            BoundId {
                group: Group::ArtifactAdmission,
                name,
            }
        }
        const fn configuration(name: &'static str) -> BoundId {
            BoundId {
                group: Group::ConfigurationInput,
                name,
            }
        }
        Some(match kind {
            K::BootstrapArtifacts => Self::Capability(artifact("maxArtifacts")),
            K::BootstrapPolicyArtifacts => Self::Capability(artifact("maxPolicyArtifacts")),
            K::BootstrapTargetProfileArtifacts => {
                Self::Capability(artifact("maxTargetProfileArtifacts"))
            }
            K::BootstrapArtifactReferences => Self::Capability(artifact("maxArtifactReferences")),
            K::BootstrapSingleArtifactCanonicalBytes => {
                Self::Capability(artifact("maxSingleArtifactCanonicalBytes"))
            }
            K::BootstrapTotalArtifactCanonicalBytes => {
                Self::Capability(artifact("maxTotalArtifactCanonicalBytes"))
            }
            K::BootstrapSingleReferenceCanonicalBytes => {
                Self::Capability(artifact("maxSingleReferenceCanonicalBytes"))
            }
            K::BootstrapTotalReferenceCanonicalBytes => {
                Self::Capability(artifact("maxTotalReferenceCanonicalBytes"))
            }
            K::ArtifactBootstrapEnvelopeDepth => Self::Bootstrap(WorkBound::EnvelopeDepth),
            K::ArtifactBootstrapDecodedAllocationBytes => {
                Self::Bootstrap(WorkBound::DecodedAllocation)
            }
            K::ArtifactBootstrapMetadataScanUnits => Self::Bootstrap(WorkBound::MetadataScan),
            K::ArtifactBootstrapValidationWorkUnits => Self::Bootstrap(WorkBound::ValidationWork),
            K::RecheckNodes => Self::Recheck(configuration("maxNodes")),
            K::RecheckDepth => Self::Recheck(configuration("maxDepth")),
            K::RecheckCollectionEntries => Self::Recheck(configuration("maxCollectionEntries")),
            K::RecheckTotalStringBytes => Self::Recheck(configuration("maxTotalStringBytes")),
            K::RecheckSingleStringBytes => Self::Recheck(configuration("maxSingleStringBytes")),
            K::RecheckProfiles => Self::Recheck(configuration("maxProfiles")),
            K::RecheckProfileIdBytes => Self::Recheck(configuration("maxProfileIdBytes")),
            K::RecheckStructuralUnits => Self::Recheck(configuration("maxStructuralAnalysisUnits")),
            K::RecheckArtifacts => Self::Recheck(artifact("maxArtifacts")),
            K::RecheckPolicyArtifacts => Self::Recheck(artifact("maxPolicyArtifacts")),
            K::RecheckTargetProfileArtifacts => {
                Self::Recheck(artifact("maxTargetProfileArtifacts"))
            }
            K::RecheckArtifactReferences => Self::Recheck(artifact("maxArtifactReferences")),
            K::RecheckSingleArtifactCanonicalBytes => {
                Self::Recheck(artifact("maxSingleArtifactCanonicalBytes"))
            }
            K::RecheckTotalArtifactCanonicalBytes => {
                Self::Recheck(artifact("maxTotalArtifactCanonicalBytes"))
            }
            K::RecheckSingleReferenceCanonicalBytes => {
                Self::Recheck(artifact("maxSingleReferenceCanonicalBytes"))
            }
            K::RecheckTotalReferenceCanonicalBytes => {
                Self::Recheck(artifact("maxTotalReferenceCanonicalBytes"))
            }
            _ => return None,
        })
    }
}

/// The bounds a Phase 4 case runs under: the capability's `policyComparable`
/// and `artifactBootstrap` bounds, and the selected policy's.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::benchmark) struct PolicyBounds {
    pub(in crate::benchmark) capability: ResolutionLimits,
    pub(in crate::benchmark) bootstrap: ArtifactBootstrapLimits,
    pub(in crate::benchmark) policy: ResolutionLimits,
}

impl PolicyBounds {
    /// The cases' capacity: [`capacity`] for the capability and the selected
    /// policy alike, and the `artifactBootstrap` bounds a fixture-owned
    /// capability states.
    pub(in crate::benchmark) fn capacity() -> Self {
        let limits = capacity();
        Self {
            bootstrap: ImplementationCapability::fixture_owned(limits.clone())
                .bootstrap_only()
                .artifact_bootstrap,
            capability: limits.clone(),
            policy: limits,
        }
    }

    /// These bounds with `bound` at `value`, wherever it is set.
    pub(in crate::benchmark) fn with(&self, bound: PolicyBound, value: Bound) -> Self {
        let set = |limits: &ResolutionLimits, id: BoundId| {
            let bounds = limits.bounds();
            ResolutionLimits::from_bounds(|each| {
                if each == id {
                    Some(value)
                } else {
                    bounds
                        .iter()
                        .find(|(bound, _)| *bound == each)
                        .map(|&(_, value)| value)
                }
            })
            .expect("every bound of the limits is set")
        };
        let mut bounds = self.clone();
        match bound {
            PolicyBound::Capability(id) => {
                bounds.capability = set(&self.capability, id);
                bounds.policy = set(&self.policy, id);
            }
            PolicyBound::Bootstrap(work) => {
                let limits = &mut bounds.bootstrap;
                match work {
                    WorkBound::EnvelopeDepth => limits.max_envelope_depth = value,
                    WorkBound::DecodedAllocation => limits.max_decoded_allocation_bytes = value,
                    WorkBound::MetadataScan => limits.max_metadata_scan_units = value,
                    WorkBound::ValidationWork => limits.max_validation_work_units = value,
                }
            }
            PolicyBound::Recheck(id) => bounds.policy = set(&self.policy, id),
        }
        bounds
    }

    /// The capability these bounds state.
    pub(in crate::benchmark) fn capability(&self) -> ImplementationCapability {
        ImplementationCapability::fixture_owned(self.capability.clone())
            .with_artifact_bootstrap(self.bootstrap)
    }
}

/// The capability every case runs under unless a bound edge lowers one of
/// its values: the configuration bounds are the ones the fixture's entry and
/// structural stages run under, the artifact bounds are explicit owner
/// capacity, and every other bound is a distinct finite fixture value. Never
/// a product default.
pub(in crate::benchmark) fn capacity() -> ResolutionLimits {
    let (input, structural) = fixture_capacity();
    let bound = |value| Bound::new(value).expect("finite positive fixture capacity");
    let mut limits = fixture_limits(10_000);
    limits.configuration_input = ConfigurationInputLimits {
        value: input.value,
        structural,
    };
    limits.artifact_admission = ArtifactAdmissionLimits {
        max_artifacts: bound(1_000),
        max_policy_artifacts: bound(1_001),
        max_target_profile_artifacts: bound(1_002),
        max_artifact_references: bound(1_003),
        max_single_artifact_canonical_bytes: bound(100_000),
        max_total_artifact_canonical_bytes: bound(10_000_000),
        max_single_reference_canonical_bytes: bound(10_000),
        max_total_reference_canonical_bytes: bound(100_000),
    };
    limits
}

/// The selected policy setting `limits`: the member a confirming recipe's
/// reference names, and Phase 9's collections submit.
pub(super) fn selected_policy(limits: &ResolutionLimits) -> Value {
    policy_member(IDENTITY, "1", json!({ SECTION: limits.section() }))
}

fn policy_member(identity: &str, revision: &str, content: Value) -> Value {
    envelope_of(
        ArtifactKind::ResourceLimitPolicy,
        identity,
        revision,
        content,
    )
}

fn target(identity: &str) -> Value {
    envelope_of(ArtifactKind::TargetProfile, identity, "1", json!({}))
}

/// The selected policy with a Target Profile and an Approval Policy.
fn mixed(chosen: Value) -> Vec<Value> {
    vec![
        chosen,
        target("storefront-web"),
        envelope_of(
            ArtifactKind::ApprovalPolicy,
            "storefront-approval",
            "1",
            json!({"localizedApproval": "required"}),
        ),
    ]
}

/// A section setting one bound apart from `limits`, so its content differs.
fn other_section(limits: &ResolutionLimits) -> Value {
    let mut section = limits.section();
    section["artifactAdmission"]["maxArtifacts"] =
        json!((limits.artifact_admission.max_artifacts.get() - 1).to_string());
    section
}

pub(super) fn tuple_of(member: &Value) -> ExactTuple {
    FormalMember::new(member.clone())
        .ok()
        .and_then(|member| member.envelope().map(|envelope| envelope.tuple().clone()))
        .expect("a fixture member establishes its tuple")
}

/// The reference a declaration writes for `tuple`.
pub(super) fn reference_value(tuple: &ExactTuple) -> Value {
    json!({
        "kind": tuple.kind.spelling(),
        "identity": tuple.identity.as_str(),
        "revision": tuple.revision.as_str(),
        "specificationRevision": tuple.specification_revision.as_str(),
        "semanticDigest": tuple.semantic_digest.as_str(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tuple_named(fixture: &PolicyFixture) -> Value {
        fixture.config["profiles"]["app"]["policies"]["resourceLimits"].clone()
    }

    /// Each recipe differs from the selected reference in exactly the part
    /// its name says, whatever the resolver later decides.
    #[test]
    fn every_reference_names_its_member_by_a_computed_digest() {
        use ResourcePolicyRecipe as R;

        let limits = capacity();
        let first = |recipe: ResourcePolicyRecipe| {
            let fixture = recipe.fixture(&limits);
            let member = reference_value(&tuple_of(&fixture.members[0]));
            (tuple_named(&fixture), member)
        };
        for recipe in [
            R::PolicyOnly,
            R::Mixed,
            R::ManyArtifacts,
            R::RepeatedBodies,
            R::DuplicateEnvelope,
            R::BodyIntegrityInvalid,
            R::BodySchemaInvalid,
            R::SectionMissing,
            R::SectionInvalid,
            R::CapabilityIncompatible,
        ] {
            let (named, member) = first(recipe);
            assert_eq!(named, member, "{recipe:?}");
        }
        let differs = |recipe, parts: &[&str]| {
            let (named, member) = first(recipe);
            for part in [
                "kind",
                "identity",
                "revision",
                "specificationRevision",
                "semanticDigest",
            ] {
                assert_eq!(
                    named[part] != member[part],
                    parts.contains(&part),
                    "{recipe:?} {part}"
                );
            }
        };
        differs(R::RoleKindMismatch, &["kind"]);
        differs(
            R::SpecificationRevisionUnsupported,
            &["specificationRevision"],
        );
        differs(R::DigestMismatch, &["semanticDigest"]);
        // The semantic digest covers the specification revision, not the
        // name or revision.
        differs(
            R::SpecificationRevisionMismatch,
            &["specificationRevision", "semanticDigest"],
        );
        differs(R::RevisionMismatch, &["revision"]);
        differs(R::KindMismatch, &["kind", "semanticDigest"]);
        differs(R::IdentityMismatch, &["identity"]);
        differs(R::NotFound, &["kind", "identity", "semanticDigest"]);
        // The second member shares the selected policy's name, not its body.
        let conflict = R::ConflictingContent.fixture(&limits);
        let other = reference_value(&tuple_of(&conflict.members[1]));
        assert_eq!(other["identity"], tuple_named(&conflict)["identity"]);
        assert_ne!(
            other["semanticDigest"],
            tuple_named(&conflict)["semanticDigest"]
        );
        // The reordered recipe submits the same members backwards.
        let mixed = R::Mixed.fixture(&limits).members;
        let mut reordered = R::MixedReordered.fixture(&limits).members;
        reordered.reverse();
        assert_eq!(mixed, reordered);
    }
}
