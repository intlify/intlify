// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! What one resolver stage records in the evaluation an invocation hands it,
//! as the stage's semantic checksum frames it. What the stage decided: every
//! unit of its phase, by the phase, the subject kind, the projected logical
//! subject, and the registry ID of the check, with its status and, when not
//! evaluated, its causes; and every Finding of the phase with its payload.
//! Apart, since each names where its unit looked, every Finding Occurrence
//! candidate of the phase with the Evidence it was observed through, under
//! the tokens the candidates' redacted components take together, and every
//! Finding Key of the phase found through nothing. The records of another
//! phase, such as those of the stages run before the start mark, enter
//! neither.

use crate::construction::registry::check::{check_id, kind_id};
use crate::resolver::evaluation::{
    Actual, Admitted, Causes, Details, Evaluation, IssueKey, Phase, Status, Suggestion, Unit,
};
use crate::resolver::evidence::EvidenceProjection;
use crate::resolver::evidence_token::EvidenceTokens;
use crate::resolver::occurrence::OccurrenceCandidate;
use crate::resolver::token::{projected, Sha256, Specification};

use super::evidence::ACTIVE;
use super::observation::Frame;

/// What a frame could not hold: a resolver defect, such as a unit whose
/// subject kind runs no such check, or a payload none of these stages
/// reports.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Unframed;

/// The Profile Specification the stage's Evidence tokens belong to: the one
/// the benchmark's invocations run under.
const SPECIFICATION: Specification<'static> = Specification {
    identity: ACTIVE.identity,
    revision: ACTIVE.revision,
};

fn count(value: usize) -> u64 {
    u64::try_from(value).unwrap_or(u64::MAX)
}

/// `unit`: its phase, its subject kind, its projected logical subject, and
/// its check's registry ID.
pub(super) fn unit(frame: &mut Frame, unit: &Unit) -> Result<(), Unframed> {
    let kind = unit.subject.kind();
    frame.text(unit.phase.id());
    frame.text(&kind_id(kind));
    frame.json(&projected(&unit.subject));
    frame.text(check_id(kind, unit.check).ok_or(Unframed)?);
    Ok(())
}

/// A Finding Key: its unit, its code, and its reason.
pub(super) fn issue(frame: &mut Frame, key: &IssueKey) -> Result<(), Unframed> {
    unit(frame, key.unit())?;
    frame.text(key.code().as_str());
    frame.flag(key.reason().is_some());
    if let Some(reason) = key.reason() {
        frame.text(reason.as_str());
    }
    Ok(())
}

/// Why a value is unavailable: the Finding Keys behind it, in their order.
pub(super) fn causes(frame: &mut Frame, causes: &Causes) -> Result<(), Unframed> {
    let keys = causes.keys().collect::<Vec<_>>();
    frame.uint(count(keys.len()));
    for key in keys {
        issue(frame, key)?;
    }
    Ok(())
}

/// A value a stage established, framed by `present`, or the causes of its
/// absence.
pub(super) fn admitted<T>(
    frame: &mut Frame,
    value: &Admitted<T>,
    present: impl FnOnce(&mut Frame, &T) -> Result<(), Unframed>,
) -> Result<(), Unframed> {
    match value {
        Ok(value) => {
            frame.uint(0);
            present(frame, value)
        }
        Err(why) => {
            frame.uint(1);
            causes(frame, why)
        }
    }
}

/// What the stage of `phase` decided in `evaluation`: every unit of the
/// phase with its status, then every Finding of the phase with its payload.
pub(super) fn decided(
    frame: &mut Frame,
    evaluation: &Evaluation,
    phase: Phase,
) -> Result<(), Unframed> {
    let statuses = evaluation
        .statuses()
        .filter(|(recorded, _)| recorded.phase == phase)
        .collect::<Vec<_>>();
    frame.uint(count(statuses.len()));
    for (recorded, status) in statuses {
        unit(frame, recorded)?;
        match status {
            Status::Evaluated => frame.uint(0),
            Status::NotEvaluated(why) => {
                frame.uint(1);
                causes(frame, why)?;
            }
        }
    }
    let findings = evaluation
        .findings()
        .into_iter()
        .filter(|finding| finding.key.unit().phase == phase)
        .collect::<Vec<_>>();
    frame.uint(count(findings.len()));
    for finding in findings {
        issue(frame, finding.key)?;
        details(frame, finding.details)?;
        match finding.suggestion {
            None => frame.uint(0),
            Some(Suggestion::CanonicalLocaleReplacement(locale)) => {
                frame.uint(1);
                frame.text(locale.as_str());
            }
        }
    }
    Ok(())
}

/// A blocking Finding's details: none, or the bound it exceeded with the
/// bound's value and the exact total or the smallest first-over witness.
fn details(frame: &mut Frame, details: Option<&Details>) -> Result<(), Unframed> {
    match details {
        None => frame.uint(0),
        Some(Details::Limit(exceeded)) => {
            frame.uint(1);
            frame.text(exceeded.bound.group.path());
            frame.text(exceeded.bound.name);
            frame.uint(exceeded.limit.get());
            match exceeded.actual {
                Actual::Exact(value) => {
                    frame.uint(0);
                    frame.uint(value);
                }
                Actual::AtLeast(value) => {
                    frame.uint(1);
                    frame.uint(value);
                }
            }
        }
        Some(Details::Shortfall(_) | Details::BootstrapLimit(_) | Details::Exhausted(_)) => {
            return Err(Unframed);
        }
    }
    Ok(())
}

/// A candidate's primary Evidence, then its related Evidence.
fn records(candidate: &OccurrenceCandidate) -> impl Iterator<Item = &EvidenceProjection> {
    std::iter::once(&candidate.primary).chain(&candidate.related)
}

/// Where the stage of `phase` looked in `evaluation`: every Finding
/// Occurrence candidate of the phase, in the order its unit ran, with its
/// primary and related Evidence, then every Finding Key of the phase that a
/// candidate found through nothing.
pub(super) fn observed(
    frame: &mut Frame,
    evaluation: &Evaluation,
    phase: Phase,
) -> Result<(), Unframed> {
    let candidates = evaluation
        .occurrence_candidates()
        .iter()
        .filter(|candidate| candidate.finding.unit().phase == phase)
        .collect::<Vec<_>>();
    // One component keeps one token in every record, as the invocation's
    // Evidence assigns them.
    let tokens = EvidenceTokens::assign(
        SPECIFICATION,
        candidates
            .iter()
            .flat_map(|candidate| records(candidate))
            .flat_map(EvidenceProjection::redacted),
        &Sha256,
    );
    frame.uint(count(candidates.len()));
    for candidate in candidates {
        issue(frame, &candidate.finding)?;
        frame.uint(count(candidate.related.len()));
        for record in records(candidate) {
            let retained = record.retained(SPECIFICATION, &tokens).ok_or(Unframed)?;
            frame.json(&retained.view());
        }
    }
    let unobserved = evaluation
        .unobserved()
        .iter()
        .filter(|key| key.unit().phase == phase)
        .collect::<Vec<_>>();
    frame.uint(count(unobserved.len()));
    for key in unobserved {
        issue(frame, key)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::benchmark::cases::prepare::prepare;
    use crate::benchmark::cases::{declarations, Recipe, Selector};
    use crate::benchmark::observation::Digest;
    use crate::benchmark::operation::{Operation, Prepared};
    use crate::resolver::evaluation::{Blocking, Check, Code, Subject};
    use crate::resolver::profile_selection::selector;

    type Framer = fn(&mut Frame, &Evaluation, Phase) -> Result<(), Unframed>;

    /// The prepared case of `operation` over `recipe` with `selector`.
    fn prepared(operation: Operation, recipe: Recipe, selector: Selector) -> Prepared {
        let declaration = declarations()
            .into_iter()
            .find(|case| {
                case.operation == operation
                    && case.fixture == recipe
                    && case.selector == selector
                    && case.limit.is_none()
            })
            .unwrap();
        prepare(&declaration).unwrap().prepared
    }

    /// What every stage up to profile selection recorded over `recipe` with
    /// `selector`.
    fn selected(recipe: Recipe, selector: Selector) -> Evaluation {
        let Prepared::Select(prepared) = prepared(Operation::ProfileSelection, recipe, selector)
        else {
            unreachable!()
        };
        prepared.resolve().unwrap().evaluation
    }

    fn framed(evaluation: &Evaluation, phase: Phase, frame_with: Framer) -> Digest {
        let mut frame = Frame::new("stage-records-test");
        frame_with(&mut frame, evaluation, phase).unwrap();
        frame.finish()
    }

    /// A stage's frames hold its own phase's records alone: the stage after
    /// it, recorded into the same evaluation, leaves them as they were.
    #[test]
    fn a_later_stages_records_never_enter_an_earlier_stages_frames() {
        let selected = selected(Recipe::InvalidSibling, Selector::App);
        let Prepared::Structural(admission) = prepared(
            Operation::StructuralAnalysis,
            Recipe::InvalidSibling,
            Selector::Absent,
        ) else {
            unreachable!()
        };
        let admitted = admission.resolve().unwrap().evaluation;
        for frame_with in [decided as Framer, observed] {
            assert_eq!(
                framed(&selected, Phase::StructuralAdmission, frame_with),
                framed(&admitted, Phase::StructuralAdmission, frame_with)
            );
        }
        // Profile selection selected the declaration, so it recorded units
        // and found nothing.
        assert_ne!(
            framed(&selected, Phase::ProfileSelection, decided),
            framed(&admitted, Phase::ProfileSelection, decided)
        );
    }

    /// What a stage decided and where it looked are both framed: selectors
    /// different checks reject differ in each.
    #[test]
    fn what_each_check_found_and_where_it_looked_are_framed() {
        let phase = Phase::ProfileSelection;
        let unknown = selected(Recipe::Minimal, Selector::Unknown);
        let invalid = selected(Recipe::Minimal, Selector::InvalidSyntax);
        let over = selected(Recipe::Minimal, Selector::FirstOverByteLimit);
        for frame_with in [decided as Framer, observed] {
            let digests = [&unknown, &invalid, &over].map(|each| framed(each, phase, frame_with));
            assert_ne!(digests[0], digests[1]);
            assert_ne!(digests[1], digests[2]);
            assert_ne!(digests[0], digests[2]);
        }
    }

    /// A unit whose subject kind runs no such check has no registry ID, so
    /// it is a defect rather than a unit framed without its check.
    #[test]
    fn a_check_its_kind_does_not_run_is_unframed() {
        let mut frame = Frame::new("stage-records-test");
        let outside = Unit {
            phase: Phase::StructuralAdmission,
            subject: Subject::SchemaSelection,
            check: Check::WithinBound,
        };
        assert_eq!(unit(&mut frame, &outside), Err(Unframed));
        let own = Unit {
            check: Check::ObjectRoot,
            ..outside
        };
        assert_eq!(unit(&mut frame, &own), Ok(()));
    }

    /// A Finding Key the stage found through nothing is framed where it
    /// looked, though every check of these stages observes what it finds:
    /// here a selector check is made to find its key without its input.
    #[test]
    fn a_key_found_through_nothing_is_framed_where_the_stage_looked() {
        let phase = Phase::ProfileSelection;
        let mut found = Evaluation::fabricated();
        let _ = found
            .check(selector(Check::RequiredSelector), Ok(()), |()| {
                Err::<(), _>(Blocking {
                    code: Code::SelectorRequired,
                    reason: None,
                    details: None,
                })
            })
            .unwrap();
        assert_eq!(found.unobserved().len(), 1);
        assert!(found.occurrence_candidates().is_empty());
        assert_ne!(
            framed(&found, phase, observed),
            framed(&Evaluation::default(), phase, observed)
        );
    }
}
