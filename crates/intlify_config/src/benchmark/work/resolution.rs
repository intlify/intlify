// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

use std::collections::BTreeMap;

use crate::benchmark::locale_canonicalization::{
    self as canonicalization, Answers, Declaration, Declared, PreparedSpellings,
};
use crate::benchmark::locale_resolution::{
    require_observable, Policies, PreparedLocales, Resolved,
};
use crate::resolver::evaluation::{Actual, Check, Status};
use crate::resolver::locales::unit;

use super::{LogicalWork, UnavailableWork, WorkFailure, WorkKind, WorkStage, WorkValue};

fn count(value: usize) -> Result<u64, WorkFailure> {
    u64::try_from(value).map_err(|_| WorkFailure::UnrepresentableCounter)
}

fn add(left: u64, right: u64) -> Result<u64, WorkFailure> {
    left.checked_add(right)
        .ok_or(WorkFailure::UnrepresentableCounter)
}

fn strings<'a>(mut values: impl Iterator<Item = &'a str>) -> Result<(u64, u64), WorkFailure> {
    values.try_fold((0, 0), |(occurrences, bytes), value| {
        Ok((add(occurrences, 1)?, add(bytes, count(value.len())?)?))
    })
}

impl LogicalWork {
    pub(super) fn locales(
        &mut self,
        prepared: &PreparedLocales,
        resolved: &Resolved,
    ) -> Result<(), WorkFailure> {
        let policies =
            require_observable(resolved).map_err(|_| WorkFailure::InvalidOrdinaryResult)?;
        let locales = &policies.locales;
        if prepared.fields().is_none() {
            return Err(WorkFailure::InvalidOrdinaryResult);
        }
        let declaration = prepared
            .config
            .profiles()
            .get(&prepared.selected)
            .ok_or(WorkFailure::InvalidOrdinaryResult)?;
        // Every spelling the occurrence bound counts, read from the
        // declaration itself rather than from the resolver under test. The
        // literal fallback candidates and the coverage selectors are counted,
        // but locale resolution leaves them to locale policy resolution.
        let declared = Declared::of(declaration);
        let (literals, selectors) = (declared.literals.len(), declared.selectors.len());
        let (occurrences, raw_bytes) = strings(
            declared
                .canonicalized
                .iter()
                .chain(&declared.literals)
                .chain(&declared.selectors)
                .copied(),
        )?;
        self.policies(prepared, policies, declaration, selectors)?;
        if locales.occurrence_total != Some(Actual::Exact(occurrences)) {
            return Err(WorkFailure::InvalidOrdinaryResult);
        }
        // A spelling reached Phase 7's provider when its subject's unit was
        // evaluated: none of them over the occurrence bound, every one Phase 7
        // spells within it, but a target's that the target bounds Phase 7
        // checks first hold back: every target's past the map's bound, and
        // a target's whose Target ID is past its bound.
        let evaluation = &resolved.evaluation;
        let canonicalized = count(
            locales
                .occurrences
                .iter()
                .filter(|occurrence| {
                    evaluation.status(&unit(occurrence.subject.clone(), Check::CanonicalLocale))
                        == Some(&Status::Evaluated)
                })
                .count(),
        )?;
        let grouping = &prepared.policy.limits().target_grouping;
        let targets = &declaration.target_profiles;
        let mapped = count(targets.len())? <= grouping.max_target_profiles.get();
        let mut withheld = 0;
        for (id, target) in targets.iter() {
            if !mapped || count(id.as_str().len())? > grouping.max_target_id_bytes.get() {
                withheld += target.requested_locales.as_slice().len()
                    + usize::from(target.default_requested_locale.as_option().is_some());
            }
        }
        if canonicalized != 0
            && Some(canonicalized)
                != occurrences.checked_sub(count(literals + selectors + withheld)?)
        {
            return Err(WorkFailure::InvalidOrdinaryResult);
        }
        for (kind, value) in [
            (WorkKind::LocalePolicyResolutionOccurrences, occurrences),
            (
                WorkKind::LocalePolicyResolutionRawIdentifierBytes,
                raw_bytes,
            ),
        ] {
            self.set(kind, WorkStage::PreparedInput, WorkValue::exact(value));
        }
        self.set(
            WorkKind::LocalePolicyResolutionCanonicalRequestedLocales,
            WorkStage::OperationResult,
            match locales.requested_set.complete() {
                Ok(set) => WorkValue::exact(count(set.as_slice().len())?),
                Err(_) => WorkValue::Unavailable {
                    reason: UnavailableWork::LocalePolicyResolutionRequestedNotResolved,
                },
            },
        );
        let not_evaluated = evaluation
            .statuses()
            .filter(|(_, status)| matches!(status, Status::NotEvaluated(_)))
            .count();
        for (kind, value) in [
            (
                WorkKind::LocalePolicyResolutionCanonicalizedOccurrences,
                canonicalized,
            ),
            (
                WorkKind::LocalePolicyResolutionEvaluationUnits,
                count(evaluation.statuses().count())?,
            ),
            (
                WorkKind::LocalePolicyResolutionNotEvaluatedUnits,
                count(not_evaluated)?,
            ),
            (
                WorkKind::LocalePolicyResolutionBlockingIssues,
                count(evaluation.issues().count())?,
            ),
            (
                WorkKind::LocalePolicyResolutionCorrections,
                count(evaluation.notices().count())?,
            ),
        ] {
            self.set(kind, WorkStage::OperationResult, WorkValue::exact(value));
        }
        Ok(())
    }

    /// Every spelling locale resolution hands its canonicalizer, whichever
    /// provider canonicalizes them: how many and their bytes, read from the
    /// declaration itself rather than from the resolver under test, which
    /// must have handed over exactly those, and how many canonical locales,
    /// of how many bytes, and how many corrections the sequence gave.
    pub(super) fn canonicalization(
        &mut self,
        prepared: &PreparedSpellings,
        answers: &Answers,
    ) -> Result<(), WorkFailure> {
        let answers = canonicalization::require_observable(answers)
            .map_err(|_| WorkFailure::InvalidOrdinaryResult)?;
        let declaration = prepared
            .declaration()
            .ok_or(WorkFailure::InvalidOrdinaryResult)?;
        let declared = Declared::of(declaration);
        if !declared.canonicalizes(&prepared.spellings) || answers.len() != prepared.spellings.len()
        {
            return Err(WorkFailure::InvalidOrdinaryResult);
        }
        let (occurrences, raw_bytes) = strings(declared.canonicalized.iter().copied())?;
        for (kind, value) in [
            (WorkKind::LocaleOccurrences, occurrences),
            (WorkKind::RawLocaleIdentifierBytes, raw_bytes),
        ] {
            self.set(kind, WorkStage::PreparedInput, WorkValue::exact(value));
        }
        let (mut canonical, mut canonical_bytes, mut corrections) = (0, 0, 0);
        for (locale, corrected) in answers.iter().filter_map(|answer| answer.as_ref().ok()) {
            canonical = add(canonical, 1)?;
            canonical_bytes = add(canonical_bytes, count(locale.as_str().len())?)?;
            corrections = add(corrections, u64::from(*corrected))?;
        }
        for (kind, value) in [
            (WorkKind::CanonicalLocaleIdentifierBytes, canonical_bytes),
            (WorkKind::RetainedCanonicalLocaleValues, canonical),
            (WorkKind::LocaleCorrectionSuggestions, corrections),
        ] {
            self.set(kind, WorkStage::OperationResult, WorkValue::exact(value));
        }
        Ok(())
    }

    /// Phase 8's eight bounds' counts: what the declaration submitted, read
    /// from it rather than from the resolver under test, and the decision
    /// table Phase 7's requested set spans with the vocabulary. A policy
    /// Phase 8 resolved holds every entry submitted, so its size must agree.
    fn policies(
        &mut self,
        prepared: &PreparedLocales,
        policies: &Policies,
        declaration: &Declaration,
        locale_items: usize,
    ) -> Result<(), WorkFailure> {
        let aliases = declaration
            .locale_negotiation
            .as_option()
            .and_then(|negotiation| negotiation.aliases.as_option())
            .map_or(0, BTreeMap::len);
        let fallback = declaration.message_fallback.as_option();
        let sources = fallback.map_or(0, BTreeMap::len);
        let longest = fallback
            .into_iter()
            .flatten()
            .map(|(_, candidates)| candidates.as_slice().len())
            .max()
            .unwrap_or(0);
        let rules = declaration
            .coverage
            .as_option()
            .and_then(|coverage| coverage.rules.as_option())
            .map_or(&[][..], Vec::as_slice);
        let surface_items: usize = rules
            .iter()
            .filter_map(|rule| rule.intent_surface_classes())
            .map(<[String]>::len)
            .sum();
        for (kind, value) in [
            (WorkKind::LocalePolicyResolutionNegotiationAliases, aliases),
            (WorkKind::LocalePolicyResolutionFallbackSources, sources),
            (
                WorkKind::LocalePolicyResolutionMaximumFallbackCandidates,
                longest,
            ),
            (WorkKind::LocalePolicyResolutionCoverageRules, rules.len()),
            (
                WorkKind::LocalePolicyResolutionCoverageLocaleSelectorItems,
                locale_items,
            ),
            (
                WorkKind::LocalePolicyResolutionCoverageSurfaceSelectorItems,
                surface_items,
            ),
        ] {
            self.set(
                kind,
                WorkStage::PreparedInput,
                WorkValue::exact(count(value)?),
            );
        }
        let cells = match policies.locales.requested_set.complete() {
            Ok(requested) => Some(
                requested
                    .as_slice()
                    .len()
                    .checked_mul(prepared.inputs.vocabulary.members().len())
                    .ok_or(WorkFailure::UnrepresentableCounter)?,
            ),
            Err(_) => None,
        };
        let table = |value: Option<usize>| -> Result<WorkValue, WorkFailure> {
            Ok(match value {
                Some(value) => WorkValue::exact(count(value)?),
                None => WorkValue::Unavailable {
                    reason: UnavailableWork::LocalePolicyResolutionRequestedNotResolved,
                },
            })
        };
        let comparisons = cells
            .map(|cells| {
                rules
                    .len()
                    .checked_mul(cells)
                    .ok_or(WorkFailure::UnrepresentableCounter)
            })
            .transpose()?;
        self.set(
            WorkKind::LocalePolicyResolutionCoverageDecisionCells,
            WorkStage::OperationResult,
            table(cells)?,
        );
        self.set(
            WorkKind::LocalePolicyResolutionCoverageRuleCellComparisons,
            WorkStage::OperationResult,
            table(comparisons)?,
        );
        if policies
            .negotiation
            .as_ref()
            .is_ok_and(|profile| profile.aliases().len() != aliases)
            || policies
                .fallback
                .as_ref()
                .is_ok_and(|policy| policy.sequences().len() != sources)
            || policies
                .coverage
                .as_ref()
                .is_ok_and(|policy| Some(policy.basis().len()) != cells)
        {
            return Err(WorkFailure::InvalidOrdinaryResult);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use crate::benchmark::cases::prepare::prepare;
    use crate::benchmark::cases::{
        declarations, Declaration, LocalePolicyResolutionRecipe, Recipe,
    };
    use crate::benchmark::operation::Output;
    use crate::resolver::evaluation::Actual;

    use super::super::{LogicalWork, WorkFailure};

    fn case(recipe: LocalePolicyResolutionRecipe) -> Declaration {
        declarations()
            .into_iter()
            .find(|case| {
                case.fixture == Recipe::LocalePolicyResolution(recipe) && case.limit.is_none()
            })
            .unwrap()
    }

    /// A policy Phase 8 resolved for another declaration holds other entries:
    /// its size disagrees with what this one declared.
    #[test]
    fn a_policy_resolved_for_another_declaration_is_no_workload_of_this_one() {
        let Output::LocalePolicyResolution(donor) =
            prepare(&case(LocalePolicyResolutionRecipe::Minimal))
                .unwrap()
                .output
        else {
            unreachable!()
        };
        let donor = donor.result.unwrap();
        for change in 0..3 {
            let mut candidate = prepare(&case(LocalePolicyResolutionRecipe::EveryRole)).unwrap();
            let Output::LocalePolicyResolution(resolved) = &mut candidate.output else {
                unreachable!()
            };
            let policies = resolved.result.as_mut().unwrap();
            match change {
                0 => policies.negotiation = donor.negotiation.clone(),
                1 => policies.fallback = donor.fallback.clone(),
                _ => policies.coverage = donor.coverage.clone(),
            }
            assert_eq!(
                LogicalWork::observe(&candidate.prepared, &candidate.output),
                Err(WorkFailure::InvalidOrdinaryResult),
                "change {change}"
            );
        }
    }

    /// A total or a canonicalization the declaration cannot account for is no
    /// workload of it.
    #[test]
    fn work_disagreeing_with_the_declaration_is_rejected() {
        let declaration = declarations()
            .into_iter()
            .find(|case| {
                case.fixture
                    == Recipe::LocalePolicyResolution(LocalePolicyResolutionRecipe::EveryRole)
                    && case.limit.is_none()
            })
            .unwrap();
        for change in 0..3 {
            let mut candidate = prepare(&declaration).unwrap();
            let Output::LocalePolicyResolution(resolved) = &mut candidate.output else {
                unreachable!()
            };
            let locales = &mut resolved.result.as_mut().unwrap().locales;
            match change {
                0 => locales.occurrence_total = Some(Actual::Exact(22)),
                1 => locales.occurrence_total = Some(Actual::AtLeast(21)),
                // 15 spellings reached Phase 7's provider, not 0 or 21 - 2 - 3.
                _ => {
                    locales.occurrences.pop();
                }
            }
            assert_eq!(
                LogicalWork::observe(&candidate.prepared, &candidate.output),
                Err(WorkFailure::InvalidOrdinaryResult),
                "change {change}"
            );
        }
    }
}
