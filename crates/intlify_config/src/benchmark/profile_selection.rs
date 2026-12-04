// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! Profile selection as an invocation runs it, over what structural
//! admission admitted: the declarations' count and each declared Profile
//! ID under the capability's bounds, the selector's checks, each with its
//! Findings, and the provisional selection of the one declaration they
//! select, recorded into the evaluation the invocation hands the stage.
//!
//! Before the start mark, every stage before it runs on an evaluation of
//! the repetition's own, as for structural admission, so that the stage
//! reads what structural admission recorded there. Neither the result nor
//! its observation is a Profile or a shared artifact.

use crate::references::PolicyReference;
use crate::resolver::entry::ConfigurationEntry;
use crate::resolver::evaluation::{Admitted, Evaluation, Phase, Subject};
use crate::resolver::profile_selection::{
    select_profile, ProfileSelectionInvariant, SelectionSubject,
};
use crate::structural::selection::{ProvisionalSelection, SelectorInput};
use crate::structural::StructuralLimits;

use super::cases::ExpectedKind;
use super::observation::{Frame, Observation};
use super::operation::{Analysis, OutputFailure};
use super::stage_records::{self as records, Unframed};
use super::structural_admission::{Admission, PreparedStage};

/// The declaration profile selection provisionally selects, or the causes
/// of its absence.
pub(super) type Selected = Admitted<ProvisionalSelection<PolicyReference>>;

/// A case's stages up to structural admission, and the selector its
/// profile selection applies.
pub(super) struct PreparedSelection {
    pub(super) stage: PreparedStage,
    pub(super) selector: SelectorInput,
}

impl PreparedSelection {
    /// One untimed invocation of the stage, retained as a timed one is, or
    /// `None` when the stages before it leave it nothing to read.
    pub(super) fn resolve(&self) -> Option<Resolved> {
        let file = self.stage.file();
        let mut evaluation = Evaluation::default();
        let structure = self.stage.admitted(&mut evaluation, &file)?;
        let result = select((
            &mut evaluation,
            &file,
            structure.analysis.as_ref().ok(),
            &self.selector,
            self.stage.structural,
        ));
        Some(Resolved {
            evaluation,
            structure,
            result,
        })
    }
}

/// Profile selection over `analysis`, what structural admission admitted
/// in `entry`, if anything: what every timed invocation runs.
pub(super) fn select(
    (evaluation, entry, analysis, selector, limits): (
        &mut Evaluation,
        &dyn ConfigurationEntry,
        Option<&Analysis>,
        &SelectorInput,
        StructuralLimits,
    ),
) -> Result<Selected, ProfileSelectionInvariant> {
    select_profile(evaluation, entry, analysis, selector, limits)
}

/// The evaluation the stage recorded into, after what the stages before it
/// recorded, what structural admission left it, and what it selected: its
/// complete ordinary output, beside the input it read.
pub(super) struct Resolved {
    pub(super) evaluation: Evaluation,
    pub(super) structure: Admission,
    pub(super) result: Result<Selected, ProfileSelectionInvariant>,
}

impl Resolved {
    /// The kind of the stage's result: a declaration selected, the selector
    /// rejected by one of its own checks, or neither, with the stage short of
    /// what it reads. `None` for a resolver defect.
    pub(super) fn kind(&self) -> Option<ExpectedKind> {
        let rejected = |key: &crate::resolver::evaluation::IssueKey| {
            matches!(
                key.unit().subject,
                Subject::Selection(SelectionSubject::Selector)
            )
        };
        Some(match self.result.as_ref().ok()? {
            Ok(_) => ExpectedKind::Selected,
            Err(why) if why.keys().any(rejected) => ExpectedKind::SelectionRejected,
            Err(_) => ExpectedKind::SelectionUnavailable,
        })
    }
}

/// A resolver defect is no blocked result: the case fails rather than
/// completing as an expected one. The stage records nothing past its own
/// phase. Logical work uses this screen.
pub(super) fn require_observable(resolved: &Resolved) -> Result<&Selected, OutputFailure> {
    let own = resolved
        .evaluation
        .statuses()
        .all(|(unit, _)| unit.phase <= Phase::ProfileSelection);
    match &resolved.result {
        Ok(selected) if own => Ok(selected),
        _ => Err(OutputFailure::SelectionInvariant),
    }
}

const fn unframed(_: Unframed) -> OutputFailure {
    OutputFailure::SelectionInvariant
}

/// The shared domain is what the stage decided: every unit it recorded with
/// its status, its Findings with their payloads, and the selected
/// declaration's Profile ID and `resourceLimits` reference, or the causes of
/// no selection. The entry domain is where it looked: the selected
/// declaration's key, and every Finding Occurrence candidate with its
/// Evidence. A selector the checks reject enters neither by its content: its
/// Evidence keeps only its type and its length.
pub(super) fn observe(resolved: &Resolved) -> Result<Observation, OutputFailure> {
    let selected = require_observable(resolved)?;
    let evaluation = &resolved.evaluation;
    let mut shared = Frame::new("profile-selection-result");
    let mut entry = Frame::new("profile-selection-entry");
    records::decided(&mut shared, evaluation, Phase::ProfileSelection).map_err(unframed)?;
    let reference = match selected {
        Ok(selection) => Some(
            serde_json::to_value(selection.resource_limits())
                .map_err(|_| OutputFailure::ObservationEncoding)?,
        ),
        Err(_) => None,
    };
    records::admitted(&mut shared, selected, |frame, selection| {
        frame.text(selection.id().as_str());
        frame.json(reference.as_ref().ok_or(Unframed)?);
        Ok(())
    })
    .map_err(unframed)?;
    entry.flag(selected.is_ok());
    if let Ok(selection) = selected {
        entry.locus(selection.declaration_key());
    }
    records::observed(&mut entry, evaluation, Phase::ProfileSelection).map_err(unframed)?;
    Ok(Observation {
        shared: shared.finish(),
        entry: Some(entry.finish()),
    })
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;
    use crate::benchmark::cases::prepare::prepare;
    use crate::benchmark::cases::{declarations, Recipe, Selector};
    use crate::benchmark::operation::{Operation, Prepared};
    use crate::resolver::dependency::{own, SemanticGroup};
    use crate::resolver::evaluation::Status;

    /// The declared profile selection case over `recipe` with `selector`.
    fn selection(recipe: Recipe, selector: Selector) -> PreparedSelection {
        let declaration = declarations()
            .into_iter()
            .find(|case| {
                case.operation == Operation::ProfileSelection
                    && case.fixture == recipe
                    && case.selector == selector
                    && case.limit.is_none()
            })
            .unwrap();
        let Prepared::Select(prepared) = prepare(&declaration).unwrap().prepared else {
            unreachable!()
        };
        *prepared
    }

    /// Each repetition runs every stage before profile selection on an
    /// evaluation of its own, so the stage reads what structural admission
    /// recorded there and adds only its own units.
    #[test]
    fn the_stage_runs_after_every_stage_before_it_on_its_own_evaluation() {
        let prepared = selection(Recipe::Minimal, Selector::App);
        let resolved = prepared.resolve().unwrap();
        let phases = resolved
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
                Phase::ProfileSelection,
            ])
        );
        assert!(resolved
            .evaluation
            .statuses()
            .all(|(_, status)| *status == Status::Evaluated));
        let again = prepared.resolve().unwrap();
        assert_eq!(resolved.evaluation, again.evaluation);
        assert_eq!(observe(&resolved).unwrap(), observe(&again).unwrap());
    }

    /// A Finding of one of the selector's own checks rejects it; a Finding
    /// of structural admission, or of a declaration's bound, leaves the stage
    /// short of what it reads.
    #[test]
    fn a_selector_finding_rejects_and_any_other_leaves_the_selection_unavailable() {
        for (recipe, selector, kind) in [
            (Recipe::Minimal, Selector::App, ExpectedKind::Selected),
            (Recipe::Minimal, Selector::Absent, ExpectedKind::Selected),
            (
                Recipe::ManyProfiles,
                Selector::Absent,
                ExpectedKind::SelectionRejected,
            ),
            (
                Recipe::Minimal,
                Selector::FirstOverByteLimit,
                ExpectedKind::SelectionRejected,
            ),
            (
                Recipe::MissingVersion,
                Selector::App,
                ExpectedKind::SelectionUnavailable,
            ),
            (
                Recipe::InvalidResourceReference,
                Selector::App,
                ExpectedKind::SelectionUnavailable,
            ),
        ] {
            let resolved = selection(recipe, selector).resolve().unwrap();
            assert_eq!(resolved.kind(), Some(kind), "{recipe:?} {selector:?}");
        }
    }

    /// Two selectors the checks reject alike leave one result kind, but
    /// what each check found tells their checksums apart.
    #[test]
    fn the_checksum_covers_what_each_check_found() {
        let unknown = selection(Recipe::Minimal, Selector::Unknown)
            .resolve()
            .unwrap();
        let invalid = selection(Recipe::Minimal, Selector::InvalidSyntax)
            .resolve()
            .unwrap();
        assert_eq!(unknown.kind(), invalid.kind());
        let baseline = observe(&unknown).unwrap();
        assert_ne!(observe(&invalid).unwrap().shared, baseline.shared);
        let mut records = selection(Recipe::Minimal, Selector::Unknown)
            .resolve()
            .unwrap();
        records.evaluation = invalid.evaluation;
        assert_ne!(observe(&records).unwrap().shared, baseline.shared);
    }

    /// A resolver defect, or a unit past the stage's phase, fails the case.
    #[test]
    fn a_defect_or_a_record_past_the_stage_fails_the_case() {
        let prepared = selection(Recipe::Minimal, Selector::App);
        let mut defect = prepared.resolve().unwrap();
        defect.result = Err(ProfileSelectionInvariant::UnreportedFailure);
        assert_eq!(
            observe(&defect).err(),
            Some(OutputFailure::SelectionInvariant)
        );
        assert_eq!(defect.kind(), None);
        let mut later = prepared.resolve().unwrap();
        own(
            &mut later.evaluation,
            SemanticGroup::ProjectIdentity,
            Ok(()),
        )
        .unwrap();
        assert_eq!(
            observe(&later).err(),
            Some(OutputFailure::SelectionInvariant)
        );
    }
}
