// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

use std::sync::Arc;

use serde_json::{json, Value};

use crate::benchmark::cases::ExpectedKind;
use crate::benchmark::clock::tests::ScriptedClock;
use crate::benchmark::locale_icu4x;
use crate::benchmark::quantity::Quantity;
use crate::input_limits::Bound;
use crate::profile_fixtures::{minimal_config, reference};
use crate::resolver::evaluation::{Code, IssueKey, Phase};
use crate::structural::selection::SelectorInput;
use crate::structural::StructuralLimits;

use super::*;

fn capacity() -> StructuralLimits {
    StructuralLimits {
        max_profiles: Bound::new(100).unwrap(),
        max_profile_id_bytes: Bound::new(256).unwrap(),
        max_structural_analysis_units: Bound::new(1_000_000).unwrap(),
    }
}

fn analysis(value: &Value) -> Analysis {
    Schema::for_model()
        .unwrap()
        .analyze(
            Arc::new(
                materialize_file(
                    Arc::from(serde_json::to_vec(value).unwrap()),
                    crate::materialize_tests::limits(),
                )
                .unwrap(),
            ),
            capacity(),
        )
        .unwrap()
}

pub(crate) fn operations() -> [Prepared; 20] {
    let source: Arc<[u8]> = Arc::from(serde_json::to_vec(&minimal_config()).unwrap());
    [
        Prepared::Entry {
            source,
            limits: crate::materialize_tests::limits(),
        },
        minimal_operation(Operation::StructuralAnalysis),
        minimal_operation(Operation::AuthoringConstruction),
        minimal_operation(Operation::ProfileSelection),
        canonicalization_operation(&requesting("EN-us")),
        resolution_operation(&minimal_config()),
        policy_operation(),
        collection_operation(),
        binding_operation(),
        target_group_operation(),
        hydration_operation(),
        construction_operation(Operation::ConstructionAuthorityAdmission),
        construction_operation(Operation::ConstructionIdentity),
        evidence_operation(Operation::SharedEvidence),
        evidence_operation(Operation::EntryEvidence),
        evidence_operation(Operation::OutcomeFinalization),
        workflow_operation(),
        snapshot_operation(),
        programmatic_operation(),
        replay_operation(),
    ]
}

/// Structural admission, authoring-model construction, or profile
/// selection over the minimal configuration, as its first case prepares it.
fn minimal_operation(operation: Operation) -> Prepared {
    use crate::benchmark::cases::{declarations, Recipe};

    let declaration = declarations()
        .into_iter()
        .find(|case| case.operation == operation && case.fixture == Recipe::Minimal)
        .unwrap();
    crate::benchmark::cases::prepare::prepare(&declaration)
        .unwrap()
        .prepared
}

/// The stages up to structural admission over `value` under `capacity`.
fn stage(value: &Value) -> structural_admission::PreparedStage {
    crate::benchmark::cases::prepare::stage_of(
        Arc::from(serde_json::to_vec(value).unwrap()),
        capacity(),
    )
}

/// Profile selection of `selector` over `value` under `capacity`.
fn selection(value: &Value, selector: SelectorInput) -> Prepared {
    Prepared::Select(Box::new(profile_selection::PreparedSelection {
        stage: stage(value),
        selector,
    }))
}

/// The replay of the set of one file entry's invocation of 015's example, as
/// its case prepares it.
fn replay_operation() -> Prepared {
    use crate::benchmark::cases::{declarations, Recipe, ReplayRecipe};

    let recipe = Recipe::Replay(ReplayRecipe::Storefront);
    let declaration = declarations()
        .into_iter()
        .find(|case| case.fixture == recipe)
        .unwrap();
    crate::benchmark::cases::prepare::prepare(&declaration)
        .unwrap()
        .prepared
}

/// One programmatic entry's complete invocation of 015's example, as its
/// case prepares it.
fn programmatic_operation() -> Prepared {
    use crate::benchmark::cases::{declarations, ProgrammaticRecipe, Recipe, ResolverState};

    let recipe = Recipe::ProgrammaticWorkflow {
        input: ProgrammaticRecipe::Storefront,
        resolver: ResolverState::Reused,
    };
    let declaration = declarations()
        .into_iter()
        .find(|case| case.fixture == recipe)
        .unwrap();
    crate::benchmark::cases::prepare::prepare(&declaration)
        .unwrap()
        .prepared
}

/// The admission of Minimal's value as a Snapshot, as its case prepares it.
fn snapshot_operation() -> Prepared {
    use crate::benchmark::cases::SnapshotRecipe;
    use crate::benchmark::snapshot_admission::tests::candidate;

    candidate(SnapshotRecipe::Minimal).prepared
}

/// One file entry's complete invocation of 015's example, as its case
/// prepares it.
pub(crate) fn workflow_operation() -> Prepared {
    use crate::benchmark::cases::{declarations, EvidenceRecipe, Recipe, ResolverState};

    let recipe = Recipe::Workflow {
        input: EvidenceRecipe::Storefront,
        resolver: ResolverState::Reused,
    };
    let declaration = declarations()
        .into_iter()
        .find(|case| case.fixture == recipe)
        .unwrap();
    crate::benchmark::cases::prepare::prepare(&declaration)
        .unwrap()
        .prepared
}

/// An Evidence stage, `operation`, over 015's example.
pub(crate) fn evidence_operation(operation: Operation) -> Prepared {
    use crate::benchmark::cases::{declarations, EvidenceRecipe, Recipe};

    let declaration = declarations()
        .into_iter()
        .find(|case| {
            case.operation == operation
                && case.fixture == Recipe::Evidence(EvidenceRecipe::Storefront)
        })
        .unwrap();
    crate::benchmark::cases::prepare::prepare(&declaration)
        .unwrap()
        .prepared
}

/// Construction, or the identity, from the committed input, as its case
/// prepares it.
pub(crate) fn construction_operation(operation: Operation) -> Prepared {
    use crate::benchmark::cases::{declarations, ConstructionRecipe, Recipe};

    let declaration = declarations()
        .into_iter()
        .find(|case| {
            case.operation == operation
                && case.fixture == Recipe::Construction(ConstructionRecipe::Committed)
        })
        .unwrap();
    crate::benchmark::cases::prepare::prepare(&declaration)
        .unwrap()
        .prepared
}

/// Phase 4 over the fixture's policy alone, as its case prepares it.
pub(crate) fn policy_operation() -> Prepared {
    use crate::benchmark::cases::{declarations, Recipe, ResourcePolicyRecipe};

    let declaration = declarations()
        .into_iter()
        .find(|case| {
            case.fixture == Recipe::ResourcePolicy(ResourcePolicyRecipe::PolicyOnly)
                && case.limit.is_none()
        })
        .unwrap();
    crate::benchmark::cases::prepare::prepare(&declaration)
        .unwrap()
        .prepared
}

/// Phase 9 over the fixture's policy alone, as its case prepares it.
pub(crate) fn collection_operation() -> Prepared {
    use crate::benchmark::cases::{declarations, ArtifactCollectionRecipe, Recipe};

    let declaration = declarations()
        .into_iter()
        .find(|case| {
            case.fixture == Recipe::ArtifactCollection(ArtifactCollectionRecipe::PolicyOnly)
        })
        .unwrap();
    crate::benchmark::cases::prepare::prepare(&declaration)
        .unwrap()
        .prepared
}

/// Phase 9's exact resolution of the required-only declaration, as its case
/// prepares it.
pub(crate) fn binding_operation() -> Prepared {
    use crate::benchmark::cases::{declarations, Recipe, ResolvedBindingRecipe};

    let declaration = declarations()
        .into_iter()
        .find(|case| case.fixture == Recipe::ResolvedBinding(ResolvedBindingRecipe::RequiredOnly))
        .unwrap();
    crate::benchmark::cases::prepare::prepare(&declaration)
        .unwrap()
        .prepared
}

/// Phases 11 and 12 over the minimal declaration's one target in one group,
/// as its case prepares it.
pub(crate) fn target_group_operation() -> Prepared {
    use crate::benchmark::cases::{declarations, Recipe, TargetAndGroupRecipe};

    let declaration = declarations()
        .into_iter()
        .find(|case| case.fixture == Recipe::TargetAndGroup(TargetAndGroupRecipe::Minimal))
        .unwrap();
    crate::benchmark::cases::prepare::prepare(&declaration)
        .unwrap()
        .prepared
}

/// Phase 13 over 015's example relation, as its case prepares it.
pub(crate) fn hydration_operation() -> Prepared {
    use crate::benchmark::cases::{declarations, HydrationRecipe, Recipe};

    let declaration = declarations()
        .into_iter()
        .find(|case| {
            case.fixture == Recipe::Hydration(HydrationRecipe::Storefront) && case.limit.is_none()
        })
        .unwrap();
    crate::benchmark::cases::prepare::prepare(&declaration)
        .unwrap()
        .prepared
}

/// The minimal configuration, its project requesting `spelling` alone and
/// taking it as its default.
pub(crate) fn requesting(spelling: &str) -> Value {
    let mut value = minimal_config();
    value["profiles"]["app"]["requestedLocales"] = json!([spelling]);
    value["profiles"]["app"]["defaultRequestedLocale"] = json!(spelling);
    value
}

/// The canonicalization of every spelling locale resolution hands the
/// finite provider over `value`, as preparation records them.
pub(crate) fn canonicalization_operation(value: &Value) -> Prepared {
    let Prepared::LocalePolicyResolution(locales) = resolution_operation(value) else {
        unreachable!()
    };
    Prepared::Canonicalization(Box::new(
        locale_canonicalization::PreparedSpellings::record(*locales).unwrap(),
    ))
}

pub(crate) fn resolution_operation(value: &Value) -> Prepared {
    let analysis = analysis(value);
    let config = analysis.construct().unwrap().unwrap();
    let bound = |value| Bound::new(value).unwrap();
    Prepared::LocalePolicyResolution(Box::new(locale_resolution::PreparedLocales {
        analysis,
        file: super::ConfigFile::new(
            Arc::from(serde_json::to_vec(value).unwrap()),
            &crate::resolver::limits::fixture_limits(10_000),
        ),
        config,
        selected: serde_json::from_value(json!("app")).unwrap(),
        policy: crate::resolver::locales::fixture_policy(bound(128), bound(128), bound(64)),
        inputs: locale_resolution::PolicyInputs::fixture_owned(),
        canonicalizer: locale_resolution::Canonicalizers::Finite(Arc::new(
            crate::locale::Canonicalizer::bind(
                &crate::locale::fixtures::fixture_pins(),
                Some(crate::locale::fixtures::FixtureProvider::new()),
                bound(128),
            )
            .unwrap(),
        )),
    }))
}

#[test]
fn every_active_pair_calls_its_real_core_operation_between_exact_markers() {
    for (expected, prepared) in Operation::ALL.into_iter().zip(operations()) {
        assert_eq!(prepared.operation(), expected);
        assert!(prepared.prerequisites_admitted());
        assert!(!expected.phase().is_empty());
        assert!(!expected.cost().is_empty());
        assert!(!expected.boundary().is_empty());
        let clock = ScriptedClock::nanos([100, 137]);
        let measured = prepared.once(&clock).unwrap();
        assert_eq!(measured.duration, Quantity::new(37));
        assert_eq!(clock.remaining(), 0);
        match &measured.output {
            Output::Entry(Ok(doc)) => {
                let value: Value = doc.decode(doc.root()).unwrap();
                assert_eq!(value, minimal_config());
            }
            Output::Structural(resolved) => {
                assert_eq!(resolved.kind(), Some(ExpectedKind::StructuralComplete));
            }
            Output::Authoring(Ok(Some(config))) => {
                assert_eq!(serde_json::to_value(config).unwrap(), minimal_config());
            }
            Output::Select(resolved) => {
                let selected = resolved.result.as_ref().unwrap().as_ref().unwrap();
                assert_eq!(selected.id().as_str(), "app");
                assert_eq!(
                    serde_json::to_value(selected.resource_limits()).unwrap(),
                    reference("resource-limit-policy")
                );
            }
            // The project's request and its default, each corrected, and
            // the target's request.
            Output::Canonicalization(Ok(answers)) => {
                assert_eq!(
                    canonical(answers),
                    [
                        Some(("en-US", true)),
                        Some(("en-US", true)),
                        Some(("en", false))
                    ]
                );
            }
            Output::LocalePolicyResolution(resolved) => {
                assert_eq!(resolved.evaluation.issues().count(), 0);
                let locales = &resolved.result.as_ref().unwrap().locales;
                let project = locales.project.as_ref().unwrap();
                assert_eq!(project.source_default(), None);
                assert_eq!(
                    project
                        .requested()
                        .as_slice()
                        .iter()
                        .map(crate::locale::CanonicalLocale::as_str)
                        .collect::<Vec<_>>(),
                    ["en"]
                );
                assert_eq!(project.requested_default().as_str(), "en");
            }
            Output::ResourcePolicy(resolved) => {
                assert_eq!(resolved.evaluation.issues().count(), 0);
                assert!(resolved.result.as_ref().unwrap().confirmed.is_ok());
            }
            Output::ArtifactCollection(resolved) => {
                assert_eq!(resolved.evaluation.issues().count(), 0);
                assert_eq!(resolved.result.as_ref().unwrap().as_ref().unwrap().len(), 1);
            }
            Output::ResolvedBinding(resolved) => {
                assert_eq!(resolved.evaluation.issues().count(), 0);
                let retained = resolved.result.as_ref().unwrap().as_ref().unwrap();
                assert_eq!(retained.bindings.len(), 6);
            }
            Output::TargetAndGroup(resolved) => {
                assert_eq!(resolved.evaluation.issues().count(), 0);
                let retained = resolved.result.as_ref().unwrap().as_ref().unwrap();
                assert_eq!((retained.targets.len(), retained.groups.len()), (1, 1));
                assert!(retained.targets[0].resolved.is_ok() && retained.partition.is_ok());
            }
            Output::Hydration(resolved) => {
                assert_eq!(resolved.evaluation.issues().count(), 0);
                let retained = resolved.result.as_ref().unwrap().as_ref().unwrap();
                assert_eq!(retained.groups.len(), 1);
                assert_eq!(
                    retained.groups[0].relations,
                    Ok(vec![("ssr".to_owned(), "browser".to_owned())])
                );
                assert!(retained.negotiation.is_ok());
            }
            Output::Construction(resolved) => {
                let resolver = resolved.constructed.as_ref().unwrap();
                assert_eq!(
                    resolver.identity(resolved.root),
                    crate::construction::resolver::committed().identity(resolved.root)
                );
            }
            Output::ConstructionIdentity(identity) => {
                let root = crate::construction::root::ConstructionRoot::built_in().unwrap();
                assert_eq!(
                    *identity,
                    crate::construction::resolver::committed().identity(root)
                );
            }
            Output::SharedEvidence(resolved) => {
                let retained = resolved.result.as_ref().unwrap();
                assert!(retained.exhausted.is_none());
                assert!(!retained.slices.is_empty());
            }
            Output::EntryEvidence(resolved) => {
                let retained = resolved.result.as_ref().unwrap();
                assert!(retained.exhausted.is_none());
                assert!(!retained.slices.is_empty());
                assert!(resolved.invocation.admitted.is_some());
            }
            Output::OutcomeFinalization(resolved) => {
                let outcome = resolved.result.as_ref().unwrap();
                assert!(outcome.profile.is_some());
                assert!(outcome.shared.is_some());
            }
            Output::Workflow(resolved) => {
                let retained = resolved.result.as_ref().unwrap();
                assert!(retained.profile.is_some() && retained.materialized.is_some());
            }
            Output::Snapshot(resolved) => {
                let Ok(admitted) = &**resolved else {
                    panic!("the Snapshot is admitted");
                };
                let doc = admitted.document.as_ref().unwrap();
                let value: Value = doc.decode(doc.root()).unwrap();
                assert_eq!(value, minimal_config());
            }
            Output::Replay(resolved) => {
                let retained = resolved.result.as_ref().unwrap();
                assert!(retained.profile.is_some() && retained.shared.terminal.is_none());
            }
            _ => panic!("unexpected owner operation result"),
        }
        // Encoding requires no additional clock read and does not destroy output.
        let observed = measured.output.observe().unwrap();
        assert_eq!(observed, measured.output.observe().unwrap());
        assert_eq!(clock.remaining(), 0);
    }
}

/// Each answer's canonical locale and whether its spelling was corrected,
/// or nothing for a spelling held back.
fn canonical(answers: &[locale_canonicalization::Answer]) -> Vec<Option<(&str, bool)>> {
    answers
        .iter()
        .map(|answer| {
            answer
                .as_ref()
                .ok()
                .map(|(locale, corrected)| (locale.as_str(), *corrected))
        })
        .collect()
}

/// The canonicalization of every spelling locale resolution hands the ICU4X
/// provider's engine over `value`, as preparation records them.
fn icu4x_operation(engine: Engine, value: &Value) -> Prepared {
    let Prepared::LocalePolicyResolution(mut locales) = resolution_operation(value) else {
        unreachable!()
    };
    locales.canonicalizer = locale_resolution::Canonicalizers::Icu4x(
        locale_icu4x::PreparedEngine::prepare(engine, Bound::new(128).unwrap()).unwrap(),
    );
    Prepared::Canonicalization(Box::new(
        locale_canonicalization::PreparedSpellings::record(*locales).unwrap(),
    ))
}

#[test]
fn both_icu4x_engines_run_the_canonicalization_boundary_between_the_same_markers() {
    for engine in [Engine::Reused, Engine::Fresh] {
        let prepared = icu4x_operation(engine, &requesting("iw-IL"));
        assert_eq!(prepared.operation(), Operation::LocaleCanonicalization);
        assert_eq!(prepared.icu4x_engine(), Some(engine));
        assert!(prepared.prerequisites_admitted());
        // A fresh engine is admitted before the start read, so the two reads
        // still enclose only the canonicalization of the whole sequence.
        let clock = ScriptedClock::nanos([100, 137]);
        let measured = prepared.once(&clock).unwrap();
        assert_eq!(measured.duration, Quantity::new(37));
        assert_eq!(clock.remaining(), 0);
        let Output::Canonicalization(Ok(answers)) = &measured.output else {
            panic!("unexpected canonicalization result")
        };
        assert_eq!(
            canonical(answers),
            [
                Some(("he-IL", true)),
                Some(("he-IL", true)),
                Some(("en", false))
            ]
        );
    }
    assert!(operations()
        .iter()
        .all(|prepared| prepared.icu4x_engine().is_none()));
}

#[test]
fn a_fresh_engine_that_binds_otherwise_fails_before_the_start_read() {
    let mut prepared = icu4x_operation(Engine::Fresh, &minimal_config());
    let Prepared::Canonicalization(spellings) = &mut prepared else {
        unreachable!()
    };
    let locale_resolution::Canonicalizers::Icu4x(locale_icu4x::PreparedEngine::Fresh {
        binding,
        ..
    }) = &mut spellings.locales.canonicalizer
    else {
        unreachable!()
    };
    binding.pins.dataset.semantic_digest = format!("sha256:{}", "0".repeat(64));
    let clock = ScriptedClock::nanos([0, 1]);
    assert!(matches!(
        prepared.once(&clock),
        Err(MeasurementFailure::PrerequisiteUnavailable)
    ));
    assert_eq!(clock.remaining(), 2);
}

fn icu4x_resolution_operation(engine: Engine) -> Prepared {
    let mut operation = resolution_operation(&minimal_config());
    let Prepared::LocalePolicyResolution(prepared) = &mut operation else {
        unreachable!()
    };
    prepared.canonicalizer = locale_resolution::Canonicalizers::Icu4x(
        locale_icu4x::PreparedEngine::prepare(engine, Bound::new(128).unwrap()).unwrap(),
    );
    operation
}

#[test]
fn both_icu4x_engines_run_phases_7_and_8_between_the_same_markers_as_the_finite_provider() {
    let finite = resolution_operation(&minimal_config())
        .once(&ScriptedClock::nanos([0, 1]))
        .unwrap()
        .output
        .observe()
        .unwrap();
    for engine in [Engine::Reused, Engine::Fresh] {
        let prepared = icu4x_resolution_operation(engine);
        assert_eq!(prepared.operation(), Operation::LocalePolicyResolution);
        assert_eq!(prepared.icu4x_engine(), Some(engine));
        assert!(prepared.prerequisites_admitted());
        // A fresh engine is admitted before the start read, so the two reads
        // still enclose only Phases 7 and 8.
        let clock = ScriptedClock::nanos([100, 137]);
        let measured = prepared.once(&clock).unwrap();
        assert_eq!(measured.duration, Quantity::new(37));
        assert_eq!(clock.remaining(), 0);
        assert_eq!(measured.output.observe().unwrap(), finite);
    }
}

#[test]
fn a_fresh_resolution_engine_that_binds_otherwise_fails_before_the_start_read() {
    let mut operation = icu4x_resolution_operation(Engine::Fresh);
    let Prepared::LocalePolicyResolution(prepared) = &mut operation else {
        unreachable!()
    };
    let locale_resolution::Canonicalizers::Icu4x(locale_icu4x::PreparedEngine::Fresh {
        binding,
        ..
    }) = &mut prepared.canonicalizer
    else {
        unreachable!()
    };
    binding.pins.dataset.semantic_digest = format!("sha256:{}", "0".repeat(64));
    let clock = ScriptedClock::nanos([0, 1]);
    assert!(matches!(
        operation.once(&clock),
        Err(MeasurementFailure::PrerequisiteUnavailable)
    ));
    assert_eq!(clock.remaining(), 2);
}

#[test]
#[cfg(any(target_os = "linux", target_os = "macos"))]
fn real_clock_runs_all_active_pairs_without_numeric_performance_gates() {
    use crate::benchmark::clock::MonotonicClock;

    let clock = MonotonicClock::acquire().unwrap();
    for prepared in operations() {
        let first = prepared.once(&clock).unwrap();
        let repeated = prepared.once(&clock).unwrap();
        assert_eq!(
            first.output.observe().unwrap(),
            repeated.output.observe().unwrap()
        );
        // Values are retained but deliberately not compared to a speed threshold.
        let _durations = [first.duration, repeated.duration];
    }
}

#[test]
fn expected_blocked_operations_can_have_valid_completed_observations() {
    let entry = Prepared::Entry {
        source: Arc::from(&b"{bad"[..]),
        limits: crate::materialize_tests::limits(),
    };
    let structural = Prepared::Structural(Box::new(stage(&json!({}))));
    let select = selection(
        &minimal_config(),
        SelectorInput::string("unknown", capacity().max_profile_id_bytes),
    );
    // Each blocked stage reports its one Finding: the missing `schemaVersion`,
    // which holds the analysis back, and the selector naming no declaration.
    let found = |evaluation: &Evaluation, phase| {
        evaluation
            .issues()
            .filter(|key| key.unit().phase == phase)
            .map(IssueKey::code)
            .collect::<Vec<_>>()
    };
    for prepared in [entry, structural, select] {
        let measured = prepared.once(&ScriptedClock::nanos([0, 1])).unwrap();
        match &measured.output {
            Output::Entry(Err(error)) => assert!(matches!(
                error.reason,
                crate::materialize::InputFailure::Syntax { .. }
            )),
            Output::Structural(resolved) => {
                assert_eq!(resolved.kind(), Some(ExpectedKind::StructuralBlocked));
                assert!(resolved.result.as_ref().unwrap().analysis.is_err());
                assert_eq!(
                    found(&resolved.evaluation, Phase::StructuralAdmission),
                    [Code::RequiredFieldMissing]
                );
            }
            Output::Select(resolved) => {
                assert_eq!(resolved.kind(), Some(ExpectedKind::SelectionRejected));
                assert_eq!(
                    found(&resolved.evaluation, Phase::ProfileSelection),
                    [Code::SelectorUnknown]
                );
            }
            _ => panic!("expected a completed blocked operation"),
        }
        assert!(measured.output.observe().is_ok());
    }
}

#[test]
fn unavailable_authoring_prerequisites_do_not_produce_a_fake_construction_observation() {
    let prepared = Prepared::Authoring(analysis(&json!({})));
    assert!(!prepared.prerequisites_admitted());
    // The future case evaluator must not run this boundary. Even a misuse cannot
    // turn a missing root into a checksum for successfully constructed config.
    let result = prepared.once(&ScriptedClock::nanos([0, 1])).unwrap();
    assert_eq!(
        result.output.observe(),
        Err(OutputFailure::MissingCompleteRoot)
    );
}

#[test]
fn locale_resolution_requires_complete_preparation_and_declared_selection_before_clock_markers() {
    for missing_profile in [false, true] {
        let mut operation = resolution_operation(&minimal_config());
        let Prepared::LocalePolicyResolution(prepared) = &mut operation else {
            unreachable!()
        };
        if missing_profile {
            prepared.selected = serde_json::from_value(json!("missing")).unwrap();
        } else {
            prepared.analysis = analysis(&json!({}));
        }
        assert!(!operation.prerequisites_admitted());
        let clock = ScriptedClock::nanos([0, 1]);
        assert!(matches!(
            operation.once(&clock),
            Err(MeasurementFailure::PrerequisiteUnavailable)
        ));
        assert_eq!(clock.remaining(), 2);
    }
}

#[test]
fn member_permutations_preserve_shared_output_but_not_source_observations() {
    let value = minimal_config();
    let mut reordered = value.clone();
    let app = value["profiles"]["app"].as_object().unwrap();
    reordered["profiles"]["app"] = Value::Object(
        app.iter()
            .rev()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect(),
    );
    let first = analysis(&value).benchmark_observation();
    let second = analysis(&reordered).benchmark_observation();
    assert_eq!(first.shared, second.shared);
    assert_ne!(first.entry, second.entry);
    let first = Output::Authoring(analysis(&value).construct())
        .observe()
        .unwrap();
    let second = Output::Authoring(analysis(&reordered).construct())
        .observe()
        .unwrap();
    assert_eq!(first, second);
}

#[test]
fn semantic_mutations_change_complete_authoring_and_structural_observations() {
    let original = minimal_config();
    let baseline = analysis(&original).benchmark_observation();
    let typed = Output::Authoring(analysis(&original).construct())
        .observe()
        .unwrap();
    for (field, changed) in [
        ("projectId", json!("changed")),
        ("requestedLocales", json!(["ja"])),
        ("defaultRequestedLocale", json!("ja")),
    ] {
        let mut value = original.clone();
        value["profiles"]["app"][field] = changed;
        assert_ne!(
            analysis(&value).benchmark_observation().shared,
            baseline.shared
        );
        assert_ne!(
            Output::Authoring(analysis(&value).construct())
                .observe()
                .unwrap()
                .shared,
            typed.shared
        );
    }
}

#[test]
fn unknown_and_rejected_selectors_never_enter_checksums_by_their_raw_content() {
    let bound = capacity().max_profile_id_bytes;
    let observed = |selector: &str| {
        selection(&minimal_config(), SelectorInput::string(selector, bound))
            .once(&ScriptedClock::nanos([0, 1]))
            .unwrap()
            .output
            .observe()
            .unwrap()
    };
    for (a, b) in [
        ("secret-a", "secret-b"),
        ("BAD", "NEW"),
        (&"a".repeat(257), &"b".repeat(2000)),
    ] {
        assert_eq!(observed(a), observed(b));
    }
}

#[test]
fn document_codec_is_iterative_and_preserves_normalized_numeric_semantics() {
    let input_limits = crate::materialize_tests::limits();
    let a = materialize_file(Arc::from(&b"[-0]"[..]), input_limits).unwrap();
    let b = materialize_file(Arc::from(&b"[0]"[..]), input_limits).unwrap();
    assert_eq!(
        observation::document(&a).shared,
        observation::document(&b).shared
    );
    assert_ne!(
        observation::document(&a).entry,
        observation::document(&b).entry
    );
    let raw = format!("{}null{}", "[".repeat(20_000), "]".repeat(20_000));
    let deep = materialize_file(Arc::from(raw.into_bytes()), input_limits).unwrap();
    assert_eq!(observation::document(&deep), observation::document(&deep));
}

#[test]
fn checksum_codec_has_canonical_encoding_and_unambiguous_framing() {
    let mut a = Frame::new("framing");
    a.text("ab");
    a.text("c");
    let mut b = Frame::new("framing");
    b.text("a");
    b.text("bc");
    assert_ne!(a.finish(), b.finish());
    let result = observation::document(
        &materialize_file(Arc::from(&b"null"[..]), crate::materialize_tests::limits()).unwrap(),
    );
    let encoded = serde_json::to_string(&result).unwrap();
    assert_eq!(
        serde_json::from_str::<Observation>(&encoded).unwrap(),
        result
    );
    assert!(serde_json::from_str::<observation::Digest>("\"ABCDEF\"").is_err());
    assert!(
        serde_json::from_str::<observation::Digest>(&format!("\"{}\"", "A".repeat(64))).is_err()
    );
    assert!(serde_json::from_str::<observation::Digest>("17").is_err());
}

/// A structural admission or profile selection case whose earlier stages
/// refuse its file fails before the start read: the stages before the start
/// mark leave the timed stage nothing to take.
#[test]
fn a_stage_whose_prior_stages_refuse_its_file_fails_before_the_start_read() {
    let refused = || {
        let mut stage = stage(&minimal_config());
        stage.input.raw.max_file_bytes = Bound::new(1).unwrap();
        stage
    };
    let structural = Prepared::Structural(Box::new(refused()));
    let select = Prepared::Select(Box::new(profile_selection::PreparedSelection {
        stage: refused(),
        selector: SelectorInput::absent(capacity().max_profile_id_bytes),
    }));
    for prepared in [structural, select] {
        assert!(!prepared.prerequisites_admitted());
        let clock = ScriptedClock::nanos([0, 1]);
        assert!(matches!(
            prepared.once(&clock),
            Err(MeasurementFailure::PrerequisiteUnavailable)
        ));
        assert_eq!(clock.remaining(), 2);
    }
}

/// The timed structural admission records into the evaluation the stages
/// before its start mark recorded into, as an untimed invocation does.
#[test]
fn the_timed_stage_records_into_the_evaluation_its_prior_stages_recorded() {
    let Prepared::Structural(prepared) = minimal_operation(Operation::StructuralAnalysis) else {
        unreachable!()
    };
    let untimed = prepared.resolve().unwrap();
    let Output::Structural(timed) = Prepared::Structural(prepared)
        .once(&ScriptedClock::nanos([0, 1]))
        .unwrap()
        .output
    else {
        unreachable!()
    };
    assert_eq!(timed.evaluation, untimed.evaluation);
}
