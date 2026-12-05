// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! Finite owner case declarations for the twenty active boundaries.
//! This is not a common Run Plan, case-identity codec, or a complete 015 suite.
//! Preparation yields an unadmitted candidate; the separate fixture registry
//! binds its exact input/result/work before method-bound collection can use it.

use serde::{Deserialize, Serialize};

use super::bounds::AuthorityBound;
use super::operation::Operation;

mod inputs;
pub(super) use inputs::Recipe;
mod resolution_inputs;
pub(super) use resolution_inputs::LocalePolicyResolutionRecipe;
mod policy_inputs;
pub(super) use policy_inputs::ResourcePolicyRecipe;
mod collection_inputs;
pub(super) use collection_inputs::ArtifactCollectionRecipe;
mod binding_inputs;
pub(super) use binding_inputs::ResolvedBindingRecipe;
mod target_group_inputs;
pub(super) use target_group_inputs::TargetAndGroupRecipe;
mod hydration_inputs;
pub(super) use hydration_inputs::HydrationRecipe;
mod construction_inputs;
pub(super) use construction_inputs::ConstructionRecipe;
mod evidence_inputs;
pub(super) use evidence_inputs::limits as evidence_limits;
#[cfg(test)]
pub(super) use evidence_inputs::EvidenceBound;
pub(super) use evidence_inputs::EvidenceRecipe;
#[cfg(test)]
pub(super) use evidence_inputs::DENSE;
mod context;
pub(super) mod prepare;
pub(super) mod registry;
pub(super) mod snapshot_inputs;
pub(super) use snapshot_inputs::SnapshotRecipe;
pub(super) mod workflow_inputs;
pub(super) use workflow_inputs::{ProgrammaticRecipe, ReplayRecipe};

// The fixed inventory uses the formal 015/017 configuration references. Until
// Intlify is released, a changed recipe rewrites its expectations in place at
// this revision rather than starting a new one.
const FIXTURE_REVISION: &str = "0";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub(super) enum LimitKind {
    FileBytes,
    ParserTokens,
    Nodes,
    Depth,
    CollectionEntries,
    TotalStringBytes,
    SingleStringBytes,
    Profiles,
    ProfileIdBytes,
    StructuralUnits,
    LocaleRawIdentifierBytes,
    LocaleCanonicalIdentifierBytes,
    ResolutionLocaleOccurrences,
    ResolutionRequestedLocales,
    ResolutionRawIdentifierBytes,
    ResolutionCanonicalIdentifierBytes,
    ResolutionNegotiationAliases,
    ResolutionFallbackSources,
    ResolutionFallbackCandidatesPerSource,
    ResolutionCoverageRules,
    ResolutionCoverageLocaleSelectorOccurrences,
    ResolutionCoverageSurfaceSelectorOccurrences,
    ResolutionCoverageDecisionCells,
    ResolutionCoverageRuleCellComparisons,
    BootstrapArtifacts,
    RecheckArtifacts,
    RecheckProfileIdBytes,
    BootstrapPolicyArtifacts,
    BootstrapTargetProfileArtifacts,
    BootstrapArtifactReferences,
    BootstrapSingleArtifactCanonicalBytes,
    BootstrapTotalArtifactCanonicalBytes,
    BootstrapSingleReferenceCanonicalBytes,
    BootstrapTotalReferenceCanonicalBytes,
    ArtifactBootstrapEnvelopeDepth,
    ArtifactBootstrapDecodedAllocationBytes,
    ArtifactBootstrapMetadataScanUnits,
    ArtifactBootstrapValidationWorkUnits,
    RecheckNodes,
    RecheckDepth,
    RecheckCollectionEntries,
    RecheckTotalStringBytes,
    RecheckSingleStringBytes,
    RecheckProfiles,
    RecheckStructuralUnits,
    RecheckPolicyArtifacts,
    RecheckTargetProfileArtifacts,
    RecheckArtifactReferences,
    RecheckSingleArtifactCanonicalBytes,
    RecheckTotalArtifactCanonicalBytes,
    RecheckSingleReferenceCanonicalBytes,
    RecheckTotalReferenceCanonicalBytes,
    TargetProfiles,
    TargetIdBytes,
    DeploymentGroups,
    GroupIdBytes,
    MembersPerGroup,
    MembershipOccurrences,
    HydrationRelations,
    HydrationEndpointBytes,
    ConstructionTotalArtifactBytes,
    ConstructionSingleArtifactBytes,
    ConstructionDepth,
    ConstructionNodes,
    ConstructionSingleStringBytes,
    ConstructionConfigurationSchemas,
    ConstructionSchemaSingleArtifactBytes,
    ConstructionSchemaTotalArtifactBytes,
    ConstructionSchemaNodes,
    ConstructionSchemaReferences,
    ConstructionRegistryRows,
    ConstructionRegistrySingleMemberArtifactBytes,
    ConstructionCrossAuthorityChecks,
    ConstructionSchemaValidationWorkUnits,
    ConstructionRegistryValidationWorkUnits,
    SharedFindingOccurrences,
    SharedFindings,
    SharedEvaluationStatusEntries,
    SharedSuppressionCausesPerStatus,
    SharedSuppressionCauseOccurrences,
    SharedRecords,
    SharedTotalCanonicalBytes,
    CapabilitySharedFindingOccurrences,
    CapabilitySharedFindings,
    CapabilitySharedEvaluationStatusEntries,
    CapabilitySharedSuppressionCausesPerStatus,
    CapabilitySharedSuppressionCauseOccurrences,
    CapabilitySharedRecords,
    CapabilitySharedTotalCanonicalBytes,
    SharedScopeSubjectOccurrences,
    SharedScopeTokenInputs,
    SharedScopeMetadataWorkUnits,
    EntryFindingOccurrences,
    EntryFindings,
    EntryRelatedEvidencePerOccurrenceGroup,
    EntryRelatedEvidenceOccurrences,
    EntrySingleEvidenceBytes,
    EntryTotalEvidenceBytes,
    EntryEvaluationStatusEntries,
    EntrySuppressionCausesPerStatus,
    EntrySuppressionCauseOccurrences,
    EntryRecords,
    EntryTotalCanonicalBytes,
    PolicyEntryFindingOccurrences,
    PolicyEntryFindings,
    PolicyEntryRelatedEvidencePerOccurrenceGroup,
    PolicyEntryRelatedEvidenceOccurrences,
    PolicyEntrySingleEvidenceBytes,
    PolicyEntryTotalEvidenceBytes,
    PolicyEntryEvaluationStatusEntries,
    CapabilityEntryRecords,
    CapabilityEntryTotalCanonicalBytes,
    InvocationLogicalPathSegments,
    InvocationLogicalPathCanonicalBytes,
    InvocationSubjectOccurrences,
    InvocationTokenInputs,
    InvocationMetadataWorkUnits,
    SnapshotNodes,
    SnapshotDepth,
    SnapshotCollectionEntries,
    SnapshotTotalStringBytes,
    SnapshotSingleStringBytes,
    SnapshotRejectedMarkers,
    SnapshotEnvelopeCanonicalBytes,
    SnapshotTraversalUnits,
}

impl LimitKind {
    const ENTRY: [Self; 7] = [
        Self::FileBytes,
        Self::ParserTokens,
        Self::Nodes,
        Self::Depth,
        Self::CollectionEntries,
        Self::TotalStringBytes,
        Self::SingleStringBytes,
    ];
    const STRUCTURAL: [Self; 1] = [Self::StructuralUnits];
    /// The pre-policy bounds of `profile-selection`.
    const SELECTION: [Self; 2] = [Self::Profiles, Self::ProfileIdBytes];

    /// The bound this kind's cases test, by the authority that sets it and
    /// its ID. Where a case sets one value in both the capability's
    /// `policyComparable` bound and the selected policy's bound of the same
    /// name, it is the bound whose check refuses the first-over case: the
    /// capability's while no policy is admitted, or before the policy
    /// recounts the domain, and the policy's once it does.
    pub(super) const fn bound(self) -> AuthorityBound {
        use crate::construction::admission::ConstructionBoundId as C;
        use crate::resolver::capability::BootstrapGroup as B;
        use crate::resolver::limits::Group as G;
        use AuthorityBound as A;
        match self {
            Self::FileBytes => A::bootstrap(B::RawInput, "maxFileBytes"),
            Self::ParserTokens => A::bootstrap(B::RawInput, "maxParserTokens"),
            Self::Nodes => A::comparable(G::ConfigurationInput, "maxNodes"),
            Self::Depth => A::comparable(G::ConfigurationInput, "maxDepth"),
            Self::CollectionEntries => A::comparable(G::ConfigurationInput, "maxCollectionEntries"),
            Self::TotalStringBytes => A::comparable(G::ConfigurationInput, "maxTotalStringBytes"),
            Self::SingleStringBytes => A::comparable(G::ConfigurationInput, "maxSingleStringBytes"),
            Self::Profiles => A::comparable(G::ConfigurationInput, "maxProfiles"),
            Self::ProfileIdBytes => A::comparable(G::ConfigurationInput, "maxProfileIdBytes"),
            Self::StructuralUnits => {
                A::comparable(G::ConfigurationInput, "maxStructuralAnalysisUnits")
            }
            Self::LocaleRawIdentifierBytes
            | Self::LocaleCanonicalIdentifierBytes
            | Self::ResolutionRawIdentifierBytes
            | Self::ResolutionCanonicalIdentifierBytes => {
                A::policy(G::LocaleResolution, "maxLocaleIdentifierBytes")
            }
            Self::ResolutionLocaleOccurrences => {
                A::policy(G::LocaleResolution, "maxLocaleOccurrences")
            }
            Self::ResolutionRequestedLocales => {
                A::policy(G::LocaleResolution, "maxRequestedLocales")
            }
            Self::ResolutionNegotiationAliases => {
                A::policy(G::LocaleResolution, "maxNegotiationAliases")
            }
            Self::ResolutionFallbackSources => A::policy(G::LocaleResolution, "maxFallbackSources"),
            Self::ResolutionFallbackCandidatesPerSource => {
                A::policy(G::LocaleResolution, "maxFallbackCandidatesPerSource")
            }
            Self::ResolutionCoverageRules => A::policy(G::LocaleResolution, "maxCoverageRules"),
            Self::ResolutionCoverageLocaleSelectorOccurrences => {
                A::policy(G::LocaleResolution, "maxCoverageLocaleSelectorOccurrences")
            }
            Self::ResolutionCoverageSurfaceSelectorOccurrences => {
                A::policy(G::LocaleResolution, "maxCoverageSurfaceSelectorOccurrences")
            }
            Self::ResolutionCoverageDecisionCells => {
                A::policy(G::LocaleResolution, "maxCoverageDecisionCells")
            }
            Self::ResolutionCoverageRuleCellComparisons => {
                A::policy(G::LocaleResolution, "maxCoverageRuleCellComparisons")
            }
            Self::BootstrapArtifacts => A::comparable(G::ArtifactAdmission, "maxArtifacts"),
            Self::RecheckArtifacts => A::policy(G::ArtifactAdmission, "maxArtifacts"),
            Self::RecheckProfileIdBytes => A::policy(G::ConfigurationInput, "maxProfileIdBytes"),
            Self::BootstrapPolicyArtifacts => {
                A::comparable(G::ArtifactAdmission, "maxPolicyArtifacts")
            }
            Self::BootstrapTargetProfileArtifacts => {
                A::comparable(G::ArtifactAdmission, "maxTargetProfileArtifacts")
            }
            Self::BootstrapArtifactReferences => {
                A::comparable(G::ArtifactAdmission, "maxArtifactReferences")
            }
            Self::BootstrapSingleArtifactCanonicalBytes => {
                A::comparable(G::ArtifactAdmission, "maxSingleArtifactCanonicalBytes")
            }
            Self::BootstrapTotalArtifactCanonicalBytes => {
                A::comparable(G::ArtifactAdmission, "maxTotalArtifactCanonicalBytes")
            }
            Self::BootstrapSingleReferenceCanonicalBytes => {
                A::comparable(G::ArtifactAdmission, "maxSingleReferenceCanonicalBytes")
            }
            Self::BootstrapTotalReferenceCanonicalBytes => {
                A::comparable(G::ArtifactAdmission, "maxTotalReferenceCanonicalBytes")
            }
            Self::ArtifactBootstrapEnvelopeDepth => {
                A::bootstrap(B::ArtifactBootstrap, "maxEnvelopeDepth")
            }
            Self::ArtifactBootstrapDecodedAllocationBytes => {
                A::bootstrap(B::ArtifactBootstrap, "maxDecodedAllocationBytes")
            }
            Self::ArtifactBootstrapMetadataScanUnits => {
                A::bootstrap(B::ArtifactBootstrap, "maxMetadataScanUnits")
            }
            Self::ArtifactBootstrapValidationWorkUnits => {
                A::bootstrap(B::ArtifactBootstrap, "maxValidationWorkUnits")
            }
            Self::RecheckNodes => A::policy(G::ConfigurationInput, "maxNodes"),
            Self::RecheckDepth => A::policy(G::ConfigurationInput, "maxDepth"),
            Self::RecheckCollectionEntries => {
                A::policy(G::ConfigurationInput, "maxCollectionEntries")
            }
            Self::RecheckTotalStringBytes => {
                A::policy(G::ConfigurationInput, "maxTotalStringBytes")
            }
            Self::RecheckSingleStringBytes => {
                A::policy(G::ConfigurationInput, "maxSingleStringBytes")
            }
            Self::RecheckProfiles => A::policy(G::ConfigurationInput, "maxProfiles"),
            Self::RecheckStructuralUnits => {
                A::policy(G::ConfigurationInput, "maxStructuralAnalysisUnits")
            }
            Self::RecheckPolicyArtifacts => A::policy(G::ArtifactAdmission, "maxPolicyArtifacts"),
            Self::RecheckTargetProfileArtifacts => {
                A::policy(G::ArtifactAdmission, "maxTargetProfileArtifacts")
            }
            Self::RecheckArtifactReferences => {
                A::policy(G::ArtifactAdmission, "maxArtifactReferences")
            }
            Self::RecheckSingleArtifactCanonicalBytes => {
                A::policy(G::ArtifactAdmission, "maxSingleArtifactCanonicalBytes")
            }
            Self::RecheckTotalArtifactCanonicalBytes => {
                A::policy(G::ArtifactAdmission, "maxTotalArtifactCanonicalBytes")
            }
            Self::RecheckSingleReferenceCanonicalBytes => {
                A::policy(G::ArtifactAdmission, "maxSingleReferenceCanonicalBytes")
            }
            Self::RecheckTotalReferenceCanonicalBytes => {
                A::policy(G::ArtifactAdmission, "maxTotalReferenceCanonicalBytes")
            }
            Self::TargetProfiles => A::policy(G::TargetGrouping, "maxTargetProfiles"),
            Self::TargetIdBytes | Self::HydrationEndpointBytes => {
                A::policy(G::TargetGrouping, "maxTargetIdBytes")
            }
            Self::DeploymentGroups => A::policy(G::TargetGrouping, "maxDeploymentGroups"),
            Self::GroupIdBytes => A::policy(G::TargetGrouping, "maxGroupIdBytes"),
            Self::MembersPerGroup => A::policy(G::TargetGrouping, "maxMembersPerGroup"),
            Self::MembershipOccurrences => A::policy(G::TargetGrouping, "maxMembershipOccurrences"),
            Self::HydrationRelations => A::policy(G::TargetGrouping, "maxHydrationRelations"),
            Self::ConstructionTotalArtifactBytes => {
                A::ConstructionRoot(C::InputMaxTotalArtifactBytes)
            }
            Self::ConstructionSingleArtifactBytes => {
                A::ConstructionRoot(C::InputMaxSingleArtifactBytes)
            }
            Self::ConstructionDepth => A::ConstructionRoot(C::InputMaxDepth),
            Self::ConstructionNodes => A::ConstructionRoot(C::InputMaxNodes),
            Self::ConstructionSingleStringBytes => {
                A::ConstructionRoot(C::InputMaxSingleStringBytes)
            }
            Self::ConstructionConfigurationSchemas => {
                A::ConstructionRoot(C::SchemaMaxConfigurationSchemas)
            }
            Self::ConstructionSchemaSingleArtifactBytes => {
                A::ConstructionRoot(C::SchemaMaxSingleArtifactBytes)
            }
            Self::ConstructionSchemaTotalArtifactBytes => {
                A::ConstructionRoot(C::SchemaMaxTotalArtifactBytes)
            }
            Self::ConstructionSchemaNodes => A::ConstructionRoot(C::SchemaMaxNodes),
            Self::ConstructionSchemaReferences => A::ConstructionRoot(C::SchemaMaxReferences),
            Self::ConstructionRegistryRows => A::ConstructionRoot(C::RegistryMaxRows),
            Self::ConstructionRegistrySingleMemberArtifactBytes => {
                A::ConstructionRoot(C::RegistryMaxSingleMemberArtifactBytes)
            }
            Self::ConstructionCrossAuthorityChecks => {
                A::ConstructionRoot(C::CrossAuthorityMaxChecks)
            }
            Self::ConstructionSchemaValidationWorkUnits => {
                A::ConstructionRoot(C::SchemaMaxValidationWorkUnits)
            }
            Self::ConstructionRegistryValidationWorkUnits => {
                A::ConstructionRoot(C::RegistryMaxValidationWorkUnits)
            }
            Self::SharedFindingOccurrences => {
                A::policy(G::DiagnosticsShared, "maxFindingOccurrences")
            }
            Self::SharedFindings => A::policy(G::DiagnosticsShared, "maxFindings"),
            Self::SharedEvaluationStatusEntries => {
                A::policy(G::DiagnosticsShared, "maxEvaluationStatusEntries")
            }
            Self::SharedSuppressionCausesPerStatus => {
                A::policy(G::DiagnosticsShared, "maxSuppressionCausesPerStatus")
            }
            Self::SharedSuppressionCauseOccurrences => {
                A::policy(G::DiagnosticsShared, "maxSuppressionCauseOccurrences")
            }
            Self::SharedRecords => A::policy(G::DiagnosticsShared, "maxRecords"),
            Self::SharedTotalCanonicalBytes => {
                A::policy(G::DiagnosticsShared, "maxTotalCanonicalBytes")
            }
            Self::CapabilitySharedFindingOccurrences => {
                A::comparable(G::DiagnosticsShared, "maxFindingOccurrences")
            }
            Self::CapabilitySharedFindings => A::comparable(G::DiagnosticsShared, "maxFindings"),
            Self::CapabilitySharedEvaluationStatusEntries => {
                A::comparable(G::DiagnosticsShared, "maxEvaluationStatusEntries")
            }
            Self::CapabilitySharedSuppressionCausesPerStatus => {
                A::comparable(G::DiagnosticsShared, "maxSuppressionCausesPerStatus")
            }
            Self::CapabilitySharedSuppressionCauseOccurrences => {
                A::comparable(G::DiagnosticsShared, "maxSuppressionCauseOccurrences")
            }
            Self::CapabilitySharedRecords => A::comparable(G::DiagnosticsShared, "maxRecords"),
            Self::CapabilitySharedTotalCanonicalBytes => {
                A::comparable(G::DiagnosticsShared, "maxTotalCanonicalBytes")
            }
            Self::SharedScopeSubjectOccurrences | Self::InvocationSubjectOccurrences => {
                A::bootstrap(B::EvidenceMetadata, "maxSubjectOccurrences")
            }
            Self::SharedScopeTokenInputs | Self::InvocationTokenInputs => {
                A::bootstrap(B::EvidenceMetadata, "maxTokenInputs")
            }
            Self::SharedScopeMetadataWorkUnits | Self::InvocationMetadataWorkUnits => {
                A::bootstrap(B::EvidenceMetadata, "maxMetadataWorkUnits")
            }
            Self::EntryFindingOccurrences => {
                A::comparable(G::DiagnosticsEntry, "maxFindingOccurrences")
            }
            Self::EntryFindings => A::comparable(G::DiagnosticsEntry, "maxFindings"),
            Self::EntryRelatedEvidencePerOccurrenceGroup => {
                A::comparable(G::DiagnosticsEntry, "maxRelatedEvidencePerOccurrenceGroup")
            }
            Self::EntryRelatedEvidenceOccurrences => {
                A::comparable(G::DiagnosticsEntry, "maxRelatedEvidenceOccurrences")
            }
            Self::EntrySingleEvidenceBytes => {
                A::comparable(G::DiagnosticsEntry, "maxSingleEvidenceBytes")
            }
            Self::EntryTotalEvidenceBytes => {
                A::comparable(G::DiagnosticsEntry, "maxTotalEvidenceBytes")
            }
            Self::EntryEvaluationStatusEntries => {
                A::comparable(G::DiagnosticsEntry, "maxEvaluationStatusEntries")
            }
            Self::EntrySuppressionCausesPerStatus => {
                A::comparable(G::DiagnosticsEntry, "maxSuppressionCausesPerStatus")
            }
            Self::EntrySuppressionCauseOccurrences => {
                A::comparable(G::DiagnosticsEntry, "maxSuppressionCauseOccurrences")
            }
            Self::EntryRecords => A::policy(G::DiagnosticsEntry, "maxRecords"),
            Self::EntryTotalCanonicalBytes => {
                A::policy(G::DiagnosticsEntry, "maxTotalCanonicalBytes")
            }
            Self::PolicyEntryFindingOccurrences => {
                A::policy(G::DiagnosticsEntry, "maxFindingOccurrences")
            }
            Self::PolicyEntryFindings => A::policy(G::DiagnosticsEntry, "maxFindings"),
            Self::PolicyEntryRelatedEvidencePerOccurrenceGroup => {
                A::policy(G::DiagnosticsEntry, "maxRelatedEvidencePerOccurrenceGroup")
            }
            Self::PolicyEntryRelatedEvidenceOccurrences => {
                A::policy(G::DiagnosticsEntry, "maxRelatedEvidenceOccurrences")
            }
            Self::PolicyEntrySingleEvidenceBytes => {
                A::policy(G::DiagnosticsEntry, "maxSingleEvidenceBytes")
            }
            Self::PolicyEntryTotalEvidenceBytes => {
                A::policy(G::DiagnosticsEntry, "maxTotalEvidenceBytes")
            }
            Self::PolicyEntryEvaluationStatusEntries => {
                A::policy(G::DiagnosticsEntry, "maxEvaluationStatusEntries")
            }
            Self::CapabilityEntryRecords => A::comparable(G::DiagnosticsEntry, "maxRecords"),
            Self::CapabilityEntryTotalCanonicalBytes => {
                A::comparable(G::DiagnosticsEntry, "maxTotalCanonicalBytes")
            }
            Self::InvocationLogicalPathSegments => {
                A::bootstrap(B::EvidenceMetadata, "maxLogicalPathSegments")
            }
            Self::InvocationLogicalPathCanonicalBytes => {
                A::bootstrap(B::EvidenceMetadata, "maxLogicalPathCanonicalBytes")
            }
            Self::SnapshotNodes => A::bootstrap(B::Snapshot, "maxNodes"),
            Self::SnapshotDepth => A::bootstrap(B::Snapshot, "maxDepth"),
            Self::SnapshotCollectionEntries => A::bootstrap(B::Snapshot, "maxCollectionEntries"),
            Self::SnapshotTotalStringBytes => A::bootstrap(B::Snapshot, "maxTotalStringBytes"),
            Self::SnapshotSingleStringBytes => A::bootstrap(B::Snapshot, "maxSingleStringBytes"),
            Self::SnapshotRejectedMarkers => A::bootstrap(B::Snapshot, "maxRejectedMarkers"),
            Self::SnapshotEnvelopeCanonicalBytes => {
                A::bootstrap(B::Snapshot, "maxEnvelopeCanonicalBytes")
            }
            Self::SnapshotTraversalUnits => A::bootstrap(B::Snapshot, "maxTraversalUnits"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub(super) enum LimitEdge {
    Exact,
    FirstOver,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub(super) enum Selector {
    Absent,
    App,
    Unknown,
    InvalidSyntax,
    InvalidType,
    ExactByteLimit,
    FirstOverByteLimit,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub(super) enum ExpectedKind {
    Materialized,
    EntryFailure,
    StructuralComplete,
    StructuralBlocked,
    AuthoringComplete,
    Selected,
    SelectionRejected,
    SelectionUnavailable,
    LocaleCanonicalized,
    LocaleRejected,
    LocalePolicyResolutionComplete,
    LocalePolicyResolutionBlocked,
    ResourcePolicyConfirmed,
    ResourcePolicyBlocked,
    ArtifactCollectionAdmitted,
    ArtifactCollectionBlocked,
    ResolvedBindingConstructed,
    ResolvedBindingBlocked,
    TargetAndGroupResolutionComplete,
    TargetAndGroupResolutionBlocked,
    HydrationRelationValidationComplete,
    HydrationRelationValidationBlocked,
    ConstructionConstructed,
    ConstructionRefused,
    ConstructionIdentityDerived,
    SharedEvidenceComplete,
    SharedEvidenceExhausted,
    EntryEvidenceComplete,
    EntryEvidenceExhausted,
    OutcomeFinalizationChecked,
    OutcomeFinalizationBlocked,
    WorkflowChecked,
    WorkflowBlocked,
    SnapshotMaterialized,
    SnapshotMarked,
    SnapshotLimitExceeded,
    ReplayProfiled,
    ReplaySharedOnly,
}

/// 026's engine state of a canonicalization case: one admitted engine reused
/// by every invocation, or a fresh engine admitted before each.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, schemars::JsonSchema,
)]
#[serde(rename_all = "kebab-case")]
pub(super) enum Engine {
    Reused,
    Fresh,
}

/// The entry a case's input arrived through, on the cases whose work depends
/// on it: acquired file bytes, or an inert Programmatic Entry Snapshot.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, schemars::JsonSchema,
)]
#[serde(rename_all = "kebab-case")]
pub(super) enum EntryKind {
    File,
    Programmatic,
}

/// The resolver a case invokes: constructed outside the interval before each
/// repetition, constructed once and reused, or reused right after it produced
/// a blocked outcome.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, schemars::JsonSchema,
)]
#[serde(rename_all = "kebab-case")]
pub(super) enum ResolverState {
    Fresh,
    Reused,
    ReusedAfterBlocked,
}

impl ResolverState {
    /// The engine state of 026's Execution State this resolver runs in.
    ///
    /// A resolver reused after a blocked outcome is still a reused one: what
    /// sets it apart is the outcome before, which its variant names.
    pub(super) const fn engine_state(self) -> &'static str {
        match self {
            Self::Fresh => "fresh",
            Self::Reused | Self::ReusedAfterBlocked => "reused",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct Declaration {
    pub(super) operation: Operation,
    pub(super) fixture: Recipe,
    pub(super) fixture_revision: String,
    #[serde(deserialize_with = "Option::deserialize")]
    pub(super) limit: Option<(LimitKind, LimitEdge)>,
    pub(super) selector: Selector,
    pub(super) expected_kind: ExpectedKind,
}

impl Declaration {
    /// The case's ID in the Workload Profile: what the case runs, each part
    /// as the declaration spells it, joined by `/`. The parts are the
    /// operation; the recipe, or the kind of recipe followed by the recipe it
    /// wraps and the engine or resolver state it names; the bound and the edge
    /// of a limit case; and, on a profile selection case, the selector its
    /// interval takes. The fixture revision and the expected kind name no
    /// case.
    pub(super) fn id(&self) -> String {
        let mut parts = vec![spelling(&self.operation)];
        match serde_json::to_value(self.fixture).expect("a recipe has a spelling") {
            serde_json::Value::Object(tagged) => {
                for (kind, wrapped) in tagged {
                    parts.push(kind);
                    match wrapped {
                        serde_json::Value::Object(states) => {
                            parts.extend(states.into_iter().map(|(_, state)| text(state)));
                        }
                        recipe => parts.push(text(recipe)),
                    }
                }
            }
            recipe => parts.push(text(recipe)),
        }
        if let Some((limit, edge)) = &self.limit {
            parts.extend([spelling(limit), spelling(edge)]);
        }
        if self.operation == Operation::ProfileSelection {
            parts.push(spelling(&self.selector));
        }
        parts.join("/")
    }
}

/// The declared spelling of a unit variant.
fn spelling<T: Serialize>(value: &T) -> String {
    text(serde_json::to_value(value).expect("a unit variant has a spelling"))
}

fn text(value: serde_json::Value) -> String {
    match value {
        serde_json::Value::String(text) => text,
        other => unreachable!("a spelling is a string, not {other}"),
    }
}

fn declaration(
    operation: Operation,
    fixture: Recipe,
    selector: Selector,
    expected_kind: ExpectedKind,
) -> Declaration {
    Declaration {
        operation,
        fixture,
        fixture_revision: FIXTURE_REVISION.into(),
        limit: None,
        selector,
        expected_kind,
    }
}

/// Order is explicit and stable. All declarations are required by the initial
/// internal profile; unsupported acquisition does not delete a declaration.
pub(super) fn declarations() -> Vec<Declaration> {
    let mut cases = Vec::new();
    // Independently scale bytes, strings, declarations, and locale occurrences;
    // the latter are authoring input only, not canonicalized locale work.
    for operation in [
        Operation::FileMaterialization,
        Operation::StructuralAnalysis,
        Operation::AuthoringConstruction,
        Operation::ProfileSelection,
    ] {
        for fixture in [
            Recipe::Minimal,
            Recipe::ReversedMembers,
            Recipe::PaddedBytes,
            Recipe::LongString,
            Recipe::ManyProfiles,
            Recipe::ManyLocaleOccurrences,
        ] {
            let expected = match operation {
                Operation::FileMaterialization => ExpectedKind::Materialized,
                Operation::StructuralAnalysis => ExpectedKind::StructuralComplete,
                Operation::AuthoringConstruction => ExpectedKind::AuthoringComplete,
                Operation::ProfileSelection => ExpectedKind::Selected,
                Operation::LocaleCanonicalization
                | Operation::LocalePolicyResolution
                | Operation::ResourcePolicyBootstrap
                | Operation::ArtifactCollectionAdmission
                | Operation::ResolvedBindingConstruction
                | Operation::TargetAndGroupResolution
                | Operation::HydrationRelationValidation
                | Operation::ConstructionAuthorityAdmission
                | Operation::ConstructionIdentity
                | Operation::SharedEvidence
                | Operation::EntryEvidence
                | Operation::OutcomeFinalization
                | Operation::FileEntryCompleteWorkflow
                | Operation::ProgrammaticEntryCompleteWorkflow
                | Operation::ProgrammaticSnapshotAdmission
                | Operation::MaterializedReresolution => unreachable!(),
            };
            let selector = if operation == Operation::ProfileSelection {
                Selector::App
            } else {
                Selector::Absent
            };
            cases.push(declaration(operation, fixture, selector, expected));
        }
    }
    for fixture in [
        Recipe::NestedArray,
        Recipe::ManyValues,
        Recipe::PortableMaximum,
        Recipe::NegativeZero,
    ] {
        cases.push(declaration(
            Operation::FileMaterialization,
            fixture,
            Selector::Absent,
            ExpectedKind::Materialized,
        ));
    }
    for fixture in [
        Recipe::InvalidUtf8,
        Recipe::InvalidJson,
        Recipe::TrailingToken,
        Recipe::DuplicateKey,
        Recipe::EscapedDuplicateKey,
        Recipe::InvalidSurrogate,
        Recipe::NonPortableNumber,
    ] {
        cases.push(declaration(
            Operation::FileMaterialization,
            fixture,
            Selector::Absent,
            ExpectedKind::EntryFailure,
        ));
    }
    for fixture in [
        Recipe::RootNull,
        Recipe::MissingVersion,
        Recipe::WrongVersionType,
        Recipe::UnsupportedVersion,
        Recipe::EmptyProfiles,
        Recipe::UnknownMember,
        Recipe::MissingNullablePolicy,
        Recipe::NullSourceDefault,
        Recipe::InvalidSibling,
        Recipe::InvalidResourceReference,
        Recipe::DenseInvalid,
    ] {
        cases.push(declaration(
            Operation::StructuralAnalysis,
            fixture,
            Selector::Absent,
            ExpectedKind::StructuralBlocked,
        ));
    }
    for (fixture, selector, expected) in [
        (Recipe::Minimal, Selector::Absent, ExpectedKind::Selected),
        (
            Recipe::ManyProfiles,
            Selector::Absent,
            ExpectedKind::SelectionRejected,
        ),
        (
            Recipe::Minimal,
            Selector::Unknown,
            ExpectedKind::SelectionRejected,
        ),
        (
            Recipe::Minimal,
            Selector::InvalidSyntax,
            ExpectedKind::SelectionRejected,
        ),
        (
            Recipe::Minimal,
            Selector::InvalidType,
            ExpectedKind::SelectionRejected,
        ),
        (
            Recipe::Minimal,
            Selector::ExactByteLimit,
            ExpectedKind::SelectionRejected,
        ),
        (
            Recipe::Minimal,
            Selector::FirstOverByteLimit,
            ExpectedKind::SelectionRejected,
        ),
        (
            Recipe::InvalidSibling,
            Selector::App,
            ExpectedKind::Selected,
        ),
        (
            Recipe::InvalidResourceReference,
            Selector::App,
            ExpectedKind::SelectionUnavailable,
        ),
        (
            Recipe::MissingVersion,
            Selector::App,
            ExpectedKind::SelectionUnavailable,
        ),
        (
            Recipe::EmptyProfiles,
            Selector::Absent,
            ExpectedKind::SelectionUnavailable,
        ),
    ] {
        cases.push(declaration(
            Operation::ProfileSelection,
            fixture,
            selector,
            expected,
        ));
    }
    for (operation, limits) in [
        (Operation::FileMaterialization, &LimitKind::ENTRY[..]),
        (Operation::StructuralAnalysis, &LimitKind::STRUCTURAL[..]),
        (Operation::ProfileSelection, &LimitKind::SELECTION[..]),
    ] {
        for &limit in limits {
            for edge in [LimitEdge::Exact, LimitEdge::FirstOver] {
                let expected = match (operation, edge) {
                    (Operation::FileMaterialization, LimitEdge::Exact) => {
                        ExpectedKind::Materialized
                    }
                    (Operation::FileMaterialization, LimitEdge::FirstOver) => {
                        ExpectedKind::EntryFailure
                    }
                    (Operation::ProfileSelection, LimitEdge::Exact) => ExpectedKind::Selected,
                    (Operation::ProfileSelection, LimitEdge::FirstOver) => {
                        ExpectedKind::SelectionUnavailable
                    }
                    (_, LimitEdge::Exact) => ExpectedKind::StructuralComplete,
                    (_, LimitEdge::FirstOver) => ExpectedKind::StructuralBlocked,
                };
                // Two profiles make first-over representable with a positive
                // bound, and need the selector to name one. No case fabricates
                // a zero ResourceBoundValue.
                let (fixture, selector) = if limit == LimitKind::Profiles {
                    (Recipe::TwoProfiles, Selector::App)
                } else {
                    (Recipe::Minimal, Selector::Absent)
                };
                let mut case = declaration(operation, fixture, selector, expected);
                case.limit = Some((limit, edge));
                cases.push(case);
            }
        }
    }
    // Append the new operation without changing the existing 77 declarations:
    // the canonicalization of every spelling locale resolution hands its
    // canonicalizer over each configuration, then the exact and first-over
    // edges of the identifier bound on the raw spelling and on the canonical
    // one.
    let canonicalized = |canonicalizes| {
        if canonicalizes {
            ExpectedKind::LocaleCanonicalized
        } else {
            ExpectedKind::LocaleRejected
        }
    };
    for recipe in LocalePolicyResolutionRecipe::CANONICALIZATION {
        cases.push(declaration(
            Operation::LocaleCanonicalization,
            Recipe::LocaleCanonicalization(recipe),
            Selector::App,
            canonicalized(recipe.canonicalizes()),
        ));
    }
    for (limit, recipe) in [
        (
            LimitKind::LocaleRawIdentifierBytes,
            LocalePolicyResolutionRecipe::Minimal,
        ),
        (
            LimitKind::LocaleCanonicalIdentifierBytes,
            LocalePolicyResolutionRecipe::ExpandingAlias,
        ),
    ] {
        for edge in [LimitEdge::Exact, LimitEdge::FirstOver] {
            let mut case = declaration(
                Operation::LocaleCanonicalization,
                Recipe::LocaleCanonicalization(recipe),
                Selector::App,
                canonicalized(edge == LimitEdge::Exact),
            );
            case.limit = Some((limit, edge));
            cases.push(case);
        }
    }
    // Append 015 Phases 7 and 8 without changing any of the 94 rows.
    let (before, after) =
        LocalePolicyResolutionRecipe::ALL.split_at(LocalePolicyResolutionRecipe::BEFORE_ICU4X);
    resolution_cases(
        &mut cases,
        before,
        &[
            (
                LimitKind::ResolutionLocaleOccurrences,
                LocalePolicyResolutionRecipe::Multi,
            ),
            (
                LimitKind::ResolutionRequestedLocales,
                LocalePolicyResolutionRecipe::Multi,
            ),
            (
                LimitKind::ResolutionRawIdentifierBytes,
                LocalePolicyResolutionRecipe::Minimal,
            ),
            (
                LimitKind::ResolutionCanonicalIdentifierBytes,
                LocalePolicyResolutionRecipe::ExpandingAlias,
            ),
        ],
    );
    // Append canonicalization through the ICU4X provider without changing any
    // of the 127 rows. Each input runs once reused and once fresh, so the two
    // engine states can be compared on the same input.
    for input in LocalePolicyResolutionRecipe::CANONICALIZATION_ICU4X {
        for engine in [Engine::Reused, Engine::Fresh] {
            cases.push(declaration(
                Operation::LocaleCanonicalization,
                Recipe::Icu4xLocaleCanonicalization { input, engine },
                Selector::App,
                canonicalized(input.canonicalizes()),
            ));
        }
    }
    // Append Phases 7 and 8 over every occurrence role without changing any of the
    // 141 rows.
    resolution_cases(
        &mut cases,
        after,
        &[(
            LimitKind::ResolutionLocaleOccurrences,
            LocalePolicyResolutionRecipe::EveryRole,
        )],
    );
    // Append Phases 7 and 8 through the ICU4X provider without changing any of the
    // 150 rows. Each input runs once reused and once fresh.
    for input in LocalePolicyResolutionRecipe::ICU4X {
        for engine in [Engine::Reused, Engine::Fresh] {
            cases.push(declaration(
                Operation::LocalePolicyResolution,
                Recipe::Icu4xLocalePolicyResolution { input, engine },
                Selector::App,
                if input.completes() {
                    ExpectedKind::LocalePolicyResolutionComplete
                } else {
                    ExpectedKind::LocalePolicyResolutionBlocked
                },
            ));
        }
    }
    // Append 015 Phase 4 without changing any of the 160 rows: every recipe,
    // then the exact and first-over edges of the capability's and the
    // policy's `maxArtifacts` and the policy's `maxProfileIdBytes`.
    let expected = |confirms| {
        if confirms {
            ExpectedKind::ResourcePolicyConfirmed
        } else {
            ExpectedKind::ResourcePolicyBlocked
        }
    };
    for recipe in ResourcePolicyRecipe::ALL {
        cases.push(declaration(
            Operation::ResourcePolicyBootstrap,
            Recipe::ResourcePolicy(recipe),
            Selector::App,
            expected(recipe.confirms()),
        ));
    }
    for (limit, recipe) in [
        (LimitKind::BootstrapArtifacts, ResourcePolicyRecipe::Mixed),
        (LimitKind::RecheckArtifacts, ResourcePolicyRecipe::Mixed),
        (
            LimitKind::RecheckProfileIdBytes,
            ResourcePolicyRecipe::PolicyOnly,
        ),
    ] {
        for edge in [LimitEdge::Exact, LimitEdge::FirstOver] {
            let mut case = declaration(
                Operation::ResourcePolicyBootstrap,
                Recipe::ResourcePolicy(recipe),
                Selector::App,
                expected(edge == LimitEdge::Exact),
            );
            case.limit = Some((limit, edge));
            cases.push(case);
        }
    }
    // Append 015 Phase 9's collection admission without changing any of the
    // 186 rows: every recipe, and no bound edge, since Phase 4 rechecked the
    // collection under the confirmed policy and Phase 9 counts nothing again.
    for recipe in ArtifactCollectionRecipe::ALL {
        cases.push(declaration(
            Operation::ArtifactCollectionAdmission,
            Recipe::ArtifactCollection(recipe),
            Selector::Absent,
            if recipe.admits() {
                ExpectedKind::ArtifactCollectionAdmitted
            } else {
                ExpectedKind::ArtifactCollectionBlocked
            },
        ));
    }
    // Append 015 Phase 9's exact resolution and bindings without changing
    // any of the 198 rows: every recipe, and no bound edge, since Phase 4
    // counted the references under the capability and rechecked them under
    // the confirmed policy, and Phase 9 counts nothing again.
    for recipe in ResolvedBindingRecipe::ALL {
        cases.push(declaration(
            Operation::ResolvedBindingConstruction,
            Recipe::ResolvedBinding(recipe),
            Selector::App,
            if recipe.binds() {
                ExpectedKind::ResolvedBindingConstructed
            } else {
                ExpectedKind::ResolvedBindingBlocked
            },
        ));
    }
    // Append Phase 8's workloads without changing any of the 213 rows: each
    // finite recipe, the exact and first-over edges of Phase 8's eight bounds
    // on every role, and of the policy's `maxTargetProfiles`, which Phase 7
    // counts over the targets of every role's declaration, and each scale
    // through either ICU4X engine.
    let every = LocalePolicyResolutionRecipe::EveryRole;
    resolution_cases(
        &mut cases,
        &LocalePolicyResolutionRecipe::POLICY,
        &[
            (LimitKind::ResolutionNegotiationAliases, every),
            (LimitKind::ResolutionFallbackSources, every),
            (LimitKind::ResolutionFallbackCandidatesPerSource, every),
            (LimitKind::ResolutionCoverageRules, every),
            (
                LimitKind::ResolutionCoverageLocaleSelectorOccurrences,
                every,
            ),
            (
                LimitKind::ResolutionCoverageSurfaceSelectorOccurrences,
                every,
            ),
            (LimitKind::ResolutionCoverageDecisionCells, every),
            (LimitKind::ResolutionCoverageRuleCellComparisons, every),
            (LimitKind::TargetProfiles, every),
        ],
    );
    for input in LocalePolicyResolutionRecipe::POLICY_ICU4X {
        for engine in [Engine::Reused, Engine::Fresh] {
            cases.push(declaration(
                Operation::LocalePolicyResolution,
                Recipe::Icu4xLocalePolicyResolution { input, engine },
                Selector::App,
                ExpectedKind::LocalePolicyResolutionComplete,
            ));
        }
    }
    // Append 015 Phases 11 and 12 after the 254 rows: every recipe, then the
    // exact and first-over edges of the five bounds their interval counts.
    let expected = |completes| {
        if completes {
            ExpectedKind::TargetAndGroupResolutionComplete
        } else {
            ExpectedKind::TargetAndGroupResolutionBlocked
        }
    };
    for recipe in TargetAndGroupRecipe::ALL {
        cases.push(declaration(
            Operation::TargetAndGroupResolution,
            Recipe::TargetAndGroup(recipe),
            Selector::App,
            expected(recipe.completes()),
        ));
    }
    for (limit, recipe) in [
        (LimitKind::TargetIdBytes, TargetAndGroupRecipe::Storefront),
        (
            LimitKind::DeploymentGroups,
            TargetAndGroupRecipe::ManyGroups,
        ),
        (LimitKind::GroupIdBytes, TargetAndGroupRecipe::Storefront),
        (LimitKind::MembersPerGroup, TargetAndGroupRecipe::Storefront),
        (
            LimitKind::MembershipOccurrences,
            TargetAndGroupRecipe::Storefront,
        ),
    ] {
        for edge in [LimitEdge::Exact, LimitEdge::FirstOver] {
            let mut case = declaration(
                Operation::TargetAndGroupResolution,
                Recipe::TargetAndGroup(recipe),
                Selector::App,
                expected(edge == LimitEdge::Exact),
            );
            case.limit = Some((limit, edge));
            cases.push(case);
        }
    }
    // Append 015 Phase 13 without changing any of the 281 rows: every recipe,
    // then the exact and first-over edges of the relations' bound and of the
    // Target ID bound on an endpoint.
    let expected = |completes| {
        if completes {
            ExpectedKind::HydrationRelationValidationComplete
        } else {
            ExpectedKind::HydrationRelationValidationBlocked
        }
    };
    for recipe in HydrationRecipe::ALL {
        cases.push(declaration(
            Operation::HydrationRelationValidation,
            Recipe::Hydration(recipe),
            Selector::App,
            expected(recipe.completes()),
        ));
    }
    for (limit, recipe) in [
        (LimitKind::HydrationRelations, HydrationRecipe::FanOutFanIn),
        (
            LimitKind::HydrationEndpointBytes,
            HydrationRecipe::Storefront,
        ),
    ] {
        for edge in [LimitEdge::Exact, LimitEdge::FirstOver] {
            let mut case = declaration(
                Operation::HydrationRelationValidation,
                Recipe::Hydration(recipe),
                Selector::App,
                expected(edge == LimitEdge::Exact),
            );
            case.limit = Some((limit, edge));
            cases.push(case);
        }
    }
    // Append 015's resolver construction without changing any of the 304
    // rows: every construction recipe, those refused being the expected
    // result, then the identity of each input that constructs.
    for recipe in ConstructionRecipe::ALL {
        cases.push(declaration(
            Operation::ConstructionAuthorityAdmission,
            Recipe::Construction(recipe),
            Selector::Absent,
            if recipe.constructs() {
                ExpectedKind::ConstructionConstructed
            } else {
                ExpectedKind::ConstructionRefused
            },
        ));
    }
    for recipe in ConstructionRecipe::ALL {
        if recipe.constructs() {
            cases.push(declaration(
                Operation::ConstructionIdentity,
                Recipe::Construction(recipe),
                Selector::Absent,
                ExpectedKind::ConstructionIdentityDerived,
            ));
        }
    }
    // Append the construction-root bounds without changing any of the 318
    // rows: each bound the committed input can be grown to, and one past it
    // where that is reachable (plan 025, #134); then, without changing any
    // of those 343 rows, the two validation-work bounds.
    for (limit, first_over) in construction_inputs::EDGES
        .into_iter()
        .chain(construction_inputs::VALIDATION_WORK_EDGES)
    {
        let edges: &[LimitEdge] = if first_over {
            &[LimitEdge::Exact, LimitEdge::FirstOver]
        } else {
            &[LimitEdge::Exact]
        };
        for &edge in edges {
            let mut case = declaration(
                Operation::ConstructionAuthorityAdmission,
                Recipe::Construction(ConstructionRecipe::Committed),
                Selector::Absent,
                if construction_inputs::edge_refused_at(limit, edge).is_none() {
                    ExpectedKind::ConstructionConstructed
                } else {
                    ExpectedKind::ConstructionRefused
                },
            );
            case.limit = Some((limit, edge));
            cases.push(case);
        }
    }
    // Append 015's Shared projection stage without changing any of the 347
    // rows: one file entry's complete invocation of each recipe with a value,
    // whose Shared domain commits whole (plan 025 decisions #34 and #255).
    for recipe in EvidenceRecipe::VALUED {
        cases.push(declaration(
            Operation::SharedEvidence,
            Recipe::Evidence(recipe),
            Selector::App,
            ExpectedKind::SharedEvidenceComplete,
        ));
    }
    // Then its Entry projection stage over each recipe, the ones without a
    // value too, whose Entry domain commits whole (plan 025 decisions #260
    // and #264).
    for recipe in EvidenceRecipe::ENTRY {
        cases.push(declaration(
            Operation::EntryEvidence,
            Recipe::Evidence(recipe),
            Selector::App,
            ExpectedKind::EntryEvidenceComplete,
        ));
    }
    // Then outcome finalization over each recipe: the example checked, and
    // every other recipe blocked (plan 025 decision #262).
    for recipe in EvidenceRecipe::ALL {
        cases.push(declaration(
            Operation::OutcomeFinalization,
            Recipe::Evidence(recipe),
            Selector::App,
            if recipe.checked() {
                ExpectedKind::OutcomeFinalizationChecked
            } else {
                ExpectedKind::OutcomeFinalizationBlocked
            },
        ));
    }
    // Then the exact and first-over edges of each bound the Shared projection
    // stage counts: at the count the Shared domain commits whole, and one
    // under it the bound exhausts it (plan 025 decisions #256 and #263).
    for (limit, recipe) in evidence_inputs::SHARED_EDGES {
        for edge in [LimitEdge::Exact, LimitEdge::FirstOver] {
            let mut case = declaration(
                Operation::SharedEvidence,
                Recipe::Evidence(recipe),
                Selector::App,
                if edge == LimitEdge::Exact {
                    ExpectedKind::SharedEvidenceComplete
                } else {
                    ExpectedKind::SharedEvidenceExhausted
                },
            );
            case.limit = Some((limit, edge));
            cases.push(case);
        }
    }
    // Then the exact and first-over edges of each bound the Entry projection
    // stage counts: at the count the Entry domain commits whole, and one
    // under it the bound exhausts it (plan 025 decisions #256 and #264).
    for (limit, recipe) in evidence_inputs::ENTRY_EDGES {
        for edge in [LimitEdge::Exact, LimitEdge::FirstOver] {
            let mut case = declaration(
                Operation::EntryEvidence,
                Recipe::Evidence(recipe),
                Selector::App,
                if edge == LimitEdge::Exact {
                    ExpectedKind::EntryEvidenceComplete
                } else {
                    ExpectedKind::EntryEvidenceExhausted
                },
            );
            case.limit = Some((limit, edge));
            cases.push(case);
        }
    }
    // Append one file entry's complete invocation of each recipe without
    // changing any of the 413 rows: from the pre-invocation admission of what
    // a binding submits through the outcome, on the resolver preparation
    // constructed and every interval reuses, the example checked and every
    // other recipe blocked. No bound has an edge here: a first-over
    // pre-invocation bound refuses the set, which is no outcome (plan 025 decisions #34 and #316).
    // Then, without changing any of those
    // 419 rows, the same invocations on a resolver constructed before each
    // start mark, and on the prepared one right after it resolved the
    // Blocked recipe before each start mark, whose outcomes are the reused
    // one's (plan 025 decision #33).
    for resolver in [
        ResolverState::Reused,
        ResolverState::Fresh,
        ResolverState::ReusedAfterBlocked,
    ] {
        for input in EvidenceRecipe::ALL {
            cases.push(declaration(
                Operation::FileEntryCompleteWorkflow,
                Recipe::Workflow { input, resolver },
                Selector::App,
                if input.checked() {
                    ExpectedKind::WorkflowChecked
                } else {
                    ExpectedKind::WorkflowBlocked
                },
            ));
        }
    }
    // Append the admission of an already constructed Snapshot through its
    // document without changing any of the 431 rows: the value of each
    // recipe a file materialization case materializes but the padded one,
    // whose file case it pairs with, and Minimal's value holding rejected
    // markers, admitted with no document (plan 025 decision #316);
    // then, without changing any of those 443 rows, Minimal's
    // value ending with a long string (plan 025 decision #325).
    for recipe in SnapshotRecipe::ALL {
        cases.push(declaration(
            Operation::ProgrammaticSnapshotAdmission,
            Recipe::Snapshot(recipe),
            Selector::Absent,
            if recipe.materializes() {
                ExpectedKind::SnapshotMaterialized
            } else {
                ExpectedKind::SnapshotMarked
            },
        ));
    }
    // Then, without changing any of those 444 rows, the exact and first-over
    // edges of each `bootstrapOnly.snapshot` bound a recipe reaches: at the
    // count of the recipe's Snapshot, admitted as it is, and one under it,
    // with the terminal marker where a binding finds the first overrun
    // (plan 025 decisions #132, #263, and #325).
    for (limit, recipe) in snapshot_inputs::EDGES {
        for edge in [LimitEdge::Exact, LimitEdge::FirstOver] {
            let mut case = declaration(
                Operation::ProgrammaticSnapshotAdmission,
                Recipe::Snapshot(recipe),
                Selector::Absent,
                match edge {
                    LimitEdge::FirstOver => ExpectedKind::SnapshotLimitExceeded,
                    LimitEdge::Exact if recipe.materializes() => ExpectedKind::SnapshotMaterialized,
                    LimitEdge::Exact => ExpectedKind::SnapshotMarked,
                },
            );
            case.limit = Some((limit, edge));
            cases.push(case);
        }
    }
    // Append one programmatic entry's complete invocation of each recipe
    // without changing any of the 460 rows: through the admission of the
    // formal Snapshot of the value a recipe's file spells, which pairs with
    // that file's case, or the example's value holding an ordinary marker, on
    // a resolver in each state the file entry's cases run on (plan 025 decision #316).
    for resolver in [
        ResolverState::Reused,
        ResolverState::Fresh,
        ResolverState::ReusedAfterBlocked,
    ] {
        for input in ProgrammaticRecipe::ALL {
            cases.push(declaration(
                Operation::ProgrammaticEntryCompleteWorkflow,
                Recipe::ProgrammaticWorkflow { input, resolver },
                Selector::App,
                if input == ProgrammaticRecipe::Storefront {
                    ExpectedKind::WorkflowChecked
                } else {
                    ExpectedKind::WorkflowBlocked
                },
            ));
        }
    }
    // Then, without changing any of those 475 rows, 015's Evidence
    // materialization stages over one programmatic entry's invocation, whose
    // entry kind each case names: the Shared projection stage over each
    // recipe with a value, the Entry projection stage over each but the one
    // its file's cases leave to the Shared edges, and outcome finalization
    // over each, the example checked (plan 025 decision #255).
    let programmatic = [
        (Operation::SharedEvidence, &ProgrammaticRecipe::VALUED[..]),
        (Operation::EntryEvidence, &ProgrammaticRecipe::ENTRY[..]),
        (Operation::OutcomeFinalization, &ProgrammaticRecipe::ALL[..]),
    ];
    for (operation, recipes) in programmatic {
        for &recipe in recipes {
            let checked = recipe == ProgrammaticRecipe::Storefront;
            cases.push(declaration(
                operation,
                Recipe::ProgrammaticEvidence(recipe),
                Selector::App,
                match operation {
                    Operation::SharedEvidence => ExpectedKind::SharedEvidenceComplete,
                    Operation::EntryEvidence => ExpectedKind::EntryEvidenceComplete,
                    _ if checked => ExpectedKind::OutcomeFinalizationChecked,
                    _ => ExpectedKind::OutcomeFinalizationBlocked,
                },
            ));
        }
    }
    // Then, without changing any of those 487 rows, the replay of the
    // Materialized Resolution Input Set of one file entry's invocation of
    // each replay recipe, on the resolver that invocation ran on (plan 025 decisions #34 and #316).
    for recipe in ReplayRecipe::ALL {
        cases.push(declaration(
            Operation::MaterializedReresolution,
            Recipe::Replay(recipe),
            Selector::App,
            if recipe.profiled() {
                ExpectedKind::ReplayProfiled
            } else {
                ExpectedKind::ReplaySharedOnly
            },
        ));
    }
    // Then, without changing any of those 490 rows, the edges of each bound
    // the rows above leave without them, at the interval that counts it:
    // Phase 4's, under the capability before any policy is admitted and
    // under the admitted policy's rechecks; the Entry projection stage's
    // under the selected policy, which recounts the domain once Phase 4
    // admits it, and under the capability alone; and the Shared projection
    // stage's under the capability alone, with no policy admitted.
    let expected = |confirms| {
        if confirms {
            ExpectedKind::ResourcePolicyConfirmed
        } else {
            ExpectedKind::ResourcePolicyBlocked
        }
    };
    for (limit, recipe) in policy_inputs::EDGES {
        for edge in [LimitEdge::Exact, LimitEdge::FirstOver] {
            let mut case = declaration(
                Operation::ResourcePolicyBootstrap,
                Recipe::ResourcePolicy(recipe),
                Selector::App,
                expected(edge == LimitEdge::Exact),
            );
            case.limit = Some((limit, edge));
            cases.push(case);
        }
    }
    let entry_edges = evidence_inputs::POLICY_ENTRY_EDGES
        .into_iter()
        .chain(evidence_inputs::CAPABILITY_ENTRY_EDGES);
    for (limit, recipe, edges) in entry_edges {
        for &edge in edges {
            let mut case = declaration(
                Operation::EntryEvidence,
                Recipe::Evidence(recipe),
                Selector::App,
                if edge == LimitEdge::Exact {
                    ExpectedKind::EntryEvidenceComplete
                } else {
                    ExpectedKind::EntryEvidenceExhausted
                },
            );
            case.limit = Some((limit, edge));
            cases.push(case);
        }
    }
    for (limit, recipe) in evidence_inputs::CAPABILITY_SHARED_EDGES {
        for edge in [LimitEdge::Exact, LimitEdge::FirstOver] {
            let mut case = declaration(
                Operation::SharedEvidence,
                Recipe::Evidence(recipe),
                Selector::App,
                if edge == LimitEdge::Exact {
                    ExpectedKind::SharedEvidenceComplete
                } else {
                    ExpectedKind::SharedEvidenceExhausted
                },
            );
            case.limit = Some((limit, edge));
            cases.push(case);
        }
    }
    // Then, without changing any of those 570 rows, a file whose names and
    // values are strings of non-ASCII scalars, and one whose names and values
    // are spelled almost wholly in escapes, each materialized.
    for fixture in [Recipe::UnicodeHeavy, Recipe::EscapeHeavy] {
        cases.push(declaration(
            Operation::FileMaterialization,
            fixture,
            Selector::Absent,
            ExpectedKind::Materialized,
        ));
    }
    cases
}

/// One case per recipe, then the exact and first-over edges of each bound on
/// its recipe.
fn resolution_cases(
    cases: &mut Vec<Declaration>,
    recipes: &[LocalePolicyResolutionRecipe],
    edges: &[(LimitKind, LocalePolicyResolutionRecipe)],
) {
    for &recipe in recipes {
        cases.push(declaration(
            Operation::LocalePolicyResolution,
            Recipe::LocalePolicyResolution(recipe),
            Selector::App,
            if recipe.completes() {
                ExpectedKind::LocalePolicyResolutionComplete
            } else {
                ExpectedKind::LocalePolicyResolutionBlocked
            },
        ));
    }
    for &(limit, recipe) in edges {
        for edge in [LimitEdge::Exact, LimitEdge::FirstOver] {
            let mut case = declaration(
                Operation::LocalePolicyResolution,
                Recipe::LocalePolicyResolution(recipe),
                Selector::App,
                if edge == LimitEdge::Exact {
                    ExpectedKind::LocalePolicyResolutionComplete
                } else {
                    ExpectedKind::LocalePolicyResolutionBlocked
                },
            );
            case.limit = Some((limit, edge));
            cases.push(case);
        }
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod locale_tests;

#[cfg(test)]
mod resolution_tests;

#[cfg(test)]
mod policy_tests;

#[cfg(test)]
mod collection_tests;

#[cfg(test)]
mod binding_tests;

#[cfg(test)]
mod target_group_tests;

#[cfg(test)]
mod hydration_tests;

#[cfg(test)]
mod construction_tests;
