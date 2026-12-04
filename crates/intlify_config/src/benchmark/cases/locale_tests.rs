// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

use std::collections::BTreeMap;

use super::prepare::prepare;
use super::resolution_inputs::{SCALED_IDENTIFIER, SCALED_INVALID_IDENTIFIER};
use super::*;
use crate::benchmark::locale_canonicalization::{Answer, Declared};
use crate::benchmark::locale_icu4x::PreparedEngine;
use crate::benchmark::operation::{Operation, Output, Prepared};
use crate::locale::{CanonicalizationFailure, ProviderFailure};
use crate::resolver::evaluation::{Actual, Code, Details};
use crate::resolver::locales::{LocaleInvariant, LocaleKey};

use LocalePolicyResolutionRecipe as R;

/// Owner-declared, not learned from a provider invocation: the ICU4X
/// provider reorders and recases the scaled identifier at its full length.
const SCALED_CANONICAL: &str = concat!(
    "en-Latn-US-fonipa-scotland-t-ja-m0-ungegn-u-ca-gregory-",
    "co-phonebk-cu-usd-fw-mon-hc-h23-ms-metric-nu-latn"
);

/// The canonicalization case over `recipe` through the finite provider.
fn finite_case(recipe: R) -> Declaration {
    declarations()
        .into_iter()
        .find(|case| case.fixture == Recipe::LocaleCanonicalization(recipe) && case.limit.is_none())
        .unwrap()
}

fn icu4x(input: R, engine: Engine) -> Declaration {
    declarations()
        .into_iter()
        .find(|case| case.fixture == Recipe::Icu4xLocaleCanonicalization { input, engine })
        .unwrap()
}

/// The spellings a case's sequence holds, and what its interval answers.
fn answered(declaration: &Declaration) -> (Vec<Box<str>>, Vec<Answer>) {
    let candidate = prepare(declaration).unwrap();
    let Prepared::Canonicalization(prepared) = candidate.prepared else {
        panic!("wrong owner boundary")
    };
    let Output::Canonicalization(Ok(answers)) = candidate.output else {
        panic!("an observable sequence")
    };
    (prepared.spellings, answers)
}

/// An answer as text: the canonical locale and whether the spelling was
/// corrected, or the issue's code.
fn spelled(answer: &Answer) -> Result<(&str, bool), Code> {
    match answer {
        Ok((locale, corrected)) => Ok((locale.as_str(), *corrected)),
        Err(blocking) => Err(blocking.code),
    }
}

fn strings(spellings: &[Box<str>]) -> Vec<&str> {
    spellings.iter().map(AsRef::as_ref).collect()
}

#[test]
fn canonicalization_cases_extend_the_catalog_without_changing_the_original_inventory() {
    let cases = declarations();
    assert_eq!(cases.len(), 490);
    assert!(cases[..77]
        .iter()
        .all(|case| case.operation != Operation::LocaleCanonicalization));
    assert!(cases[77..94]
        .iter()
        .all(|case| case.operation == Operation::LocaleCanonicalization));
    assert_eq!(
        cases[77..90]
            .iter()
            .map(|case| case.fixture)
            .collect::<Vec<_>>(),
        R::CANONICALIZATION.map(Recipe::LocaleCanonicalization)
    );
    assert_eq!(
        cases[77..94]
            .iter()
            .filter(|case| case.limit.is_some())
            .count(),
        4
    );
    for case in &cases[77..94] {
        assert_eq!(case.selector, Selector::App);
        let candidate = prepare(case).unwrap();
        assert!(
            candidate.input_limits.is_some(),
            "complete config preparation is explicit"
        );
        let Output::Canonicalization(Ok(answers)) = &candidate.output else {
            panic!("wrong measured boundary")
        };
        assert!(!answers.is_empty());
        assert_eq!(
            answers.iter().all(Result::is_ok),
            case.expected_kind == ExpectedKind::LocaleCanonicalized,
            "{case:?}"
        );
    }
}

/// Locale resolution hands over the project's requested locales, its default
/// and its source, the alias keys and then their values, the fallback keys,
/// and each target's requested locales and default, in that order; never a
/// fallback candidate or a coverage selector, which it only counts.
#[test]
fn the_sequence_is_every_spelling_locale_resolution_hands_over_in_its_order() {
    let (spellings, answers) = answered(&finite_case(R::EveryRole));
    assert_eq!(
        strings(&spellings),
        [
            "en", "ja", "he-IL", "ja", "en", "en-US", "fr", "en", "en", "he-IL", "ja", "ja", "en",
            "ja", "he-IL", "en",
        ]
    );
    assert!(answers
        .iter()
        .all(|answer| spelled(answer).is_ok_and(|(_, corrected)| !corrected)));
    // Its 21 occurrences hold two literal fallback candidates and three
    // coverage selector items beside them.
    let Prepared::LocalePolicyResolution(policy) = prepare(
        &declarations()
            .into_iter()
            .find(|case| {
                case.operation == Operation::LocalePolicyResolution
                    && case.fixture == Recipe::LocalePolicyResolution(R::EveryRole)
                    && case.limit.is_none()
            })
            .unwrap(),
    )
    .unwrap()
    .prepared
    else {
        unreachable!()
    };
    let declaration = policy.config.profiles().get(&policy.selected).unwrap();
    let declared = Declared::of(declaration);
    assert_eq!((declared.literals.len(), declared.selectors.len()), (2, 3));
    assert!(declared.canonicalizes(&spellings));
}

#[test]
fn equivalent_locale_spellings_share_only_the_semantic_observation() {
    let observed = |recipe| prepare(&finite_case(recipe)).unwrap().observation;
    // Each locale spelled by an alias at its place, and the same spellings
    // in another order, share what was decided and nothing of the sequence.
    for (left, right) in [
        (R::Reordered, R::Aliased),
        (R::Multi, R::Reordered),
        (R::ExpandedAlias, R::ExpandingAlias),
        (R::CanonicalExtensions, R::ExtensionOrdering),
        (R::EveryRole, R::EveryRoleAliased),
    ] {
        let (left, right) = (observed(left), observed(right));
        assert_eq!(left.shared, right.shared, "{left:?} / {right:?}");
        assert_ne!(left.entry, right.entry, "{left:?} / {right:?}");
    }
    assert_ne!(observed(R::Minimal).shared, observed(R::Multi).shared);
    assert_ne!(
        observed(R::EveryRole).shared,
        observed(R::EveryRoleInvalid).shared
    );
}

/// Each spelling's answer is the one the finite provider's table declares,
/// or, through the ICU4X provider, the owner's declaration for the scaled
/// identifier and for each language of the scale, which is its own
/// canonical form, and the finite provider's for the rest.
#[test]
fn locale_declarations_match_their_exact_independent_semantic_expectations() {
    let mut checked = 0;
    for case in declarations()
        .into_iter()
        .filter(|case| case.operation == Operation::LocaleCanonicalization && case.limit.is_none())
    {
        let candidate = prepare(&case).unwrap();
        let Prepared::Canonicalization(prepared) = &candidate.prepared else {
            panic!("locale canonicalization required")
        };
        let Output::Canonicalization(Ok(answers)) = &candidate.output else {
            panic!("an observable sequence")
        };
        assert!(
            Declared::of(prepared.declaration().unwrap()).canonicalizes(&prepared.spellings),
            "{case:?}"
        );
        let spellings = strings(&prepared.spellings);
        let expected = match (case.fixture, prepared.locales.finite()) {
            (Recipe::LocaleCanonicalization(_), Some(core)) => {
                let table = core.fixture_rows().collect::<BTreeMap<_, _>>();
                spellings
                    .iter()
                    .map(|&raw| match table[raw] {
                        Some(canonical) => Ok((canonical.to_owned(), raw != canonical)),
                        None => Err(Code::LocaleInvalid),
                    })
                    .collect::<Vec<_>>()
            }
            (
                Recipe::Icu4xLocaleCanonicalization {
                    input: R::ScaledIdentifier | R::ScaledInvalidIdentifier | R::CanonicalScale,
                    ..
                },
                None,
            ) => spellings
                .iter()
                .map(|&raw| match raw {
                    SCALED_IDENTIFIER => Ok((SCALED_CANONICAL.to_owned(), true)),
                    SCALED_INVALID_IDENTIFIER => Err(Code::LocaleInvalid),
                    _ => Ok((raw.to_owned(), false)),
                })
                .collect(),
            (Recipe::Icu4xLocaleCanonicalization { input, .. }, None) => {
                answered(&finite_case(input))
                    .1
                    .iter()
                    .map(|answer| {
                        spelled(answer).map(|(locale, corrected)| (locale.to_owned(), corrected))
                    })
                    .collect()
            }
            _ => panic!("{case:?} canonicalizes through another provider"),
        };
        let actual = answers
            .iter()
            .map(|answer| spelled(answer).map(|(locale, corrected)| (locale.to_owned(), corrected)))
            .collect::<Vec<_>>();
        assert_eq!(actual, expected, "{case:?}");
        checked += 1;
    }
    // 13 configurations through the finite provider, and 7 through the
    // ICU4X provider, each with two engines.
    assert_eq!(checked, 27);
}

/// The identifier bound sits at the longest raw spelling, or at the longest
/// canonical one. At its exact value every answer is as without it; one
/// under, each spelling past it is held back by its exact length, and still
/// takes its place in the sequence.
#[test]
fn identifier_bound_edges_keep_every_spelling_in_the_sequence() {
    for (limit, recipe) in [
        (LimitKind::LocaleRawIdentifierBytes, R::Minimal),
        (LimitKind::LocaleCanonicalIdentifierBytes, R::ExpandingAlias),
    ] {
        let edge = |edge| {
            declarations()
                .into_iter()
                .find(|case| case.limit == Some((limit, edge)))
                .unwrap()
        };
        let (spellings, unbounded) = answered(&finite_case(recipe));
        assert_eq!(
            answered(&edge(LimitEdge::Exact)),
            (spellings.clone(), unbounded.clone())
        );
        let (held, over) = answered(&edge(LimitEdge::FirstOver));
        assert_eq!(held, spellings);
        assert!(over.iter().any(Result::is_err), "{limit:?}");
        for (answer, unbounded) in over.iter().zip(&unbounded) {
            match answer {
                Ok(_) => assert_eq!(answer, unbounded),
                Err(blocking) => {
                    let Some(Details::Limit(exceeded)) = blocking.details else {
                        panic!("the identifier bound holds it back")
                    };
                    assert_eq!(exceeded.bound.name, "maxLocaleIdentifierBytes");
                    assert_eq!(exceeded.actual, Actual::Exact(exceeded.limit.get() + 1));
                }
            }
        }
    }
}

/// Each canonicalization case canonicalizes exactly the spellings locale
/// resolution reaches inside the locale policy resolution case over the same
/// configuration, through the same provider, with the same answers: the
/// interval it nests in.
#[test]
fn each_case_canonicalizes_what_locale_policy_resolution_over_its_configuration_reaches() {
    let policy = |fixture: Recipe| {
        declarations().into_iter().find(|case| {
            case.operation == Operation::LocalePolicyResolution
                && case.fixture == fixture
                && case.limit.is_none()
        })
    };
    let mut nested = 0;
    for case in declarations()
        .into_iter()
        .filter(|case| case.operation == Operation::LocaleCanonicalization && case.limit.is_none())
    {
        let outer = match case.fixture {
            Recipe::LocaleCanonicalization(recipe) => {
                policy(Recipe::LocalePolicyResolution(recipe))
            }
            Recipe::Icu4xLocaleCanonicalization { input, engine } => {
                policy(Recipe::Icu4xLocalePolicyResolution { input, engine })
            }
            _ => unreachable!(),
        };
        let Some(outer) = outer else {
            continue;
        };
        let Output::LocalePolicyResolution(resolved) = prepare(&outer).unwrap().output else {
            unreachable!()
        };
        let mut reached = resolved
            .result
            .unwrap()
            .locales
            .occurrences
            .iter()
            .map(|occurrence| match &occurrence.key {
                LocaleKey::Canonical(locale) => {
                    (Some(locale.as_str().to_owned()), occurrence.corrected)
                }
                LocaleKey::Content(_) => (None, false),
            })
            .collect::<Vec<_>>();
        let mut canonicalized = answered(&case)
            .1
            .iter()
            .map(|answer| match spelled(answer) {
                Ok((locale, corrected)) => (Some(locale.to_owned()), corrected),
                Err(_) => (None, false),
            })
            .collect::<Vec<_>>();
        reached.sort_unstable();
        canonicalized.sort_unstable();
        assert_eq!(canonicalized, reached, "{case:?}");
        nested += 1;
    }
    // Ten configurations through the finite provider, and four through
    // either ICU4X engine.
    assert_eq!(nested, 18);
}

#[test]
fn locale_context_requires_actual_declared_input_and_no_fabricated_file_preparation() {
    use super::context::{observe, ContextFailure};

    let mut candidate = prepare(&finite_case(R::Multi)).unwrap();
    let original = observe(&candidate).unwrap();
    let limits = candidate.input_limits.take();
    assert_eq!(
        observe(&candidate),
        Err(ContextFailure::PreparationLimitsMismatch)
    );
    candidate.input_limits = limits;
    let Prepared::Canonicalization(prepared) = &mut candidate.prepared else {
        unreachable!()
    };
    // The same spellings in another order are this input, in their order.
    prepared.spellings.reverse();
    assert_ne!(observe(&candidate).unwrap(), original);
    // A spelling dropped, or one the declaration does not spell, is not.
    for change in 0..2 {
        let mut changed = prepare(&finite_case(R::Multi)).unwrap();
        let Prepared::Canonicalization(prepared) = &mut changed.prepared else {
            unreachable!()
        };
        if change == 0 {
            prepared.spellings.pop();
        } else {
            prepared.spellings[0] = "de".into();
        }
        assert_eq!(
            observe(&changed),
            Err(ContextFailure::LocaleInputMismatch),
            "change {change}"
        );
    }

    let mut file = prepare(&declarations()[0]).unwrap();
    file.input_limits = None;
    assert_eq!(
        observe(&file),
        Err(ContextFailure::PreparationLimitsMismatch)
    );
}

#[test]
fn provider_unavailability_and_invariants_never_become_completed_locale_observations() {
    use crate::benchmark::operation::OutputFailure;

    let failed = |failure| {
        Output::Canonicalization(Err(LocaleInvariant::Canonicalization(failure))).observe()
    };
    for failure in [
        CanonicalizationFailure::Provider(ProviderFailure::UnsupportedInput),
        CanonicalizationFailure::Provider(ProviderFailure::Unavailable),
    ] {
        assert_eq!(
            failed(failure),
            Err(OutputFailure::LocaleProviderUnavailable)
        );
    }
    for failure in [
        CanonicalizationFailure::UnrepresentableByteCount,
        CanonicalizationFailure::ProviderBindingChanged,
        CanonicalizationFailure::ProviderOutputInvariant,
    ] {
        assert_eq!(failed(failure), Err(OutputFailure::LocaleProviderInvariant));
    }
}

#[test]
fn icu4x_cases_follow_the_original_catalog_with_both_engines_for_each_input() {
    let cases = declarations();
    // Only the finite rows of locale policy resolution follow them, before
    // its ICU4X rows.
    assert!(cases[..127]
        .iter()
        .chain(&cases[141..150])
        .all(|case| case.fixture.icu4x_engine().is_none()));
    assert_eq!(cases[127..141].len(), 2 * R::CANONICALIZATION_ICU4X.len());
    for (pair, input) in cases[127..141].chunks(2).zip(R::CANONICALIZATION_ICU4X) {
        assert_eq!(
            pair[0].fixture,
            Recipe::Icu4xLocaleCanonicalization {
                input,
                engine: Engine::Reused
            }
        );
        assert_eq!(
            pair[1].fixture,
            Recipe::Icu4xLocaleCanonicalization {
                input,
                engine: Engine::Fresh
            }
        );
        for case in pair {
            assert_eq!(case.operation, Operation::LocaleCanonicalization);
            assert_eq!(case.limit, None);
            assert_eq!(case.selector, Selector::App);
            assert_eq!(
                case.fixture.source(),
                Recipe::LocalePolicyResolution(input).source()
            );
            let candidate = prepare(case).unwrap();
            assert!(
                candidate.input_limits.is_some(),
                "complete config preparation is explicit"
            );
            let Prepared::Canonicalization(prepared) = &candidate.prepared else {
                panic!("wrong owner boundary")
            };
            assert_eq!(
                prepared.locales.icu4x().map(PreparedEngine::engine),
                case.fixture.icu4x_engine()
            );
        }
    }
}

#[test]
fn fresh_and_reused_engines_agree_on_every_semantic_and_work_observation() {
    use super::context::observe;

    let registry = super::registry::Registry::load().unwrap();
    for input in R::CANONICALIZATION_ICU4X {
        let reused = prepare(&icu4x(input, Engine::Reused)).unwrap();
        let fresh = prepare(&icu4x(input, Engine::Fresh)).unwrap();
        assert_eq!(reused.observation, fresh.observation, "{input:?}");
        assert_eq!(reused.logical_work, fresh.logical_work, "{input:?}");
        // The engine state is a fact of the input, so the two contexts differ.
        assert_ne!(observe(&reused).unwrap(), observe(&fresh).unwrap());
        // The checked-in rows pin the same equivalence.
        let reused = registry.prepare(&icu4x(input, Engine::Reused)).unwrap();
        let fresh = registry.prepare(&icu4x(input, Engine::Fresh)).unwrap();
        assert_eq!(reused.expected(), fresh.expected(), "{input:?}");
        assert_eq!(reused.expected_work(), fresh.expected_work(), "{input:?}");
        assert_ne!(reused.input_context(), fresh.input_context());
    }
}

/// Every configuration both providers canonicalize gets the same answers
/// from either: one semantic observation and one logical work.
#[test]
fn equal_answers_from_either_provider_are_one_semantic_observation() {
    for input in [
        R::EveryRole,
        R::EveryRoleAliased,
        R::ExpandingAlias,
        R::EveryRoleInvalid,
    ] {
        let finite = prepare(&finite_case(input)).unwrap();
        let icu4x = prepare(&icu4x(input, Engine::Reused)).unwrap();
        assert_eq!(icu4x.observation, finite.observation, "{input:?}");
        assert_eq!(icu4x.logical_work, finite.logical_work, "{input:?}");
    }
}

#[test]
fn icu4x_context_requires_the_declared_input_and_engine() {
    use super::context::{observe, ContextFailure};

    let mut candidate = prepare(&icu4x(R::EveryRole, Engine::Reused)).unwrap();
    assert!(observe(&candidate).is_ok());
    let limits = candidate.input_limits.take();
    assert_eq!(
        observe(&candidate),
        Err(ContextFailure::PreparationLimitsMismatch)
    );
    candidate.input_limits = limits;
    let fresh = prepare(&icu4x(R::EveryRole, Engine::Fresh)).unwrap();
    let reused = std::mem::replace(&mut candidate.prepared, fresh.prepared);
    assert_eq!(
        observe(&candidate),
        Err(ContextFailure::LocaleInputMismatch)
    );
    candidate.prepared = reused;
    let Prepared::Canonicalization(prepared) = &mut candidate.prepared else {
        unreachable!()
    };
    prepared.spellings[0] = "de".into();
    assert_eq!(
        observe(&candidate),
        Err(ContextFailure::LocaleInputMismatch)
    );
    // A finite provider's declaration cannot claim an ICU4X engine.
    let mut finite = prepare(&finite_case(R::EveryRole)).unwrap();
    finite.prepared = prepare(&icu4x(R::EveryRole, Engine::Reused))
        .unwrap()
        .prepared;
    assert_eq!(observe(&finite), Err(ContextFailure::LocaleInputMismatch));
}
