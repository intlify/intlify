// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

use std::collections::BTreeSet;
use std::sync::Arc;

use crate::input_limits::Bound;
use crate::materialize::materialize_file;
use crate::resolver::evaluation::{Actual, Phase, Subject};
use crate::resolver::profile_selection::SelectionSubject;
use crate::resolver::structural_admission::CAPABILITY;
use crate::structural::selection::{InvalidSelectorType, Selection, SelectorInput};
use crate::structural::StructuralLimits;

use super::prepare::{canonicalization_edge, configuration_schema, prepare, PreparationFailure};
use super::*;

fn limits() -> StructuralLimits {
    StructuralLimits {
        max_profiles: Bound::new(64).unwrap(),
        max_profile_id_bytes: Bound::new(256).unwrap(),
        max_structural_analysis_units: Bound::new(1_000_000).unwrap(),
    }
}

#[test]
fn declared_matrix_is_finite_unique_ordered_and_covers_every_active_boundary() {
    let cases = declarations();
    assert_eq!(cases.len(), 572);
    assert_eq!(cases, declarations());
    let mut identities = BTreeSet::new();
    for case in &cases {
        let encoded = serde_json::to_vec(case).unwrap();
        assert!(identities.insert(encoded.clone()));
        let decoded: Declaration = serde_json::from_slice(&encoded).unwrap();
        assert_eq!(decoded, *case);
        assert_eq!(case.fixture_revision, "0");
        assert_eq!(case.fixture.source(), case.fixture.source());
        assert!(case.fixture.source().len() < 100_000);
        if !matches!(
            case.operation,
            Operation::ProfileSelection
                | Operation::LocaleCanonicalization
                | Operation::LocalePolicyResolution
                | Operation::ResourcePolicyBootstrap
                | Operation::ResolvedBindingConstruction
                | Operation::TargetAndGroupResolution
                | Operation::HydrationRelationValidation
                | Operation::SharedEvidence
                | Operation::EntryEvidence
                | Operation::OutcomeFinalization
                | Operation::FileEntryCompleteWorkflow
                | Operation::ProgrammaticEntryCompleteWorkflow
                | Operation::MaterializedReresolution
        ) {
            assert_eq!(case.selector, Selector::Absent);
        }
    }
    for operation in Operation::ALL {
        assert!(cases.iter().any(|case| case.operation == operation));
    }
    for limit in LimitKind::ENTRY
        .into_iter()
        .chain(LimitKind::STRUCTURAL)
        .chain(LimitKind::SELECTION)
        .chain([
            LimitKind::LocaleRawIdentifierBytes,
            LimitKind::LocaleCanonicalIdentifierBytes,
            LimitKind::ResolutionLocaleOccurrences,
            LimitKind::ResolutionRequestedLocales,
            LimitKind::ResolutionRawIdentifierBytes,
            LimitKind::ResolutionCanonicalIdentifierBytes,
            LimitKind::BootstrapArtifacts,
            LimitKind::RecheckArtifacts,
            LimitKind::RecheckProfileIdBytes,
            LimitKind::TargetProfiles,
            LimitKind::TargetIdBytes,
            LimitKind::DeploymentGroups,
            LimitKind::GroupIdBytes,
            LimitKind::MembersPerGroup,
            LimitKind::MembershipOccurrences,
            LimitKind::HydrationRelations,
            LimitKind::HydrationEndpointBytes,
        ])
        .chain(super::policy_inputs::EDGES.map(|(limit, _)| limit))
    {
        // Phase 7 counts its occurrences over two recipes: the project's
        // locales, and every occurrence role.
        let recipes = if limit == LimitKind::ResolutionLocaleOccurrences {
            2
        } else {
            1
        };
        for edge in [LimitEdge::Exact, LimitEdge::FirstOver] {
            assert_eq!(
                cases
                    .iter()
                    .filter(|case| case.limit == Some((limit, edge)))
                    .count(),
                recipes
            );
        }
    }
}

#[test]
fn each_case_has_its_own_id_which_its_declaration_alone_derives() {
    let cases = declarations();
    let ids = cases.iter().map(Declaration::id).collect::<Vec<_>>();
    assert_eq!(ids.iter().collect::<BTreeSet<_>>().len(), cases.len());
    for (case, id) in cases.iter().zip(&ids) {
        // The same declaration derives the same ID, decoded again or built
        // again, and neither its revision nor what it expects is in it.
        let decoded: Declaration =
            serde_json::from_slice(&serde_json::to_vec(case).unwrap()).unwrap();
        assert_eq!(decoded.id(), *id);
        let mut relabelled = case.clone();
        relabelled.fixture_revision = "1".into();
        relabelled.expected_kind = if case.expected_kind == ExpectedKind::Materialized {
            ExpectedKind::EntryFailure
        } else {
            ExpectedKind::Materialized
        };
        assert_eq!(relabelled.id(), *id);
        // Each part is one lowercase spelling, and the operation leads.
        assert!(id.split('/').all(|part| {
            !part.is_empty()
                && part
                    .bytes()
                    .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
        }));
        let operation = serde_json::to_value(case.operation).unwrap();
        assert_eq!(id.split('/').next(), operation.as_str(), "{id}");
    }
    // Every other part of the declaration names the case: the recipe, the
    // state a recipe names, the bound and its edge, and the selector a
    // profile selection case takes.
    let named = |operation, fixture, limit, selector| {
        let case = cases
            .iter()
            .find(|case| {
                case.operation == operation
                    && case.fixture == fixture
                    && case.limit == limit
                    && case.selector == selector
            })
            .unwrap_or_else(|| panic!("{operation:?} {fixture:?} {limit:?} {selector:?}"));
        case.id()
    };
    let lpr = LocalePolicyResolutionRecipe::EveryRole;
    for (id, expected) in [
        (
            named(
                Operation::FileMaterialization,
                Recipe::Minimal,
                None,
                Selector::Absent,
            ),
            "file-materialization/minimal",
        ),
        (
            named(
                Operation::FileMaterialization,
                Recipe::Minimal,
                Some((LimitKind::FileBytes, LimitEdge::FirstOver)),
                Selector::Absent,
            ),
            "file-materialization/minimal/file-bytes/first-over",
        ),
        (
            named(
                Operation::ProfileSelection,
                Recipe::Minimal,
                None,
                Selector::Absent,
            ),
            "profile-selection/minimal/absent",
        ),
        (
            named(
                Operation::ProfileSelection,
                Recipe::Minimal,
                None,
                Selector::App,
            ),
            "profile-selection/minimal/app",
        ),
        (
            named(
                Operation::ProfileSelection,
                Recipe::TwoProfiles,
                Some((LimitKind::Profiles, LimitEdge::Exact)),
                Selector::App,
            ),
            "profile-selection/two-profiles/profiles/exact/app",
        ),
        (
            named(
                Operation::LocaleCanonicalization,
                Recipe::Icu4xLocaleCanonicalization {
                    input: lpr,
                    engine: Engine::Fresh,
                },
                None,
                Selector::App,
            ),
            "locale-canonicalization/icu4x-locale-canonicalization/every-role/fresh",
        ),
        (
            named(
                Operation::LocalePolicyResolution,
                Recipe::LocalePolicyResolution(lpr),
                Some((LimitKind::ResolutionLocaleOccurrences, LimitEdge::Exact)),
                Selector::App,
            ),
            "locale-policy-resolution/locale-policy-resolution/every-role/resolution-locale-occurrences/exact",
        ),
        (
            named(
                Operation::SharedEvidence,
                Recipe::ProgrammaticEvidence(ProgrammaticRecipe::Storefront),
                None,
                Selector::App,
            ),
            "shared-evidence/programmatic-evidence/storefront",
        ),
        (
            named(
                Operation::FileEntryCompleteWorkflow,
                Recipe::Workflow {
                    input: EvidenceRecipe::Storefront,
                    resolver: ResolverState::ReusedAfterBlocked,
                },
                None,
                Selector::App,
            ),
            "file-entry-complete-workflow/workflow/storefront/reused-after-blocked",
        ),
    ] {
        assert_eq!(id, expected);
    }
}

#[test]
fn declared_unbounded_case_kinds_agree_with_independently_checked_fixture_semantics() {
    let schema = configuration_schema();
    let published: serde_json::Value = serde_json::from_str(include_str!(
        "../../../schema/project-profile-config-v0.schema.json"
    ))
    .unwrap();
    assert_eq!(schema.schema_body(), &published);
    let oracle = jsonschema::draft7::new(&published).unwrap();
    for case in declarations().into_iter().filter(|case| {
        case.limit.is_none()
            && !matches!(
                case.operation,
                Operation::LocaleCanonicalization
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
                    | Operation::MaterializedReresolution
            )
    }) {
        let source = case.fixture.source();
        let input = materialize_file(Arc::clone(&source), crate::materialize_tests::limits());
        if case.operation == Operation::FileMaterialization {
            assert_eq!(
                input.is_ok(),
                case.expected_kind == ExpectedKind::Materialized,
                "{case:?}"
            );
            continue;
        }
        let doc = Arc::new(input.unwrap_or_else(|_| panic!("case prerequisite {case:?}")));
        let value: serde_json::Value = serde_json::from_slice(&source).unwrap();
        let analysis = schema.analyze(doc, limits()).unwrap();
        if matches!(
            case.operation,
            Operation::StructuralAnalysis | Operation::AuthoringConstruction
        ) {
            assert_eq!(
                analysis.is_complete(),
                oracle.is_valid(&value),
                "independent schema oracle: {case:?}"
            );
        }
        match case.operation {
            Operation::StructuralAnalysis => assert_eq!(
                analysis.is_complete(),
                case.expected_kind == ExpectedKind::StructuralComplete,
                "{case:?}"
            ),
            Operation::AuthoringConstruction => assert_eq!(
                serde_json::to_value(analysis.construct().unwrap().unwrap()).unwrap(),
                value,
                "{case:?}"
            ),
            Operation::ProfileSelection => {
                let bound = limits().max_profile_id_bytes;
                let selector = match case.selector {
                    Selector::Absent => SelectorInput::absent(bound),
                    Selector::App => SelectorInput::string("app", bound),
                    Selector::Unknown => SelectorInput::string("unknown", bound),
                    Selector::InvalidSyntax => SelectorInput::string("APP", bound),
                    Selector::InvalidType => {
                        SelectorInput::invalid_type(InvalidSelectorType::Object, bound)
                    }
                    Selector::ExactByteLimit => SelectorInput::string(&"z".repeat(256), bound),
                    Selector::FirstOverByteLimit => SelectorInput::string(&"z".repeat(257), bound),
                };
                let actual = match analysis.select(&selector).unwrap() {
                    Selection::Selected(selected) => {
                        assert_eq!(selected.id().as_str(), "app");
                        ExpectedKind::Selected
                    }
                    Selection::Rejected(_) => ExpectedKind::SelectionRejected,
                    Selection::Unavailable(_) => ExpectedKind::SelectionUnavailable,
                };
                assert_eq!(actual, case.expected_kind, "{case:?}");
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
    }
}

#[test]
fn raw_scaling_and_member_permutation_preserve_logical_input_but_not_source_identity() {
    let parse =
        |recipe: Recipe| serde_json::from_slice::<serde_json::Value>(&recipe.source()).unwrap();
    assert_eq!(parse(Recipe::Minimal), parse(Recipe::ReversedMembers));
    assert_eq!(parse(Recipe::Minimal), parse(Recipe::PaddedBytes));
    assert_ne!(Recipe::Minimal.source(), Recipe::ReversedMembers.source());
    assert_eq!(
        Recipe::PaddedBytes.source().len(),
        Recipe::Minimal.source().len() + 4096
    );
    assert_eq!(
        parse(Recipe::ManyProfiles)["profiles"]
            .as_object()
            .unwrap()
            .len(),
        16
    );
    assert_eq!(
        parse(Recipe::ManyLocaleOccurrences)["profiles"]["app"]["requestedLocales"]
            .as_array()
            .unwrap()
            .len(),
        32
    );
}

/// The Unicode-heavy file's names and values are non-ASCII scalars of every
/// UTF-8 width, each name ending with its index; the escape-heavy file is
/// ASCII alone, and its strings decode to every character an escape spells
/// in turn, beside the index each name ends with.
#[test]
fn the_unicode_heavy_and_escape_heavy_files_hold_what_their_names_say() {
    let parse = |recipe: Recipe| {
        let value: serde_json::Value = serde_json::from_slice(&recipe.source()).unwrap();
        let serde_json::Value::Object(members) = value else {
            panic!("{recipe:?} is an object");
        };
        assert_eq!(members.len(), 64, "{recipe:?}");
        members
    };
    let mut widths = BTreeSet::new();
    for (index, (name, value)) in parse(Recipe::UnicodeHeavy).into_iter().enumerate() {
        let (scalars, suffix) = name.rsplit_once('-').unwrap();
        assert_eq!(suffix, index.to_string());
        let value = value.as_str().unwrap();
        assert_eq!(value.chars().count(), 64);
        for scalar in scalars.chars().chain(value.chars()) {
            assert!(!scalar.is_ascii(), "{scalar:?}");
            widths.insert(scalar.len_utf8());
        }
    }
    assert_eq!(widths, BTreeSet::from([2, 3, 4]));
    let source = Recipe::EscapeHeavy.source();
    assert!(source.is_ascii());
    let escaped = ['"', '\\', '/', 'b', 'f', 'n', 'r', 't', 'u'];
    let spelled = String::from_utf8(source.to_vec()).unwrap();
    for form in escaped {
        assert!(spelled.contains(&format!("{}{form}", '\\')), "{form}");
    }
    let unicode = [0x08, 0x0c, 0x00, 0x1f, 0xe9, 0x65e5, 0x1_f600]
        .map(|scalar| char::from_u32(scalar).unwrap());
    let decodes: BTreeSet<char> = ['"', '\\', '/', '\n', '\r', '\t', 'A']
        .into_iter()
        .chain(unicode)
        .collect();
    let mut decoded = BTreeSet::new();
    for (index, (name, value)) in parse(Recipe::EscapeHeavy).into_iter().enumerate() {
        assert!(name.ends_with(&index.to_string()), "{name:?}");
        let value = value.as_str().unwrap();
        assert_eq!(value.chars().count(), 64);
        decoded.extend(name.chars().filter(|each| !each.is_ascii_digit()));
        decoded.extend(value.chars());
    }
    assert_eq!(decoded, decodes);
}

#[test]
fn every_finite_case_prepares_its_exact_result_and_work_including_all_limit_edges() {
    use crate::benchmark::clock::tests::ScriptedClock;
    use crate::benchmark::operation::{Output, Prepared};
    use crate::benchmark::work::LogicalWork;
    use crate::materialize::InputFailure;
    let mut edges = 0;
    for declaration in declarations() {
        let candidate =
            prepare(&declaration).unwrap_or_else(|error| panic!("{declaration:?}: {error:?}"));
        assert_eq!(candidate.declaration, declaration);
        let repeated = candidate
            .prepared
            .once(&ScriptedClock::nanos([0, 1]))
            .unwrap()
            .output;
        assert_eq!(repeated.observe().unwrap(), candidate.observation);
        assert!(LogicalWork::observe(&candidate.prepared, &repeated)
            .unwrap()
            .matches_expected(&candidate.logical_work));
        if let Some((kind, edge)) = declaration.limit {
            edges += 1;
            if edge == LimitEdge::FirstOver {
                match &candidate.output {
                    Output::Entry(Err(error)) => {
                        let violations = match &error.reason {
                            InputFailure::FileBytes(violation)
                            | InputFailure::ParserTokens { violation, .. } => vec![*violation],
                            InputFailure::Inadmissible(facts) => facts.violations.clone(),
                            _ => panic!("wrong rejection {declaration:?}"),
                        };
                        assert_eq!(violations.len(), 1);
                        assert_eq!(violations[0].actual, violations[0].limit.get() + 1);
                    }
                    // The capability's bound holds the analysis back, its one
                    // Finding naming the exact total, one past the bound.
                    Output::Structural(resolved) => {
                        let evaluation = &resolved.evaluation;
                        let found = evaluation
                            .issues()
                            .filter(|key| key.unit().phase == Phase::StructuralAdmission)
                            .collect::<Vec<_>>();
                        assert_eq!(found.len(), 1);
                        assert_eq!(*found[0].unit(), CAPABILITY);
                        let exceeded = evaluation.limit(found[0]).unwrap();
                        assert_eq!(exceeded.actual, Actual::Exact(exceeded.limit.get() + 1));
                        assert!(resolved.result.as_ref().unwrap().analysis.is_err());
                    }
                    // Selection applies `maxProfiles` to every declaration and
                    // `maxProfileIdBytes` to each declared Profile ID, and one
                    // past either is its one Finding and selects nothing.
                    Output::Select(resolved) => {
                        let evaluation = &resolved.evaluation;
                        let found = evaluation
                            .issues()
                            .filter(|key| key.unit().phase == Phase::ProfileSelection)
                            .collect::<Vec<_>>();
                        assert_eq!(found.len(), 1);
                        let subject = match kind {
                            LimitKind::Profiles => SelectionSubject::Profiles,
                            _ => SelectionSubject::ProfileId(
                                serde_json::from_value(serde_json::json!("app")).unwrap(),
                            ),
                        };
                        assert_eq!(found[0].unit().subject, Subject::Selection(subject));
                        let exceeded = evaluation.limit(found[0]).unwrap();
                        assert_eq!(exceeded.actual, Actual::Exact(exceeded.limit.get() + 1));
                        assert!(resolved.result.as_ref().unwrap().is_err());
                    }
                    // Each spelling past the identifier bound is held back by
                    // its exact length, raw or canonical: the count the case
                    // declares, one past the bound the case sets under it.
                    Output::Canonicalization(Ok(answers)) => {
                        let Recipe::LocaleCanonicalization(recipe) = declaration.fixture else {
                            panic!("not a canonicalization recipe {declaration:?}");
                        };
                        let declared = canonicalization_edge(kind, recipe).unwrap();
                        let held = answers.iter().filter_map(|answer| answer.as_ref().err());
                        let mut count = 0;
                        for blocking in held {
                            let Some(crate::resolver::evaluation::Details::Limit(exceeded)) =
                                blocking.details
                            else {
                                panic!("wrong canonicalization issue {declaration:?}");
                            };
                            assert_eq!(exceeded.limit.get(), declared - 1, "{declaration:?}");
                            assert_eq!(exceeded.actual, Actual::Exact(declared), "{declaration:?}");
                            count += 1;
                        }
                        assert!(count > 0, "{declaration:?}");
                    }
                    Output::LocalePolicyResolution(resolved) => {
                        // Only the bound itself, one past its value: the
                        // total, or the first-over witness of a key that can
                        // stand for several values, which each unit's Check
                        // Registry row tells apart.
                        let evaluation = &resolved.evaluation;
                        assert!(evaluation.issues().next().is_some());
                        for issue in evaluation.issues() {
                            let exceeded = evaluation.limit(issue).unwrap();
                            let (crate::resolver::evaluation::Actual::Exact(actual)
                            | crate::resolver::evaluation::Actual::AtLeast(actual)) =
                                exceeded.actual;
                            assert_eq!(actual, exceeded.limit.get() + 1);
                        }
                    }
                    // A Target ID key's bytes are Phase 7's, but Phase 12
                    // checks each member's own.
                    Output::TargetAndGroup(resolved) => {
                        // Only the bound itself, one past its value.
                        let evaluation = &resolved.evaluation;
                        assert_eq!(evaluation.issues().count(), 1);
                        let issue = evaluation.issues().next().unwrap();
                        let exceeded = evaluation.limit(issue).unwrap();
                        assert_eq!(
                            exceeded.actual,
                            crate::resolver::evaluation::Actual::Exact(exceeded.limit.get() + 1)
                        );
                    }
                    Output::Hydration(resolved) => {
                        // Only the bound itself, one past its value: an
                        // endpoint, whose relation's key can stand for
                        // several values, keeps only that witness.
                        use crate::resolver::evaluation::Actual;

                        let evaluation = &resolved.evaluation;
                        assert_eq!(evaluation.issues().count(), 1);
                        let issue = evaluation.issues().next().unwrap();
                        let exceeded = evaluation.limit(issue).unwrap();
                        let witness = exceeded.limit.get() + 1;
                        let expected = if matches!(kind, LimitKind::HydrationEndpointBytes) {
                            Actual::AtLeast(witness)
                        } else {
                            Actual::Exact(witness)
                        };
                        assert_eq!(exceeded.actual, expected);
                    }
                    Output::ResourcePolicy(resolved) => {
                        // Only the bound itself, one past its value, under
                        // the capability or the policy, or the bootstrap's
                        // work past its bound; a key that stands for several
                        // values keeps only that smallest witness.
                        use crate::resolver::evaluation::Actual;

                        let evaluation = &resolved.evaluation;
                        assert!(evaluation.issues().next().is_some());
                        for issue in evaluation.issues() {
                            let (limit, actual) = match (
                                evaluation.limit(issue),
                                evaluation.bootstrap_limit(issue),
                            ) {
                                (Some(exceeded), _) => (exceeded.limit, exceeded.actual),
                                (None, Some(exceeded)) => (exceeded.limit, exceeded.actual),
                                (None, None) => panic!("{declaration:?} {issue:?}"),
                            };
                            assert!(matches!(
                                actual,
                                Actual::Exact(actual) | Actual::AtLeast(actual)
                                    if actual == limit.get() + 1
                            ));
                        }
                    }
                    Output::Construction(resolved) => {
                        // Refused at the bounds' row, naming the bound one past
                        // its value.
                        let (refusal, _) = resolved.constructed.as_ref().unwrap_err();
                        assert_eq!(refusal.number(), 1);
                        assert_eq!(refusal.bound(), super::construction_inputs::bound(kind));
                    }
                    Output::SharedEvidence(resolved) => {
                        // The Shared domain is exhausted, its terminal Finding
                        // naming the bound.
                        let (bound, _) = super::evidence_inputs::EvidenceBound::of(kind).unwrap();
                        let exhausted = &resolved.result.as_ref().unwrap().exhausted;
                        assert_eq!(
                            exhausted.as_ref().map(|(_, bound)| *bound),
                            Some(bound.exhausted())
                        );
                    }
                    Output::EntryEvidence(resolved) => {
                        // The Entry domain is exhausted, its terminal Finding
                        // naming the bound.
                        let (bound, _) = super::evidence_inputs::EvidenceBound::of(kind).unwrap();
                        let exhausted = &resolved.result.as_ref().unwrap().exhausted;
                        assert_eq!(
                            exhausted.as_ref().map(|(_, bound)| *bound),
                            Some(bound.exhausted())
                        );
                    }
                    Output::Snapshot(resolved) => {
                        // The Snapshot is admitted ending with the marker of
                        // the bound, one past its value.
                        let Prepared::Snapshot(prepared) = &candidate.prepared else {
                            unreachable!()
                        };
                        let bound = super::snapshot_inputs::bound(kind).unwrap();
                        let witness = bound.limit(&prepared.limits).get() + 1;
                        let Ok(admitted) = &**resolved else {
                            panic!("{declaration:?} is admitted");
                        };
                        let root = admitted.snapshot.root();
                        let last = crate::benchmark::snapshot_admission::markers(root).pop();
                        let marker =
                            crate::snapshot::Marker::BootstrapLimitExceeded { bound, witness };
                        assert_eq!(last, Some(marker));
                    }
                    _ => panic!("first-over must fail its owning stage"),
                }
            }
        }
    }
    assert_eq!(edges, 249);
}

#[test]
fn invalid_entry_recipes_have_exact_declared_failure_kinds_not_any_generic_failure() {
    use crate::benchmark::operation::Output;
    use crate::materialize::{Incompatibility, InputFailure};
    for declaration in declarations()
        .into_iter()
        .filter(|case| case.limit.is_none() && case.expected_kind == ExpectedKind::EntryFailure)
    {
        let candidate = prepare(&declaration).unwrap();
        let Output::Entry(Err(error)) = candidate.output else {
            panic!("expected raw-input failure");
        };
        // Each recipe has exactly one fact of its kind and no other.
        let found = match &error.reason {
            InputFailure::InvalidUtf8 { .. } => "invalid-utf8",
            InputFailure::Syntax { .. } => "syntax",
            InputFailure::Inadmissible(facts) if facts.violations.is_empty() => {
                match (facts.duplicates.as_slice(), facts.incompatible.as_slice()) {
                    ([_], []) => "duplicate",
                    ([], [value]) if value.reason == Incompatibility::InvalidUnicode => {
                        "invalid-unicode"
                    }
                    ([], [value]) if value.reason == Incompatibility::NonPortableNumber => {
                        "non-portable-number"
                    }
                    _ => "several",
                }
            }
            _ => "another",
        };
        let expected = match declaration.fixture {
            Recipe::InvalidUtf8 => "invalid-utf8",
            Recipe::InvalidJson | Recipe::TrailingToken => "syntax",
            Recipe::DuplicateKey | Recipe::EscapedDuplicateKey => "duplicate",
            Recipe::InvalidSurrogate => "invalid-unicode",
            Recipe::NonPortableNumber => "non-portable-number",
            _ => panic!("unexpected failing recipe"),
        };
        assert_eq!(found, expected, "{declaration:?}");
    }
}

#[test]
fn arbitrary_or_mutated_declarations_cannot_acquire_fixture_preparation() {
    let original = declarations().remove(0);
    let mut revision = original.clone();
    revision.fixture_revision = "unknown".into();
    let mut selector = original.clone();
    selector.selector = Selector::App;
    let mut limit = original;
    limit.limit = Some((LimitKind::Profiles, LimitEdge::Exact));
    for declaration in [revision, selector, limit] {
        assert!(matches!(
            prepare(&declaration),
            Err(PreparationFailure::UndeclaredCase)
        ));
    }
    let mut changed = declarations().remove(0);
    changed.expected_kind = ExpectedKind::Selected;
    assert!(matches!(
        prepare(&changed),
        Err(PreparationFailure::UndeclaredCase)
    ));
}

#[test]
fn every_declared_case_is_admitted_against_fixed_input_result_and_work_expectations() {
    let registry = super::registry::Registry::load().unwrap();
    let mut contexts = BTreeSet::new();
    for declaration in declarations() {
        let fixture = registry
            .prepare(&declaration)
            .unwrap_or_else(|error| panic!("{declaration:?}: {error:?}"));
        assert_eq!(fixture.declaration(), &declaration);
        assert!(contexts.insert(fixture.input_context()));
        let repeated = fixture
            .prepared()
            .once(&crate::benchmark::clock::tests::ScriptedClock::nanos([
                0, 1,
            ]))
            .unwrap()
            .output;
        assert_eq!(repeated.observe().unwrap(), fixture.expected());
        assert!(
            crate::benchmark::work::LogicalWork::observe(fixture.prepared(), &repeated)
                .unwrap()
                .matches_expected(fixture.expected_work())
        );
    }
    assert_eq!(contexts.len(), 572);
}
