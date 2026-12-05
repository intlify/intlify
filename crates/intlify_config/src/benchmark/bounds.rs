// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! The bound registry: every bound of the construction root, of the Resource
//! Limit Policy, and of the capability's `policyComparable` and
//! `bootstrapOnly` namespaces, with the benchmark boundary whose interval
//! counts it and the Workload Profile cases that boundary holds at the
//! bound's exact and first-over edges, or the reason it names no boundary.
//!
//! A bound applies only where it names a boundary. It still applies when no
//! input reaches one of its two edges, which then carries the reason. A
//! bound that names no boundary carries a reason of a closed kind: no input
//! reaches either edge, its value is only compared, or only work outside
//! every measured component interval counts it.

use crate::construction::admission::ConstructionBoundId;
use crate::resolver::capability::{BootstrapBoundId, BootstrapGroup};
use crate::resolver::limits::{BoundId, Group};

use super::cases::LimitEdge;

/// Who sets a bound.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Authority {
    /// The construction root, which a resolver is constructed under.
    ConstructionRoot,
    /// The selected Resource Limit Policy, once it is admitted.
    ResourceLimitPolicy,
    /// The capability's `policyComparable` namespace, which mirrors the
    /// policy's bounds.
    PolicyComparable,
    /// The capability's `bootstrapOnly` namespace, for the work no policy
    /// bounds.
    BootstrapOnly,
}

/// One bound, by the authority that sets it and the ID that authority's
/// list of bounds gives it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum AuthorityBound {
    ConstructionRoot(ConstructionBoundId),
    ResourceLimitPolicy(BoundId),
    PolicyComparable(BoundId),
    BootstrapOnly(BootstrapBoundId),
}

impl AuthorityBound {
    /// The selected policy's bound `name` in `group`.
    pub(super) const fn policy(group: Group, name: &'static str) -> Self {
        Self::ResourceLimitPolicy(BoundId { group, name })
    }

    /// The capability's `policyComparable` bound `name` in `group`.
    pub(super) const fn comparable(group: Group, name: &'static str) -> Self {
        Self::PolicyComparable(BoundId { group, name })
    }

    /// The capability's `bootstrapOnly` bound `name` in `group`.
    pub(super) const fn bootstrap(group: BootstrapGroup, name: &'static str) -> Self {
        Self::BootstrapOnly(BootstrapBoundId { group, name })
    }

    pub(super) const fn authority(self) -> Authority {
        match self {
            Self::ConstructionRoot(_) => Authority::ConstructionRoot,
            Self::ResourceLimitPolicy(_) => Authority::ResourceLimitPolicy,
            Self::PolicyComparable(_) => Authority::PolicyComparable,
            Self::BootstrapOnly(_) => Authority::BootstrapOnly,
        }
    }
}

/// One bound and what the registry records for it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Entry {
    pub(super) bound: AuthorityBound,
    pub(super) registration: Registration,
}

/// What the registry records for one bound.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Registration {
    /// The bound applies. `at` is the boundary whose interval counts it and
    /// holds its cases. Each of `also` is another interval that counts it,
    /// one enclosing `at` or beside it, and holds cases of its own, so that
    /// every limit case of the Workload Profile has a bound that holds it.
    Applies {
        at: Holding,
        also: &'static [Holding],
    },
    /// The bound names no boundary.
    NotApplicable(Reason),
}

impl Registration {
    /// Every boundary the bound names, `at` first.
    pub(super) fn holdings(&self) -> impl Iterator<Item = &Holding> {
        let (at, also) = match self {
            Self::Applies { at, also } => (Some(at), *also),
            Self::NotApplicable(_) => (None, &[] as &[Holding]),
        };
        at.into_iter().chain(also)
    }
}

/// The cases one boundary holds at a bound's two edges.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Holding {
    pub(super) boundary: &'static str,
    pub(super) exact: Edge,
    pub(super) first_over: Edge,
}

impl Holding {
    /// Each edge with what the boundary holds at it.
    pub(super) const fn edges(&self) -> [(LimitEdge, Edge); 2] {
        [
            (LimitEdge::Exact, self.exact),
            (LimitEdge::FirstOver, self.first_over),
        ]
    }
}

/// What a boundary holds at one edge of a bound.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Edge {
    /// The Workload Profile cases at the edge, by their IDs. A first-over
    /// case is held by the one bound whose check refuses it. An exact case
    /// is held by the bound its kind tests, and one that sets one value in
    /// both authorities' bounds of a name also by the other authority's
    /// bound where that bound's edge has no case of its own.
    Held(&'static [&'static str]),
    /// No case is at the edge.
    Missing(Reason),
}

/// A reason of a closed kind, with a short sentence on what happens to the
/// bound or the edge.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Reason {
    pub(super) kind: ReasonKind,
    pub(super) text: &'static str,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ReasonKind {
    /// A component interval counts the bound, but no input reaches either
    /// edge.
    Unreachable,
    /// Nothing counts against the bound: its value is only compared, with
    /// the minimum every capability meets and, for a bound a policy also
    /// sets, with the policy's value.
    ComparedOnly,
    /// Only work outside every measured component interval counts the
    /// bound.
    OutsideComponents,
    /// No input reaches this edge of a bound that applies.
    EdgeUnreachable,
}

impl Reason {
    const fn unreachable(text: &'static str) -> Self {
        Self {
            kind: ReasonKind::Unreachable,
            text,
        }
    }

    const fn compared_only(text: &'static str) -> Self {
        Self {
            kind: ReasonKind::ComparedOnly,
            text,
        }
    }

    const fn outside_components(text: &'static str) -> Self {
        Self {
            kind: ReasonKind::OutsideComponents,
            text,
        }
    }

    const fn edge_unreachable(text: &'static str) -> Self {
        Self {
            kind: ReasonKind::EdgeUnreachable,
            text,
        }
    }
}

const COLLECTION_ENTRIES_PAST_NODES: Reason = Reason::unreachable(
    "Each entry's value is a node and each artifact's root one more, so an input with this \
     many entries has more nodes than input.maxNodes allows, which sets the same value and \
     refuses the input first.",
);

const STRINGS_PAST_ARTIFACT_BYTES: Reason = Reason::unreachable(
    "No decoded string is longer than the bytes that spell it, so the strings reach this \
     bound only past input.maxTotalArtifactBytes, which sets the same value and refuses the \
     input first.",
);

const MEMBER_PAST_INPUT_BOUND: Reason = Reason::edge_unreachable(
    "A member one byte over this bound is one byte over input.maxSingleArtifactBytes, which \
     sets the same value and refuses the input first.",
);

const REGISTRIES_UNDER_TOTAL: Reason = Reason::unreachable(
    "Each of the three registries is held to input.maxSingleArtifactBytes first, so together \
     they stay under this bound.",
);

const ONE_ENTRY_FINDING_UNDER_POLICY: Reason = Reason::edge_unreachable(
    "A policy is admitted only for an entry that yields a value, which leaves at most one \
     Entry Finding, so one under the count would be zero, which is no bound.",
);

const NO_ENTRY_CAUSES_UNDER_POLICY: Reason = Reason::unreachable(
    "Only an entry that yields no value leaves Entry statuses with causes, and a policy is \
     admitted only with a value, so whenever this bound governs the Entry domain its count \
     is zero.",
);

const LOCALE_RESOLUTION_COMPARED: Reason = Reason::compared_only(
    "Locale resolution runs only under the confirmed policy's bounds, so the capability's \
     value is only compared, with the minimum and with the policy's.",
);

const TARGET_GROUPING_COMPARED: Reason = Reason::compared_only(
    "Targets, groups, and hydration relations are resolved only under the confirmed \
     policy's bounds, so the capability's value is only compared, with the minimum and with \
     the policy's.",
);

const MARKERS_UNDER_MINIMUM: Reason = Reason::unreachable(
    "Every marker, an ordinary one or a terminal one, frames shorter than this bound's \
     minimum, so no admitted value is reached.",
);

const INPUT_BOUNDARY_OUTSIDE: Reason = Reason::outside_components(
    "Only the boundaries that admit an invocation's common inputs before the resolver starts \
     count it, which no component interval includes, and an input over it is refused there, \
     with no outcome.",
);

const LOCALE_DATA_OUTSIDE: Reason = Reason::outside_components(
    "Only the admission of the locale canonicalization data counts it, which no component \
     interval includes: each component case admits the data, or binds what it admitted, \
     before its start mark.",
);

const ENTRY_BOUNDARY_OUTSIDE: Reason = Reason::outside_components(
    "Only the entry boundaries an adapter applies before the invocation count it, which no \
     component interval includes, and an input over it is refused there, with no outcome.",
);

const NO_DIGEST_COLLISION: Reason = Reason::unreachable(
    "It counts comparisons inside a digest-collision bucket, and no input collides under \
     SHA-256, so the count stays at zero, under every admitted value.",
);

const RESERVE_SLOT_COMPARED: Reason = Reason::compared_only(
    "No invocation reads it: the capability's value is only compared with the minimum, and \
     an outcome holds at most one of each reserved record.",
);

const RESERVE_UNDER_MINIMUM: Reason = Reason::unreachable(
    "Outcome finalization checks the mandatory reserve against it, but the reserve, an \
     outcome envelope with at most each domain's terminal records and one cause, stays far \
     under the minimum, and a reserve past it would be a resolver defect, not an outcome.",
);

/// A bound whose cases one boundary holds.
const fn at(bound: AuthorityBound, boundary: &'static str, exact: Edge, first_over: Edge) -> Entry {
    Entry {
        bound,
        registration: Registration::Applies {
            at: holding(boundary, exact, first_over),
            also: &[],
        },
    }
}

/// A bound whose cases `at` holds, other intervals that count it holding
/// cases of their own.
const fn also(bound: AuthorityBound, at: Holding, also: &'static [Holding]) -> Entry {
    Entry {
        bound,
        registration: Registration::Applies { at, also },
    }
}

const fn holding(boundary: &'static str, exact: Edge, first_over: Edge) -> Holding {
    Holding {
        boundary,
        exact,
        first_over,
    }
}

/// A bound that names no boundary.
const fn no_boundary(bound: AuthorityBound, reason: Reason) -> Entry {
    Entry {
        bound,
        registration: Registration::NotApplicable(reason),
    }
}

/// Every bound, each once: the construction root's, the Resource Limit
/// Policy's, the capability's `policyComparable` bounds, then its
/// `bootstrapOnly` bounds, each authority's in the order it lists them.
#[rustfmt::skip]
pub(super) static REGISTRY: [Entry; 176] = {
    use AuthorityBound as A;
    use BootstrapGroup as B;
    use ConstructionBoundId as C;
    use Edge::{Held, Missing};
    use Group as G;
    const ENTRY_EVIDENCE_PROJECTION: &str = "entry-evidence-projection/0";
    const HYDRATION_RELATION_VALIDATION: &str = "hydration-relation-validation/0";
    const LOCALE_CANONICALIZATION: &str = "locale-canonicalization/0";
    const LOCALE_POLICY_RESOLUTION: &str = "locale-policy-resolution/0";
    const MINIMUM_FILE_MATERIALIZATION: &str = "minimum-file-materialization/0";
    const PROFILE_SELECTION: &str = "profile-selection/0";
    const PROGRAMMATIC_SNAPSHOT_ADMISSION: &str = "programmatic-snapshot-admission/0";
    const RESOLVER_CONSTRUCTION: &str = "resolver-construction/0";
    const RESOURCE_POLICY_BOOTSTRAP: &str = "resource-policy-bootstrap/0";
    const SHARED_EVIDENCE_PROJECTION: &str = "shared-evidence-projection/0";
    const STRUCTURAL_ADMISSION: &str = "structural-admission/0";
    const TARGET_AND_GROUP_RESOLUTION: &str = "target-and-group-resolution/0";
    [
        at(A::ConstructionRoot(C::InputMaxTotalArtifactBytes), RESOLVER_CONSTRUCTION,
            Held(&["construction-authority-admission/construction/committed/construction-total-artifact-bytes/exact"]),
            Held(&["construction-authority-admission/construction/committed/construction-total-artifact-bytes/first-over"])),
        at(A::ConstructionRoot(C::InputMaxSingleArtifactBytes), RESOLVER_CONSTRUCTION,
            Held(&["construction-authority-admission/construction/committed/construction-single-artifact-bytes/exact"]),
            Held(&["construction-authority-admission/construction/committed/construction-single-artifact-bytes/first-over"])),
        at(A::ConstructionRoot(C::InputMaxDepth), RESOLVER_CONSTRUCTION,
            Held(&["construction-authority-admission/construction/committed/construction-depth/exact"]),
            Held(&["construction-authority-admission/construction/committed/construction-depth/first-over"])),
        at(A::ConstructionRoot(C::InputMaxNodes), RESOLVER_CONSTRUCTION,
            Held(&["construction-authority-admission/construction/committed/construction-nodes/exact"]),
            Held(&["construction-authority-admission/construction/committed/construction-nodes/first-over"])),
        no_boundary(A::ConstructionRoot(C::InputMaxCollectionEntries), COLLECTION_ENTRIES_PAST_NODES),
        no_boundary(A::ConstructionRoot(C::InputMaxTotalStringBytes), STRINGS_PAST_ARTIFACT_BYTES),
        at(A::ConstructionRoot(C::InputMaxSingleStringBytes), RESOLVER_CONSTRUCTION,
            Held(&["construction-authority-admission/construction/committed/construction-single-string-bytes/exact"]),
            Held(&["construction-authority-admission/construction/committed/construction-single-string-bytes/first-over"])),
        at(A::ConstructionRoot(C::SchemaMaxConfigurationSchemas), RESOLVER_CONSTRUCTION,
            Held(&["construction-authority-admission/construction/committed/construction-configuration-schemas/exact"]),
            Held(&["construction-authority-admission/construction/committed/construction-configuration-schemas/first-over"])),
        at(A::ConstructionRoot(C::SchemaMaxSingleArtifactBytes), RESOLVER_CONSTRUCTION,
            Held(&["construction-authority-admission/construction/committed/construction-schema-single-artifact-bytes/exact"]),
            Held(&["construction-authority-admission/construction/committed/construction-schema-single-artifact-bytes/first-over"])),
        at(A::ConstructionRoot(C::SchemaMaxTotalArtifactBytes), RESOLVER_CONSTRUCTION,
            Held(&["construction-authority-admission/construction/committed/construction-schema-total-artifact-bytes/exact"]),
            Held(&["construction-authority-admission/construction/committed/construction-schema-total-artifact-bytes/first-over"])),
        at(A::ConstructionRoot(C::SchemaMaxNodes), RESOLVER_CONSTRUCTION,
            Held(&["construction-authority-admission/construction/committed/construction-schema-nodes/exact"]),
            Held(&["construction-authority-admission/construction/committed/construction-schema-nodes/first-over"])),
        at(A::ConstructionRoot(C::SchemaMaxReferences), RESOLVER_CONSTRUCTION,
            Held(&["construction-authority-admission/construction/committed/construction-schema-references/exact"]),
            Held(&["construction-authority-admission/construction/committed/construction-schema-references/first-over"])),
        at(A::ConstructionRoot(C::SchemaMaxValidationWorkUnits), RESOLVER_CONSTRUCTION,
            Held(&["construction-authority-admission/construction/committed/construction-schema-validation-work-units/exact"]),
            Held(&["construction-authority-admission/construction/committed/construction-schema-validation-work-units/first-over"])),
        at(A::ConstructionRoot(C::RegistryMaxRows), RESOLVER_CONSTRUCTION,
            Held(&["construction-authority-admission/construction/committed/construction-registry-rows/exact"]),
            Held(&["construction-authority-admission/construction/committed/construction-registry-rows/first-over"])),
        at(A::ConstructionRoot(C::RegistryMaxSingleMemberArtifactBytes), RESOLVER_CONSTRUCTION,
            Held(&["construction-authority-admission/construction/committed/construction-registry-single-member-artifact-bytes/exact"]),
            Missing(MEMBER_PAST_INPUT_BOUND)),
        no_boundary(A::ConstructionRoot(C::RegistryMaxTotalArtifactBytes), REGISTRIES_UNDER_TOTAL),
        at(A::ConstructionRoot(C::RegistryMaxValidationWorkUnits), RESOLVER_CONSTRUCTION,
            Held(&["construction-authority-admission/construction/committed/construction-registry-validation-work-units/exact"]),
            Held(&["construction-authority-admission/construction/committed/construction-registry-validation-work-units/first-over"])),
        at(A::ConstructionRoot(C::CrossAuthorityMaxChecks), RESOLVER_CONSTRUCTION,
            Held(&["construction-authority-admission/construction/committed/construction-cross-authority-checks/exact"]),
            Held(&["construction-authority-admission/construction/committed/construction-cross-authority-checks/first-over"])),
        at(A::policy(G::ConfigurationInput, "maxNodes"), RESOURCE_POLICY_BOOTSTRAP,
            Held(&["resource-policy-bootstrap/resource-policy/policy-only/recheck-nodes/exact"]),
            Held(&["resource-policy-bootstrap/resource-policy/policy-only/recheck-nodes/first-over"])),
        at(A::policy(G::ConfigurationInput, "maxDepth"), RESOURCE_POLICY_BOOTSTRAP,
            Held(&["resource-policy-bootstrap/resource-policy/policy-only/recheck-depth/exact"]),
            Held(&["resource-policy-bootstrap/resource-policy/policy-only/recheck-depth/first-over"])),
        at(A::policy(G::ConfigurationInput, "maxCollectionEntries"), RESOURCE_POLICY_BOOTSTRAP,
            Held(&["resource-policy-bootstrap/resource-policy/policy-only/recheck-collection-entries/exact"]),
            Held(&["resource-policy-bootstrap/resource-policy/policy-only/recheck-collection-entries/first-over"])),
        at(A::policy(G::ConfigurationInput, "maxTotalStringBytes"), RESOURCE_POLICY_BOOTSTRAP,
            Held(&["resource-policy-bootstrap/resource-policy/policy-only/recheck-total-string-bytes/exact"]),
            Held(&["resource-policy-bootstrap/resource-policy/policy-only/recheck-total-string-bytes/first-over"])),
        at(A::policy(G::ConfigurationInput, "maxSingleStringBytes"), RESOURCE_POLICY_BOOTSTRAP,
            Held(&["resource-policy-bootstrap/resource-policy/policy-only/recheck-single-string-bytes/exact"]),
            Held(&["resource-policy-bootstrap/resource-policy/policy-only/recheck-single-string-bytes/first-over"])),
        at(A::policy(G::ConfigurationInput, "maxProfiles"), RESOURCE_POLICY_BOOTSTRAP,
            Held(&["resource-policy-bootstrap/resource-policy/two-profiles/recheck-profiles/exact"]),
            Held(&["resource-policy-bootstrap/resource-policy/two-profiles/recheck-profiles/first-over"])),
        at(A::policy(G::ConfigurationInput, "maxProfileIdBytes"), RESOURCE_POLICY_BOOTSTRAP,
            Held(&["resource-policy-bootstrap/resource-policy/policy-only/recheck-profile-id-bytes/exact"]),
            Held(&["resource-policy-bootstrap/resource-policy/policy-only/recheck-profile-id-bytes/first-over"])),
        at(A::policy(G::ConfigurationInput, "maxStructuralAnalysisUnits"), RESOURCE_POLICY_BOOTSTRAP,
            Held(&["resource-policy-bootstrap/resource-policy/policy-only/recheck-structural-units/exact"]),
            Held(&["resource-policy-bootstrap/resource-policy/policy-only/recheck-structural-units/first-over"])),
        also(A::policy(G::LocaleResolution, "maxLocaleIdentifierBytes"),
            holding(LOCALE_CANONICALIZATION,
                Held(&[
                    "locale-canonicalization/locale-canonicalization/minimal/locale-raw-identifier-bytes/exact",
                    "locale-canonicalization/locale-canonicalization/expanding-alias/locale-canonical-identifier-bytes/exact",
                ]),
                Held(&[
                    "locale-canonicalization/locale-canonicalization/minimal/locale-raw-identifier-bytes/first-over",
                    "locale-canonicalization/locale-canonicalization/expanding-alias/locale-canonical-identifier-bytes/first-over",
                ])),
            &[
                holding(LOCALE_POLICY_RESOLUTION,
                    Held(&[
                        "locale-policy-resolution/locale-policy-resolution/minimal/resolution-raw-identifier-bytes/exact",
                        "locale-policy-resolution/locale-policy-resolution/expanding-alias/resolution-canonical-identifier-bytes/exact",
                    ]),
                    Held(&[
                        "locale-policy-resolution/locale-policy-resolution/minimal/resolution-raw-identifier-bytes/first-over",
                        "locale-policy-resolution/locale-policy-resolution/expanding-alias/resolution-canonical-identifier-bytes/first-over",
                    ])),
            ]),
        at(A::policy(G::LocaleResolution, "maxLocaleOccurrences"), LOCALE_POLICY_RESOLUTION,
            Held(&[
                "locale-policy-resolution/locale-policy-resolution/multi/resolution-locale-occurrences/exact",
                "locale-policy-resolution/locale-policy-resolution/every-role/resolution-locale-occurrences/exact",
            ]),
            Held(&[
                "locale-policy-resolution/locale-policy-resolution/multi/resolution-locale-occurrences/first-over",
                "locale-policy-resolution/locale-policy-resolution/every-role/resolution-locale-occurrences/first-over",
            ])),
        at(A::policy(G::LocaleResolution, "maxRequestedLocales"), LOCALE_POLICY_RESOLUTION,
            Held(&["locale-policy-resolution/locale-policy-resolution/multi/resolution-requested-locales/exact"]),
            Held(&["locale-policy-resolution/locale-policy-resolution/multi/resolution-requested-locales/first-over"])),
        at(A::policy(G::LocaleResolution, "maxNegotiationAliases"), LOCALE_POLICY_RESOLUTION,
            Held(&["locale-policy-resolution/locale-policy-resolution/every-role/resolution-negotiation-aliases/exact"]),
            Held(&["locale-policy-resolution/locale-policy-resolution/every-role/resolution-negotiation-aliases/first-over"])),
        at(A::policy(G::LocaleResolution, "maxFallbackSources"), LOCALE_POLICY_RESOLUTION,
            Held(&["locale-policy-resolution/locale-policy-resolution/every-role/resolution-fallback-sources/exact"]),
            Held(&["locale-policy-resolution/locale-policy-resolution/every-role/resolution-fallback-sources/first-over"])),
        at(A::policy(G::LocaleResolution, "maxFallbackCandidatesPerSource"), LOCALE_POLICY_RESOLUTION,
            Held(&["locale-policy-resolution/locale-policy-resolution/every-role/resolution-fallback-candidates-per-source/exact"]),
            Held(&["locale-policy-resolution/locale-policy-resolution/every-role/resolution-fallback-candidates-per-source/first-over"])),
        at(A::policy(G::LocaleResolution, "maxCoverageRules"), LOCALE_POLICY_RESOLUTION,
            Held(&["locale-policy-resolution/locale-policy-resolution/every-role/resolution-coverage-rules/exact"]),
            Held(&["locale-policy-resolution/locale-policy-resolution/every-role/resolution-coverage-rules/first-over"])),
        at(A::policy(G::LocaleResolution, "maxCoverageLocaleSelectorOccurrences"), LOCALE_POLICY_RESOLUTION,
            Held(&["locale-policy-resolution/locale-policy-resolution/every-role/resolution-coverage-locale-selector-occurrences/exact"]),
            Held(&["locale-policy-resolution/locale-policy-resolution/every-role/resolution-coverage-locale-selector-occurrences/first-over"])),
        at(A::policy(G::LocaleResolution, "maxCoverageSurfaceSelectorOccurrences"), LOCALE_POLICY_RESOLUTION,
            Held(&["locale-policy-resolution/locale-policy-resolution/every-role/resolution-coverage-surface-selector-occurrences/exact"]),
            Held(&["locale-policy-resolution/locale-policy-resolution/every-role/resolution-coverage-surface-selector-occurrences/first-over"])),
        at(A::policy(G::LocaleResolution, "maxCoverageDecisionCells"), LOCALE_POLICY_RESOLUTION,
            Held(&["locale-policy-resolution/locale-policy-resolution/every-role/resolution-coverage-decision-cells/exact"]),
            Held(&["locale-policy-resolution/locale-policy-resolution/every-role/resolution-coverage-decision-cells/first-over"])),
        at(A::policy(G::LocaleResolution, "maxCoverageRuleCellComparisons"), LOCALE_POLICY_RESOLUTION,
            Held(&["locale-policy-resolution/locale-policy-resolution/every-role/resolution-coverage-rule-cell-comparisons/exact"]),
            Held(&["locale-policy-resolution/locale-policy-resolution/every-role/resolution-coverage-rule-cell-comparisons/first-over"])),
        at(A::policy(G::ArtifactAdmission, "maxArtifacts"), RESOURCE_POLICY_BOOTSTRAP,
            Held(&["resource-policy-bootstrap/resource-policy/mixed/recheck-artifacts/exact"]),
            Held(&["resource-policy-bootstrap/resource-policy/mixed/recheck-artifacts/first-over"])),
        at(A::policy(G::ArtifactAdmission, "maxPolicyArtifacts"), RESOURCE_POLICY_BOOTSTRAP,
            Held(&["resource-policy-bootstrap/resource-policy/mixed/recheck-policy-artifacts/exact"]),
            Held(&["resource-policy-bootstrap/resource-policy/mixed/recheck-policy-artifacts/first-over"])),
        at(A::policy(G::ArtifactAdmission, "maxTargetProfileArtifacts"), RESOURCE_POLICY_BOOTSTRAP,
            Held(&["resource-policy-bootstrap/resource-policy/many-artifacts/recheck-target-profile-artifacts/exact"]),
            Held(&["resource-policy-bootstrap/resource-policy/many-artifacts/recheck-target-profile-artifacts/first-over"])),
        at(A::policy(G::ArtifactAdmission, "maxArtifactReferences"), RESOURCE_POLICY_BOOTSTRAP,
            Held(&["resource-policy-bootstrap/resource-policy/policy-only/recheck-artifact-references/exact"]),
            Held(&["resource-policy-bootstrap/resource-policy/policy-only/recheck-artifact-references/first-over"])),
        at(A::policy(G::ArtifactAdmission, "maxSingleArtifactCanonicalBytes"), RESOURCE_POLICY_BOOTSTRAP,
            Held(&["resource-policy-bootstrap/resource-policy/mixed/recheck-single-artifact-canonical-bytes/exact"]),
            Held(&["resource-policy-bootstrap/resource-policy/mixed/recheck-single-artifact-canonical-bytes/first-over"])),
        at(A::policy(G::ArtifactAdmission, "maxTotalArtifactCanonicalBytes"), RESOURCE_POLICY_BOOTSTRAP,
            Held(&["resource-policy-bootstrap/resource-policy/mixed/recheck-total-artifact-canonical-bytes/exact"]),
            Held(&["resource-policy-bootstrap/resource-policy/mixed/recheck-total-artifact-canonical-bytes/first-over"])),
        at(A::policy(G::ArtifactAdmission, "maxSingleReferenceCanonicalBytes"), RESOURCE_POLICY_BOOTSTRAP,
            Held(&["resource-policy-bootstrap/resource-policy/policy-only/recheck-single-reference-canonical-bytes/exact"]),
            Held(&["resource-policy-bootstrap/resource-policy/policy-only/recheck-single-reference-canonical-bytes/first-over"])),
        at(A::policy(G::ArtifactAdmission, "maxTotalReferenceCanonicalBytes"), RESOURCE_POLICY_BOOTSTRAP,
            Held(&["resource-policy-bootstrap/resource-policy/policy-only/recheck-total-reference-canonical-bytes/exact"]),
            Held(&["resource-policy-bootstrap/resource-policy/policy-only/recheck-total-reference-canonical-bytes/first-over"])),
        at(A::policy(G::TargetGrouping, "maxTargetProfiles"), LOCALE_POLICY_RESOLUTION,
            Held(&["locale-policy-resolution/locale-policy-resolution/every-role/target-profiles/exact"]),
            Held(&["locale-policy-resolution/locale-policy-resolution/every-role/target-profiles/first-over"])),
        also(A::policy(G::TargetGrouping, "maxTargetIdBytes"),
            holding(TARGET_AND_GROUP_RESOLUTION,
                Held(&["target-and-group-resolution/target-and-group/storefront/target-id-bytes/exact"]),
                Held(&["target-and-group-resolution/target-and-group/storefront/target-id-bytes/first-over"])),
            &[
                holding(HYDRATION_RELATION_VALIDATION,
                    Held(&["hydration-relation-validation/hydration/storefront/hydration-endpoint-bytes/exact"]),
                    Held(&["hydration-relation-validation/hydration/storefront/hydration-endpoint-bytes/first-over"])),
            ]),
        at(A::policy(G::TargetGrouping, "maxDeploymentGroups"), TARGET_AND_GROUP_RESOLUTION,
            Held(&["target-and-group-resolution/target-and-group/many-groups/deployment-groups/exact"]),
            Held(&["target-and-group-resolution/target-and-group/many-groups/deployment-groups/first-over"])),
        at(A::policy(G::TargetGrouping, "maxGroupIdBytes"), TARGET_AND_GROUP_RESOLUTION,
            Held(&["target-and-group-resolution/target-and-group/storefront/group-id-bytes/exact"]),
            Held(&["target-and-group-resolution/target-and-group/storefront/group-id-bytes/first-over"])),
        at(A::policy(G::TargetGrouping, "maxMembersPerGroup"), TARGET_AND_GROUP_RESOLUTION,
            Held(&["target-and-group-resolution/target-and-group/storefront/members-per-group/exact"]),
            Held(&["target-and-group-resolution/target-and-group/storefront/members-per-group/first-over"])),
        at(A::policy(G::TargetGrouping, "maxMembershipOccurrences"), TARGET_AND_GROUP_RESOLUTION,
            Held(&["target-and-group-resolution/target-and-group/storefront/membership-occurrences/exact"]),
            Held(&["target-and-group-resolution/target-and-group/storefront/membership-occurrences/first-over"])),
        at(A::policy(G::TargetGrouping, "maxHydrationRelations"), HYDRATION_RELATION_VALIDATION,
            Held(&["hydration-relation-validation/hydration/fan-out-fan-in/hydration-relations/exact"]),
            Held(&["hydration-relation-validation/hydration/fan-out-fan-in/hydration-relations/first-over"])),
        at(A::policy(G::DiagnosticsEntry, "maxFindingOccurrences"), ENTRY_EVIDENCE_PROJECTION,
            Held(&["entry-evidence/evidence/blocked/policy-entry-finding-occurrences/exact"]),
            Held(&["entry-evidence/evidence/blocked/policy-entry-finding-occurrences/first-over"])),
        at(A::policy(G::DiagnosticsEntry, "maxFindings"), ENTRY_EVIDENCE_PROJECTION,
            Held(&["entry-evidence/evidence/unsupported-profile-revision/policy-entry-findings/exact"]),
            Missing(ONE_ENTRY_FINDING_UNDER_POLICY)),
        at(A::policy(G::DiagnosticsEntry, "maxRelatedEvidencePerOccurrenceGroup"), ENTRY_EVIDENCE_PROJECTION,
            Held(&["entry-evidence/evidence/selector-past-policy/policy-entry-related-evidence-per-occurrence-group/exact"]),
            Held(&["entry-evidence/evidence/selector-past-policy/policy-entry-related-evidence-per-occurrence-group/first-over"])),
        at(A::policy(G::DiagnosticsEntry, "maxRelatedEvidenceOccurrences"), ENTRY_EVIDENCE_PROJECTION,
            Held(&["entry-evidence/evidence/selector-past-policy/policy-entry-related-evidence-occurrences/exact"]),
            Held(&["entry-evidence/evidence/selector-past-policy/policy-entry-related-evidence-occurrences/first-over"])),
        at(A::policy(G::DiagnosticsEntry, "maxSingleEvidenceBytes"), ENTRY_EVIDENCE_PROJECTION,
            Held(&["entry-evidence/evidence/blocked/policy-entry-single-evidence-bytes/exact"]),
            Held(&["entry-evidence/evidence/blocked/policy-entry-single-evidence-bytes/first-over"])),
        at(A::policy(G::DiagnosticsEntry, "maxTotalEvidenceBytes"), ENTRY_EVIDENCE_PROJECTION,
            Held(&["entry-evidence/evidence/blocked/policy-entry-total-evidence-bytes/exact"]),
            Held(&["entry-evidence/evidence/blocked/policy-entry-total-evidence-bytes/first-over"])),
        at(A::policy(G::DiagnosticsEntry, "maxEvaluationStatusEntries"), ENTRY_EVIDENCE_PROJECTION,
            Held(&["entry-evidence/evidence/storefront/entry-evaluation-status-entries/exact"]),
            Held(&["entry-evidence/evidence/storefront/policy-entry-evaluation-status-entries/first-over"])),
        no_boundary(A::policy(G::DiagnosticsEntry, "maxSuppressionCausesPerStatus"), NO_ENTRY_CAUSES_UNDER_POLICY),
        no_boundary(A::policy(G::DiagnosticsEntry, "maxSuppressionCauseOccurrences"), NO_ENTRY_CAUSES_UNDER_POLICY),
        at(A::policy(G::DiagnosticsEntry, "maxRecords"), ENTRY_EVIDENCE_PROJECTION,
            Held(&["entry-evidence/evidence/storefront/entry-records/exact"]),
            Held(&["entry-evidence/evidence/storefront/entry-records/first-over"])),
        at(A::policy(G::DiagnosticsEntry, "maxTotalCanonicalBytes"), ENTRY_EVIDENCE_PROJECTION,
            Held(&["entry-evidence/evidence/storefront/entry-total-canonical-bytes/exact"]),
            Held(&["entry-evidence/evidence/storefront/entry-total-canonical-bytes/first-over"])),
        at(A::policy(G::DiagnosticsShared, "maxFindingOccurrences"), SHARED_EVIDENCE_PROJECTION,
            Held(&["shared-evidence/evidence/blocked/shared-finding-occurrences/exact"]),
            Held(&["shared-evidence/evidence/blocked/shared-finding-occurrences/first-over"])),
        at(A::policy(G::DiagnosticsShared, "maxFindings"), SHARED_EVIDENCE_PROJECTION,
            Held(&["shared-evidence/evidence/blocked/shared-findings/exact"]),
            Held(&["shared-evidence/evidence/blocked/shared-findings/first-over"])),
        at(A::policy(G::DiagnosticsShared, "maxEvaluationStatusEntries"), SHARED_EVIDENCE_PROJECTION,
            Held(&["shared-evidence/evidence/storefront/shared-evaluation-status-entries/exact"]),
            Held(&["shared-evidence/evidence/storefront/shared-evaluation-status-entries/first-over"])),
        at(A::policy(G::DiagnosticsShared, "maxSuppressionCausesPerStatus"), SHARED_EVIDENCE_PROJECTION,
            Held(&["shared-evidence/evidence/blocked/shared-suppression-causes-per-status/exact"]),
            Held(&["shared-evidence/evidence/blocked/shared-suppression-causes-per-status/first-over"])),
        at(A::policy(G::DiagnosticsShared, "maxSuppressionCauseOccurrences"), SHARED_EVIDENCE_PROJECTION,
            Held(&["shared-evidence/evidence/blocked/shared-suppression-cause-occurrences/exact"]),
            Held(&["shared-evidence/evidence/blocked/shared-suppression-cause-occurrences/first-over"])),
        at(A::policy(G::DiagnosticsShared, "maxRecords"), SHARED_EVIDENCE_PROJECTION,
            Held(&["shared-evidence/evidence/storefront/shared-records/exact"]),
            Held(&["shared-evidence/evidence/storefront/shared-records/first-over"])),
        at(A::policy(G::DiagnosticsShared, "maxTotalCanonicalBytes"), SHARED_EVIDENCE_PROJECTION,
            Held(&["shared-evidence/evidence/storefront/shared-total-canonical-bytes/exact"]),
            Held(&["shared-evidence/evidence/storefront/shared-total-canonical-bytes/first-over"])),
        at(A::comparable(G::ConfigurationInput, "maxNodes"), MINIMUM_FILE_MATERIALIZATION,
            Held(&["file-materialization/minimal/nodes/exact"]),
            Held(&["file-materialization/minimal/nodes/first-over"])),
        at(A::comparable(G::ConfigurationInput, "maxDepth"), MINIMUM_FILE_MATERIALIZATION,
            Held(&["file-materialization/minimal/depth/exact"]),
            Held(&["file-materialization/minimal/depth/first-over"])),
        at(A::comparable(G::ConfigurationInput, "maxCollectionEntries"), MINIMUM_FILE_MATERIALIZATION,
            Held(&["file-materialization/minimal/collection-entries/exact"]),
            Held(&["file-materialization/minimal/collection-entries/first-over"])),
        at(A::comparable(G::ConfigurationInput, "maxTotalStringBytes"), MINIMUM_FILE_MATERIALIZATION,
            Held(&["file-materialization/minimal/total-string-bytes/exact"]),
            Held(&["file-materialization/minimal/total-string-bytes/first-over"])),
        at(A::comparable(G::ConfigurationInput, "maxSingleStringBytes"), MINIMUM_FILE_MATERIALIZATION,
            Held(&["file-materialization/minimal/single-string-bytes/exact"]),
            Held(&["file-materialization/minimal/single-string-bytes/first-over"])),
        at(A::comparable(G::ConfigurationInput, "maxProfiles"), PROFILE_SELECTION,
            Held(&["profile-selection/two-profiles/profiles/exact/app"]),
            Held(&["profile-selection/two-profiles/profiles/first-over/app"])),
        at(A::comparable(G::ConfigurationInput, "maxProfileIdBytes"), PROFILE_SELECTION,
            Held(&["profile-selection/minimal/profile-id-bytes/exact/absent"]),
            Held(&["profile-selection/minimal/profile-id-bytes/first-over/absent"])),
        at(A::comparable(G::ConfigurationInput, "maxStructuralAnalysisUnits"), STRUCTURAL_ADMISSION,
            Held(&["structural-analysis/minimal/structural-units/exact"]),
            Held(&["structural-analysis/minimal/structural-units/first-over"])),
        no_boundary(A::comparable(G::LocaleResolution, "maxLocaleIdentifierBytes"), LOCALE_RESOLUTION_COMPARED),
        no_boundary(A::comparable(G::LocaleResolution, "maxLocaleOccurrences"), LOCALE_RESOLUTION_COMPARED),
        no_boundary(A::comparable(G::LocaleResolution, "maxRequestedLocales"), LOCALE_RESOLUTION_COMPARED),
        no_boundary(A::comparable(G::LocaleResolution, "maxNegotiationAliases"), LOCALE_RESOLUTION_COMPARED),
        no_boundary(A::comparable(G::LocaleResolution, "maxFallbackSources"), LOCALE_RESOLUTION_COMPARED),
        no_boundary(A::comparable(G::LocaleResolution, "maxFallbackCandidatesPerSource"), LOCALE_RESOLUTION_COMPARED),
        no_boundary(A::comparable(G::LocaleResolution, "maxCoverageRules"), LOCALE_RESOLUTION_COMPARED),
        no_boundary(A::comparable(G::LocaleResolution, "maxCoverageLocaleSelectorOccurrences"), LOCALE_RESOLUTION_COMPARED),
        no_boundary(A::comparable(G::LocaleResolution, "maxCoverageSurfaceSelectorOccurrences"), LOCALE_RESOLUTION_COMPARED),
        no_boundary(A::comparable(G::LocaleResolution, "maxCoverageDecisionCells"), LOCALE_RESOLUTION_COMPARED),
        no_boundary(A::comparable(G::LocaleResolution, "maxCoverageRuleCellComparisons"), LOCALE_RESOLUTION_COMPARED),
        at(A::comparable(G::ArtifactAdmission, "maxArtifacts"), RESOURCE_POLICY_BOOTSTRAP,
            Held(&["resource-policy-bootstrap/resource-policy/mixed/bootstrap-artifacts/exact"]),
            Held(&["resource-policy-bootstrap/resource-policy/mixed/bootstrap-artifacts/first-over"])),
        at(A::comparable(G::ArtifactAdmission, "maxPolicyArtifacts"), RESOURCE_POLICY_BOOTSTRAP,
            Held(&["resource-policy-bootstrap/resource-policy/mixed/bootstrap-policy-artifacts/exact"]),
            Held(&["resource-policy-bootstrap/resource-policy/mixed/bootstrap-policy-artifacts/first-over"])),
        at(A::comparable(G::ArtifactAdmission, "maxTargetProfileArtifacts"), RESOURCE_POLICY_BOOTSTRAP,
            Held(&["resource-policy-bootstrap/resource-policy/many-artifacts/bootstrap-target-profile-artifacts/exact"]),
            Held(&["resource-policy-bootstrap/resource-policy/many-artifacts/bootstrap-target-profile-artifacts/first-over"])),
        at(A::comparable(G::ArtifactAdmission, "maxArtifactReferences"), RESOURCE_POLICY_BOOTSTRAP,
            Held(&["resource-policy-bootstrap/resource-policy/policy-only/bootstrap-artifact-references/exact"]),
            Held(&["resource-policy-bootstrap/resource-policy/policy-only/bootstrap-artifact-references/first-over"])),
        at(A::comparable(G::ArtifactAdmission, "maxSingleArtifactCanonicalBytes"), RESOURCE_POLICY_BOOTSTRAP,
            Held(&["resource-policy-bootstrap/resource-policy/mixed/bootstrap-single-artifact-canonical-bytes/exact"]),
            Held(&["resource-policy-bootstrap/resource-policy/mixed/bootstrap-single-artifact-canonical-bytes/first-over"])),
        at(A::comparable(G::ArtifactAdmission, "maxTotalArtifactCanonicalBytes"), RESOURCE_POLICY_BOOTSTRAP,
            Held(&["resource-policy-bootstrap/resource-policy/mixed/bootstrap-total-artifact-canonical-bytes/exact"]),
            Held(&["resource-policy-bootstrap/resource-policy/mixed/bootstrap-total-artifact-canonical-bytes/first-over"])),
        at(A::comparable(G::ArtifactAdmission, "maxSingleReferenceCanonicalBytes"), RESOURCE_POLICY_BOOTSTRAP,
            Held(&["resource-policy-bootstrap/resource-policy/policy-only/bootstrap-single-reference-canonical-bytes/exact"]),
            Held(&["resource-policy-bootstrap/resource-policy/policy-only/bootstrap-single-reference-canonical-bytes/first-over"])),
        at(A::comparable(G::ArtifactAdmission, "maxTotalReferenceCanonicalBytes"), RESOURCE_POLICY_BOOTSTRAP,
            Held(&["resource-policy-bootstrap/resource-policy/policy-only/bootstrap-total-reference-canonical-bytes/exact"]),
            Held(&["resource-policy-bootstrap/resource-policy/policy-only/bootstrap-total-reference-canonical-bytes/first-over"])),
        no_boundary(A::comparable(G::TargetGrouping, "maxTargetProfiles"), TARGET_GROUPING_COMPARED),
        no_boundary(A::comparable(G::TargetGrouping, "maxTargetIdBytes"), TARGET_GROUPING_COMPARED),
        no_boundary(A::comparable(G::TargetGrouping, "maxDeploymentGroups"), TARGET_GROUPING_COMPARED),
        no_boundary(A::comparable(G::TargetGrouping, "maxGroupIdBytes"), TARGET_GROUPING_COMPARED),
        no_boundary(A::comparable(G::TargetGrouping, "maxMembersPerGroup"), TARGET_GROUPING_COMPARED),
        no_boundary(A::comparable(G::TargetGrouping, "maxMembershipOccurrences"), TARGET_GROUPING_COMPARED),
        no_boundary(A::comparable(G::TargetGrouping, "maxHydrationRelations"), TARGET_GROUPING_COMPARED),
        at(A::comparable(G::DiagnosticsEntry, "maxFindingOccurrences"), ENTRY_EVIDENCE_PROJECTION,
            Held(&["entry-evidence/evidence/inadmissible/entry-finding-occurrences/exact"]),
            Held(&["entry-evidence/evidence/inadmissible/entry-finding-occurrences/first-over"])),
        at(A::comparable(G::DiagnosticsEntry, "maxFindings"), ENTRY_EVIDENCE_PROJECTION,
            Held(&["entry-evidence/evidence/inadmissible/entry-findings/exact"]),
            Held(&["entry-evidence/evidence/inadmissible/entry-findings/first-over"])),
        at(A::comparable(G::DiagnosticsEntry, "maxRelatedEvidencePerOccurrenceGroup"), ENTRY_EVIDENCE_PROJECTION,
            Held(&["entry-evidence/evidence/inadmissible/entry-related-evidence-per-occurrence-group/exact"]),
            Held(&["entry-evidence/evidence/inadmissible/entry-related-evidence-per-occurrence-group/first-over"])),
        at(A::comparable(G::DiagnosticsEntry, "maxRelatedEvidenceOccurrences"), ENTRY_EVIDENCE_PROJECTION,
            Held(&["entry-evidence/evidence/inadmissible/entry-related-evidence-occurrences/exact"]),
            Held(&["entry-evidence/evidence/inadmissible/entry-related-evidence-occurrences/first-over"])),
        at(A::comparable(G::DiagnosticsEntry, "maxSingleEvidenceBytes"), ENTRY_EVIDENCE_PROJECTION,
            Held(&["entry-evidence/evidence/inadmissible/entry-single-evidence-bytes/exact"]),
            Held(&["entry-evidence/evidence/inadmissible/entry-single-evidence-bytes/first-over"])),
        at(A::comparable(G::DiagnosticsEntry, "maxTotalEvidenceBytes"), ENTRY_EVIDENCE_PROJECTION,
            Held(&["entry-evidence/evidence/inadmissible/entry-total-evidence-bytes/exact"]),
            Held(&["entry-evidence/evidence/inadmissible/entry-total-evidence-bytes/first-over"])),
        at(A::comparable(G::DiagnosticsEntry, "maxEvaluationStatusEntries"), ENTRY_EVIDENCE_PROJECTION,
            Held(&["entry-evidence/evidence/storefront/entry-evaluation-status-entries/exact"]),
            Held(&["entry-evidence/evidence/storefront/entry-evaluation-status-entries/first-over"])),
        at(A::comparable(G::DiagnosticsEntry, "maxSuppressionCausesPerStatus"), ENTRY_EVIDENCE_PROJECTION,
            Held(&["entry-evidence/evidence/inadmissible/entry-suppression-causes-per-status/exact"]),
            Held(&["entry-evidence/evidence/inadmissible/entry-suppression-causes-per-status/first-over"])),
        at(A::comparable(G::DiagnosticsEntry, "maxSuppressionCauseOccurrences"), ENTRY_EVIDENCE_PROJECTION,
            Held(&["entry-evidence/evidence/inadmissible/entry-suppression-cause-occurrences/exact"]),
            Held(&["entry-evidence/evidence/inadmissible/entry-suppression-cause-occurrences/first-over"])),
        at(A::comparable(G::DiagnosticsEntry, "maxRecords"), ENTRY_EVIDENCE_PROJECTION,
            Held(&["entry-evidence/evidence/inadmissible/capability-entry-records/exact"]),
            Held(&["entry-evidence/evidence/inadmissible/capability-entry-records/first-over"])),
        at(A::comparable(G::DiagnosticsEntry, "maxTotalCanonicalBytes"), ENTRY_EVIDENCE_PROJECTION,
            Held(&["entry-evidence/evidence/inadmissible/capability-entry-total-canonical-bytes/exact"]),
            Held(&["entry-evidence/evidence/inadmissible/capability-entry-total-canonical-bytes/first-over"])),
        at(A::comparable(G::DiagnosticsShared, "maxFindingOccurrences"), SHARED_EVIDENCE_PROJECTION,
            Held(&["shared-evidence/evidence/no-policy/capability-shared-finding-occurrences/exact"]),
            Held(&["shared-evidence/evidence/no-policy/capability-shared-finding-occurrences/first-over"])),
        at(A::comparable(G::DiagnosticsShared, "maxFindings"), SHARED_EVIDENCE_PROJECTION,
            Held(&["shared-evidence/evidence/no-policy/capability-shared-findings/exact"]),
            Held(&["shared-evidence/evidence/no-policy/capability-shared-findings/first-over"])),
        at(A::comparable(G::DiagnosticsShared, "maxEvaluationStatusEntries"), SHARED_EVIDENCE_PROJECTION,
            Held(&["shared-evidence/evidence/no-policy/capability-shared-evaluation-status-entries/exact"]),
            Held(&["shared-evidence/evidence/no-policy/capability-shared-evaluation-status-entries/first-over"])),
        at(A::comparable(G::DiagnosticsShared, "maxSuppressionCausesPerStatus"), SHARED_EVIDENCE_PROJECTION,
            Held(&["shared-evidence/evidence/no-policy/capability-shared-suppression-causes-per-status/exact"]),
            Held(&["shared-evidence/evidence/no-policy/capability-shared-suppression-causes-per-status/first-over"])),
        at(A::comparable(G::DiagnosticsShared, "maxSuppressionCauseOccurrences"), SHARED_EVIDENCE_PROJECTION,
            Held(&["shared-evidence/evidence/no-policy/capability-shared-suppression-cause-occurrences/exact"]),
            Held(&["shared-evidence/evidence/no-policy/capability-shared-suppression-cause-occurrences/first-over"])),
        at(A::comparable(G::DiagnosticsShared, "maxRecords"), SHARED_EVIDENCE_PROJECTION,
            Held(&["shared-evidence/evidence/no-policy/capability-shared-records/exact"]),
            Held(&["shared-evidence/evidence/no-policy/capability-shared-records/first-over"])),
        at(A::comparable(G::DiagnosticsShared, "maxTotalCanonicalBytes"), SHARED_EVIDENCE_PROJECTION,
            Held(&["shared-evidence/evidence/no-policy/capability-shared-total-canonical-bytes/exact"]),
            Held(&["shared-evidence/evidence/no-policy/capability-shared-total-canonical-bytes/first-over"])),
        at(A::bootstrap(B::RawInput, "maxFileBytes"), MINIMUM_FILE_MATERIALIZATION,
            Held(&["file-materialization/minimal/file-bytes/exact"]),
            Held(&["file-materialization/minimal/file-bytes/first-over"])),
        at(A::bootstrap(B::RawInput, "maxParserTokens"), MINIMUM_FILE_MATERIALIZATION,
            Held(&["file-materialization/minimal/parser-tokens/exact"]),
            Held(&["file-materialization/minimal/parser-tokens/first-over"])),
        at(A::bootstrap(B::Snapshot, "maxNodes"), PROGRAMMATIC_SNAPSHOT_ADMISSION,
            Held(&["programmatic-snapshot-admission/snapshot/minimal/snapshot-nodes/exact"]),
            Held(&["programmatic-snapshot-admission/snapshot/minimal/snapshot-nodes/first-over"])),
        at(A::bootstrap(B::Snapshot, "maxDepth"), PROGRAMMATIC_SNAPSHOT_ADMISSION,
            Held(&["programmatic-snapshot-admission/snapshot/minimal/snapshot-depth/exact"]),
            Held(&["programmatic-snapshot-admission/snapshot/minimal/snapshot-depth/first-over"])),
        at(A::bootstrap(B::Snapshot, "maxCollectionEntries"), PROGRAMMATIC_SNAPSHOT_ADMISSION,
            Held(&["programmatic-snapshot-admission/snapshot/minimal/snapshot-collection-entries/exact"]),
            Held(&["programmatic-snapshot-admission/snapshot/minimal/snapshot-collection-entries/first-over"])),
        at(A::bootstrap(B::Snapshot, "maxTotalStringBytes"), PROGRAMMATIC_SNAPSHOT_ADMISSION,
            Held(&["programmatic-snapshot-admission/snapshot/minimal/snapshot-total-string-bytes/exact"]),
            Held(&["programmatic-snapshot-admission/snapshot/minimal/snapshot-total-string-bytes/first-over"])),
        at(A::bootstrap(B::Snapshot, "maxSingleStringBytes"), PROGRAMMATIC_SNAPSHOT_ADMISSION,
            Held(&["programmatic-snapshot-admission/snapshot/minimal/snapshot-single-string-bytes/exact"]),
            Held(&["programmatic-snapshot-admission/snapshot/minimal/snapshot-single-string-bytes/first-over"])),
        at(A::bootstrap(B::Snapshot, "maxRejectedMarkers"), PROGRAMMATIC_SNAPSHOT_ADMISSION,
            Held(&["programmatic-snapshot-admission/snapshot/many-markers/snapshot-rejected-markers/exact"]),
            Held(&["programmatic-snapshot-admission/snapshot/many-markers/snapshot-rejected-markers/first-over"])),
        at(A::bootstrap(B::Snapshot, "maxEnvelopeCanonicalBytes"), PROGRAMMATIC_SNAPSHOT_ADMISSION,
            Held(&["programmatic-snapshot-admission/snapshot/trailing-string/snapshot-envelope-canonical-bytes/exact"]),
            Held(&["programmatic-snapshot-admission/snapshot/trailing-string/snapshot-envelope-canonical-bytes/first-over"])),
        no_boundary(A::bootstrap(B::Snapshot, "maxSingleMarkerCanonicalBytes"), MARKERS_UNDER_MINIMUM),
        at(A::bootstrap(B::Snapshot, "maxTraversalUnits"), PROGRAMMATIC_SNAPSHOT_ADMISSION,
            Held(&["programmatic-snapshot-admission/snapshot/minimal/snapshot-traversal-units/exact"]),
            Held(&["programmatic-snapshot-admission/snapshot/minimal/snapshot-traversal-units/first-over"])),
        no_boundary(A::bootstrap(B::InputBoundary, "maxDepth"), INPUT_BOUNDARY_OUTSIDE),
        no_boundary(A::bootstrap(B::InputBoundary, "maxSpecificationInputBytes"), INPUT_BOUNDARY_OUTSIDE),
        no_boundary(A::bootstrap(B::InputBoundary, "maxVocabularyBytes"), INPUT_BOUNDARY_OUTSIDE),
        no_boundary(A::bootstrap(B::InputBoundary, "maxVocabularyMembers"), INPUT_BOUNDARY_OUTSIDE),
        no_boundary(A::bootstrap(B::InputBoundary, "maxVocabularyMemberBytes"), INPUT_BOUNDARY_OUTSIDE),
        no_boundary(A::bootstrap(B::InputBoundary, "maxVocabularyTotalMemberBytes"), INPUT_BOUNDARY_OUTSIDE),
        no_boundary(A::bootstrap(B::InputBoundary, "maxLocaleDataManifestBytes"), INPUT_BOUNDARY_OUTSIDE),
        no_boundary(A::bootstrap(B::InputBoundary, "maxCollectionMemberBytes"), INPUT_BOUNDARY_OUTSIDE),
        no_boundary(A::bootstrap(B::InputBoundary, "maxCollectionTotalBytes"), INPUT_BOUNDARY_OUTSIDE),
        no_boundary(A::bootstrap(B::InputBoundary, "maxVerificationInputBytes"), INPUT_BOUNDARY_OUTSIDE),
        no_boundary(A::bootstrap(B::InputBoundary, "maxVerificationPins"), INPUT_BOUNDARY_OUTSIDE),
        at(A::bootstrap(B::ArtifactBootstrap, "maxEnvelopeDepth"), RESOURCE_POLICY_BOOTSTRAP,
            Held(&["resource-policy-bootstrap/resource-policy/policy-only/artifact-bootstrap-envelope-depth/exact"]),
            Held(&["resource-policy-bootstrap/resource-policy/policy-only/artifact-bootstrap-envelope-depth/first-over"])),
        at(A::bootstrap(B::ArtifactBootstrap, "maxDecodedAllocationBytes"), RESOURCE_POLICY_BOOTSTRAP,
            Held(&["resource-policy-bootstrap/resource-policy/policy-only/artifact-bootstrap-decoded-allocation-bytes/exact"]),
            Held(&["resource-policy-bootstrap/resource-policy/policy-only/artifact-bootstrap-decoded-allocation-bytes/first-over"])),
        at(A::bootstrap(B::ArtifactBootstrap, "maxMetadataScanUnits"), RESOURCE_POLICY_BOOTSTRAP,
            Held(&["resource-policy-bootstrap/resource-policy/policy-only/artifact-bootstrap-metadata-scan-units/exact"]),
            Held(&["resource-policy-bootstrap/resource-policy/policy-only/artifact-bootstrap-metadata-scan-units/first-over"])),
        at(A::bootstrap(B::ArtifactBootstrap, "maxValidationWorkUnits"), RESOURCE_POLICY_BOOTSTRAP,
            Held(&["resource-policy-bootstrap/resource-policy/policy-only/artifact-bootstrap-validation-work-units/exact"]),
            Held(&["resource-policy-bootstrap/resource-policy/policy-only/artifact-bootstrap-validation-work-units/first-over"])),
        no_boundary(A::bootstrap(B::LocaleData, "maxPayloads"), LOCALE_DATA_OUTSIDE),
        no_boundary(A::bootstrap(B::LocaleData, "maxPayloadBytes"), LOCALE_DATA_OUTSIDE),
        no_boundary(A::bootstrap(B::LocaleData, "maxMarkerBytes"), LOCALE_DATA_OUTSIDE),
        no_boundary(A::bootstrap(B::LocaleData, "maxValidityGroups"), LOCALE_DATA_OUTSIDE),
        no_boundary(A::bootstrap(B::LocaleData, "maxCodes"), LOCALE_DATA_OUTSIDE),
        no_boundary(A::bootstrap(B::LocaleData, "maxExtensionKeys"), LOCALE_DATA_OUTSIDE),
        no_boundary(A::bootstrap(B::LocaleData, "maxTypes"), LOCALE_DATA_OUTSIDE),
        no_boundary(A::bootstrap(B::LocaleData, "maxCorrections"), LOCALE_DATA_OUTSIDE),
        no_boundary(A::bootstrap(B::LocaleData, "maxValidationWorkUnits"), LOCALE_DATA_OUTSIDE),
        no_boundary(A::bootstrap(B::EvidenceMetadata, "maxSourceIdentityBytes"), ENTRY_BOUNDARY_OUTSIDE),
        no_boundary(A::bootstrap(B::EvidenceMetadata, "maxSourceRevisionBytes"), ENTRY_BOUNDARY_OUTSIDE),
        no_boundary(A::bootstrap(B::EvidenceMetadata, "maxLocatorBytes"), ENTRY_BOUNDARY_OUTSIDE),
        no_boundary(A::bootstrap(B::EvidenceMetadata, "maxCallSiteSourceBytes"), ENTRY_BOUNDARY_OUTSIDE),
        no_boundary(A::bootstrap(B::EvidenceMetadata, "maxCallSiteMappings"), ENTRY_BOUNDARY_OUTSIDE),
        at(A::bootstrap(B::EvidenceMetadata, "maxLogicalPathSegments"), ENTRY_EVIDENCE_PROJECTION,
            Held(&["entry-evidence/evidence/storefront/invocation-logical-path-segments/exact"]),
            Held(&["entry-evidence/evidence/storefront/invocation-logical-path-segments/first-over"])),
        at(A::bootstrap(B::EvidenceMetadata, "maxLogicalPathCanonicalBytes"), ENTRY_EVIDENCE_PROJECTION,
            Held(&["entry-evidence/evidence/storefront/invocation-logical-path-canonical-bytes/exact"]),
            Held(&["entry-evidence/evidence/storefront/invocation-logical-path-canonical-bytes/first-over"])),
        also(A::bootstrap(B::EvidenceMetadata, "maxSubjectOccurrences"),
            holding(ENTRY_EVIDENCE_PROJECTION,
                Held(&["entry-evidence/evidence/storefront/invocation-subject-occurrences/exact"]),
                Held(&["entry-evidence/evidence/storefront/invocation-subject-occurrences/first-over"])),
            &[
                holding(SHARED_EVIDENCE_PROJECTION,
                    Held(&["shared-evidence/evidence/storefront/shared-scope-subject-occurrences/exact"]),
                    Held(&["shared-evidence/evidence/storefront/shared-scope-subject-occurrences/first-over"])),
            ]),
        also(A::bootstrap(B::EvidenceMetadata, "maxTokenInputs"),
            holding(ENTRY_EVIDENCE_PROJECTION,
                Held(&["entry-evidence/evidence/storefront/invocation-token-inputs/exact"]),
                Held(&["entry-evidence/evidence/storefront/invocation-token-inputs/first-over"])),
            &[
                holding(SHARED_EVIDENCE_PROJECTION,
                    Held(&["shared-evidence/evidence/storefront/shared-scope-token-inputs/exact"]),
                    Held(&["shared-evidence/evidence/storefront/shared-scope-token-inputs/first-over"])),
            ]),
        no_boundary(A::bootstrap(B::EvidenceMetadata, "maxCollisionComparisons"), NO_DIGEST_COLLISION),
        also(A::bootstrap(B::EvidenceMetadata, "maxMetadataWorkUnits"),
            holding(ENTRY_EVIDENCE_PROJECTION,
                Held(&["entry-evidence/evidence/storefront/invocation-metadata-work-units/exact"]),
                Held(&["entry-evidence/evidence/storefront/invocation-metadata-work-units/first-over"])),
            &[
                holding(SHARED_EVIDENCE_PROJECTION,
                    Held(&["shared-evidence/evidence/storefront/shared-scope-metadata-work-units/exact"]),
                    Held(&["shared-evidence/evidence/storefront/shared-scope-metadata-work-units/first-over"])),
            ]),
        no_boundary(A::bootstrap(B::MandatoryReserve, "maxOutcomeEnvelopeSlots"), RESERVE_SLOT_COMPARED),
        no_boundary(A::bootstrap(B::MandatoryReserve, "maxConstructionIdentitySlots"), RESERVE_SLOT_COMPARED),
        no_boundary(A::bootstrap(B::MandatoryReserve, "maxEntryTerminalFindingSlots"), RESERVE_SLOT_COMPARED),
        no_boundary(A::bootstrap(B::MandatoryReserve, "maxEntryTerminalStatusSlots"), RESERVE_SLOT_COMPARED),
        no_boundary(A::bootstrap(B::MandatoryReserve, "maxSharedTerminalFindingSlots"), RESERVE_SLOT_COMPARED),
        no_boundary(A::bootstrap(B::MandatoryReserve, "maxSharedTerminalStatusSlots"), RESERVE_SLOT_COMPARED),
        no_boundary(A::bootstrap(B::MandatoryReserve, "maxSharedUnavailableCauseSlots"), RESERVE_SLOT_COMPARED),
        no_boundary(A::bootstrap(B::MandatoryReserve, "maxCanonicalBytes"), RESERVE_UNDER_MINIMUM),
    ]
};

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use crate::benchmark::cases::registry::Registry;
    use crate::benchmark::cases::{Declaration, EvidenceBound, Recipe};
    use crate::benchmark::operation::Operation;
    use crate::input_limits::Bound;
    use crate::resolver::capability::CapabilityBound;
    use crate::resolver::limits::ResolutionLimits;

    use super::*;

    /// The cases of the Workload Profile.
    fn workload_profile() -> Vec<Declaration> {
        Registry::load()
            .expect("the Workload Profile is admitted")
            .declarations()
            .cloned()
            .collect()
    }

    /// The two bounds `case` sets to one value: the capability's
    /// `policyComparable` bound and the selected policy's of the same name,
    /// on an Evidence case whose preparation sets one diagnostic bound in
    /// both.
    fn sharing(case: &Declaration) -> Option<[AuthorityBound; 2]> {
        let (Recipe::Evidence(recipe), Some((kind, _))) = (case.fixture, case.limit) else {
            return None;
        };
        let (bound, _) = EvidenceBound::of(kind)?;
        let EvidenceBound::Diagnostic(group, name) = bound else {
            return None;
        };
        let id = BoundId { group, name };
        let value = Bound::new(3)?;
        let (capability, policy, _) = bound.limits(recipe, value);
        let set = |limits: &ResolutionLimits| {
            limits
                .bounds()
                .into_iter()
                .find(|&(each, _)| each == id)
                .map(|(_, set)| set)
        };
        (set(&capability) == Some(value) && set(&policy) == Some(value)).then_some([
            AuthorityBound::PolicyComparable(id),
            AuthorityBound::ResourceLimitPolicy(id),
        ])
    }

    /// Whether `case`, at `edge`, is a case of `bound`: one of the bound
    /// its kind tests, or, at the exact edge, of the bound of the same name
    /// the other authority sets to the same value.
    fn is_case_of(case: &Declaration, edge: LimitEdge, bound: AuthorityBound) -> bool {
        let Some((kind, at)) = case.limit else {
            return false;
        };
        at == edge
            && (kind.bound() == bound
                || (edge == LimitEdge::Exact
                    && sharing(case)
                        .is_some_and(|pair| pair.contains(&kind.bound()) && pair.contains(&bound))))
    }

    #[test]
    fn each_authority_has_every_bound_of_its_list_once_in_its_order() {
        let one = Bound::new(1).unwrap();
        let construction = ConstructionBoundId::ALL.map(AuthorityBound::ConstructionRoot);
        let policy = ResolutionLimits::from_bounds(|_| Some(one))
            .unwrap()
            .bounds()
            .map(|(id, _)| AuthorityBound::ResourceLimitPolicy(id));
        let capability = CapabilityBound::inventory().map(|(bound, _)| match bound {
            CapabilityBound::PolicyComparable(id) => AuthorityBound::PolicyComparable(id),
            CapabilityBound::BootstrapOnly(id) => AuthorityBound::BootstrapOnly(id),
        });
        let listed: Vec<AuthorityBound> = construction
            .into_iter()
            .chain(policy)
            .chain(capability)
            .collect();
        let registered: Vec<AuthorityBound> = REGISTRY.iter().map(|entry| entry.bound).collect();
        for (authority, count) in [
            (Authority::ConstructionRoot, 18),
            (Authority::ResourceLimitPolicy, 52),
            (Authority::PolicyComparable, 52),
            (Authority::BootstrapOnly, 54),
        ] {
            let of = |bounds: &[AuthorityBound]| {
                bounds
                    .iter()
                    .copied()
                    .filter(|bound| bound.authority() == authority)
                    .collect::<Vec<_>>()
            };
            assert_eq!(of(&registered), of(&listed), "{authority:?}");
            assert_eq!(of(&registered).len(), count, "{authority:?}");
        }
        assert_eq!(registered, listed);
    }

    #[test]
    fn each_named_boundary_is_a_benchmark_boundary_named_once() {
        let boundaries = Operation::ALL.map(Operation::boundary);
        for entry in &REGISTRY {
            let mut named: Vec<&str> = entry
                .registration
                .holdings()
                .map(|holding| holding.boundary)
                .collect();
            assert!(
                named.iter().all(|boundary| boundaries.contains(boundary)),
                "{entry:?}"
            );
            let count = named.len();
            named.sort_unstable();
            named.dedup();
            assert_eq!(named.len(), count, "{entry:?}");
        }
    }

    #[test]
    fn each_named_case_is_a_limit_case_of_its_bound_edge_and_boundary() {
        let profile = workload_profile();
        let cases: BTreeMap<String, &Declaration> =
            profile.iter().map(|case| (case.id(), case)).collect();
        assert_eq!(cases.len(), profile.len());
        for entry in &REGISTRY {
            for holding in entry.registration.holdings() {
                for (edge, held) in holding.edges() {
                    let Edge::Held(ids) = held else {
                        continue;
                    };
                    for id in ids {
                        let case = cases
                            .get(*id)
                            .unwrap_or_else(|| panic!("{id} is no case of the Workload Profile"));
                        assert!(is_case_of(case, edge, entry.bound), "{id}: {entry:?}");
                        assert_eq!(case.operation.boundary(), holding.boundary, "{id}");
                    }
                }
            }
        }
    }

    #[test]
    fn every_limit_case_is_held_by_the_bound_it_tests() {
        let mut holders: BTreeMap<&str, Vec<AuthorityBound>> = BTreeMap::new();
        for entry in &REGISTRY {
            for holding in entry.registration.holdings() {
                for (_, held) in holding.edges() {
                    if let Edge::Held(ids) = held {
                        for id in ids {
                            holders.entry(*id).or_default().push(entry.bound);
                        }
                    }
                }
            }
        }
        for case in workload_profile() {
            let Some((kind, edge)) = case.limit else {
                continue;
            };
            let id = case.id();
            let held = holders.get(id.as_str()).cloned().unwrap_or_default();
            if held.len() == 2 && edge == LimitEdge::Exact {
                // Two authorities' bounds of one name, set to one value.
                let pair = sharing(&case)
                    .unwrap_or_else(|| panic!("{id} sets no two bounds to one value"));
                assert!(pair.contains(&kind.bound()), "{id}");
                assert!(
                    pair.iter().all(|bound| held.contains(bound)),
                    "{id}: {held:?}"
                );
            } else {
                // Otherwise by the bound its kind tests alone: at the
                // first-over edge, the one whose check refuses the case.
                assert_eq!(held, [kind.bound()], "{id}");
            }
        }
    }

    /// An edge the registry gives a reason for lacking a case has none at
    /// its boundary: no case of its bound at that edge, not even an exact
    /// case that sets the value of the other authority's bound of its name,
    /// which a registry dropping that holder would otherwise hide.
    #[test]
    fn no_edge_missing_its_case_has_one() {
        let profile = workload_profile();
        let mut missing = 0;
        for entry in &REGISTRY {
            for holding in entry.registration.holdings() {
                for (edge, held) in holding.edges() {
                    let Edge::Missing(_) = held else {
                        continue;
                    };
                    missing += 1;
                    for case in &profile {
                        assert!(
                            case.operation.boundary() != holding.boundary
                                || !is_case_of(case, edge, entry.bound),
                            "{}: {entry:?}",
                            case.id()
                        );
                    }
                }
            }
        }
        assert!(missing > 0);
    }

    /// A bound only compared is one the capability sets, whose value its
    /// minimum and the policy's are compared with, as each of its locale
    /// resolution and target grouping bounds is, since those groups run
    /// under the confirmed policy's bounds alone; and only the capability's
    /// `bootstrapOnly` work lies outside every component interval.
    #[test]
    fn each_reason_kind_belongs_to_the_bounds_its_definition_names() {
        for entry in &REGISTRY {
            let kind = match entry.registration {
                Registration::NotApplicable(reason) => Some(reason.kind),
                Registration::Applies { .. } => None,
            };
            if let AuthorityBound::PolicyComparable(id) = entry.bound {
                if matches!(id.group, Group::LocaleResolution | Group::TargetGrouping) {
                    assert_eq!(kind, Some(ReasonKind::ComparedOnly), "{entry:?}");
                }
            }
            let authority = entry.bound.authority();
            match kind {
                Some(ReasonKind::ComparedOnly) => assert!(
                    matches!(
                        authority,
                        Authority::PolicyComparable | Authority::BootstrapOnly
                    ),
                    "{entry:?}"
                ),
                Some(ReasonKind::OutsideComponents) => {
                    assert_eq!(authority, Authority::BootstrapOnly, "{entry:?}");
                }
                _ => {}
            }
        }
    }

    #[test]
    fn every_reason_is_of_its_kind_and_says_what_happens() {
        let said = |reason: Reason| !reason.text.trim().is_empty();
        for entry in &REGISTRY {
            match entry.registration {
                Registration::NotApplicable(reason) => {
                    assert!(
                        matches!(
                            reason.kind,
                            ReasonKind::Unreachable
                                | ReasonKind::ComparedOnly
                                | ReasonKind::OutsideComponents
                        ),
                        "{entry:?}"
                    );
                    assert!(said(reason), "{entry:?}");
                }
                Registration::Applies { .. } => {
                    for holding in entry.registration.holdings() {
                        let edges = holding.edges();
                        // A bound with no case at either edge names no
                        // boundary.
                        assert!(
                            edges.iter().any(|(_, edge)| matches!(edge, Edge::Held(_))),
                            "{entry:?}"
                        );
                        for (_, edge) in edges {
                            match edge {
                                Edge::Held(ids) => assert!(!ids.is_empty(), "{entry:?}"),
                                Edge::Missing(reason) => {
                                    assert_eq!(reason.kind, ReasonKind::EdgeUnreachable);
                                    assert!(said(reason), "{entry:?}");
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}
