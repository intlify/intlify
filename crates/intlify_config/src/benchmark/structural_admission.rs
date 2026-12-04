// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! Structural admission as an invocation runs it, over the value entry
//! admission materialized: the Configuration Schema Selection's checks, the
//! schema-guided analysis under the capability's bound, every scope-level
//! candidate with its Findings, and the owner of the profile specification
//! group, recorded into the evaluation the invocation hands the stage.
//!
//! Before the start mark, the project-profile assertion's admission and
//! entry admission run on an evaluation of the repetition's own, under a
//! fixture-owned capability whose configuration bounds are the case's, and
//! the specifications the resolver supports for the fixture provider. The
//! stage consumes the value entry admission materialized, so each
//! repetition materializes its own. Neither the result nor its observation
//! is a Profile or a shared artifact.

use std::collections::BTreeMap;
use std::sync::Arc;

use crate::boundary::capability::ImplementationCapability;
use crate::input_limits::InputLimits;
use crate::materialize::{materialize_file, InputCounts, MaterializedDocument};
use crate::references::{PolicyReference, TargetProfileReference};
use crate::resolver::entry::fixtures::FileFixture;
use crate::resolver::entry::{admit_entry, ConfigurationEntry, EntryFile};
use crate::resolver::evaluation::{Admitted, Causes, Evaluation, Phase};
use crate::resolver::profile_resolution::held;
use crate::resolver::specification::{
    admit_project_profile, SpecificationInput, SupportedSpecifications,
};
use crate::resolver::structural_admission::{
    admit_structure, whole, StructuralAdmission, StructuralInvariant,
};
use crate::resolver::value_admissions::{Looked, ValueAdmissions};
use crate::structural::StructuralLimits;

use super::cases::ExpectedKind;
use super::evidence::{self, Id};
use super::observation::{Frame, Observation};
use super::operation::{Analysis, OutputFailure, Schema};
use super::stage_records::{self as records, Unframed};

/// What structural admission leaves: the analysis or the causes of its
/// absence, and what each candidate left at its value.
pub(super) type Admission = StructuralAdmission<PolicyReference, TargetProfileReference>;

/// A case's configuration file and what the stages up to structural
/// admission run under: the bounds entry admission reads the file under,
/// the bounds and the schema of the analysis, the specifications the
/// project-profile assertion is admitted against, and the capability, whose
/// bounds classify the file's keys and whose `evidenceMetadata` bounds
/// limit a Finding's Logical input path.
pub(super) struct PreparedStage {
    pub(super) source: Arc<[u8]>,
    pub(super) input: InputLimits,
    pub(super) structural: StructuralLimits,
    pub(super) schema: Schema,
    pub(super) supported: SupportedSpecifications<Id>,
    pub(super) specifications: SpecificationInput<Id>,
    pub(super) capability: ImplementationCapability,
    /// What entry admission counts of the file and of its value.
    pub(super) counts: InputCounts,
    /// The file's source identity, and its keys classified under the
    /// capability's bounds.
    fixture: FileFixture,
}

/// What entry admission hands structural admission: what the
/// project-profile assertion's admission left, which the profile
/// specification group's owner waits on, and the materialized value.
pub(super) struct Entered {
    pub(super) project_profile: Admitted<()>,
    pub(super) document: MaterializedDocument,
}

impl PreparedStage {
    /// The stages over `source` under `input` and `structural`, with `schema`
    /// and `capability`, or `None` when `input` does not admit the file.
    pub(super) fn new(
        source: Arc<[u8]>,
        (input, structural): (InputLimits, StructuralLimits),
        schema: Schema,
        capability: ImplementationCapability,
    ) -> Option<Self> {
        let counts = materialize_file(Arc::clone(&source), input)
            .ok()?
            .counts()?;
        Some(Self {
            fixture: FileFixture::new(capability.policy_comparable()),
            supported: evidence::supported()?,
            specifications: evidence::specifications(),
            source,
            input,
            structural,
            schema,
            capability,
            counts,
        })
    }

    /// The configuration file, as entry admission reads it.
    pub(super) fn file(&self) -> EntryFile<'_> {
        self.fixture.file(Arc::clone(&self.source))
    }

    /// The project-profile assertion's admission and entry admission over
    /// `file`, recording into `evaluation`: what structural admission takes,
    /// or `None` on a resolver defect or a file entry admission refused.
    pub(super) fn entered(
        &self,
        evaluation: &mut Evaluation,
        file: &EntryFile<'_>,
    ) -> Option<Entered> {
        let project_profile =
            admit_project_profile(evaluation, &self.supported, &self.specifications).ok()?;
        let paths = &self.capability.bootstrap_only().evidence_metadata;
        let document = admit_entry(evaluation, file, self.input, paths)
            .ok()?
            .ok()?;
        Some(Entered {
            project_profile: held(project_profile.as_ref()),
            document,
        })
    }

    /// Every stage up to structural admission over `file`, recording into
    /// `evaluation`: what profile selection takes, or `None` on a resolver
    /// defect or a file entry admission refused.
    pub(super) fn admitted(
        &self,
        evaluation: &mut Evaluation,
        file: &EntryFile<'_>,
    ) -> Option<Admission> {
        let entered = self.entered(evaluation, file)?;
        admit((
            evaluation,
            file,
            entered.document,
            &self.schema,
            self.structural,
            entered.project_profile,
        ))
        .ok()
    }

    /// One untimed invocation of the stage, retained as a timed one is, or
    /// `None` when the stages before it leave it nothing to admit.
    pub(super) fn resolve(&self) -> Option<Resolved> {
        let file = self.file();
        let mut evaluation = Evaluation::default();
        let entered = self.entered(&mut evaluation, &file)?;
        let result = admit((
            &mut evaluation,
            &file,
            entered.document,
            &self.schema,
            self.structural,
            entered.project_profile,
        ));
        Some(Resolved { evaluation, result })
    }
}

/// Structural admission over `document`, observed through `entry`: what
/// every timed invocation runs.
pub(super) fn admit(
    (evaluation, entry, document, schema, limits, project_profile): (
        &mut Evaluation,
        &dyn ConfigurationEntry,
        MaterializedDocument,
        &Schema,
        StructuralLimits,
        Admitted<()>,
    ),
) -> Result<Admission, StructuralInvariant> {
    admit_structure(evaluation, entry, document, schema, limits, project_profile)
}

/// The evaluation the stage recorded into, after what the stages before it
/// recorded, and what the stage left: its complete ordinary output.
pub(super) struct Resolved {
    pub(super) evaluation: Evaluation,
    pub(super) result: Result<Admission, StructuralInvariant>,
}

impl Resolved {
    /// The kind of the stage's result: the whole root admitted, or some
    /// check blocked or left not evaluated. `None` for a resolver defect.
    pub(super) fn kind(&self) -> Option<ExpectedKind> {
        let admission = self.result.as_ref().ok()?;
        Some(
            if admission.analysis.is_ok() && whole(&self.evaluation).is_ok() {
                ExpectedKind::StructuralComplete
            } else {
                ExpectedKind::StructuralBlocked
            },
        )
    }

    /// The analysis the stage admitted whole: the completely admitted value
    /// authoring-model construction takes. `None` when the stage admitted
    /// less, or found a defect.
    pub(super) fn into_whole(self) -> Option<Analysis> {
        if self.kind()? != ExpectedKind::StructuralComplete {
            return None;
        }
        self.result.ok()?.analysis.ok()
    }
}

/// A resolver defect is no blocked result: the case fails rather than
/// completing as an expected one. The stage records nothing past its own
/// phase. Logical work uses this screen.
pub(super) fn require_observable(resolved: &Resolved) -> Result<&Admission, OutputFailure> {
    let own = resolved
        .evaluation
        .statuses()
        .all(|(unit, _)| unit.phase <= Phase::StructuralAdmission);
    match &resolved.result {
        Ok(admission) if own => Ok(admission),
        _ => Err(OutputFailure::AdmissionInvariant),
    }
}

const fn unframed(_: Unframed) -> OutputFailure {
    OutputFailure::AdmissionInvariant
}

/// The shared domain is what the stage decided: every unit it recorded with
/// its status, its Findings with their payloads, the analysis's own shared
/// observation or the causes of its absence, and what each candidate left
/// at its value, named by the value's rank in the document's canonical
/// preorder. The entry domain is where it looked: the analysis's source
/// observation, and every Finding Occurrence candidate with its Evidence, so
/// reordering the file's members changes the entry domain alone.
pub(super) fn observe(resolved: &Resolved) -> Result<Observation, OutputFailure> {
    let admission = require_observable(resolved)?;
    let evaluation = &resolved.evaluation;
    let mut shared = Frame::new("structural-admission-result");
    let mut entry = Frame::new("structural-admission-entry");
    records::decided(&mut shared, evaluation, Phase::StructuralAdmission).map_err(unframed)?;
    match &admission.analysis {
        Ok(analysis) => {
            let observation = analysis.benchmark_observation();
            shared.uint(0);
            shared.digest(observation.shared);
            entry.digest(observation.entry.ok_or(OutputFailure::AdmissionInvariant)?);
            values(&mut shared, analysis, &admission.values).map_err(unframed)?;
        }
        Err(why) => {
            // Without the analysis's candidates nothing is left at a value.
            if admission.values.benchmark_rejected().next().is_some() {
                return Err(OutputFailure::AdmissionInvariant);
            }
            shared.uint(1);
            records::causes(&mut shared, why).map_err(unframed)?;
        }
    }
    records::observed(&mut entry, evaluation, Phase::StructuralAdmission).map_err(unframed)?;
    Ok(Observation {
        shared: shared.finish(),
        entry: Some(entry.finish()),
    })
}

/// What each candidate that did not pass left: at a value, at the value of
/// an entry whose key it checked, or at an object lacking a member, by the
/// member's name; each named by the value's rank in the document's
/// canonical preorder, and in that order.
fn values(
    frame: &mut Frame,
    analysis: &Analysis,
    values: &ValueAdmissions,
) -> Result<(), Unframed> {
    let order = analysis.benchmark_document_order();
    let ranked = values
        .benchmark_rejected()
        .map(|(value, looked, why)| {
            let rank = order.get(&value).copied().ok_or(Unframed)?;
            Ok(((rank, looked), why))
        })
        .collect::<Result<BTreeMap<(u64, Looked<'_>), &Causes>, Unframed>>()?;
    frame.uint(u64::try_from(ranked.len()).unwrap_or(u64::MAX));
    for ((rank, looked), why) in ranked {
        frame.uint(rank);
        place(frame, looked);
        records::causes(frame, why)?;
    }
    Ok(())
}

/// How a candidate looked where its value's rank names: at the value, at
/// the key of the entry the value belongs to, or at the object for the
/// member it lacks, by the member's name.
fn place(frame: &mut Frame, looked: Looked<'_>) {
    match looked {
        Looked::Value => frame.uint(0),
        Looked::Key => frame.uint(1),
        Looked::Missing(name) => {
            frame.uint(2);
            frame.text(name);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;
    use crate::benchmark::cases::prepare::prepare;
    use crate::benchmark::cases::{declarations, Recipe};
    use crate::benchmark::operation::{Operation, Prepared};
    use crate::structural::selection::SelectorInput;

    /// The stages of the declared structural admission case over `recipe`.
    fn stage(recipe: Recipe) -> PreparedStage {
        let declaration = declarations()
            .into_iter()
            .find(|case| {
                case.operation == Operation::StructuralAnalysis
                    && case.fixture == recipe
                    && case.limit.is_none()
            })
            .unwrap();
        let Prepared::Structural(prepared) = prepare(&declaration).unwrap().prepared else {
            unreachable!()
        };
        *prepared
    }

    /// The causes structural admission leaves when the root has no
    /// `schemaVersion`.
    fn unselected() -> Causes {
        let resolved = stage(Recipe::MissingVersion).resolve().unwrap();
        resolved.result.ok().unwrap().analysis.err().unwrap()
    }

    /// Each repetition admits a value of its own into an evaluation that
    /// holds only what the stages before it recorded, so two repetitions
    /// leave one result.
    #[test]
    fn each_repetition_admits_its_own_value_after_the_stages_before_it() {
        let prepared = stage(Recipe::Minimal);
        let first = prepared.resolve().unwrap();
        let phases = first
            .evaluation
            .statuses()
            .map(|(unit, _)| unit.phase)
            .collect::<BTreeSet<_>>();
        assert_eq!(
            phases,
            BTreeSet::from([
                Phase::ResolverBootstrapAdmission,
                Phase::EntryAdmission,
                Phase::StructuralAdmission,
            ])
        );
        let second = prepared.resolve().unwrap();
        assert_eq!(first.evaluation, second.evaluation);
        assert_eq!(observe(&first).unwrap(), observe(&second).unwrap());
    }

    /// Only a root the stage admitted whole hands on the analysis
    /// authoring-model construction takes. The schema selection's checks
    /// hold the analysis back; a sibling's Findings leave it, short of the
    /// whole root.
    #[test]
    fn only_a_root_admitted_whole_hands_on_its_analysis() {
        let complete = stage(Recipe::Minimal).resolve().unwrap();
        assert_eq!(complete.kind(), Some(ExpectedKind::StructuralComplete));
        assert!(complete.into_whole().unwrap().is_complete());
        let missing = stage(Recipe::MissingVersion).resolve().unwrap();
        assert!(missing.result.as_ref().unwrap().analysis.is_err());
        assert_eq!(missing.kind(), Some(ExpectedKind::StructuralBlocked));
        assert!(missing.into_whole().is_none());
        let sibling = stage(Recipe::InvalidSibling).resolve().unwrap();
        assert!(sibling.result.as_ref().unwrap().analysis.is_ok());
        assert_eq!(sibling.kind(), Some(ExpectedKind::StructuralBlocked));
        assert!(sibling.into_whole().is_none());
    }

    /// Each authoring-model construction case starts from the analysis
    /// structural admission admitted whole over the same file: the
    /// completely admitted value, not an analysis no stage admitted.
    #[test]
    fn authoring_construction_starts_from_the_analysis_admitted_whole() {
        let authoring = declarations()
            .into_iter()
            .filter(|case| case.operation == Operation::AuthoringConstruction)
            .collect::<Vec<_>>();
        assert_eq!(authoring.len(), 6);
        for declaration in authoring {
            let Prepared::Authoring(analysis) = prepare(&declaration).unwrap().prepared else {
                unreachable!()
            };
            let admitted = stage(declaration.fixture).resolve().unwrap();
            let admitted = admitted.into_whole().unwrap();
            assert_eq!(
                analysis.benchmark_observation(),
                admitted.benchmark_observation(),
                "{:?}",
                declaration.fixture
            );
        }
    }

    /// Reordering the file's members changes where the stage looked, not
    /// what it decided.
    #[test]
    fn member_order_changes_only_the_entry_domain() {
        let first = observe(&stage(Recipe::Minimal).resolve().unwrap()).unwrap();
        let second = observe(&stage(Recipe::ReversedMembers).resolve().unwrap()).unwrap();
        assert_eq!(first.shared, second.shared);
        assert_ne!(first.entry, second.entry);
    }

    /// The checksum covers each part of the stage's result: what it
    /// recorded in the evaluation, the analysis or the causes of its
    /// absence, and what each candidate left at its value.
    #[test]
    fn the_checksum_covers_the_records_the_analysis_and_each_value() {
        let sibling = stage(Recipe::InvalidSibling);
        let baseline = observe(&sibling.resolve().unwrap()).unwrap();
        let mut records = sibling.resolve().unwrap();
        records.evaluation = stage(Recipe::Minimal).resolve().unwrap().evaluation;
        let mut values = sibling.resolve().unwrap();
        values.result.as_mut().unwrap().values = ValueAdmissions::default();
        let mut analysis = sibling.resolve().unwrap();
        let admission = analysis.result.as_mut().unwrap();
        admission.analysis = Err(unselected());
        admission.values = ValueAdmissions::default();
        for changed in [records, values, analysis] {
            assert_ne!(observe(&changed).unwrap().shared, baseline.shared);
        }
    }

    /// A resolver defect, a unit past the stage's phase, or a value left
    /// without the analysis whose candidate left it fails the case.
    #[test]
    fn a_defect_or_a_record_past_the_stage_fails_the_case() {
        let prepared = stage(Recipe::Minimal);
        let mut defect = prepared.resolve().unwrap();
        defect.result = Err(StructuralInvariant::UnreportedFailure);
        assert_eq!(
            observe(&defect).err(),
            Some(OutputFailure::AdmissionInvariant)
        );
        assert_eq!(defect.kind(), None);
        let mut later = prepared.resolve().unwrap();
        let file = prepared.file();
        let analysis = later.result.as_ref().unwrap().analysis.as_ref().ok();
        let selector = SelectorInput::absent(prepared.structural.max_profile_id_bytes);
        crate::resolver::profile_selection::select_profile(
            &mut later.evaluation,
            &file,
            analysis,
            &selector,
            prepared.structural,
        )
        .unwrap()
        .unwrap();
        assert_eq!(
            observe(&later).err(),
            Some(OutputFailure::AdmissionInvariant)
        );
        let mut orphaned = stage(Recipe::InvalidSibling).resolve().unwrap();
        orphaned.result.as_mut().unwrap().analysis = Err(unselected());
        assert_eq!(
            observe(&orphaned).err(),
            Some(OutputFailure::AdmissionInvariant)
        );
    }

    /// Each way a candidate looked is framed apart: at a value, at the key
    /// of an entry, and at an object for each member it lacks.
    #[test]
    fn each_way_a_candidate_looked_is_framed_apart() {
        let framed = |looked| {
            let mut frame = Frame::new("structural-admission-test");
            place(&mut frame, looked);
            frame.finish()
        };
        let digests = [
            Looked::Value,
            Looked::Key,
            Looked::Missing("profile"),
            Looked::Missing("locales"),
        ]
        .map(framed);
        for (index, digest) in digests.iter().enumerate() {
            assert!(!digests[index + 1..].contains(digest), "{index}");
        }
    }
}
