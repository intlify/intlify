// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! Untimed preparation for declared finite fixtures. A candidate is not admitted
//! expected-output authority: the checked oracle registry must still compare its
//! complete output/work observations before any measurement is allowed.

use std::sync::Arc;

use serde_json::Value;

use crate::artifacts::collection::{
    read_collection, CollectionLimits, CollectionReport, FormalCollection,
};
use crate::boundary::capability::ImplementationCapability;
use crate::input_limits::{Bound, InputLimits, RawInputLimits, ValueLimits};
use crate::locale::fixtures::{fixture_pins, FixtureProvider};
use crate::locale::Canonicalizer;
use crate::materialize::materialize_file;
use crate::model::ProfileId;
use crate::resolver::entry::fixtures::FileFixture;
use crate::resolver::evidence_metadata::fixtures::unbounded;
use crate::resolver::limits::{ConfigurationInputLimits, ConfirmedPolicy};
use crate::structural::selection::{InvalidSelectorType, Selection, SelectorInput};
use crate::structural::StructuralLimits;

use super::super::locale_icu4x::PreparedEngine;
use super::super::locale_resolution::PreparedLocales;
use super::super::observation::Observation;
use super::super::operation::{
    observer, Analysis, Config, ConfigFile, Operation, Output, Prepared, Schema,
};
use super::super::profile_selection::PreparedSelection;
use super::super::structural_admission::{PreparedStage, Resolved as StructuralResolved};
use super::super::work::LogicalWork;
use super::policy_inputs::{capacity, tuple_of, PolicyBound, PolicyBounds};
use super::{
    declarations, Declaration, Engine, ExpectedKind, HydrationRecipe, LimitEdge, LimitKind,
    LocalePolicyResolutionRecipe, Recipe, ResourcePolicyRecipe, Selector, TargetAndGroupRecipe,
};

pub(in crate::benchmark) struct Candidate {
    pub(in crate::benchmark) declaration: Declaration,
    pub(super) input_limits: Option<InputLimits>,
    pub(in crate::benchmark) prepared: Prepared,
    pub(in crate::benchmark) output: Output,
    pub(in crate::benchmark) observation: Observation,
    pub(in crate::benchmark) logical_work: LogicalWork,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "kebab-case")]
pub(in crate::benchmark) enum PreparationFailure {
    UndeclaredCase,
    PrerequisiteUnavailable,
    UnrepresentableCounterEdge,
    CoreInvariant,
    UnexpectedOutputKind,
    Observation,
}

/// The configuration schema the cases are prepared with: the one admitted by
/// the resolver the committed input builds.
pub(super) fn configuration_schema() -> &'static Schema {
    crate::construction::resolver::committed().configuration_schema()
}

/// The capability a structural admission or a profile selection case runs
/// under: the owner fixture's, with the configuration bounds its entry and
/// structural stages run under, and no bound on a Finding's Logical input
/// path.
fn stage_capability(input: InputLimits, structural: StructuralLimits) -> ImplementationCapability {
    let mut limits = capacity();
    limits.configuration_input = ConfigurationInputLimits {
        value: input.value,
        structural,
    };
    ImplementationCapability::fixture_owned(limits).with_evidence_metadata(unbounded())
}

/// The stages up to structural admission over `source` under the owner
/// fixture's capacity, as a case over that file prepares them.
#[cfg(test)]
pub(in crate::benchmark) fn stage_of(
    source: Arc<[u8]>,
    structural: StructuralLimits,
) -> PreparedStage {
    let (input, _) = fixture_capacity();
    PreparedStage::new(
        source,
        (input, structural),
        configuration_schema().clone(),
        stage_capability(input, structural),
    )
    .expect("a file the fixture capacity admits")
}

/// The numbers are explicit owner fixture capacity, not resolver defaults or a
/// substitute for an admitted Implementation Capability / Resource Limit Policy.
pub(super) fn fixture_capacity() -> (InputLimits, StructuralLimits) {
    let bound = |value| Bound::new(value).expect("finite positive fixture capacity");
    (
        InputLimits {
            raw: RawInputLimits {
                max_file_bytes: bound(1_000_000),
                max_parser_tokens: bound(100_000),
            },
            value: ValueLimits {
                max_nodes: bound(100_000),
                max_depth: bound(50_000),
                max_collection_entries: bound(100_000),
                max_total_string_bytes: bound(1_000_000),
                max_single_string_bytes: bound(100_000),
            },
        },
        StructuralLimits {
            max_profiles: bound(64),
            max_profile_id_bytes: bound(256),
            max_structural_analysis_units: bound(1_000_000),
        },
    )
}

pub(in crate::benchmark) fn prepare(
    declaration: &Declaration,
) -> Result<Candidate, PreparationFailure> {
    if !declarations().contains(declaration) {
        return Err(PreparationFailure::UndeclaredCase);
    }
    if declaration.operation == Operation::LocaleCanonicalization {
        return prepare_canonicalization(declaration);
    }
    if declaration.operation == Operation::LocalePolicyResolution {
        return prepare_resolution(declaration);
    }
    if declaration.operation == Operation::ResourcePolicyBootstrap {
        return prepare_policy(declaration);
    }
    if declaration.operation == Operation::ArtifactCollectionAdmission {
        return prepare_collection(declaration);
    }
    if declaration.operation == Operation::ResolvedBindingConstruction {
        return prepare_bindings(declaration);
    }
    if declaration.operation == Operation::TargetAndGroupResolution {
        return prepare_targets(declaration);
    }
    if declaration.operation == Operation::HydrationRelationValidation {
        return prepare_hydration(declaration);
    }
    if matches!(
        declaration.operation,
        Operation::ConstructionAuthorityAdmission | Operation::ConstructionIdentity
    ) {
        return prepare_construction(declaration);
    }
    if matches!(
        declaration.operation,
        Operation::SharedEvidence | Operation::EntryEvidence | Operation::OutcomeFinalization
    ) {
        return prepare_evidence(declaration);
    }
    if matches!(
        declaration.operation,
        Operation::FileEntryCompleteWorkflow | Operation::ProgrammaticEntryCompleteWorkflow
    ) {
        return prepare_workflow(declaration);
    }
    if declaration.operation == Operation::ProgrammaticSnapshotAdmission {
        return prepare_snapshot(declaration);
    }
    if declaration.operation == Operation::MaterializedReresolution {
        return prepare_replay(declaration);
    }
    let source = declaration.fixture.source();
    let (mut input_limits, mut structural_limits) = fixture_capacity();
    if let Some((kind, edge)) = declaration.limit {
        let baseline = materialize_file(Arc::clone(&source), input_limits)
            .map_err(|_| PreparationFailure::PrerequisiteUnavailable)?;
        let counts = baseline
            .counts()
            .expect("a materialized file has its counts");
        let actual = match kind {
            LimitKind::FileBytes => counts.file_bytes,
            LimitKind::ParserTokens => counts.parser_tokens,
            LimitKind::Nodes => counts.value.nodes,
            LimitKind::Depth => counts.value.depth,
            LimitKind::CollectionEntries => counts.value.collection_entries,
            LimitKind::TotalStringBytes => counts.value.total_string_bytes,
            LimitKind::SingleStringBytes => counts.value.single_string_bytes,
            LimitKind::Profiles | LimitKind::ProfileIdBytes | LimitKind::StructuralUnits => {
                let analysis = configuration_schema()
                    .analyze(Arc::new(baseline), structural_limits)
                    .map_err(|_| PreparationFailure::CoreInvariant)?;
                if !analysis.is_complete() {
                    return Err(PreparationFailure::PrerequisiteUnavailable);
                }
                match kind {
                    LimitKind::Profiles => analysis.benchmark_profile_counts().map(|v| v.0),
                    LimitKind::ProfileIdBytes => analysis.benchmark_profile_counts().map(|v| v.1),
                    _ => analysis.structural_units(),
                }
                .ok_or(PreparationFailure::PrerequisiteUnavailable)?
            }
            LimitKind::LocaleRawIdentifierBytes
            | LimitKind::LocaleCanonicalIdentifierBytes
            | LimitKind::ResolutionLocaleOccurrences
            | LimitKind::ResolutionRequestedLocales
            | LimitKind::ResolutionRawIdentifierBytes
            | LimitKind::ResolutionCanonicalIdentifierBytes
            | LimitKind::ResolutionNegotiationAliases
            | LimitKind::ResolutionFallbackSources
            | LimitKind::ResolutionFallbackCandidatesPerSource
            | LimitKind::ResolutionCoverageRules
            | LimitKind::ResolutionCoverageLocaleSelectorOccurrences
            | LimitKind::ResolutionCoverageSurfaceSelectorOccurrences
            | LimitKind::ResolutionCoverageDecisionCells
            | LimitKind::ResolutionCoverageRuleCellComparisons
            | LimitKind::BootstrapArtifacts
            | LimitKind::RecheckArtifacts
            | LimitKind::RecheckProfileIdBytes
            | LimitKind::BootstrapPolicyArtifacts
            | LimitKind::BootstrapTargetProfileArtifacts
            | LimitKind::BootstrapArtifactReferences
            | LimitKind::BootstrapSingleArtifactCanonicalBytes
            | LimitKind::BootstrapTotalArtifactCanonicalBytes
            | LimitKind::BootstrapSingleReferenceCanonicalBytes
            | LimitKind::BootstrapTotalReferenceCanonicalBytes
            | LimitKind::ArtifactBootstrapEnvelopeDepth
            | LimitKind::ArtifactBootstrapDecodedAllocationBytes
            | LimitKind::ArtifactBootstrapMetadataScanUnits
            | LimitKind::ArtifactBootstrapValidationWorkUnits
            | LimitKind::RecheckNodes
            | LimitKind::RecheckDepth
            | LimitKind::RecheckCollectionEntries
            | LimitKind::RecheckTotalStringBytes
            | LimitKind::RecheckSingleStringBytes
            | LimitKind::RecheckProfiles
            | LimitKind::RecheckStructuralUnits
            | LimitKind::RecheckPolicyArtifacts
            | LimitKind::RecheckTargetProfileArtifacts
            | LimitKind::RecheckArtifactReferences
            | LimitKind::RecheckSingleArtifactCanonicalBytes
            | LimitKind::RecheckTotalArtifactCanonicalBytes
            | LimitKind::RecheckSingleReferenceCanonicalBytes
            | LimitKind::RecheckTotalReferenceCanonicalBytes
            | LimitKind::TargetProfiles
            | LimitKind::TargetIdBytes
            | LimitKind::DeploymentGroups
            | LimitKind::GroupIdBytes
            | LimitKind::MembersPerGroup
            | LimitKind::MembershipOccurrences
            | LimitKind::HydrationRelations
            | LimitKind::HydrationEndpointBytes
            | LimitKind::ConstructionTotalArtifactBytes
            | LimitKind::ConstructionSingleArtifactBytes
            | LimitKind::ConstructionDepth
            | LimitKind::ConstructionNodes
            | LimitKind::ConstructionSingleStringBytes
            | LimitKind::ConstructionConfigurationSchemas
            | LimitKind::ConstructionSchemaSingleArtifactBytes
            | LimitKind::ConstructionSchemaTotalArtifactBytes
            | LimitKind::ConstructionSchemaNodes
            | LimitKind::ConstructionSchemaReferences
            | LimitKind::ConstructionRegistryRows
            | LimitKind::ConstructionRegistrySingleMemberArtifactBytes
            | LimitKind::ConstructionCrossAuthorityChecks
            | LimitKind::ConstructionSchemaValidationWorkUnits
            | LimitKind::ConstructionRegistryValidationWorkUnits
            | LimitKind::SharedFindingOccurrences
            | LimitKind::SharedFindings
            | LimitKind::SharedEvaluationStatusEntries
            | LimitKind::SharedSuppressionCausesPerStatus
            | LimitKind::SharedSuppressionCauseOccurrences
            | LimitKind::SharedRecords
            | LimitKind::SharedTotalCanonicalBytes
            | LimitKind::CapabilitySharedFindingOccurrences
            | LimitKind::CapabilitySharedFindings
            | LimitKind::CapabilitySharedEvaluationStatusEntries
            | LimitKind::CapabilitySharedSuppressionCausesPerStatus
            | LimitKind::CapabilitySharedSuppressionCauseOccurrences
            | LimitKind::CapabilitySharedRecords
            | LimitKind::CapabilitySharedTotalCanonicalBytes
            | LimitKind::SharedScopeSubjectOccurrences
            | LimitKind::SharedScopeTokenInputs
            | LimitKind::SharedScopeMetadataWorkUnits
            | LimitKind::EntryFindingOccurrences
            | LimitKind::EntryFindings
            | LimitKind::EntryRelatedEvidencePerOccurrenceGroup
            | LimitKind::EntryRelatedEvidenceOccurrences
            | LimitKind::EntrySingleEvidenceBytes
            | LimitKind::EntryTotalEvidenceBytes
            | LimitKind::EntryEvaluationStatusEntries
            | LimitKind::EntrySuppressionCausesPerStatus
            | LimitKind::EntrySuppressionCauseOccurrences
            | LimitKind::EntryRecords
            | LimitKind::EntryTotalCanonicalBytes
            | LimitKind::PolicyEntryFindingOccurrences
            | LimitKind::PolicyEntryFindings
            | LimitKind::PolicyEntryRelatedEvidencePerOccurrenceGroup
            | LimitKind::PolicyEntryRelatedEvidenceOccurrences
            | LimitKind::PolicyEntrySingleEvidenceBytes
            | LimitKind::PolicyEntryTotalEvidenceBytes
            | LimitKind::PolicyEntryEvaluationStatusEntries
            | LimitKind::CapabilityEntryRecords
            | LimitKind::CapabilityEntryTotalCanonicalBytes
            | LimitKind::InvocationLogicalPathSegments
            | LimitKind::InvocationLogicalPathCanonicalBytes
            | LimitKind::InvocationSubjectOccurrences
            | LimitKind::InvocationTokenInputs
            | LimitKind::InvocationMetadataWorkUnits
            | LimitKind::SnapshotNodes
            | LimitKind::SnapshotDepth
            | LimitKind::SnapshotCollectionEntries
            | LimitKind::SnapshotTotalStringBytes
            | LimitKind::SnapshotSingleStringBytes
            | LimitKind::SnapshotRejectedMarkers
            | LimitKind::SnapshotEnvelopeCanonicalBytes
            | LimitKind::SnapshotTraversalUnits => {
                return Err(PreparationFailure::UndeclaredCase);
            }
        };
        let limit = match edge {
            LimitEdge::Exact => Some(actual),
            LimitEdge::FirstOver => actual.checked_sub(1),
        }
        .and_then(Bound::new)
        .ok_or(PreparationFailure::UnrepresentableCounterEdge)?;
        match kind {
            LimitKind::FileBytes => input_limits.raw.max_file_bytes = limit,
            LimitKind::ParserTokens => input_limits.raw.max_parser_tokens = limit,
            LimitKind::Nodes => input_limits.value.max_nodes = limit,
            LimitKind::Depth => input_limits.value.max_depth = limit,
            LimitKind::CollectionEntries => input_limits.value.max_collection_entries = limit,
            LimitKind::TotalStringBytes => input_limits.value.max_total_string_bytes = limit,
            LimitKind::SingleStringBytes => input_limits.value.max_single_string_bytes = limit,
            LimitKind::Profiles => structural_limits.max_profiles = limit,
            LimitKind::ProfileIdBytes => structural_limits.max_profile_id_bytes = limit,
            LimitKind::StructuralUnits => structural_limits.max_structural_analysis_units = limit,
            LimitKind::LocaleRawIdentifierBytes
            | LimitKind::LocaleCanonicalIdentifierBytes
            | LimitKind::ResolutionLocaleOccurrences
            | LimitKind::ResolutionRequestedLocales
            | LimitKind::ResolutionRawIdentifierBytes
            | LimitKind::ResolutionCanonicalIdentifierBytes
            | LimitKind::ResolutionNegotiationAliases
            | LimitKind::ResolutionFallbackSources
            | LimitKind::ResolutionFallbackCandidatesPerSource
            | LimitKind::ResolutionCoverageRules
            | LimitKind::ResolutionCoverageLocaleSelectorOccurrences
            | LimitKind::ResolutionCoverageSurfaceSelectorOccurrences
            | LimitKind::ResolutionCoverageDecisionCells
            | LimitKind::ResolutionCoverageRuleCellComparisons
            | LimitKind::BootstrapArtifacts
            | LimitKind::RecheckArtifacts
            | LimitKind::RecheckProfileIdBytes
            | LimitKind::BootstrapPolicyArtifacts
            | LimitKind::BootstrapTargetProfileArtifacts
            | LimitKind::BootstrapArtifactReferences
            | LimitKind::BootstrapSingleArtifactCanonicalBytes
            | LimitKind::BootstrapTotalArtifactCanonicalBytes
            | LimitKind::BootstrapSingleReferenceCanonicalBytes
            | LimitKind::BootstrapTotalReferenceCanonicalBytes
            | LimitKind::ArtifactBootstrapEnvelopeDepth
            | LimitKind::ArtifactBootstrapDecodedAllocationBytes
            | LimitKind::ArtifactBootstrapMetadataScanUnits
            | LimitKind::ArtifactBootstrapValidationWorkUnits
            | LimitKind::RecheckNodes
            | LimitKind::RecheckDepth
            | LimitKind::RecheckCollectionEntries
            | LimitKind::RecheckTotalStringBytes
            | LimitKind::RecheckSingleStringBytes
            | LimitKind::RecheckProfiles
            | LimitKind::RecheckStructuralUnits
            | LimitKind::RecheckPolicyArtifacts
            | LimitKind::RecheckTargetProfileArtifacts
            | LimitKind::RecheckArtifactReferences
            | LimitKind::RecheckSingleArtifactCanonicalBytes
            | LimitKind::RecheckTotalArtifactCanonicalBytes
            | LimitKind::RecheckSingleReferenceCanonicalBytes
            | LimitKind::RecheckTotalReferenceCanonicalBytes
            | LimitKind::TargetProfiles
            | LimitKind::TargetIdBytes
            | LimitKind::DeploymentGroups
            | LimitKind::GroupIdBytes
            | LimitKind::MembersPerGroup
            | LimitKind::MembershipOccurrences
            | LimitKind::HydrationRelations
            | LimitKind::HydrationEndpointBytes
            | LimitKind::ConstructionTotalArtifactBytes
            | LimitKind::ConstructionSingleArtifactBytes
            | LimitKind::ConstructionDepth
            | LimitKind::ConstructionNodes
            | LimitKind::ConstructionSingleStringBytes
            | LimitKind::ConstructionConfigurationSchemas
            | LimitKind::ConstructionSchemaSingleArtifactBytes
            | LimitKind::ConstructionSchemaTotalArtifactBytes
            | LimitKind::ConstructionSchemaNodes
            | LimitKind::ConstructionSchemaReferences
            | LimitKind::ConstructionRegistryRows
            | LimitKind::ConstructionRegistrySingleMemberArtifactBytes
            | LimitKind::ConstructionCrossAuthorityChecks
            | LimitKind::ConstructionSchemaValidationWorkUnits
            | LimitKind::ConstructionRegistryValidationWorkUnits
            | LimitKind::SharedFindingOccurrences
            | LimitKind::SharedFindings
            | LimitKind::SharedEvaluationStatusEntries
            | LimitKind::SharedSuppressionCausesPerStatus
            | LimitKind::SharedSuppressionCauseOccurrences
            | LimitKind::SharedRecords
            | LimitKind::SharedTotalCanonicalBytes
            | LimitKind::CapabilitySharedFindingOccurrences
            | LimitKind::CapabilitySharedFindings
            | LimitKind::CapabilitySharedEvaluationStatusEntries
            | LimitKind::CapabilitySharedSuppressionCausesPerStatus
            | LimitKind::CapabilitySharedSuppressionCauseOccurrences
            | LimitKind::CapabilitySharedRecords
            | LimitKind::CapabilitySharedTotalCanonicalBytes
            | LimitKind::SharedScopeSubjectOccurrences
            | LimitKind::SharedScopeTokenInputs
            | LimitKind::SharedScopeMetadataWorkUnits
            | LimitKind::EntryFindingOccurrences
            | LimitKind::EntryFindings
            | LimitKind::EntryRelatedEvidencePerOccurrenceGroup
            | LimitKind::EntryRelatedEvidenceOccurrences
            | LimitKind::EntrySingleEvidenceBytes
            | LimitKind::EntryTotalEvidenceBytes
            | LimitKind::EntryEvaluationStatusEntries
            | LimitKind::EntrySuppressionCausesPerStatus
            | LimitKind::EntrySuppressionCauseOccurrences
            | LimitKind::EntryRecords
            | LimitKind::EntryTotalCanonicalBytes
            | LimitKind::PolicyEntryFindingOccurrences
            | LimitKind::PolicyEntryFindings
            | LimitKind::PolicyEntryRelatedEvidencePerOccurrenceGroup
            | LimitKind::PolicyEntryRelatedEvidenceOccurrences
            | LimitKind::PolicyEntrySingleEvidenceBytes
            | LimitKind::PolicyEntryTotalEvidenceBytes
            | LimitKind::PolicyEntryEvaluationStatusEntries
            | LimitKind::CapabilityEntryRecords
            | LimitKind::CapabilityEntryTotalCanonicalBytes
            | LimitKind::InvocationLogicalPathSegments
            | LimitKind::InvocationLogicalPathCanonicalBytes
            | LimitKind::InvocationSubjectOccurrences
            | LimitKind::InvocationTokenInputs
            | LimitKind::InvocationMetadataWorkUnits
            | LimitKind::SnapshotNodes
            | LimitKind::SnapshotDepth
            | LimitKind::SnapshotCollectionEntries
            | LimitKind::SnapshotTotalStringBytes
            | LimitKind::SnapshotSingleStringBytes
            | LimitKind::SnapshotRejectedMarkers
            | LimitKind::SnapshotEnvelopeCanonicalBytes
            | LimitKind::SnapshotTraversalUnits => unreachable!(),
        }
    }
    let prepared = if declaration.operation == Operation::FileMaterialization {
        Prepared::Entry {
            source,
            limits: input_limits,
        }
    } else {
        let stage = PreparedStage::new(
            source,
            (input_limits, structural_limits),
            configuration_schema().clone(),
            stage_capability(input_limits, structural_limits),
        )
        .ok_or(PreparationFailure::PrerequisiteUnavailable)?;
        match declaration.operation {
            Operation::StructuralAnalysis => Prepared::Structural(Box::new(stage)),
            // The completely admitted value: the analysis an untimed run of
            // structural admission, after the stages before it, admitted
            // whole.
            Operation::AuthoringConstruction => Prepared::Authoring(
                stage
                    .resolve()
                    .and_then(StructuralResolved::into_whole)
                    .ok_or(PreparationFailure::PrerequisiteUnavailable)?,
            ),
            Operation::ProfileSelection => {
                let bound = structural_limits.max_profile_id_bytes;
                let selector = selector_input(declaration.selector, bound);
                Prepared::Select(Box::new(PreparedSelection { stage, selector }))
            }
            Operation::FileMaterialization
            | Operation::LocaleCanonicalization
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
        }
    };
    // Only dispatch is repeated here; both reference preparation and timed calls
    // invoke the same ordinary core functions, never a benchmark-only algorithm.
    let output = match &prepared {
        Prepared::Entry { source, limits } => {
            Output::Entry(materialize_file(Arc::clone(source), *limits))
        }
        Prepared::Structural(prepared) => Output::Structural(Box::new(
            prepared
                .resolve()
                .ok_or(PreparationFailure::PrerequisiteUnavailable)?,
        )),
        Prepared::Authoring(analysis) => Output::Authoring(analysis.construct()),
        Prepared::Select(prepared) => Output::Select(Box::new(
            prepared
                .resolve()
                .ok_or(PreparationFailure::PrerequisiteUnavailable)?,
        )),
        Prepared::Canonicalization(_)
        | Prepared::LocalePolicyResolution(_)
        | Prepared::ResourcePolicy(_)
        | Prepared::ArtifactCollection(_)
        | Prepared::ResolvedBinding(_)
        | Prepared::TargetAndGroup(_)
        | Prepared::Hydration(_)
        | Prepared::Construction(_)
        | Prepared::ConstructionIdentity(_)
        | Prepared::SharedEvidence(_)
        | Prepared::EntryEvidence(_)
        | Prepared::OutcomeFinalization(_)
        | Prepared::Workflow(_)
        | Prepared::Snapshot(_)
        | Prepared::Replay(_) => {
            unreachable!(
                "Phases 7, 4, 9, 11, 12, and 13, construction, the Evidence stages, the complete \
                 invocation, the Snapshot admission, and the replay have their own preparation"
            )
        }
    };
    let kind = match &output {
        Output::Entry(Ok(_)) => ExpectedKind::Materialized,
        Output::Entry(Err(_)) => ExpectedKind::EntryFailure,
        Output::Structural(resolved) => resolved.kind().ok_or(PreparationFailure::CoreInvariant)?,
        Output::Authoring(Ok(Some(_))) => ExpectedKind::AuthoringComplete,
        Output::Select(resolved) => resolved.kind().ok_or(PreparationFailure::CoreInvariant)?,
        _ => return Err(PreparationFailure::CoreInvariant),
    };
    if kind != declaration.expected_kind {
        return Err(PreparationFailure::UnexpectedOutputKind);
    }
    let observation = output
        .observe()
        .map_err(|_| PreparationFailure::Observation)?;
    let logical_work =
        LogicalWork::observe(&prepared, &output).map_err(|_| PreparationFailure::Observation)?;
    Ok(Candidate {
        declaration: declaration.clone(),
        input_limits: Some(input_limits),
        prepared,
        output,
        observation,
        logical_work,
    })
}

/// The canonicalization of every spelling locale resolution hands its
/// canonicalizer over a recipe's configuration, under what locale policy
/// resolution over it runs under. Preparation records the sequence through
/// the engine the case measures, and the reference output comes from that
/// engine too.
fn prepare_canonicalization(declaration: &Declaration) -> Result<Candidate, PreparationFailure> {
    use crate::benchmark::locale_canonicalization::{canonicalize_each, PreparedSpellings};
    use crate::benchmark::locale_resolution::Canonicalizers;

    let (recipe, engine) = match declaration.fixture {
        Recipe::LocaleCanonicalization(recipe) => (recipe, None),
        Recipe::Icu4xLocaleCanonicalization { input, engine } => (input, Some(engine)),
        _ => return Err(PreparationFailure::UndeclaredCase),
    };
    let mut bounds = LocaleBounds::of(recipe);
    if let Some((kind, edge)) = declaration.limit {
        bounds.identifier_bytes = edge_bound(canonicalization_edge(kind, recipe)?, edge)?;
    }
    let (locales, input_limits) = prepared_locales(declaration, bounds, engine)?;
    let prepared =
        PreparedSpellings::record(locales).ok_or(PreparationFailure::PrerequisiteUnavailable)?;
    let spellings = &prepared.spellings[..];
    let answers = match &prepared.locales.canonicalizer {
        Canonicalizers::Finite(core) => canonicalize_each((core.as_ref(), spellings)),
        Canonicalizers::Icu4x(engine) => engine
            .with_engine(|core| canonicalize_each((core, spellings)))
            .map_err(|_| PreparationFailure::PrerequisiteUnavailable)?,
    };
    let kind = match &answers {
        Ok(answers) if answers.iter().all(Result::is_ok) => ExpectedKind::LocaleCanonicalized,
        Ok(_) => ExpectedKind::LocaleRejected,
        Err(_) => return Err(PreparationFailure::Observation),
    };
    if declaration.expected_kind != kind {
        return Err(PreparationFailure::UnexpectedOutputKind);
    }
    let output = Output::Canonicalization(answers);
    let prepared = Prepared::Canonicalization(Box::new(prepared));
    let observation = output
        .observe()
        .map_err(|_| PreparationFailure::Observation)?;
    let logical_work =
        LogicalWork::observe(&prepared, &output).map_err(|_| PreparationFailure::Observation)?;
    Ok(Candidate {
        declaration: declaration.clone(),
        input_limits: Some(input_limits),
        prepared,
        output,
        observation,
        logical_work,
    })
}

/// The independently specified count of the identifier bound over its fixed
/// recipe; never derived from the resolver under test.
pub(super) fn canonicalization_edge(
    kind: LimitKind,
    recipe: LocalePolicyResolutionRecipe,
) -> Result<u64, PreparationFailure> {
    use LocalePolicyResolutionRecipe as R;

    Ok(match (kind, recipe) {
        // `en`, every spelling of the minimal configuration.
        (LimitKind::LocaleRawIdentifierBytes, R::Minimal) => 2,
        // `und-u-ca-islamicc`'s canonical `und-u-ca-islamic-civil`.
        (LimitKind::LocaleCanonicalIdentifierBytes, R::ExpandingAlias) => 22,
        _ => return Err(PreparationFailure::UndeclaredCase),
    })
}

/// A bound at `edge` of its `exact` count: the count, or one under it.
fn edge_bound(exact: u64, edge: LimitEdge) -> Result<Bound, PreparationFailure> {
    Bound::new(match edge {
        LimitEdge::Exact => exact,
        LimitEdge::FirstOver => exact - 1,
    })
    .ok_or(PreparationFailure::UnrepresentableCounterEdge)
}

/// Locale resolution's three bounds as a case's recipe and edge give them,
/// and the bound of locale policy resolution an edge replaces.
#[derive(Clone, Copy)]
struct LocaleBounds {
    occurrences: Bound,
    requested: Bound,
    identifier_bytes: Bound,
    policy: Option<(LimitKind, Bound)>,
}

impl LocaleBounds {
    /// Explicit finite capacity, not product defaults or an admitted policy.
    /// The scales hold 258 spellings and 128 requested locales.
    fn of(recipe: LocalePolicyResolutionRecipe) -> Self {
        let bound = |value| Bound::new(value).expect("explicit finite resolution capacity");
        let (occurrences, requested, identifier_bytes) = if recipe.scales() {
            (bound(512), bound(256), bound(128))
        } else {
            (bound(128), bound(64), bound(128))
        };
        Self {
            occurrences,
            requested,
            identifier_bytes,
            policy: None,
        }
    }
}

/// The complete configuration of a case's recipe, the declaration its
/// selector selects, and the policy, specifications, vocabulary, and
/// canonicalizer locale resolution and locale policy resolution run under
/// over it, through the ICU4X provider's `engine` or else through the finite
/// provider; and the bounds the file is materialized under.
fn prepared_locales(
    declaration: &Declaration,
    bounds: LocaleBounds,
    engine: Option<Engine>,
) -> Result<(PreparedLocales, InputLimits), PreparationFailure> {
    use crate::benchmark::locale_resolution::{Canonicalizers, PolicyInputs};
    use crate::resolver::locales::fixture_policy;

    let (input_limits, structural_limits) = fixture_capacity();
    let source = declaration.fixture.source();
    let doc = materialize_file(Arc::clone(&source), input_limits)
        .map_err(|_| PreparationFailure::PrerequisiteUnavailable)?;
    let analysis = configuration_schema()
        .analyze(Arc::new(doc), structural_limits)
        .map_err(|_| PreparationFailure::CoreInvariant)?;
    let config = analysis
        .construct()
        .map_err(|_| PreparationFailure::CoreInvariant)?
        .ok_or(PreparationFailure::PrerequisiteUnavailable)?;
    let selection = analysis
        .select(&selector_input(
            declaration.selector,
            structural_limits.max_profile_id_bytes,
        ))
        .map_err(|_| PreparationFailure::CoreInvariant)?;
    let Selection::Selected(selected) = selection else {
        return Err(PreparationFailure::PrerequisiteUnavailable);
    };
    // Locale resolution's three bounds as the case gives them, and its two
    // target bounds and the eight of locale policy resolution at a capacity
    // no recipe reaches, but the one an edge replaces: the scales declare
    // 256 targets of four-byte IDs. The canonicalizer is bound under the
    // policy's identifier bound, as specification admission binds it.
    let bound = |value| Bound::new(value).expect("explicit finite resolution capacity");
    let mut limits = fixture_policy(
        bounds.identifier_bytes,
        bounds.occurrences,
        bounds.requested,
    )
    .limits()
    .clone();
    limits.target_grouping.max_target_profiles = bound(512);
    limits.target_grouping.max_target_id_bytes = bound(64);
    policy_capacity(&mut limits.locale_resolution);
    if let Some((kind, bound)) = bounds.policy {
        policy_bound(&mut limits, kind, bound);
    }
    let policy = ConfirmedPolicy::fixture_owned(limits);
    let limit = policy
        .limits()
        .locale_resolution
        .max_locale_identifier_bytes;
    let canonicalizer = match engine {
        None => Canonicalizers::Finite(Arc::new(
            Canonicalizer::bind(&fixture_pins(), Some(FixtureProvider::new()), limit)
                .map_err(|_| PreparationFailure::PrerequisiteUnavailable)?,
        )),
        Some(engine) => Canonicalizers::Icu4x(
            PreparedEngine::prepare(engine, limit)
                .map_err(|_| PreparationFailure::PrerequisiteUnavailable)?,
        ),
    };
    let prepared = PreparedLocales {
        analysis,
        file: ConfigFile::new(source, &capacity()),
        config,
        selected: selected.id().clone(),
        policy,
        inputs: PolicyInputs::fixture_owned(),
        canonicalizer,
    };
    Ok((prepared, input_limits))
}

/// The independently specified count of a bound over its fixed recipe; never
/// derived from the resolver under test.
fn resolution_edge(
    kind: LimitKind,
    recipe: LocalePolicyResolutionRecipe,
) -> Result<u64, PreparationFailure> {
    use LocalePolicyResolutionRecipe as R;

    if recipe == R::EveryRole {
        if let Some(count) = every_role_policy_count(kind) {
            return Ok(count);
        }
    }
    Ok(match (kind, recipe) {
        // Four requested locales, the default and the source, and the
        // browser target's requested locale.
        (LimitKind::ResolutionLocaleOccurrences, R::Multi) => 7,
        (LimitKind::ResolutionLocaleOccurrences, R::EveryRole) => 21,
        (LimitKind::ResolutionRequestedLocales, R::Multi) => 4,
        // `en`; and `browser` and `server`, the two targets of every
        // role's declaration.
        (LimitKind::ResolutionRawIdentifierBytes, R::Minimal)
        | (LimitKind::TargetProfiles, R::EveryRole) => 2,
        // `und-u-ca-islamicc`'s canonical `und-u-ca-islamic-civil`.
        (LimitKind::ResolutionCanonicalIdentifierBytes, R::ExpandingAlias) => 22,
        _ => return Err(PreparationFailure::UndeclaredCase),
    })
}

/// Phase 8's counts over every role: two aliases, two fallback sources whose
/// longest sequence is `ja`'s two candidates, and two surface items; three
/// rules with three locale items; and three requested locales by three
/// vocabulary members, each cell compared with the three rules.
const fn every_role_policy_count(kind: LimitKind) -> Option<u64> {
    Some(match kind {
        LimitKind::ResolutionNegotiationAliases
        | LimitKind::ResolutionFallbackSources
        | LimitKind::ResolutionFallbackCandidatesPerSource
        | LimitKind::ResolutionCoverageSurfaceSelectorOccurrences => 2,
        LimitKind::ResolutionCoverageRules
        | LimitKind::ResolutionCoverageLocaleSelectorOccurrences => 3,
        LimitKind::ResolutionCoverageDecisionCells => 9,
        LimitKind::ResolutionCoverageRuleCellComparisons => 27,
        _ => return None,
    })
}

/// Phase 8's eight bounds at distinct capacities that every case passing
/// Phase 7's requested bound and the rule bound fits: a decision table of 256
/// requested locales by the vocabulary's three members, compared with 64
/// rules.
fn policy_capacity(limits: &mut crate::resolver::limits::LocaleResolutionLimits) {
    let bound = |value| Bound::new(value).expect("explicit finite policy capacity");
    limits.max_negotiation_aliases = bound(32);
    limits.max_fallback_sources = bound(48);
    limits.max_fallback_candidates_per_source = bound(56);
    limits.max_coverage_rules = bound(64);
    limits.max_coverage_locale_selector_occurrences = bound(96);
    limits.max_coverage_surface_selector_occurrences = bound(112);
    limits.max_coverage_decision_cells = bound(1024);
    limits.max_coverage_rule_cell_comparisons = bound(65_536);
}

/// The policy bound a case's edge replaces: one of Phase 8's, or the target
/// map's, which Phase 7 counts.
fn policy_bound(
    limits: &mut crate::resolver::limits::ResolutionLimits,
    kind: LimitKind,
    bound: Bound,
) {
    if kind == LimitKind::TargetProfiles {
        limits.target_grouping.max_target_profiles = bound;
        return;
    }
    let limits = &mut limits.locale_resolution;
    match kind {
        LimitKind::ResolutionNegotiationAliases => limits.max_negotiation_aliases = bound,
        LimitKind::ResolutionFallbackSources => limits.max_fallback_sources = bound,
        LimitKind::ResolutionFallbackCandidatesPerSource => {
            limits.max_fallback_candidates_per_source = bound;
        }
        LimitKind::ResolutionCoverageRules => limits.max_coverage_rules = bound,
        LimitKind::ResolutionCoverageLocaleSelectorOccurrences => {
            limits.max_coverage_locale_selector_occurrences = bound;
        }
        LimitKind::ResolutionCoverageSurfaceSelectorOccurrences => {
            limits.max_coverage_surface_selector_occurrences = bound;
        }
        LimitKind::ResolutionCoverageDecisionCells => limits.max_coverage_decision_cells = bound,
        LimitKind::ResolutionCoverageRuleCellComparisons => {
            limits.max_coverage_rule_cell_comparisons = bound;
        }
        _ => unreachable!("only a Phase 8 bound reaches here"),
    }
}

fn prepare_resolution(declaration: &Declaration) -> Result<Candidate, PreparationFailure> {
    use crate::benchmark::locale_resolution::{resolve, Canonicalizers};

    let (recipe, engine) = match declaration.fixture {
        Recipe::LocalePolicyResolution(recipe) => (recipe, None),
        Recipe::Icu4xLocalePolicyResolution { input, engine } => (input, Some(engine)),
        _ => return Err(PreparationFailure::UndeclaredCase),
    };
    let mut bounds = LocaleBounds::of(recipe);
    if let Some((kind, edge)) = declaration.limit {
        let bound = edge_bound(resolution_edge(kind, recipe)?, edge)?;
        match kind {
            LimitKind::ResolutionLocaleOccurrences => bounds.occurrences = bound,
            LimitKind::ResolutionRequestedLocales => bounds.requested = bound,
            LimitKind::ResolutionRawIdentifierBytes
            | LimitKind::ResolutionCanonicalIdentifierBytes => bounds.identifier_bytes = bound,
            _ => bounds.policy = Some((kind, bound)),
        }
    }
    let (prepared, input_limits) = prepared_locales(declaration, bounds, engine)?;
    let fields = prepared
        .fields()
        .ok_or(PreparationFailure::PrerequisiteUnavailable)?;
    let file = prepared.file.file();
    let observer = observer(&prepared.analysis, &file, &prepared.selected)
        .ok_or(PreparationFailure::PrerequisiteUnavailable)?;
    let declared = (&fields, &observer);
    // The reference output comes from the engine the case measures.
    let resolved = match &prepared.canonicalizer {
        Canonicalizers::Finite(core) => {
            resolve(&prepared.policy, &prepared.inputs, core.as_ref(), declared)
        }
        Canonicalizers::Icu4x(engine) => engine
            .with_engine(|core| resolve(&prepared.policy, &prepared.inputs, core, declared))
            .map_err(|_| PreparationFailure::PrerequisiteUnavailable)?,
    };
    let kind = match &resolved.result {
        Ok(_) if resolved.evaluation.issues().next().is_none() => {
            ExpectedKind::LocalePolicyResolutionComplete
        }
        Ok(_) => ExpectedKind::LocalePolicyResolutionBlocked,
        Err(_) => return Err(PreparationFailure::Observation),
    };
    if declaration.expected_kind != kind {
        return Err(PreparationFailure::UnexpectedOutputKind);
    }
    let output = Output::LocalePolicyResolution(resolved);
    let prepared = Prepared::LocalePolicyResolution(Box::new(prepared));
    let observation = output
        .observe()
        .map_err(|_| PreparationFailure::Observation)?;
    let logical_work =
        LogicalWork::observe(&prepared, &output).map_err(|_| PreparationFailure::Observation)?;
    Ok(Candidate {
        declaration: declaration.clone(),
        input_limits: Some(input_limits),
        prepared,
        output,
        observation,
        logical_work,
    })
}

/// The count a Phase 4 bound counts over a case's prepared input, read from
/// the input rather than from the resolver under test: the submitted members,
/// by the kinds they declare and their canonical bytes; the selected
/// declaration's references, as the earlier phases left them; what the
/// earlier phases measured of the configuration; and the selected policy,
/// which every recipe submits first, by its envelope's nesting and its
/// content's keys and strings. `None` for any other bound.
fn policy_count(
    kind: LimitKind,
    prepared: &crate::benchmark::resource_policy::PreparedPolicy,
) -> Option<u64> {
    use crate::artifacts::envelope::{ArtifactKind, Declaration, FormalMember};
    use LimitKind as K;

    let inputs = prepared.inputs()?;
    let members = prepared.collection.members();
    let len = |count: usize| u64::try_from(count).ok();
    let declared = |wanted: fn(ArtifactKind) -> bool| {
        let declared = members.iter().filter(
            |member| matches!(member.declaration(), Declaration::Admitted(kind) if wanted(kind)),
        );
        len(declared.count())
    };
    let artifact_bytes = members.iter().map(FormalMember::canonical_bytes);
    let references = inputs
        .references
        .iter()
        .filter(|reference| reference.occurs);
    let reference_bytes = references
        .clone()
        .filter_map(|reference| reference.bytes.as_ref().ok().copied());
    let value = inputs.measures.value.as_ref().ok()?;
    let selected = members.first()?.value();
    Some(match kind {
        K::BootstrapArtifacts | K::RecheckArtifacts => len(members.len())?,
        K::BootstrapPolicyArtifacts | K::RecheckPolicyArtifacts => {
            declared(ArtifactKind::is_policy)?
        }
        K::BootstrapTargetProfileArtifacts | K::RecheckTargetProfileArtifacts => {
            declared(|kind| kind == ArtifactKind::TargetProfile)?
        }
        K::BootstrapArtifactReferences | K::RecheckArtifactReferences => len(references.count())?,
        K::BootstrapSingleArtifactCanonicalBytes | K::RecheckSingleArtifactCanonicalBytes => {
            artifact_bytes.max()?
        }
        K::BootstrapTotalArtifactCanonicalBytes | K::RecheckTotalArtifactCanonicalBytes => {
            artifact_bytes.sum()
        }
        K::BootstrapSingleReferenceCanonicalBytes | K::RecheckSingleReferenceCanonicalBytes => {
            reference_bytes.max()?
        }
        K::BootstrapTotalReferenceCanonicalBytes | K::RecheckTotalReferenceCanonicalBytes => {
            reference_bytes.sum()
        }
        K::ArtifactBootstrapEnvelopeDepth => nesting(selected),
        K::ArtifactBootstrapDecodedAllocationBytes => decoded_bytes(&selected["body"]["content"]),
        // Each member is an envelope whose five tuple fields are strings.
        K::ArtifactBootstrapMetadataScanUnits => 5 * len(members.len())?,
        // The body's four rules, and with the section the closed shapes of
        // the section, `diagnostics`, and the six groups, and the 52 bounds.
        K::ArtifactBootstrapValidationWorkUnits => 64,
        K::RecheckNodes => value.nodes,
        K::RecheckDepth => value.depth,
        K::RecheckCollectionEntries => value.collection_entries,
        K::RecheckTotalStringBytes => value.total_string_bytes,
        K::RecheckSingleStringBytes => value.single_string_bytes,
        K::RecheckProfiles => *inputs.measures.declarations.as_ref().ok()?,
        // The longest declared Profile ID, which the selector names too.
        K::RecheckProfileIdBytes => {
            let ids = inputs.measures.profile_ids.as_ref().ok()?;
            len(ids.iter().map(|id| id.as_str().len()).max()?)?
        }
        K::RecheckStructuralUnits => *inputs.measures.structural_units.as_ref().ok()?,
        _ => return None,
    })
}

/// The deepest object or array nesting of `value`, itself at one; a string
/// or another scalar adds no level.
fn nesting(value: &Value) -> u64 {
    let deepest = match value {
        Value::Object(members) => members.values().map(nesting).max(),
        Value::Array(items) => items.iter().map(nesting).max(),
        _ => return 0,
    };
    1 + deepest.unwrap_or(0)
}

/// The UTF-8 bytes of every key and string value in `value`, at every
/// occurrence.
fn decoded_bytes(value: &Value) -> u64 {
    let bytes = |text: &str| u64::try_from(text.len()).unwrap_or(u64::MAX);
    match value {
        Value::String(text) => bytes(text),
        Value::Array(items) => items.iter().map(decoded_bytes).sum(),
        Value::Object(members) => members
            .iter()
            .map(|(key, value)| bytes(key) + decoded_bytes(value))
            .sum(),
        _ => 0,
    }
}

/// The bounds a Phase 4 case runs under: the capacity, or at an edge the
/// bound its limit names at the count of the input prepared under it, or one
/// under that count. The selected policy spells its own bounds, so the count
/// of its bytes depends on the value it spells: each value is prepared again
/// until the input it gives counts that value back.
fn policy_bounds(
    declaration: &Declaration,
    recipe: ResourcePolicyRecipe,
) -> Result<PolicyBounds, PreparationFailure> {
    let capacity = PolicyBounds::capacity();
    let Some((kind, edge)) = declaration.limit else {
        return Ok(capacity);
    };
    let bound = PolicyBound::of(kind).ok_or(PreparationFailure::UndeclaredCase)?;
    let mut bounds = capacity.clone();
    for _ in 0..4 {
        let prepared = policy_input(recipe, declaration.selector, &bounds)?;
        let count =
            policy_count(kind, &prepared).ok_or(PreparationFailure::PrerequisiteUnavailable)?;
        let value = match edge {
            LimitEdge::Exact => Some(count),
            LimitEdge::FirstOver => count.checked_sub(1),
        }
        .and_then(Bound::new)
        .ok_or(PreparationFailure::UnrepresentableCounterEdge)?;
        let next = capacity.with(bound, value);
        if next == bounds {
            return Ok(bounds);
        }
        bounds = next;
    }
    Err(PreparationFailure::UnrepresentableCounterEdge)
}

/// The caller's finite limits on the collection at 015's pre-invocation
/// boundary: explicit owner capacity, not the `artifactAdmission` bounds.
pub(super) const COLLECTION_LIMITS: CollectionLimits = CollectionLimits {
    member_bytes: 1_000_000,
    total_bytes: 10_000_000,
    depth: 64,
};

/// Phase 4's input over `recipe` under `bounds`: the configuration whose
/// reference names the selected policy setting the policy's bounds, through
/// Phases 1 to 3 and selected with `selector`, its file admitted under the
/// capability's bounds, the members, and the capability.
fn policy_input(
    recipe: ResourcePolicyRecipe,
    selector: Selector,
    bounds: &PolicyBounds,
) -> Result<crate::benchmark::resource_policy::PreparedPolicy, PreparationFailure> {
    let fixture = recipe.fixture(&bounds.policy);
    let SelectedConfig {
        analysis,
        source,
        config,
        selector,
        selected,
    } = select_config(&fixture.config, selector)?;
    let collection = submitted(&fixture.members)?;
    let profile_ids = config.profiles().iter().map(|(id, _)| id.clone()).collect();
    Ok(crate::benchmark::resource_policy::PreparedPolicy {
        analysis,
        source,
        fixture: FileFixture::new(&bounds.capability),
        config,
        selected,
        selector,
        capability: bounds.capability(),
        collection,
        profile_ids,
    })
}

fn prepare_policy(declaration: &Declaration) -> Result<Candidate, PreparationFailure> {
    use crate::benchmark::resource_policy::resolve;

    let Recipe::ResourcePolicy(recipe) = declaration.fixture else {
        return Err(PreparationFailure::UndeclaredCase);
    };
    let (input_limits, _) = fixture_capacity();
    let bounds = policy_bounds(declaration, recipe)?;
    let prepared = policy_input(recipe, declaration.selector, &bounds)?;
    let inputs = prepared
        .inputs()
        .ok_or(PreparationFailure::PrerequisiteUnavailable)?;
    let file = prepared.file();
    let observer = prepared
        .observer(&file)
        .ok_or(PreparationFailure::PrerequisiteUnavailable)?;
    let resolved = resolve(
        &prepared.capability,
        &prepared.collection,
        &inputs,
        &observer,
    );
    let kind = match &resolved.result {
        Ok(outcome) if outcome.confirmed.is_ok() => ExpectedKind::ResourcePolicyConfirmed,
        Ok(_) => ExpectedKind::ResourcePolicyBlocked,
        Err(_) => return Err(PreparationFailure::Observation),
    };
    if declaration.expected_kind != kind {
        return Err(PreparationFailure::UnexpectedOutputKind);
    }
    let output = Output::ResourcePolicy(resolved);
    let prepared = Prepared::ResourcePolicy(Box::new(prepared));
    let observation = output
        .observe()
        .map_err(|_| PreparationFailure::Observation)?;
    let logical_work =
        LogicalWork::observe(&prepared, &output).map_err(|_| PreparationFailure::Observation)?;
    Ok(Candidate {
        declaration: declaration.clone(),
        input_limits: Some(input_limits),
        prepared,
        output,
        observation,
        logical_work,
    })
}

/// Phase 9 over a recipe's collection, read at 015's pre-invocation boundary,
/// under the policy whose bounds its Resource Limit Policy sets. No
/// configuration is materialized: the collection admission reads none.
fn prepare_collection(declaration: &Declaration) -> Result<Candidate, PreparationFailure> {
    use crate::benchmark::artifact_collection::PreparedCollection;

    let Recipe::ArtifactCollection(recipe) = declaration.fixture else {
        return Err(PreparationFailure::UndeclaredCase);
    };
    let collection = submitted(&recipe.members())?;
    let prepared = PreparedCollection {
        policy: ConfirmedPolicy::fixture_owned(capacity()),
        collection,
    };
    let resolved = prepared.resolve();
    let kind = match &resolved.result {
        Ok(Ok(_)) => ExpectedKind::ArtifactCollectionAdmitted,
        Ok(Err(_)) => ExpectedKind::ArtifactCollectionBlocked,
        Err(_) => return Err(PreparationFailure::Observation),
    };
    if declaration.expected_kind != kind {
        return Err(PreparationFailure::UnexpectedOutputKind);
    }
    let output = Output::ArtifactCollection(resolved);
    let prepared = Prepared::ArtifactCollection(Box::new(prepared));
    let observation = output
        .observe()
        .map_err(|_| PreparationFailure::Observation)?;
    let logical_work =
        LogicalWork::observe(&prepared, &output).map_err(|_| PreparationFailure::Observation)?;
    Ok(Candidate {
        declaration: declaration.clone(),
        input_limits: None,
        prepared,
        output,
        observation,
        logical_work,
    })
}

/// Phase 9's exact resolution over a recipe's configuration, selected with
/// `app`, and its collection, read at 015's pre-invocation boundary and
/// admitted into the Set under the policy whose bounds its Resource Limit
/// Policy sets. Phase 7, which checks the target bounds a Target Profile
/// reference waits on, canonicalizes through the finite provider bound under
/// the policy's identifier bound, as Phase 5 binds it, before the interval.
fn prepare_bindings(declaration: &Declaration) -> Result<Candidate, PreparationFailure> {
    use crate::benchmark::resolved_binding::PreparedBindings;

    let Recipe::ResolvedBinding(recipe) = declaration.fixture else {
        return Err(PreparationFailure::UndeclaredCase);
    };
    let policy = ConfirmedPolicy::fixture_owned(capacity());
    let canonicalizer = finite_canonicalizer(&policy)?;
    let fixture = recipe.fixture();
    let SelectedConfig {
        analysis,
        source,
        config,
        selected,
        ..
    } = select_config(&fixture.config, declaration.selector)?;
    let prepared = PreparedBindings {
        analysis,
        file: ConfigFile::new(source, &capacity()),
        config,
        selected,
        policy,
        canonicalizer,
        collection: submitted(&fixture.members)?,
    };
    let resolved = prepared
        .resolve()
        .ok_or(PreparationFailure::PrerequisiteUnavailable)?;
    let kind = match &resolved.result {
        Ok(Ok(_)) => ExpectedKind::ResolvedBindingConstructed,
        Ok(Err(_)) => ExpectedKind::ResolvedBindingBlocked,
        Err(_) => return Err(PreparationFailure::Observation),
    };
    if declaration.expected_kind != kind {
        return Err(PreparationFailure::UnexpectedOutputKind);
    }
    let output = Output::ResolvedBinding(resolved);
    let prepared = Prepared::ResolvedBinding(Box::new(prepared));
    let observation = output
        .observe()
        .map_err(|_| PreparationFailure::Observation)?;
    let logical_work =
        LogicalWork::observe(&prepared, &output).map_err(|_| PreparationFailure::Observation)?;
    Ok(Candidate {
        declaration: declaration.clone(),
        input_limits: Some(fixture_capacity().0),
        prepared,
        output,
        observation,
        logical_work,
    })
}

/// The independently specified count of a bound over its fixed recipe; never
/// derived from the resolver under test.
fn target_group_edge(
    kind: LimitKind,
    recipe: TargetAndGroupRecipe,
) -> Result<u64, PreparationFailure> {
    use TargetAndGroupRecipe as R;

    Ok(match (kind, recipe) {
        // `browser` and `ssr`, both members of `web`, the one group.
        (LimitKind::MembersPerGroup | LimitKind::MembershipOccurrences, R::Storefront) => 2,
        // `browser`, the longer Target ID, and `web`.
        (LimitKind::TargetIdBytes, R::Storefront) => 7,
        (LimitKind::GroupIdBytes, R::Storefront) => 3,
        // One group for each of the scale's 64 targets.
        (LimitKind::DeploymentGroups, R::ManyGroups) => 64,
        _ => return Err(PreparationFailure::UndeclaredCase),
    })
}

/// Phases 11 and 12 over a recipe's configuration, selected with `app`, under
/// the policy whose bound a case's edge replaces. Phase 7 canonicalizes
/// through the finite provider bound under the policy's identifier bound, as
/// Phase 5 binds it, and the collection, read at 015's pre-invocation
/// boundary, is admitted into the Set that Phase 9 resolves against, all
/// before the interval.
fn prepare_targets(declaration: &Declaration) -> Result<Candidate, PreparationFailure> {
    use crate::benchmark::target_group::PreparedTargets;

    let Recipe::TargetAndGroup(recipe) = declaration.fixture else {
        return Err(PreparationFailure::UndeclaredCase);
    };
    let mut limits = capacity();
    if let Some((kind, edge)) = declaration.limit {
        let exact = target_group_edge(kind, recipe)?;
        let bound = Bound::new(match edge {
            LimitEdge::Exact => exact,
            LimitEdge::FirstOver => exact - 1,
        })
        .ok_or(PreparationFailure::UnrepresentableCounterEdge)?;
        let grouping = &mut limits.target_grouping;
        match kind {
            LimitKind::TargetIdBytes => grouping.max_target_id_bytes = bound,
            LimitKind::DeploymentGroups => grouping.max_deployment_groups = bound,
            LimitKind::GroupIdBytes => grouping.max_group_id_bytes = bound,
            LimitKind::MembersPerGroup => grouping.max_members_per_group = bound,
            LimitKind::MembershipOccurrences => grouping.max_membership_occurrences = bound,
            _ => unreachable!("only a Phase 11 or 12 bound reaches here"),
        }
    }
    let policy = ConfirmedPolicy::fixture_owned(limits);
    let canonicalizer = finite_canonicalizer(&policy)?;
    let fixture = recipe.fixture();
    let SelectedConfig {
        analysis,
        source,
        config,
        selected,
        ..
    } = select_config(&fixture.config, declaration.selector)?;
    let prepared = PreparedTargets {
        analysis,
        file: ConfigFile::new(source, &capacity()),
        config,
        selected,
        policy,
        canonicalizer,
        collection: submitted(&fixture.members)?,
    };
    let resolved = prepared
        .resolve()
        .ok_or(PreparationFailure::PrerequisiteUnavailable)?;
    let kind = match &resolved.result {
        Ok(Ok(retained))
            if retained.partition.is_ok()
                && retained
                    .targets
                    .iter()
                    .all(|target| target.resolved.is_ok()) =>
        {
            ExpectedKind::TargetAndGroupResolutionComplete
        }
        Ok(Ok(_)) => ExpectedKind::TargetAndGroupResolutionBlocked,
        Ok(Err(_)) | Err(_) => return Err(PreparationFailure::Observation),
    };
    if declaration.expected_kind != kind {
        return Err(PreparationFailure::UnexpectedOutputKind);
    }
    let output = Output::TargetAndGroup(resolved);
    let prepared = Prepared::TargetAndGroup(Box::new(prepared));
    let observation = output
        .observe()
        .map_err(|_| PreparationFailure::Observation)?;
    let logical_work =
        LogicalWork::observe(&prepared, &output).map_err(|_| PreparationFailure::Observation)?;
    Ok(Candidate {
        declaration: declaration.clone(),
        input_limits: Some(fixture_capacity().0),
        prepared,
        output,
        observation,
        logical_work,
    })
}

/// The finite provider Phase 7 canonicalizes through, bound under the
/// policy's identifier bound, as Phase 5 binds it.
fn finite_canonicalizer(
    policy: &ConfirmedPolicy,
) -> Result<Arc<crate::benchmark::locale::Core>, PreparationFailure> {
    Canonicalizer::bind(
        &fixture_pins(),
        Some(FixtureProvider::new()),
        policy
            .limits()
            .locale_resolution
            .max_locale_identifier_bytes,
    )
    .map(Arc::new)
    .map_err(|_| PreparationFailure::PrerequisiteUnavailable)
}

/// The independently specified count of a bound over its fixed recipe; never
/// derived from the resolver under test.
fn hydration_edge(kind: LimitKind, recipe: HydrationRecipe) -> Result<u64, PreparationFailure> {
    use HydrationRecipe as R;

    Ok(match (kind, recipe) {
        // `ssr -> browser`, `ssr -> app`, and `edge -> browser`.
        (LimitKind::HydrationRelations, R::FanOutFanIn) => 3,
        // `browser`, the longer endpoint of `ssr -> browser`.
        (LimitKind::HydrationEndpointBytes, R::Storefront) => 7,
        _ => return Err(PreparationFailure::UndeclaredCase),
    })
}

/// Phase 13 over a recipe's configuration, selected with `app`, under the
/// policy whose bound a case's edge replaces, and over the recipe's
/// collection, whose Target Profiles declare the roles. Every earlier phase
/// runs in preparation, as for Phases 11 and 12, with Phase 8's negotiation
/// besides.
fn prepare_hydration(declaration: &Declaration) -> Result<Candidate, PreparationFailure> {
    use crate::benchmark::hydration_relation::PreparedHydration;

    let Recipe::Hydration(recipe) = declaration.fixture else {
        return Err(PreparationFailure::UndeclaredCase);
    };
    let mut limits = capacity();
    if let Some((kind, edge)) = declaration.limit {
        let exact = hydration_edge(kind, recipe)?;
        let bound = Bound::new(match edge {
            LimitEdge::Exact => exact,
            LimitEdge::FirstOver => exact - 1,
        })
        .ok_or(PreparationFailure::UnrepresentableCounterEdge)?;
        let grouping = &mut limits.target_grouping;
        match kind {
            LimitKind::HydrationRelations => grouping.max_hydration_relations = bound,
            // An endpoint's bound is the Target ID bound Phase 11 applies too.
            LimitKind::HydrationEndpointBytes => grouping.max_target_id_bytes = bound,
            _ => unreachable!("only a Phase 13 bound reaches here"),
        }
    }
    let policy = ConfirmedPolicy::fixture_owned(limits);
    let canonicalizer = finite_canonicalizer(&policy)?;
    let fixture = recipe.fixture();
    let SelectedConfig {
        analysis,
        source,
        config,
        selected,
        ..
    } = select_config(&fixture.config, declaration.selector)?;
    let prepared = PreparedHydration {
        analysis,
        file: ConfigFile::new(source, &capacity()),
        config,
        selected,
        policy,
        canonicalizer,
        collection: submitted(&fixture.members)?,
    };
    let resolved = prepared
        .resolve()
        .ok_or(PreparationFailure::PrerequisiteUnavailable)?;
    let kind = match &resolved.result {
        Ok(Ok(retained))
            if retained.negotiation.is_ok()
                && retained.groups.iter().all(|group| group.relations.is_ok()) =>
        {
            ExpectedKind::HydrationRelationValidationComplete
        }
        Ok(Ok(_)) => ExpectedKind::HydrationRelationValidationBlocked,
        Ok(Err(_)) | Err(_) => return Err(PreparationFailure::Observation),
    };
    if declaration.expected_kind != kind {
        return Err(PreparationFailure::UnexpectedOutputKind);
    }
    let output = Output::Hydration(resolved);
    let prepared = Prepared::Hydration(Box::new(prepared));
    let observation = output
        .observe()
        .map_err(|_| PreparationFailure::Observation)?;
    let logical_work =
        LogicalWork::observe(&prepared, &output).map_err(|_| PreparationFailure::Observation)?;
    Ok(Candidate {
        declaration: declaration.clone(),
        input_limits: Some(fixture_capacity().0),
        prepared,
        output,
        observation,
        logical_work,
    })
}

/// A complete configuration and the declaration its selector selects.
struct SelectedConfig {
    analysis: Analysis,
    /// The bytes the analysis materialized.
    source: Arc<[u8]>,
    config: Config,
    selector: SelectorInput,
    selected: ProfileId,
}

/// 015's resolver construction from a recipe's input under the built-in
/// root, assembled and read before the interval. A construction case
/// observes the construction, refused or not; an identity case observes the
/// identity of the resolver constructed before it.
fn prepare_construction(declaration: &Declaration) -> Result<Candidate, PreparationFailure> {
    use crate::benchmark::construction::{PreparedConstruction, PreparedIdentity};
    use crate::construction::root::ConstructionRoot;

    let (input, refused_at) = super::construction_inputs::case_input(declaration)
        .ok_or(PreparationFailure::UnrepresentableCounterEdge)?;
    let root = ConstructionRoot::built_in().map_err(|_| PreparationFailure::CoreInvariant)?;
    let construction = PreparedConstruction { root, input };
    let resolved = construction.construct();
    // The row a refusal names, and at the bounds' row the bound, are the
    // case's own declaration, not learned from this construction.
    let refusal = resolved
        .constructed
        .as_ref()
        .err()
        .map(|(refusal, _)| *refusal);
    let bound = declaration
        .limit
        .and_then(|(kind, _)| super::construction_inputs::bound(kind));
    if refusal.map(crate::construction::component::Refusal::number) != refused_at
        || refusal.is_some_and(|refusal| refusal.number() == 1 && refusal.bound() != bound)
    {
        return Err(PreparationFailure::UnexpectedOutputKind);
    }
    let (prepared, output, kind) = match declaration.operation {
        Operation::ConstructionAuthorityAdmission => {
            let kind = if resolved.constructed.is_ok() {
                ExpectedKind::ConstructionConstructed
            } else {
                ExpectedKind::ConstructionRefused
            };
            (
                Prepared::Construction(Box::new(construction)),
                Output::Construction(Box::new(resolved)),
                kind,
            )
        }
        Operation::ConstructionIdentity => {
            let resolver = resolved
                .constructed
                .map_err(|_| PreparationFailure::PrerequisiteUnavailable)?;
            let prepared = PreparedIdentity { root, resolver };
            let identity = prepared.derive();
            (
                Prepared::ConstructionIdentity(Box::new(prepared)),
                Output::ConstructionIdentity(identity),
                ExpectedKind::ConstructionIdentityDerived,
            )
        }
        _ => return Err(PreparationFailure::UndeclaredCase),
    };
    if declaration.expected_kind != kind {
        return Err(PreparationFailure::UnexpectedOutputKind);
    }
    let observation = output
        .observe()
        .map_err(|_| PreparationFailure::Observation)?;
    let logical_work =
        LogicalWork::observe(&prepared, &output).map_err(|_| PreparationFailure::Observation)?;
    Ok(Candidate {
        declaration: declaration.clone(),
        input_limits: None,
        prepared,
        output,
        observation,
        logical_work,
    })
}

/// `config` through Phases 1 to 3 under the fixture capacity: materialized,
/// analyzed into a complete model, and selected with `selector`.
fn select_config(config: &Value, selector: Selector) -> Result<SelectedConfig, PreparationFailure> {
    let (input_limits, structural_limits) = fixture_capacity();
    let source: Arc<[u8]> =
        Arc::from(serde_json::to_vec(config).map_err(|_| PreparationFailure::CoreInvariant)?);
    let doc = materialize_file(Arc::clone(&source), input_limits)
        .map_err(|_| PreparationFailure::PrerequisiteUnavailable)?;
    let analysis = configuration_schema()
        .analyze(Arc::new(doc), structural_limits)
        .map_err(|_| PreparationFailure::CoreInvariant)?;
    let config = analysis
        .construct()
        .map_err(|_| PreparationFailure::CoreInvariant)?
        .ok_or(PreparationFailure::PrerequisiteUnavailable)?;
    // The selector is observed under the bound the structural stage ran
    // under, the capability's `maxProfileIdBytes`.
    let selector = selector_input(selector, structural_limits.max_profile_id_bytes);
    let selection = analysis
        .select(&selector)
        .map_err(|_| PreparationFailure::CoreInvariant)?;
    let Selection::Selected(selected) = selection else {
        return Err(PreparationFailure::PrerequisiteUnavailable);
    };
    let selected = selected.id().clone();
    Ok(SelectedConfig {
        analysis,
        source,
        config,
        selector,
        selected,
    })
}

/// One file entry's complete invocation under fixture-owned inputs, whose
/// evaluation phases run before each interval, and one of 015's Evidence
/// materialization stages over it once. An edge of a bound
/// a projection stage counts sits at the count an unbounded baseline run of
/// that stage reports in its logical work, or one under it (plan 025
/// decisions #263 and #264).
fn prepare_evidence(declaration: &Declaration) -> Result<Candidate, PreparationFailure> {
    use super::evidence_inputs::EvidenceBound;
    use crate::benchmark::evidence::outcome::PreparedOutcome;
    use crate::benchmark::evidence::Retained;

    let (recipe, programmatic) = match declaration.fixture {
        Recipe::Evidence(recipe) => (recipe, None),
        Recipe::ProgrammaticEvidence(recipe) => (recipe.file(), Some(recipe)),
        _ => return Err(PreparationFailure::UndeclaredCase),
    };
    let selector = declaration.selector;
    let edge = declaration
        .limit
        .map(|(kind, edge)| {
            EvidenceBound::of(kind)
                .map(|(bound, work)| (bound, work, edge))
                .ok_or(PreparationFailure::UndeclaredCase)
        })
        .transpose()?;
    let own = (recipe.capability_limits(), recipe.limits());
    let (limits, metadata) = match edge {
        None => (own, unbounded()),
        Some((bound, work, edge)) => {
            let baseline = evidence_inputs(recipe, selector, own, unbounded())?;
            let (prepared, output) = if declaration.operation == Operation::EntryEvidence {
                let resolved = baseline
                    .resolve_entry()
                    .ok_or(PreparationFailure::PrerequisiteUnavailable)?;
                (
                    Prepared::EntryEvidence(Box::new(baseline)),
                    Output::EntryEvidence(resolved),
                )
            } else {
                let resolved = baseline
                    .resolve_shared()
                    .ok_or(PreparationFailure::PrerequisiteUnavailable)?;
                (
                    Prepared::SharedEvidence(Box::new(baseline)),
                    Output::SharedEvidence(resolved),
                )
            };
            let counted = LogicalWork::observe(&prepared, &output)
                .map_err(|_| PreparationFailure::Observation)?
                .exact(work)
                .ok_or(PreparationFailure::Observation)?;
            let limit = match edge {
                LimitEdge::Exact => Some(counted),
                LimitEdge::FirstOver => counted.checked_sub(1),
            }
            .and_then(Bound::new)
            .ok_or(PreparationFailure::UnrepresentableCounterEdge)?;
            let (capability, policy, metadata) = bound.limits(recipe, limit);
            ((capability, policy), metadata)
        }
    };
    let (input, _) = fixture_capacity();
    let mut prepared = evidence_inputs(recipe, selector, limits, metadata)?;
    // A programmatic entry enters with the Snapshot of the file's value.
    if let Some(programmatic) = programmatic {
        let admitted = super::workflow_inputs::admitted(programmatic, Arc::clone(&prepared.source));
        prepared.snapshot = Some(admitted.ok_or(PreparationFailure::CoreInvariant)?);
    }
    // Each stage's domain commits whole in every declared case.
    let whole = |result: Result<&Retained, _>, kind| match result {
        Ok(retained) if retained.exhausted.is_none() => Ok(kind),
        Ok(_) | Err(_) => Err(PreparationFailure::Observation),
    };
    let (kind, output, prepared) = match declaration.operation {
        Operation::SharedEvidence => {
            let resolved = prepared
                .resolve_shared()
                .ok_or(PreparationFailure::PrerequisiteUnavailable)?;
            // A first-over edge's bound exhausts the Shared domain; the edges'
            // tests check that its terminal Finding names that bound.
            let kind = match (&resolved.result, edge) {
                (Ok(retained), Some((_, _, LimitEdge::FirstOver)))
                    if retained.exhausted.is_some() =>
                {
                    ExpectedKind::SharedEvidenceExhausted
                }
                (_, None | Some((_, _, LimitEdge::Exact))) => whole(
                    resolved.result.as_ref(),
                    ExpectedKind::SharedEvidenceComplete,
                )?,
                _ => return Err(PreparationFailure::Observation),
            };
            (
                kind,
                Output::SharedEvidence(resolved),
                Prepared::SharedEvidence(Box::new(prepared)),
            )
        }
        Operation::EntryEvidence => {
            let resolved = prepared
                .resolve_entry()
                .ok_or(PreparationFailure::PrerequisiteUnavailable)?;
            // A first-over edge's bound exhausts the Entry domain; the edges'
            // tests check that its terminal Finding names that bound.
            let kind = match (&resolved.result, edge) {
                (Ok(retained), Some((_, _, LimitEdge::FirstOver)))
                    if retained.exhausted.is_some() =>
                {
                    ExpectedKind::EntryEvidenceExhausted
                }
                (_, None | Some((_, _, LimitEdge::Exact))) => whole(
                    resolved.result.as_ref(),
                    ExpectedKind::EntryEvidenceComplete,
                )?,
                _ => return Err(PreparationFailure::Observation),
            };
            (
                kind,
                Output::EntryEvidence(resolved),
                Prepared::EntryEvidence(Box::new(prepared)),
            )
        }
        _ => {
            // Finalization puts the committed resolver's identity in the
            // outcome, which is checked exactly when it carries a profile.
            let root = crate::construction::root::ConstructionRoot::built_in()
                .map_err(|_| PreparationFailure::CoreInvariant)?;
            let prepared = PreparedOutcome {
                evidence: prepared,
                identity: crate::construction::resolver::committed().identity(root),
            };
            let resolved = prepared
                .resolve()
                .ok_or(PreparationFailure::PrerequisiteUnavailable)?;
            let kind = match &resolved.result {
                Ok(outcome) if outcome.profile.is_some() => {
                    ExpectedKind::OutcomeFinalizationChecked
                }
                Ok(_) => ExpectedKind::OutcomeFinalizationBlocked,
                Err(_) => return Err(PreparationFailure::Observation),
            };
            (
                kind,
                Output::OutcomeFinalization(Box::new(resolved)),
                Prepared::OutcomeFinalization(Box::new(prepared)),
            )
        }
    };
    if declaration.expected_kind != kind {
        return Err(PreparationFailure::UnexpectedOutputKind);
    }
    let observation = output
        .observe()
        .map_err(|_| PreparationFailure::Observation)?;
    let logical_work =
        LogicalWork::observe(&prepared, &output).map_err(|_| PreparationFailure::Observation)?;
    Ok(Candidate {
        declaration: declaration.clone(),
        input_limits: Some(input),
        prepared,
        output,
        observation,
        logical_work,
    })
}

/// One entry's complete invocation of a recipe, on a resolver
/// constructed here from the committed input, with what a binding submits
/// for it on that resolver and what each repetition in the declared state
/// runs before its start mark, and the invocation run once in that state.
/// The outcome is checked or blocked as declared; a
/// refused set, a resolver defect, or a failure of what the state runs first
/// fails the preparation.
fn prepare_workflow(declaration: &Declaration) -> Result<Candidate, PreparationFailure> {
    use crate::benchmark::workflow::PreparedWorkflow;
    use crate::construction::resolver::{build, committed};
    use crate::construction::root::ConstructionRoot;

    let root = ConstructionRoot::built_in().map_err(|_| PreparationFailure::CoreInvariant)?;
    let constructed =
        build(root, committed().input().clone()).map_err(|_| PreparationFailure::CoreInvariant)?;
    let (raw, before) = super::workflow_inputs::rebuilt(declaration.fixture, &constructed, root)
        .ok_or(PreparationFailure::CoreInvariant)?;
    let prepared = PreparedWorkflow::new(root, constructed, raw, before);
    let resolved = prepared
        .resolve()
        .ok_or(PreparationFailure::PrerequisiteUnavailable)?;
    let kind = match &resolved.result {
        Ok(retained) if retained.profile.is_some() => ExpectedKind::WorkflowChecked,
        Ok(_) => ExpectedKind::WorkflowBlocked,
        Err(_) => return Err(PreparationFailure::PrerequisiteUnavailable),
    };
    if declaration.expected_kind != kind {
        return Err(PreparationFailure::UnexpectedOutputKind);
    }
    let output = Output::Workflow(Box::new(resolved));
    let prepared = Prepared::Workflow(Box::new(prepared));
    let observation = output
        .observe()
        .map_err(|_| PreparationFailure::Observation)?;
    let logical_work =
        LogicalWork::observe(&prepared, &output).map_err(|_| PreparationFailure::Observation)?;
    Ok(Candidate {
        declaration: declaration.clone(),
        input_limits: None,
        prepared,
        output,
        observation,
        logical_work,
    })
}

/// A replay case: the resolver built once from the committed input, which
/// invokes the recipe's file entry submission once, and the Materialized
/// Resolution Input Set beside that outcome, replayed once as declared, with
/// the profile or with the Shared projection alone; a stale set or a
/// resolver defect fails the preparation.
fn prepare_replay(declaration: &Declaration) -> Result<Candidate, PreparationFailure> {
    use crate::benchmark::reresolution::PreparedReplay;
    use crate::construction::resolver::{build, committed};
    use crate::construction::root::ConstructionRoot;

    let Recipe::Replay(recipe) = declaration.fixture else {
        return Err(PreparationFailure::UndeclaredCase);
    };
    let root = ConstructionRoot::built_in().map_err(|_| PreparationFailure::CoreInvariant)?;
    let constructed =
        build(root, committed().input().clone()).map_err(|_| PreparationFailure::CoreInvariant)?;
    let entry = super::EntryKind::File;
    let raw = super::workflow_inputs::replayed(recipe, entry, &constructed, root)
        .ok_or(PreparationFailure::CoreInvariant)?;
    let prepared = PreparedReplay::new(root, constructed, raw)
        .ok_or(PreparationFailure::PrerequisiteUnavailable)?;
    let resolved = prepared.resolve();
    let kind = match &resolved.result {
        Ok(retained) if retained.profile.is_some() => ExpectedKind::ReplayProfiled,
        Ok(_) => ExpectedKind::ReplaySharedOnly,
        Err(_) => return Err(PreparationFailure::PrerequisiteUnavailable),
    };
    if declaration.expected_kind != kind {
        return Err(PreparationFailure::UnexpectedOutputKind);
    }
    let output = Output::Replay(Box::new(resolved));
    let prepared = Prepared::Replay(Box::new(prepared));
    let observation = output
        .observe()
        .map_err(|_| PreparationFailure::Observation)?;
    let logical_work =
        LogicalWork::observe(&prepared, &output).map_err(|_| PreparationFailure::Observation)?;
    Ok(Candidate {
        declaration: declaration.clone(),
        input_limits: None,
        prepared,
        output,
        observation,
        logical_work,
    })
}

/// The formal Snapshot a binding built for a recipe before the case, as a
/// file of the recipe's value spells it, admitted once under the case's
/// bounds through the document of its value. An edge of a
/// `bootstrapOnly.snapshot` bound sits at the count an unbounded baseline
/// admission of the recipe's Snapshot reports in its work, with that
/// Snapshot, or one under it, with the terminal marker at the first overrun
/// (plan 025 decision #263). It is admitted with a document,
/// holding a marker without one, or ending with the marker of its bound, as
/// declared; a refused report fails the preparation.
fn prepare_snapshot(declaration: &Declaration) -> Result<Candidate, PreparationFailure> {
    use super::snapshot_inputs::{bound, bounded, first_over, limits, report};
    use crate::benchmark::snapshot_admission::{admit, markers, PreparedSnapshot};
    use crate::snapshot::{Marker, SnapshotCounts};

    let Recipe::Snapshot(recipe) = declaration.fixture else {
        return Err(PreparationFailure::UndeclaredCase);
    };
    let report = report(recipe).ok_or(PreparationFailure::CoreInvariant)?;
    let edge = declaration
        .limit
        .map(|(kind, edge)| {
            bound(kind)
                .map(|bound| (bound, edge))
                .ok_or(PreparationFailure::UndeclaredCase)
        })
        .transpose()?;
    let prepared = match edge {
        None => PreparedSnapshot {
            report,
            limits: limits(),
        },
        Some((bound, edge)) => {
            let baseline = admit((&report, limits()))
                .map_err(|_| PreparationFailure::PrerequisiteUnavailable)?;
            let counted = SnapshotCounts::of(baseline.snapshot.root())
                .by_bound()
                .into_iter()
                .find_map(|(each, count)| (each == bound).then_some(count));
            let limit = counted
                .and_then(|counted| match edge {
                    LimitEdge::Exact => Some(counted),
                    LimitEdge::FirstOver => counted.checked_sub(1),
                })
                .and_then(Bound::new)
                .ok_or(PreparationFailure::UnrepresentableCounterEdge)?;
            let report = match edge {
                LimitEdge::Exact => report,
                LimitEdge::FirstOver => first_over(recipe, bound, limit)
                    .ok_or(PreparationFailure::UnrepresentableCounterEdge)?,
            };
            PreparedSnapshot {
                report,
                limits: bounded(bound, limit),
            }
        }
    };
    let resolved = admit((&prepared.report, prepared.limits));
    // A first-over edge's Snapshot ends with the marker of its bound, whose
    // witness the boundary has checked.
    let kind = match &resolved {
        Ok(admitted) if admitted.document.is_some() => ExpectedKind::SnapshotMaterialized,
        Ok(admitted) => match (markers(admitted.snapshot.root()).last(), edge) {
            (Some(Marker::Rejected(_)), _) => ExpectedKind::SnapshotMarked,
            (
                Some(Marker::BootstrapLimitExceeded { bound, .. }),
                Some((edged, LimitEdge::FirstOver)),
            ) if *bound == edged => ExpectedKind::SnapshotLimitExceeded,
            _ => return Err(PreparationFailure::Observation),
        },
        Err(_) => return Err(PreparationFailure::PrerequisiteUnavailable),
    };
    if declaration.expected_kind != kind {
        return Err(PreparationFailure::UnexpectedOutputKind);
    }
    let output = Output::Snapshot(Box::new(resolved));
    let prepared = Prepared::Snapshot(Box::new(prepared));
    let observation = output
        .observe()
        .map_err(|_| PreparationFailure::Observation)?;
    let logical_work =
        LogicalWork::observe(&prepared, &output).map_err(|_| PreparationFailure::Observation)?;
    Ok(Candidate {
        declaration: declaration.clone(),
        // The tree is built from the recipe's file, materialized under the
        // fixture capacity.
        input_limits: Some(fixture_capacity().0),
        prepared,
        output,
        observation,
        logical_work,
    })
}

/// The invocation's inputs over `recipe`'s configuration under `selector`:
/// the capability setting the first of `limits` and the selected policy the
/// second, the capability's `evidenceMetadata` bounds `metadata`, and the
/// fixture provider, the recipe's specifications, the Verification Input,
/// and the vocabulary.
pub(super) fn evidence_inputs(
    recipe: super::EvidenceRecipe,
    selector: Selector,
    (limits, policy): (
        crate::resolver::limits::ResolutionLimits,
        crate::resolver::limits::ResolutionLimits,
    ),
    metadata: crate::resolver::capability::EvidenceMetadataLimits,
) -> Result<crate::benchmark::evidence::PreparedEvidence, PreparationFailure> {
    use crate::benchmark::evidence::{self, PreparedEvidence};
    use crate::boundary::verification::VerificationInput;

    let fixture = recipe.fixture(&policy);
    let (input, structural) = fixture_capacity();
    let selected = fixture
        .members
        .first()
        .ok_or(PreparationFailure::CoreInvariant)?;
    Ok(PreparedEvidence {
        source: Arc::from(recipe.source(&policy)),
        input,
        snapshot: None,
        structural,
        schema: configuration_schema().clone(),
        selector: selector_input(selector, structural.max_profile_id_bytes),
        supported: evidence::supported().ok_or(PreparationFailure::CoreInvariant)?,
        specifications: recipe.specifications(),
        verification: VerificationInput::fixture_owned([tuple_of(selected)]),
        collection: submitted(&fixture.members)?,
        vocabulary: evidence::vocabulary().ok_or(PreparationFailure::CoreInvariant)?,
        capability: ImplementationCapability::fixture_owned(limits)
            .with_evidence_metadata(metadata),
    })
}

/// `members`, in submission order, read at 015's pre-invocation boundary.
fn submitted(members: &[Value]) -> Result<FormalCollection, PreparationFailure> {
    let members = members
        .iter()
        .map(serde_json::to_vec)
        .collect::<Result<Vec<_>, _>>()
        .map_err(|_| PreparationFailure::CoreInvariant)?;
    let bytes = members.iter().map(Vec::as_slice).collect::<Vec<_>>();
    read_collection(Some(CollectionReport::Formal(&bytes)), &COLLECTION_LIMITS)
        .map_err(|_| PreparationFailure::PrerequisiteUnavailable)
}

/// Only finite, non-secret owner fixture literals enter this constructor.
pub(super) fn selector_input(selector: Selector, bound: Bound) -> SelectorInput {
    match selector {
        Selector::Absent => SelectorInput::absent(bound),
        Selector::App => SelectorInput::string("app", bound),
        Selector::Unknown => SelectorInput::string("unknown", bound),
        Selector::InvalidSyntax => SelectorInput::string("APP", bound),
        Selector::InvalidType => SelectorInput::invalid_type(InvalidSelectorType::Object, bound),
        Selector::ExactByteLimit => SelectorInput::string(&"z".repeat(256), bound),
        Selector::FirstOverByteLimit => SelectorInput::string(&"z".repeat(257), bound),
    }
}
