// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! Prepared owner operations. Only actual ordinary core functions run between
//! markers; setup, dispatch, observation encoding, and destruction remain outside.

use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::construction::identity::ConstructionIdentity;
use crate::input_limits::InputLimits;
use crate::materialize::{materialize_file, MaterializationError, MaterializedDocument};
use crate::model::{IntlifyConfig, ProfileId};
use crate::references::{PolicyReference, TargetProfileReference};
use crate::resolver::declaration_observer::DeclarationObserver;
use crate::resolver::entry::fixtures::FileFixture;
use crate::resolver::entry::{ConfigurationEntry, EntryFile};
use crate::resolver::evaluation::Evaluation;
use crate::resolver::limits::ResolutionLimits;
use crate::structural::{AdmissionInvariant, AuthoringSchema, StructuralAnalysis};

use super::cases::{Engine, EntryKind, ResolverState};
use super::clock::Clock;
use super::instrument::{Instrument, Interval, Timed};
use super::locale_icu4x::PreparedEngine;
use super::locale_resolution::Canonicalizers;
use super::measure::{Measured, MeasurementFailure};
use super::observation::{self, Frame, Observation};
use super::{
    artifact_collection, construction, evidence, hydration_relation, locale_canonicalization,
    locale_resolution, profile_selection, reresolution, resolved_binding, resource_policy,
    snapshot_admission, structural_admission, target_group, workflow,
};

pub(super) type Config = IntlifyConfig<PolicyReference, TargetProfileReference>;
pub(super) type Analysis = StructuralAnalysis<PolicyReference, TargetProfileReference>;
pub(super) type Schema = AuthoringSchema<PolicyReference, TargetProfileReference>;

/// A case's configuration file, which the phases after profile selection
/// observe the selected declaration in, admitted as entry admission
/// would under the fixture owner's source identity.
pub(super) struct ConfigFile {
    source: Arc<[u8]>,
    fixture: FileFixture,
}

impl ConfigFile {
    /// The file of `source`, the bytes the case's analysis materialized,
    /// whose keys are classified under the capability bounds `comparable`.
    pub(super) fn new(source: Arc<[u8]>, comparable: &ResolutionLimits) -> Self {
        Self {
            source,
            fixture: FileFixture::new(comparable),
        }
    }

    pub(super) fn file(&self) -> EntryFile<'_> {
        self.fixture.file(Arc::clone(&self.source))
    }
}

/// Where a check after profile selection observes the declaration `selected`
/// of `analysis`: in `entry`, as profile selection hands it on,
/// built before the interval. None when the configuration does not hold the
/// declaration.
pub(super) fn observer<'a>(
    analysis: &'a Analysis,
    entry: &'a dyn ConfigurationEntry,
    selected: &'a ProfileId,
) -> Option<DeclarationObserver<'a>> {
    let profiles = analysis.profiles_value()?;
    DeclarationObserver::new(entry, profiles, selected.as_str()).ok()
}

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, schemars::JsonSchema,
)]
#[serde(rename_all = "kebab-case")]
pub(super) enum Operation {
    FileMaterialization,
    StructuralAnalysis,
    AuthoringConstruction,
    ProfileSelection,
    LocaleCanonicalization,
    LocalePolicyResolution,
    ResourcePolicyBootstrap,
    ArtifactCollectionAdmission,
    ResolvedBindingConstruction,
    TargetAndGroupResolution,
    HydrationRelationValidation,
    ConstructionAuthorityAdmission,
    ConstructionIdentity,
    SharedEvidence,
    EntryEvidence,
    OutcomeFinalization,
    FileEntryCompleteWorkflow,
    ProgrammaticSnapshotAdmission,
    ProgrammaticEntryCompleteWorkflow,
    MaterializedReresolution,
}

impl Operation {
    pub(super) const ALL: [Self; 20] = [
        Self::FileMaterialization,
        Self::StructuralAnalysis,
        Self::AuthoringConstruction,
        Self::ProfileSelection,
        Self::LocaleCanonicalization,
        Self::LocalePolicyResolution,
        Self::ResourcePolicyBootstrap,
        Self::ArtifactCollectionAdmission,
        Self::ResolvedBindingConstruction,
        Self::TargetAndGroupResolution,
        Self::HydrationRelationValidation,
        Self::ConstructionAuthorityAdmission,
        Self::ConstructionIdentity,
        Self::SharedEvidence,
        Self::EntryEvidence,
        Self::OutcomeFinalization,
        Self::FileEntryCompleteWorkflow,
        Self::ProgrammaticSnapshotAdmission,
        Self::ProgrammaticEntryCompleteWorkflow,
        Self::MaterializedReresolution,
    ];
    pub(super) const fn phase(self) -> &'static str {
        match self {
            Self::FileMaterialization | Self::ProgrammaticSnapshotAdmission => {
                "profile_entry_materialize"
            }
            Self::StructuralAnalysis | Self::AuthoringConstruction => "profile_structural_admit",
            Self::ProfileSelection => "profile_select",
            Self::LocaleCanonicalization | Self::LocalePolicyResolution => "profile_locale_resolve",
            Self::ResourcePolicyBootstrap
            | Self::ArtifactCollectionAdmission
            | Self::ResolvedBindingConstruction => "profile_artifact_admit",
            Self::TargetAndGroupResolution | Self::HydrationRelationValidation => {
                "profile_target_group_resolve"
            }
            Self::ConstructionAuthorityAdmission | Self::ConstructionIdentity => {
                "profile_resolver_construct"
            }
            Self::SharedEvidence | Self::EntryEvidence | Self::OutcomeFinalization => {
                "profile_evidence_materialize"
            }
            Self::FileEntryCompleteWorkflow
            | Self::ProgrammaticEntryCompleteWorkflow
            | Self::MaterializedReresolution => "profile_resolve_e2e",
        }
    }
    pub(super) const fn cost(self) -> &'static str {
        match self {
            Self::FileMaterialization => "file_decode_and_source_map",
            Self::StructuralAnalysis => "structural_analysis",
            Self::AuthoringConstruction => "authoring_model_construction",
            Self::ProfileSelection => "named_profile_selection",
            Self::LocaleCanonicalization => "locale_canonicalization",
            Self::LocalePolicyResolution => "locale_policy_resolution",
            Self::ResourcePolicyBootstrap => "resource_policy_bootstrap",
            Self::ArtifactCollectionAdmission => "complete_artifact_collection_admission",
            Self::ResolvedBindingConstruction => "resolved_binding_construction",
            Self::TargetAndGroupResolution => "target_and_group_resolution",
            Self::HydrationRelationValidation => "hydration_relation_validation",
            Self::ConstructionAuthorityAdmission => "construction_authority_admission",
            Self::ConstructionIdentity => "construction_identity",
            Self::SharedEvidence => "shared_evidence",
            Self::EntryEvidence => "entry_evidence",
            Self::OutcomeFinalization => "outcome_finalization",
            Self::FileEntryCompleteWorkflow => "file_entry_complete_workflow",
            Self::ProgrammaticSnapshotAdmission => "programmatic_snapshot_admission",
            Self::ProgrammaticEntryCompleteWorkflow => "programmatic_entry_complete_workflow",
            Self::MaterializedReresolution => "materialized_reresolution",
        }
    }
    pub(super) const fn boundary(self) -> &'static str {
        match self {
            Self::FileMaterialization => "minimum-file-materialization/0",
            Self::StructuralAnalysis => "structural-admission/0",
            Self::AuthoringConstruction => "authoring-model-construction/0",
            Self::ProfileSelection => "profile-selection/0",
            Self::LocaleCanonicalization => "locale-canonicalization/0",
            Self::LocalePolicyResolution => "locale-policy-resolution/0",
            Self::ResourcePolicyBootstrap => "resource-policy-bootstrap/0",
            Self::ArtifactCollectionAdmission => "artifact-collection-admission/0",
            Self::ResolvedBindingConstruction => "resolved-binding-construction/0",
            Self::TargetAndGroupResolution => "target-and-group-resolution/0",
            Self::HydrationRelationValidation => "hydration-relation-validation/0",
            Self::ConstructionAuthorityAdmission => "resolver-construction/0",
            Self::ConstructionIdentity => "resolver-construction-identity/0",
            Self::SharedEvidence => "shared-evidence-projection/0",
            Self::EntryEvidence => "entry-evidence-projection/0",
            Self::OutcomeFinalization => "outcome-finalization/0",
            Self::FileEntryCompleteWorkflow => "file-entry-complete-workflow/0",
            Self::ProgrammaticSnapshotAdmission => "programmatic-snapshot-admission/0",
            Self::ProgrammaticEntryCompleteWorkflow => "programmatic-entry-complete-workflow/0",
            Self::MaterializedReresolution => "materialized-reresolution/0",
        }
    }
    /// The pair and boundary of the peak live memory measured over this
    /// operation's interval: a fresh resolver construction's, and
    /// each entry's complete invocation's. The two invocations' intervals
    /// begin with their own entry's admission, so each has a boundary of its
    /// own, and their one cost names no entry, so each states its entry kind.
    /// A replay is neither.
    pub(super) const fn peak_memory(self) -> Option<PeakMemory> {
        const PHASE: &str = "profile_resolve_peak_memory";
        const INVOCATION: &str = "invocation_peak_live_memory";
        match self {
            Self::ConstructionAuthorityAdmission => Some(PeakMemory {
                phase: PHASE,
                cost: "construction_peak_live_memory",
                boundary: "resolver-construction-peak-memory/0",
                entry_kind: None,
            }),
            Self::FileEntryCompleteWorkflow => Some(PeakMemory {
                phase: PHASE,
                cost: INVOCATION,
                boundary: "file-entry-invocation-peak-memory/0",
                entry_kind: Some(EntryKind::File),
            }),
            Self::ProgrammaticEntryCompleteWorkflow => Some(PeakMemory {
                phase: PHASE,
                cost: INVOCATION,
                boundary: "programmatic-entry-invocation-peak-memory/0",
                entry_kind: Some(EntryKind::Programmatic),
            }),
            _ => None,
        }
    }
}

/// Design 015's memory pair over one operation's interval, and the boundary
/// the pair is measured at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct PeakMemory {
    pub(super) phase: &'static str,
    pub(super) cost: &'static str,
    pub(super) boundary: &'static str,
    /// The entry of an invocation's case, which its cost does not name.
    pub(super) entry_kind: Option<EntryKind>,
}

pub(super) enum Prepared {
    Entry {
        source: Arc<[u8]>,
        limits: InputLimits,
    },
    /// Structural admission, after the stages before it.
    Structural(Box<structural_admission::PreparedStage>),
    /// Authoring-model construction over the analysis structural admission
    /// admitted whole.
    Authoring(Analysis),
    /// Profile selection, after the stages before it.
    Select(Box<profile_selection::PreparedSelection>),
    /// The canonicalization of every spelling locale resolution hands its
    /// canonicalizer, in the order it hands them.
    Canonicalization(Box<locale_canonicalization::PreparedSpellings>),
    LocalePolicyResolution(Box<locale_resolution::PreparedLocales>),
    ResourcePolicy(Box<resource_policy::PreparedPolicy>),
    ArtifactCollection(Box<artifact_collection::PreparedCollection>),
    ResolvedBinding(Box<resolved_binding::PreparedBindings>),
    TargetAndGroup(Box<target_group::PreparedTargets>),
    Hydration(Box<hydration_relation::PreparedHydration>),
    Construction(Box<construction::PreparedConstruction>),
    ConstructionIdentity(Box<construction::PreparedIdentity>),
    SharedEvidence(Box<evidence::PreparedEvidence>),
    EntryEvidence(Box<evidence::PreparedEvidence>),
    OutcomeFinalization(Box<evidence::outcome::PreparedOutcome>),
    Workflow(Box<workflow::PreparedWorkflow>),
    Snapshot(Box<snapshot_admission::PreparedSnapshot>),
    Replay(Box<reresolution::PreparedReplay>),
}

pub(super) enum Output {
    Entry(Result<MaterializedDocument, MaterializationError>),
    Structural(Box<structural_admission::Resolved>),
    Authoring(Result<Option<Config>, AdmissionInvariant>),
    Select(Box<profile_selection::Resolved>),
    Canonicalization(locale_canonicalization::Answers),
    LocalePolicyResolution(locale_resolution::Resolved),
    ResourcePolicy(resource_policy::Resolved),
    ArtifactCollection(artifact_collection::Resolved),
    ResolvedBinding(resolved_binding::Resolved),
    TargetAndGroup(target_group::Resolved),
    Hydration(hydration_relation::Resolved),
    Construction(Box<construction::Resolved>),
    ConstructionIdentity(ConstructionIdentity),
    SharedEvidence(evidence::Resolved),
    EntryEvidence(evidence::entry::Resolved),
    OutcomeFinalization(Box<evidence::outcome::Resolved>),
    Workflow(Box<workflow::Resolved>),
    Snapshot(Box<snapshot_admission::Resolved>),
    Replay(Box<reresolution::Resolved>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub(super) enum OutputFailure {
    AdmissionInvariant,
    SelectionInvariant,
    MissingCompleteRoot,
    ObservationEncoding,
    LocaleProviderUnavailable,
    LocaleProviderInvariant,
    LocalePolicyResolutionInvariant,
    ResourcePolicyInvariant,
    ArtifactCollectionInvariant,
    ResolvedBindingInvariant,
    TargetAndGroupResolutionInvariant,
    HydrationRelationValidationInvariant,
    EvidenceMaterializationInvariant,
    CompleteInvocationFailure,
    SnapshotAdmissionRefused,
    ReplayFailure,
}

impl Prepared {
    pub(super) const fn operation(&self) -> Operation {
        match self {
            Self::Entry { .. } => Operation::FileMaterialization,
            Self::Structural(_) => Operation::StructuralAnalysis,
            Self::Authoring(_) => Operation::AuthoringConstruction,
            Self::Select(_) => Operation::ProfileSelection,
            Self::Canonicalization(_) => Operation::LocaleCanonicalization,
            Self::LocalePolicyResolution(_) => Operation::LocalePolicyResolution,
            Self::ResourcePolicy(_) => Operation::ResourcePolicyBootstrap,
            Self::ArtifactCollection(_) => Operation::ArtifactCollectionAdmission,
            Self::ResolvedBinding(_) => Operation::ResolvedBindingConstruction,
            Self::TargetAndGroup(_) => Operation::TargetAndGroupResolution,
            Self::Hydration(_) => Operation::HydrationRelationValidation,
            Self::Construction(_) => Operation::ConstructionAuthorityAdmission,
            Self::ConstructionIdentity(_) => Operation::ConstructionIdentity,
            Self::SharedEvidence(_) => Operation::SharedEvidence,
            Self::EntryEvidence(_) => Operation::EntryEvidence,
            Self::OutcomeFinalization(_) => Operation::OutcomeFinalization,
            Self::Workflow(prepared) => prepared.operation(),
            Self::Snapshot(_) => Operation::ProgrammaticSnapshotAdmission,
            Self::Replay(_) => Operation::MaterializedReresolution,
        }
    }

    /// The engine state of a case canonicalizing through the ICU4X provider;
    /// `None` for every other case.
    pub(super) fn icu4x_engine(&self) -> Option<Engine> {
        match self {
            Self::Canonicalization(prepared) => {
                prepared.locales.icu4x().map(PreparedEngine::engine)
            }
            Self::LocalePolicyResolution(prepared) => prepared.icu4x().map(PreparedEngine::engine),
            _ => None,
        }
    }

    /// The state of the resolver a complete invocation case invokes; `None`
    /// for every other case.
    pub(super) fn resolver_state(&self) -> Option<ResolverState> {
        match self {
            Self::Workflow(prepared) => Some(prepared.state()),
            _ => None,
        }
    }

    /// Time one invocation, as a duration sample's repetition does.
    pub(super) fn once(&self, clock: &impl Clock) -> Result<Measured<Output>, MeasurementFailure> {
        let interval = self.interval(&Timed(clock))?;
        Ok(Measured {
            duration: interval.quantity,
            output: interval.output,
        })
    }

    /// Measure one invocation with either instrument. Both measure the same
    /// production boundary: the clock times it, and the observer counts the
    /// live bytes it requests.
    pub(super) fn interval<I: Instrument>(
        &self,
        instrument: &I,
    ) -> Result<Interval<Output>, I::Failure> {
        // Prepare owned immutable handles and dispatch before the first marker.
        match self {
            Self::Entry { source, limits } => {
                let measured = instrument
                    .interval((Arc::clone(source), *limits), |(source, limits)| {
                        materialize_file(source, limits)
                    })?;
                Ok(Interval {
                    quantity: measured.quantity,
                    output: Output::Entry(measured.output),
                })
            }
            Self::Structural(prepared) => {
                // The project-profile assertion's admission and entry
                // admission run before the start mark, on an evaluation of
                // the repetition's own; the stage consumes the value they
                // materialized and records into that evaluation, which is
                // retained past the end mark.
                let file = prepared.file();
                let entry: &dyn ConfigurationEntry = &file;
                let mut evaluation = Evaluation::default();
                let entered = prepared
                    .entered(&mut evaluation, &file)
                    .ok_or_else(I::unavailable)?;
                let measured = instrument.interval(
                    (
                        &mut evaluation,
                        entry,
                        entered.document,
                        &prepared.schema,
                        prepared.structural,
                        entered.project_profile,
                    ),
                    structural_admission::admit,
                )?;
                Ok(Interval {
                    quantity: measured.quantity,
                    output: Output::Structural(Box::new(structural_admission::Resolved {
                        evaluation,
                        result: measured.output,
                    })),
                })
            }
            Self::Authoring(analysis) => {
                let measured = instrument.interval(analysis, Analysis::construct)?;
                Ok(Interval {
                    quantity: measured.quantity,
                    output: Output::Authoring(measured.output),
                })
            }
            Self::Select(prepared) => {
                // Every stage before profile selection runs before the start
                // mark, on an evaluation of the repetition's own; the stage
                // reads what structural admission left and recorded there,
                // and both are retained past the end mark.
                let file = prepared.stage.file();
                let entry: &dyn ConfigurationEntry = &file;
                let mut evaluation = Evaluation::default();
                let structure = prepared
                    .stage
                    .admitted(&mut evaluation, &file)
                    .ok_or_else(I::unavailable)?;
                let measured = instrument.interval(
                    (
                        &mut evaluation,
                        entry,
                        structure.analysis.as_ref().ok(),
                        &prepared.selector,
                        prepared.stage.structural,
                    ),
                    profile_selection::select,
                )?;
                Ok(Interval {
                    quantity: measured.quantity,
                    output: Output::Select(Box::new(profile_selection::Resolved {
                        evaluation,
                        structure,
                        result: measured.output,
                    })),
                })
            }
            Self::Canonicalization(prepared) => {
                // The sequence was recorded in preparation; the interval
                // canonicalizes it whole, as one sample.
                let spellings = &prepared.spellings[..];
                let measured = match &prepared.locales.canonicalizer {
                    Canonicalizers::Finite(core) => instrument.interval(
                        (core.as_ref(), spellings),
                        locale_canonicalization::canonicalize_each,
                    )?,
                    // A fresh engine is admitted and bound before the start
                    // mark and released after the end mark.
                    Canonicalizers::Icu4x(engine) => engine
                        .with_engine(|core| {
                            instrument.interval(
                                (core, spellings),
                                locale_canonicalization::canonicalize_each,
                            )
                        })
                        .map_err(|_| I::unavailable())??,
                };
                Ok(Interval {
                    quantity: measured.quantity,
                    output: Output::Canonicalization(measured.output),
                })
            }
            Self::LocalePolicyResolution(prepared) => {
                let fields = prepared.fields().ok_or_else(I::unavailable)?;
                let file = prepared.file.file();
                let observer = observer(&prepared.analysis, &file, &prepared.selected)
                    .ok_or_else(I::unavailable)?;
                let measured = match &prepared.canonicalizer {
                    Canonicalizers::Finite(core) => instrument.interval(
                        (
                            &prepared.policy,
                            &prepared.inputs,
                            core.as_ref(),
                            (&fields, &observer),
                        ),
                        |(policy, inputs, canonicalizer, declared)| {
                            locale_resolution::resolve(policy, inputs, canonicalizer, declared)
                        },
                    )?,
                    // A fresh engine is admitted and bound before the start
                    // mark and released after the end mark.
                    Canonicalizers::Icu4x(engine) => engine
                        .with_engine(|core| {
                            instrument.interval(
                                (
                                    &prepared.policy,
                                    &prepared.inputs,
                                    core,
                                    (&fields, &observer),
                                ),
                                |(policy, inputs, canonicalizer, declared)| {
                                    locale_resolution::resolve(
                                        policy,
                                        inputs,
                                        canonicalizer,
                                        declared,
                                    )
                                },
                            )
                        })
                        .map_err(|_| I::unavailable())??,
                };
                Ok(Interval {
                    quantity: measured.quantity,
                    output: Output::LocalePolicyResolution(measured.output),
                })
            }
            Self::ResourcePolicy(prepared) => {
                let inputs = prepared.inputs().ok_or_else(I::unavailable)?;
                let file = prepared.file();
                let observer = prepared.observer(&file).ok_or_else(I::unavailable)?;
                let measured = instrument.interval(
                    (
                        &prepared.capability,
                        &prepared.collection,
                        &inputs,
                        &observer,
                    ),
                    |(capability, collection, inputs, observer)| {
                        resource_policy::resolve(capability, collection, inputs, observer)
                    },
                )?;
                Ok(Interval {
                    quantity: measured.quantity,
                    output: Output::ResourcePolicy(measured.output),
                })
            }
            Self::ArtifactCollection(prepared) => {
                let measured = instrument.interval(
                    (&prepared.policy, &prepared.collection),
                    |(policy, collection)| artifact_collection::admit(policy, collection),
                )?;
                // The Set borrows the prepared collection, so it is copied out
                // after the end mark.
                Ok(Interval {
                    quantity: measured.quantity,
                    output: Output::ArtifactCollection(artifact_collection::Resolved::retain(
                        measured.output,
                    )),
                })
            }
            Self::ResolvedBinding(prepared) => {
                // The collection is admitted into the Set, and the selected
                // declaration's observer built, before the start mark; the
                // resolution and the bindings borrow the Set, so they are
                // copied out after the end mark.
                let inputs = prepared.inputs().ok_or_else(I::unavailable)?;
                let file = prepared.file.file();
                let observer = prepared.observer(&file).ok_or_else(I::unavailable)?;
                let measured =
                    instrument.interval((&inputs, &observer), resolved_binding::construct)?;
                Ok(Interval {
                    quantity: measured.quantity,
                    output: Output::ResolvedBinding(resolved_binding::Resolved::retain(
                        measured.output,
                    )),
                })
            }
            Self::TargetAndGroup(prepared) => {
                // Phase 7, the collection admission, and Phase 9 run, and the
                // selected declaration's observer is built, before the start
                // mark; the targets borrow the Set, so they are copied out
                // after the end mark.
                let set = prepared.set().ok_or_else(I::unavailable)?;
                let inputs = prepared.inputs(&set).ok_or_else(I::unavailable)?;
                let file = prepared.file.file();
                let observer = prepared.observer(&file).ok_or_else(I::unavailable)?;
                let measured =
                    instrument.interval((&inputs, &observer), target_group::construct)?;
                Ok(Interval {
                    quantity: measured.quantity,
                    output: Output::TargetAndGroup(target_group::Resolved::retain(measured.output)),
                })
            }
            Self::Hydration(prepared) => {
                // Every earlier phase runs, and the selected declaration's
                // observer is built, before the start mark; Phase 13's result
                // owns its values.
                let set = prepared.set().ok_or_else(I::unavailable)?;
                let inputs = prepared.inputs(&set).ok_or_else(I::unavailable)?;
                let file = prepared.file.file();
                let observer = prepared.observer(&file).ok_or_else(I::unavailable)?;
                let measured =
                    instrument.interval((&inputs, &observer), hydration_relation::construct)?;
                Ok(Interval {
                    quantity: measured.quantity,
                    output: Output::Hydration(hydration_relation::Resolved::retain(
                        measured.output,
                    )),
                })
            }
            Self::Construction(prepared) => {
                // The input is copied before the start mark. The resolver,
                // or the refused input construction hands back, is released
                // after the end mark.
                let measured = instrument
                    .interval((prepared.root, prepared.input.clone()), construction::build)?;
                Ok(Interval {
                    quantity: measured.quantity,
                    output: Output::Construction(Box::new(construction::Resolved {
                        root: prepared.root,
                        constructed: measured.output,
                    })),
                })
            }
            Self::ConstructionIdentity(prepared) => {
                // The resolver is constructed before the first start mark and
                // reused; the identity's bytes are copied out.
                let measured = instrument
                    .interval((prepared.root, &prepared.resolver), |(root, resolver)| {
                        resolver.identity(root)
                    })?;
                Ok(Interval {
                    quantity: measured.quantity,
                    output: Output::ConstructionIdentity(measured.output),
                })
            }
            Self::SharedEvidence(prepared) => {
                // Every evaluation phase of the invocation runs before the
                // start mark, on an evaluation of its own; the Shared slices
                // borrow it, so they are copied out after the end mark.
                let invocation = prepared.invocation();
                let mut evaluation = Evaluation::default();
                let mut set = None;
                let invoked = prepared
                    .invoke(&mut evaluation, &invocation, &mut set)
                    .ok_or_else(I::unavailable)?;
                let measured =
                    instrument.interval((&evaluation, &invoked, &invocation), evidence::shared)?;
                Ok(Interval {
                    quantity: measured.quantity,
                    output: Output::SharedEvidence(evidence::Resolved::retain(
                        &evaluation,
                        &invocation,
                        measured.output,
                    )),
                })
            }
            Self::EntryEvidence(prepared) => {
                // Every evaluation phase of the invocation and the Shared
                // projection stage, whose result the Entry projection stage
                // takes, run before the start mark on an evaluation of their
                // own; the Entry slices borrow it, so they are copied out
                // after the end mark.
                let invocation = prepared.invocation();
                let mut evaluation = Evaluation::default();
                let mut set = None;
                let invoked = prepared
                    .invoke(&mut evaluation, &invocation, &mut set)
                    .ok_or_else(I::unavailable)?;
                let stage = evidence::shared((&evaluation, &invoked, &invocation))
                    .ok()
                    .ok_or_else(I::unavailable)?;
                let measured = instrument.interval(
                    (stage, &evaluation, &invoked, &invocation),
                    evidence::entry::entry,
                )?;
                Ok(Interval {
                    quantity: measured.quantity,
                    output: Output::EntryEvidence(evidence::entry::Resolved::retain(
                        &evaluation,
                        &invoked,
                        &invocation,
                        measured.output,
                    )),
                })
            }
            Self::OutcomeFinalization(prepared) => {
                // Every evaluation phase of the invocation and both projection
                // stages, whose result finalization takes, run before the
                // start mark on an evaluation of their own; the outcome
                // borrows it, so it is copied out after the end mark.
                let inputs = &prepared.evidence;
                let invocation = inputs.invocation();
                let mut evaluation = Evaluation::default();
                let mut set = None;
                let invoked = inputs
                    .invoke(&mut evaluation, &invocation, &mut set)
                    .ok_or_else(I::unavailable)?;
                let stage = evidence::shared((&evaluation, &invoked, &invocation))
                    .ok()
                    .ok_or_else(I::unavailable)?;
                let stage = evidence::entry::entry((stage, &evaluation, &invoked, &invocation))
                    .ok()
                    .ok_or_else(I::unavailable)?;
                let measured = instrument.interval(
                    (stage, &evaluation, &invoked, prepared.identity, &invocation),
                    evidence::outcome::finalization,
                )?;
                Ok(Interval {
                    quantity: measured.quantity,
                    output: Output::OutcomeFinalization(Box::new(
                        evidence::outcome::Resolved::retain(&invocation, measured.output),
                    )),
                })
            }
            Self::Workflow(prepared) => {
                let measured = prepared.interval(instrument)?;
                Ok(Interval {
                    quantity: measured.quantity,
                    output: Output::Workflow(Box::new(measured.output)),
                })
            }
            Self::Snapshot(prepared) => {
                // The report is built before the start mark and borrowed;
                // the admitted tree and its document own their values.
                let measured = instrument.interval(
                    (&prepared.report, prepared.limits),
                    snapshot_admission::admit,
                )?;
                Ok(Interval {
                    quantity: measured.quantity,
                    output: Output::Snapshot(Box::new(measured.output)),
                })
            }
            Self::Replay(prepared) => {
                let measured = prepared.interval(instrument)?;
                Ok(Interval {
                    quantity: measured.quantity,
                    output: Output::Replay(Box::new(measured.output)),
                })
            }
        }
    }

    pub(super) fn prerequisites_admitted(&self) -> bool {
        match self {
            Self::Structural(prepared) => {
                let file = prepared.file();
                prepared
                    .entered(&mut Evaluation::default(), &file)
                    .is_some()
            }
            Self::Authoring(analysis) => analysis.is_complete(),
            Self::Select(prepared) => {
                let file = prepared.stage.file();
                prepared
                    .stage
                    .admitted(&mut Evaluation::default(), &file)
                    .is_some()
            }
            Self::LocalePolicyResolution(prepared) => {
                let file = prepared.file.file();
                prepared.fields().is_some()
                    && observer(&prepared.analysis, &file, &prepared.selected).is_some()
            }
            Self::ResourcePolicy(prepared) => {
                prepared.inputs().is_some() && prepared.observer(&prepared.file()).is_some()
            }
            Self::ResolvedBinding(prepared) => prepared.inputs().is_some(),
            Self::TargetAndGroup(prepared) => prepared
                .set()
                .is_some_and(|set| prepared.inputs(&set).is_some()),
            Self::Hydration(prepared) => prepared
                .set()
                .is_some_and(|set| prepared.inputs(&set).is_some()),
            _ => true,
        }
    }
}

impl Output {
    pub(super) fn observe(&self) -> Result<Observation, OutputFailure> {
        match self {
            Self::Entry(Ok(doc)) => Ok(observation::document(doc)),
            Self::Entry(Err(error)) => Ok(observation::materialization_failure(error)),
            Self::Structural(resolved) => structural_admission::observe(resolved),
            Self::Authoring(Err(_)) => Err(OutputFailure::AdmissionInvariant),
            Self::Authoring(Ok(None)) => Err(OutputFailure::MissingCompleteRoot),
            Self::Authoring(Ok(Some(config))) => {
                let value =
                    serde_json::to_value(config).map_err(|_| OutputFailure::ObservationEncoding)?;
                let mut frame = Frame::new("complete-authoring-model");
                frame.json(&value);
                Ok(Observation {
                    shared: frame.finish(),
                    entry: None,
                })
            }
            Self::Select(resolved) => profile_selection::observe(resolved),
            Self::Canonicalization(answers) => locale_canonicalization::observe(answers),
            Self::LocalePolicyResolution(resolved) => locale_resolution::observe(resolved),
            Self::ResourcePolicy(resolved) => resource_policy::observe(resolved),
            Self::ArtifactCollection(resolved) => artifact_collection::observe(resolved),
            Self::ResolvedBinding(resolved) => resolved_binding::observe(resolved),
            Self::TargetAndGroup(resolved) => target_group::observe(resolved),
            Self::Hydration(resolved) => hydration_relation::observe(resolved),
            Self::Construction(resolved) => construction::observe(resolved),
            Self::ConstructionIdentity(identity) => Ok(construction::observe_identity(identity)),
            Self::SharedEvidence(resolved) => evidence::observe(resolved),
            Self::EntryEvidence(resolved) => evidence::entry::observe(resolved),
            Self::OutcomeFinalization(resolved) => evidence::outcome::observe(resolved),
            Self::Workflow(resolved) => workflow::observe(resolved),
            Self::Snapshot(resolved) => snapshot_admission::observe(resolved),
            Self::Replay(resolved) => reresolution::observe(resolved),
        }
    }
}

#[cfg(test)]
pub(super) mod tests;
