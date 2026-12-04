// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

use crate::benchmark::operation::Analysis;
use crate::benchmark::profile_selection::{self, PreparedSelection};
use crate::benchmark::quantity::Quantity;
use crate::benchmark::structural_admission::{self, PreparedStage};
use crate::resolver::evaluation::{Actual, Evaluation, Phase, Status, Unit};
use crate::resolver::structural_admission::CAPABILITY;
use crate::structural::selection::SelectorByteObservation;

use super::{LogicalWork, UnavailableWork, WorkFailure, WorkKind, WorkStage, WorkValue};

fn count(value: usize) -> Result<u64, WorkFailure> {
    u64::try_from(value).map_err(|_| WorkFailure::UnrepresentableCounter)
}

/// What a stage recorded of its own phase: its units, those not evaluated,
/// their raw candidates, its Finding Keys, and its Finding Occurrence
/// candidates.
struct Recorded {
    units: u64,
    not_evaluated: u64,
    candidates: u64,
    blocking: u64,
    occurrences: u64,
}

impl Recorded {
    fn of(evaluation: &Evaluation, phase: Phase) -> Result<Self, WorkFailure> {
        let own = |unit: &Unit| unit.phase == phase;
        let statuses = || evaluation.statuses().filter(|(unit, _)| own(unit));
        Ok(Self {
            units: count(statuses().count())?,
            not_evaluated: count(
                statuses()
                    .filter(|(_, status)| matches!(status, Status::NotEvaluated(_)))
                    .count(),
            )?,
            candidates: count(
                evaluation
                    .candidates()
                    .filter(|(unit, _)| own(unit))
                    .count(),
            )?,
            blocking: count(evaluation.issues().filter(|key| own(key.unit())).count())?,
            occurrences: count(
                evaluation
                    .occurrence_candidates()
                    .iter()
                    .filter(|candidate| own(candidate.finding.unit()))
                    .count(),
            )?,
        })
    }
}

/// The analysis's applicable keyword subjects as structural admission left
/// them: the analysis's own count, or, past the capability's bound, the
/// exact total the bound's Finding names; unavailable without a schema the
/// analysis ran under.
fn structural_units(resolved: &structural_admission::Resolved) -> Result<WorkValue, WorkFailure> {
    let admission = structural_admission::require_observable(resolved)
        .map_err(|_| WorkFailure::InvalidOrdinaryResult)?;
    if let Ok(analysis) = &admission.analysis {
        return analysis
            .structural_units()
            .map(WorkValue::exact)
            .ok_or(WorkFailure::InvalidOrdinaryResult);
    }
    let evaluation = &resolved.evaluation;
    let exceeded = evaluation
        .issues()
        .filter(|key| *key.unit() == CAPABILITY)
        .find_map(|key| evaluation.limit(key));
    Ok(match exceeded.map(|exceeded| exceeded.actual) {
        Some(Actual::Exact(value)) => WorkValue::exact(value),
        Some(Actual::AtLeast(value)) => WorkValue::AtLeast {
            value: Quantity::new(value),
        },
        None => WorkValue::Unavailable {
            reason: UnavailableWork::SchemaPrerequisiteUnavailable,
        },
    })
}

impl LogicalWork {
    /// Structural admission's work: what entry admission counted of the file
    /// and its value, which the stage takes; the analysis's applicable
    /// keyword subjects, which the capability's bound counts; and what the
    /// stage recorded.
    pub(super) fn structural_admission(
        &mut self,
        prepared: &PreparedStage,
        resolved: &structural_admission::Resolved,
    ) -> Result<(), WorkFailure> {
        let units = structural_units(resolved)?;
        self.input(prepared.counts, WorkStage::PreparedInput);
        self.set(
            WorkKind::StructuralAnalysisUnits,
            WorkStage::OperationResult,
            units,
        );
        let recorded = Recorded::of(&resolved.evaluation, Phase::StructuralAdmission)?;
        for (kind, value) in [
            (
                WorkKind::StructuralAdmissionSubjectOccurrences,
                recorded.candidates,
            ),
            (WorkKind::StructuralAdmissionEvaluationUnits, recorded.units),
            (
                WorkKind::StructuralAdmissionNotEvaluatedUnits,
                recorded.not_evaluated,
            ),
            (
                WorkKind::StructuralAdmissionBlockingIssues,
                recorded.blocking,
            ),
            (
                WorkKind::StructuralAdmissionFindingCandidates,
                recorded.occurrences,
            ),
        ] {
            self.set(kind, WorkStage::OperationResult, WorkValue::exact(value));
        }
        Ok(())
    }

    /// Profile selection's work: what entry admission counted of the file
    /// and its value; the declarations and the longest declared Profile ID,
    /// which the stage counts under the capability's bounds, from what
    /// structural admission admitted; the selector's bytes; and what the
    /// stage recorded.
    pub(super) fn profile_selection(
        &mut self,
        prepared: &PreparedSelection,
        resolved: &profile_selection::Resolved,
    ) -> Result<(), WorkFailure> {
        profile_selection::require_observable(resolved)
            .map_err(|_| WorkFailure::InvalidOrdinaryResult)?;
        self.input(prepared.stage.counts, WorkStage::PreparedInput);
        let profiles = resolved
            .structure
            .analysis
            .as_ref()
            .ok()
            .and_then(Analysis::benchmark_profile_counts);
        for (kind, observation) in [
            (WorkKind::ProfileDeclarations, profiles.map(|value| value.0)),
            (
                WorkKind::MaximumDeclaredProfileIdBytes,
                profiles.map(|value| value.1),
            ),
        ] {
            self.set(
                kind,
                WorkStage::PreparedInput,
                observation.map_or(
                    WorkValue::Unavailable {
                        reason: UnavailableWork::ProfileContainerNotAdmitted,
                    },
                    WorkValue::exact,
                ),
            );
        }
        let (stage, observation) = match prepared.selector.benchmark_id_bytes() {
            SelectorByteObservation::NotApplicable => {
                (WorkStage::NotApplicable, WorkValue::NotApplicable {})
            }
            SelectorByteObservation::Exact(value) => {
                (WorkStage::PreparedInput, WorkValue::exact(value))
            }
            // Only the bound's first-over witness, never a rejected length.
            SelectorByteObservation::AtLeast(value) => (
                WorkStage::PreparedInput,
                WorkValue::AtLeast {
                    value: Quantity::new(value),
                },
            ),
        };
        self.set(WorkKind::SelectorIdBytes, stage, observation);
        let recorded = Recorded::of(&resolved.evaluation, Phase::ProfileSelection)?;
        for (kind, value) in [
            (WorkKind::ProfileSelectionEvaluationUnits, recorded.units),
            (
                WorkKind::ProfileSelectionNotEvaluatedUnits,
                recorded.not_evaluated,
            ),
            (WorkKind::ProfileSelectionBlockingIssues, recorded.blocking),
            (
                WorkKind::ProfileSelectionFindingCandidates,
                recorded.occurrences,
            ),
        ] {
            self.set(kind, WorkStage::OperationResult, WorkValue::exact(value));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use crate::benchmark::cases::prepare::prepare;
    use crate::benchmark::cases::{declarations, LimitEdge, LimitKind, Recipe, Selector};
    use crate::benchmark::operation::{Operation, Prepared};
    use crate::input_limits::Bound;
    use crate::resolver::evaluation::{
        Actual, Blocking, Check, LimitExceeded, Phase, Subject, Unit,
    };
    use crate::resolver::limits::{BoundId, Group};
    use crate::resolver::structural_admission::StructuralSubject;

    use super::super::{LogicalWork, UnavailableWork, WorkKind, WorkValue};

    /// The work of the declared case of `operation` over `recipe` with
    /// `selector`, at `limit` when one is given.
    fn work(
        operation: Operation,
        (recipe, selector): (Recipe, Selector),
        limit: Option<(LimitKind, LimitEdge)>,
    ) -> LogicalWork {
        let declaration = declarations()
            .into_iter()
            .find(|case| {
                case.operation == operation
                    && case.fixture == recipe
                    && case.selector == selector
                    && case.limit == limit
            })
            .unwrap();
        prepare(&declaration).unwrap().logical_work
    }

    fn value(work: &LogicalWork, kind: WorkKind) -> u64 {
        work.exact(kind).unwrap()
    }

    /// Structural admission counts its own units and candidates whatever it
    /// found, its Findings where it found them, and the analysis's subjects
    /// from the bound's Finding once the bound held the analysis back.
    #[test]
    fn structural_admission_counts_its_records_and_the_analysis_past_its_bound() {
        let stage = Operation::StructuralAnalysis;
        let complete = work(stage, (Recipe::Minimal, Selector::Absent), None);
        let dense = work(stage, (Recipe::DenseInvalid, Selector::Absent), None);
        assert_eq!(
            value(&complete, WorkKind::StructuralAdmissionBlockingIssues),
            0
        );
        assert_eq!(
            value(&complete, WorkKind::StructuralAdmissionFindingCandidates),
            0
        );
        assert_eq!(
            value(&complete, WorkKind::StructuralAdmissionNotEvaluatedUnits),
            0
        );
        assert!(value(&dense, WorkKind::StructuralAdmissionBlockingIssues) > 0);
        assert!(
            value(&dense, WorkKind::StructuralAdmissionFindingCandidates)
                >= value(&dense, WorkKind::StructuralAdmissionBlockingIssues)
        );
        // Each unit joins at least one candidate.
        for each in [&complete, &dense] {
            assert!(
                value(each, WorkKind::StructuralAdmissionSubjectOccurrences)
                    >= value(each, WorkKind::StructuralAdmissionEvaluationUnits)
            );
        }
        let units = value(&complete, WorkKind::StructuralAnalysisUnits);
        let edge = |edge| {
            work(
                stage,
                (Recipe::Minimal, Selector::Absent),
                Some((LimitKind::StructuralUnits, edge)),
            )
        };
        for edge in [edge(LimitEdge::Exact), edge(LimitEdge::FirstOver)] {
            assert_eq!(value(&edge, WorkKind::StructuralAnalysisUnits), units);
        }
        let unselected = work(stage, (Recipe::MissingVersion, Selector::Absent), None);
        assert_eq!(
            unselected.exact(WorkKind::StructuralAnalysisUnits),
            None,
            "no schema, no analysis"
        );
        assert!(unselected.facts.iter().any(|fact| {
            fact.kind == WorkKind::StructuralAnalysisUnits
                && fact.observation
                    == WorkValue::Unavailable {
                        reason: UnavailableWork::SchemaPrerequisiteUnavailable,
                    }
        }));
    }

    /// Profile selection counts the declarations from what structural
    /// admission admitted, and only its own records: a declaration past
    /// the bound is its one Finding, and a root structural admission held
    /// back leaves it none.
    #[test]
    fn profile_selection_counts_the_declarations_and_only_its_own_records() {
        let stage = Operation::ProfileSelection;
        let many = work(stage, (Recipe::ManyProfiles, Selector::App), None);
        assert_eq!(value(&many, WorkKind::ProfileDeclarations), 16);
        assert_eq!(value(&many, WorkKind::ProfileSelectionBlockingIssues), 0);
        let over = work(
            stage,
            (Recipe::TwoProfiles, Selector::App),
            Some((LimitKind::Profiles, LimitEdge::FirstOver)),
        );
        assert_eq!(value(&over, WorkKind::ProfileSelectionBlockingIssues), 1);
        assert_eq!(value(&over, WorkKind::ProfileSelectionFindingCandidates), 1);
        let unselected = work(stage, (Recipe::MissingVersion, Selector::App), None);
        assert_eq!(
            value(&unselected, WorkKind::ProfileSelectionBlockingIssues),
            0
        );
        assert!(value(&unselected, WorkKind::ProfileSelectionNotEvaluatedUnits) > 0);
        assert_eq!(unselected.exact(WorkKind::ProfileDeclarations), None);
    }

    /// Only the capability's bound counts the subjects of an analysis held
    /// back: one held back for want of a schema leaves them unavailable,
    /// whatever bound another unit's Finding beside it names.
    #[test]
    fn only_the_capabilitys_bound_counts_an_analysis_held_back() {
        let declaration = declarations()
            .into_iter()
            .find(|case| {
                case.operation == Operation::StructuralAnalysis
                    && case.fixture == Recipe::MissingVersion
                    && case.limit.is_none()
            })
            .unwrap();
        let Prepared::Structural(prepared) = prepare(&declaration).unwrap().prepared else {
            unreachable!()
        };
        let mut resolved = prepared.resolve().unwrap();
        let mut evaluation = std::mem::take(&mut resolved.evaluation).fabricating();
        let field = Unit {
            phase: Phase::StructuralAdmission,
            subject: Subject::Structural(StructuralSubject::root(&["profiles"])),
            check: Check::FieldValue,
        };
        let _ = evaluation
            .check(field, Ok(()), |()| {
                Err::<(), _>(Blocking::limit(LimitExceeded {
                    bound: BoundId {
                        group: Group::ConfigurationInput,
                        name: "maxNodes",
                    },
                    limit: Bound::new(1).unwrap(),
                    actual: Actual::Exact(2),
                }))
            })
            .unwrap();
        resolved.evaluation = evaluation;
        assert_eq!(
            super::structural_units(&resolved),
            Ok(WorkValue::Unavailable {
                reason: UnavailableWork::SchemaPrerequisiteUnavailable,
            })
        );
    }
}
