// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! The canonicalization of every locale spelling locale resolution hands its
//! canonicalizer over the selected declaration of a complete configuration,
//! through the finite provider or the ICU4X provider. Preparation runs locale
//! resolution once over the configuration, under what a case of locale policy
//! resolution over it runs under, and records the spellings it hands over, in
//! order: a spelling past the identifier bound is among them, though the
//! provider never sees it. The interval canonicalizes that sequence as one
//! sample, apart from the checks locale resolution runs between its
//! spellings. Neither the result nor its observation is a Profile or a shared
//! artifact.

use crate::locale::{
    CanonicalLocale, CanonicalizationFailure, Canonicalizer, Provider, ProviderFailure,
};
use crate::model::{FallbackCandidate, ProfileDeclaration};
use crate::references::{PolicyReference, TargetProfileReference};
use crate::resolver::declaration_observer::DeclarationObserver;
use crate::resolver::evaluation::{Actual, Blocking, Details, Evaluation};
use crate::resolver::limits::ConfirmedPolicy;
use crate::resolver::locales::recording::recorded;
use crate::resolver::locales::{canonicalize, resolve_locales, LocaleFields, LocaleInvariant};

use super::locale_resolution::{Canonicalizers, PreparedLocales};
use super::observation::{Digest, Frame, Observation};
use super::operation::{observer, OutputFailure};

/// A declaration of a case's configuration.
pub(super) type Declaration = ProfileDeclaration<PolicyReference, TargetProfileReference>;

/// What one spelling's canonicalization gives: its canonical locale and
/// whether the spelling differs from it, or the issue an author can fix.
pub(super) type Answer = Result<(CanonicalLocale, bool), Blocking>;

/// What the interval gives: each spelling's answer in order, or the failure
/// no author can fix that stopped the sequence.
pub(super) type Answers = Result<Vec<Answer>, LocaleInvariant>;

/// A case's configuration and what locale resolution runs under over it,
/// and every spelling locale resolution hands its canonicalizer there, in
/// the order it hands them.
pub(super) struct PreparedSpellings {
    pub(super) locales: PreparedLocales,
    pub(super) spellings: Vec<Box<str>>,
}

impl PreparedSpellings {
    /// Runs locale resolution once over the selected declaration of
    /// `locales`, through the canonicalizer the case measures, and keeps the
    /// spellings it handed over. `None` when the declaration is not there,
    /// the engine is not admitted, or locale resolution fails as no author
    /// can fix.
    pub(super) fn record(locales: PreparedLocales) -> Option<Self> {
        let spellings = {
            let fields = locales.fields()?;
            let file = locales.file.file();
            let observer = observer(&locales.analysis, &file, &locales.selected)?;
            let declared = (&fields, &observer);
            let (resolved, spellings) = match &locales.canonicalizer {
                Canonicalizers::Finite(core) => {
                    locale_resolution(&locales.policy, core.as_ref(), declared)
                }
                Canonicalizers::Icu4x(engine) => engine
                    .with_engine(|core| locale_resolution(&locales.policy, core, declared))
                    .ok()?,
            };
            resolved.ok()?;
            spellings
        };
        Some(Self { locales, spellings })
    }

    /// The selected declaration, whose spellings the sequence holds.
    pub(super) fn declaration(&self) -> Option<&Declaration> {
        self.locales.config.profiles().get(&self.locales.selected)
    }
}

/// Locale resolution over a fresh evaluation, under `policy` and through
/// `canonicalizer`, with every spelling it hands the canonicalizer recorded.
fn locale_resolution<P: Provider>(
    policy: &ConfirmedPolicy,
    canonicalizer: &Canonicalizer<P>,
    (fields, observer): (&LocaleFields<'_>, &DeclarationObserver<'_>),
) -> (Result<(), LocaleInvariant>, Vec<Box<str>>) {
    // It observes through the canonicalizer specification admission bound,
    // as an invocation's does.
    let observer = observer.with_locales(canonicalizer);
    let mut evaluation = Evaluation::default();
    recorded(|| {
        resolve_locales(
            &mut evaluation,
            Ok(policy),
            Ok(canonicalizer),
            fields,
            Some(&observer),
        )
        .map(|_| ())
    })
}

/// Each spelling in turn through the canonicalization locale resolution
/// runs, the identifier bound before the provider: what the interval runs. A
/// failure no author can fix stops the sequence, as it stops locale
/// resolution.
pub(super) fn canonicalize_each<P: Provider>(
    (canonicalizer, spellings): (&Canonicalizer<P>, &[Box<str>]),
) -> Answers {
    let mut answers = Vec::with_capacity(spellings.len());
    for raw in spellings {
        answers.push(canonicalize(canonicalizer, raw)?);
    }
    Ok(answers)
}

/// The locale spellings a declaration submits, read from the declaration
/// itself rather than from the resolver under test: those in a role locale
/// resolution canonicalizes, and apart, the literal fallback candidates and
/// the coverage selector items it only counts, which locale policy
/// resolution canonicalizes.
pub(super) struct Declared<'d> {
    pub(super) canonicalized: Vec<&'d str>,
    pub(super) literals: Vec<&'d str>,
    pub(super) selectors: Vec<&'d str>,
}

impl<'d> Declared<'d> {
    pub(super) fn of(declaration: &'d Declaration) -> Self {
        let mut canonicalized = declaration
            .requested_locales
            .as_slice()
            .iter()
            .map(String::as_str)
            .chain(
                declaration
                    .default_source_locale
                    .as_option()
                    .map(String::as_str),
            )
            .chain(std::iter::once(
                declaration.default_requested_locale.as_str(),
            ))
            .collect::<Vec<_>>();
        if let Some(aliases) = declaration
            .locale_negotiation
            .as_option()
            .and_then(|negotiation| negotiation.aliases.as_option())
        {
            for (key, value) in aliases {
                canonicalized.extend([key.as_str(), value.as_str()]);
            }
        }
        let mut literals = Vec::new();
        for (key, candidates) in declaration
            .message_fallback
            .as_option()
            .into_iter()
            .flatten()
        {
            canonicalized.push(key);
            literals.extend(
                candidates
                    .as_slice()
                    .iter()
                    .filter_map(|candidate| match candidate {
                        FallbackCandidate::Locale(locale) => Some(locale.as_str()),
                        FallbackCandidate::IntentSource(_) => None,
                    }),
            );
        }
        let selectors = declaration
            .coverage
            .as_option()
            .and_then(|coverage| coverage.rules.as_option())
            .into_iter()
            .flatten()
            .filter_map(|rule| rule.requested_locales())
            .flat_map(|items| items.iter().map(String::as_str))
            .collect();
        for target in declaration.target_profiles.values() {
            canonicalized.extend(
                target
                    .requested_locales
                    .as_slice()
                    .iter()
                    .map(String::as_str),
            );
            canonicalized.extend(
                target
                    .default_requested_locale
                    .as_option()
                    .map(String::as_str),
            );
        }
        Self {
            canonicalized,
            literals,
            selectors,
        }
    }

    /// Whether `spellings` are the ones locale resolution canonicalizes,
    /// each as often as the declaration submits it, in any order.
    pub(super) fn canonicalizes(&self, spellings: &[Box<str>]) -> bool {
        let mut declared = self.canonicalized.clone();
        let mut handed = spellings.iter().map(AsRef::as_ref).collect::<Vec<&str>>();
        declared.sort_unstable();
        handed.sort_unstable();
        declared == handed
    }
}

/// A resolver defect, or a spelling the provider cannot answer, is no
/// blocked outcome: the case fails rather than completing as an expected
/// failure. Logical work uses this screen too.
pub(super) fn require_observable(answers: &Answers) -> Result<&[Answer], OutputFailure> {
    match answers {
        Ok(answers) => Ok(answers),
        Err(LocaleInvariant::Canonicalization(CanonicalizationFailure::Provider(
            ProviderFailure::UnsupportedInput | ProviderFailure::Unavailable,
        ))) => Err(OutputFailure::LocaleProviderUnavailable),
        Err(
            LocaleInvariant::Canonicalization(_)
            | LocaleInvariant::Evaluation(_)
            | LocaleInvariant::Observer(_),
        ) => Err(OutputFailure::LocaleProviderInvariant),
    }
}

fn count(value: usize) -> Result<u64, OutputFailure> {
    u64::try_from(value).map_err(|_| OutputFailure::LocaleProviderInvariant)
}

/// One answer as the canonicalization decided it: the canonical locale, or
/// the issue's code and reason, and the bound it exceeded with the bound's
/// value and the exact total. A rejected spelling enters by its length
/// alone, never by its content.
fn decided(frame: &mut Frame, answer: &Answer) -> Result<(), OutputFailure> {
    match answer {
        Ok((locale, _)) => {
            frame.uint(0);
            frame.text(locale.as_str());
        }
        Err(blocking) => {
            frame.uint(1);
            frame.text(blocking.code.as_str());
            frame.flag(blocking.reason.is_some());
            if let Some(reason) = blocking.reason {
                frame.text(reason.as_str());
            }
            match blocking.details {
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
                Some(
                    Details::Shortfall(_) | Details::BootstrapLimit(_) | Details::Exhausted(_),
                ) => {
                    return Err(OutputFailure::LocaleProviderInvariant);
                }
            }
        }
    }
    Ok(())
}

/// The shared domain is what the canonicalization decided, nothing of where
/// a spelling sits or how it was spelled: each answer's canonical locale or
/// issue, as a multiset in the order of their own frames. The entry domain
/// is the sequence as locale resolution handed it over: each answer in
/// order, and whether its spelling differs from its canonical locale. So
/// reordering a set, or spelling a locale by an alias, changes the entry
/// domain alone.
pub(super) fn observe(answers: &Answers) -> Result<Observation, OutputFailure> {
    let answers = require_observable(answers)?;
    let mut decisions = answers
        .iter()
        .map(|answer| {
            let mut frame = Frame::new("locale-canonicalization-answer");
            decided(&mut frame, answer)?;
            Ok(frame.finish())
        })
        .collect::<Result<Vec<Digest>, OutputFailure>>()?;
    decisions.sort_unstable();
    let mut shared = Frame::new("locale-canonicalization-result");
    shared.uint(count(decisions.len())?);
    for decision in decisions {
        shared.digest(decision);
    }
    let mut entry = Frame::new("locale-canonicalization-sequence");
    entry.uint(count(answers.len())?);
    for answer in answers {
        decided(&mut entry, answer)?;
        entry.flag(matches!(answer, Ok((_, true))));
    }
    Ok(Observation {
        shared: shared.finish(),
        entry: Some(entry.finish()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::resolver::evaluation::{Check, EvaluationInvariant};
    use crate::resolver::locales::fixtures::{canonical, canonicalizer};
    use crate::resolver::locales::{unit, LocaleSubject};

    /// What the canonicalization answers `raw` under an identifier bound of
    /// `bytes`.
    fn answer(bytes: u64, raw: &str) -> Answer {
        canonicalize(&canonicalizer(bytes), raw).unwrap()
    }

    fn invalid() -> Answer {
        answer(64, "zz")
    }

    fn distinct(digests: &[Observation]) {
        for (index, left) in digests.iter().enumerate() {
            assert!(
                digests[index + 1..]
                    .iter()
                    .all(|right| right.shared != left.shared),
                "observation {index} repeats"
            );
        }
    }

    /// A failure no author can fix is no completed observation: a spelling
    /// the provider cannot answer makes the provider unavailable, and any
    /// other is a defect.
    #[test]
    fn a_failure_no_author_can_fix_fails_the_case() {
        let provider =
            |failure| LocaleInvariant::Canonicalization(CanonicalizationFailure::Provider(failure));
        for (invariant, failure) in [
            (
                provider(ProviderFailure::UnsupportedInput),
                OutputFailure::LocaleProviderUnavailable,
            ),
            (
                provider(ProviderFailure::Unavailable),
                OutputFailure::LocaleProviderUnavailable,
            ),
            (
                LocaleInvariant::Canonicalization(CanonicalizationFailure::ProviderOutputInvariant),
                OutputFailure::LocaleProviderInvariant,
            ),
            (
                LocaleInvariant::Canonicalization(CanonicalizationFailure::ProviderBindingChanged),
                OutputFailure::LocaleProviderInvariant,
            ),
            (
                LocaleInvariant::Evaluation(EvaluationInvariant::UnitRecordedTwice(unit(
                    LocaleSubject::Occurrences,
                    Check::WithinBound,
                ))),
                OutputFailure::LocaleProviderInvariant,
            ),
        ] {
            assert_eq!(observe(&Err(invariant)), Err(failure));
        }
    }

    /// Each answer frames apart from every other: a canonical locale, an
    /// invalid spelling, and a spelling past the bound, by the bound's value
    /// and by its exact total or witness, its raw or its canonical spelling
    /// alike.
    #[test]
    fn each_answer_frames_apart() {
        let observed = |answer: Answer| observe(&Ok(vec![answer])).unwrap();
        let witness = answer(4, "en-US").map_err(Blocking::first_over);
        assert_eq!(answer(4, "en-US"), answer(4, "he-IL"));
        distinct(&[
            observed(answer(64, "en")),
            observed(answer(64, "en-US")),
            observed(invalid()),
            observed(answer(4, "en-US")),
            observed(answer(5, "en-u-ca-gregory-nu-latn")),
            observed(answer(4, "zh-Hant-TW")),
            observed(answer(21, "und-u-ca-islamicc")),
            observed(witness),
            observe(&Ok(Vec::new())).unwrap(),
        ]);
    }

    /// The shared domain holds what was decided, in no order and without
    /// the spellings; the entry domain holds the sequence and its
    /// corrections.
    #[test]
    fn order_and_corrections_change_only_the_entry_domain() {
        let en = || Ok((canonical("en"), false));
        let ja = || Ok((canonical("ja"), false));
        let observed = |answers: Vec<Answer>| observe(&Ok(answers)).unwrap();
        let ordered = observed(vec![en(), ja(), invalid()]);
        for other in [
            observed(vec![invalid(), ja(), en()]),
            observed(vec![Ok((canonical("en"), true)), ja(), invalid()]),
        ] {
            assert_eq!(other.shared, ordered.shared);
            assert_ne!(other.entry, ordered.entry);
        }
        // A repeated answer is no answer given once.
        assert_ne!(
            observed(vec![en(), en()]).shared,
            observed(vec![en()]).shared
        );
    }

    /// Preparation keeps no sequence of a locale resolution that failed as
    /// no author can fix, such as over a spelling the provider does not
    /// support.
    #[test]
    fn a_locale_resolution_that_could_not_finish_records_no_sequence() {
        use crate::benchmark::operation::tests::{requesting, resolution_operation};
        use crate::benchmark::operation::Prepared;

        let Prepared::LocalePolicyResolution(locales) = resolution_operation(&requesting("pt-BR"))
        else {
            unreachable!()
        };
        assert!(PreparedSpellings::record(*locales).is_none());
    }
}
