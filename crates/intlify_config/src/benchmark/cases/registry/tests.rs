// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

use super::*;

use std::sync::Arc;

use serde_json::{json, Value};

use crate::benchmark::clock::tests::ScriptedClock;
use crate::benchmark::locale_resolution::Canonicalizers;
use crate::benchmark::operation::{Operation, Output};
use crate::input_limits::Bound;
use crate::materialize::materialize_file;
use crate::structural::selection::SelectorInput;

use super::super::{Recipe, Selector};

fn original() -> Document {
    serde_json::from_str(EXPECTATIONS).unwrap()
}

fn case(operation: Operation, recipe: Recipe, selector: Selector) -> Declaration {
    declarations()
        .into_iter()
        .find(|case| {
            case.operation == operation
                && case.fixture == recipe
                && case.selector == selector
                && case.limit.is_none()
        })
        .unwrap()
}

fn different_digest() -> Digest {
    Frame::new("deliberately-wrong-registry-expectation").finish()
}

#[test]
fn registry_identity_revision_codec_and_exact_inventory_are_required() {
    for (field, expected) in [
        ("identity", RegistryFailure::Identity),
        ("revision", RegistryFailure::Revision),
        ("observationCodec", RegistryFailure::ObservationCodec),
    ] {
        let mut value = serde_json::to_value(original()).unwrap();
        value[field] = json!("unknown");
        assert_eq!(
            Registry::admit_document(serde_json::from_value(value).unwrap()).err(),
            Some(expected)
        );
    }
    let mut missing = original();
    missing.rows.remove(3);
    let mut duplicate = original();
    duplicate.rows[1] = duplicate.rows[0].clone();
    let mut extra = original();
    extra.rows.push(extra.rows[0].clone());
    let mut reordered = original();
    reordered.rows.swap(0, 1);
    let mut unknown = original();
    unknown.rows[0].declaration.fixture_revision = "unknown".into();
    for document in [missing, duplicate, extra, reordered, unknown] {
        assert_eq!(
            Registry::admit_document(document).err(),
            Some(RegistryFailure::Inventory)
        );
    }
}

#[test]
fn expectation_objects_are_closed_and_nullable_fields_must_be_present() {
    let value: Value = serde_json::from_str(EXPECTATIONS).unwrap();
    for path in ["", "/rows/0", "/rows/0/declaration", "/rows/0/result"] {
        for key in value.pointer(path).unwrap().as_object().unwrap().keys() {
            let mut missing = value.clone();
            missing
                .pointer_mut(path)
                .unwrap()
                .as_object_mut()
                .unwrap()
                .remove(key);
            assert!(
                serde_json::from_value::<Document>(missing).is_err(),
                "{path}/{key}"
            );
        }
        let mut extra = value.clone();
        extra
            .pointer_mut(path)
            .unwrap()
            .as_object_mut()
            .unwrap()
            .insert("extra".into(), json!(true));
        assert!(serde_json::from_value::<Document>(extra).is_err(), "{path}");
    }
    let duplicate = EXPECTATIONS.replacen(
        "\"identity\":",
        "\"identity\": \"duplicate\", \"identity\":",
        1,
    );
    assert!(serde_json::from_str::<Document>(&duplicate).is_err());
    let null_entry = value["rows"]
        .as_array()
        .unwrap()
        .iter()
        .position(|row| row["result"]["entry"].is_null())
        .unwrap();
    let mut missing_null = value;
    missing_null["rows"][null_entry]["result"]
        .as_object_mut()
        .unwrap()
        .remove("entry");
    assert!(serde_json::from_value::<Document>(missing_null).is_err());
}

#[test]
fn planning_work_is_complete_and_checked_before_fixture_preparation() {
    let registry = Registry::load().unwrap();
    assert_eq!(registry.expectations().len(), 570);
    for row in registry.expectations() {
        assert_eq!(work_digest(row.work()).unwrap(), row.logical_work);
        let fixture = registry.prepare(row.declaration()).unwrap();
        assert!(fixture.expected_work.matches_expected(row.work()));
    }
    let mut bad = original();
    bad.rows[0].work = bad
        .rows
        .iter()
        .find(|row| row.work != bad.rows[0].work)
        .expect("the inventory includes distinct complete work vectors")
        .work
        .clone();
    assert_eq!(
        Registry::admit_document(bad).err(),
        Some(RegistryFailure::LogicalWork)
    );
    let mut bad = original();
    let mut work = serde_json::to_value(&bad.rows[0].work).unwrap();
    work["facts"][0]["observation"]["value"] = json!("1561");
    bad.rows[0].work = serde_json::from_value(work).unwrap();
    assert_eq!(
        Registry::admit_document(bad).err(),
        Some(RegistryFailure::LogicalWork)
    );
}

#[test]
fn changed_pinned_context_result_or_work_does_not_authorize_a_fixture() {
    let declaration = original().rows[0].declaration.clone();
    for (field, expected) in [
        ("/inputContext", FixtureFailure::InputContextMismatch),
        ("/result/shared", FixtureFailure::ResultMismatch),
        ("/result/entry", FixtureFailure::ResultMismatch),
    ] {
        let mut value = serde_json::to_value(original()).unwrap();
        *value["rows"][0].pointer_mut(field).unwrap() =
            serde_json::to_value(different_digest()).unwrap();
        let registry = Registry::admit_document(serde_json::from_value(value).unwrap()).unwrap();
        assert_eq!(
            registry.prepare(&declaration).err(),
            Some(expected),
            "{field}"
        );
    }
    let mut bad = original();
    bad.rows[0].logical_work = different_digest();
    assert_eq!(
        Registry::admit_document(bad).err(),
        Some(RegistryFailure::LogicalWork)
    );
}

#[test]
fn equivalent_failures_do_not_hide_different_raw_inputs() {
    let declaration = case(
        Operation::FileMaterialization,
        Recipe::InvalidJson,
        Selector::Absent,
    );
    let mut candidate = prepare(&declaration).unwrap();
    let Prepared::Entry { source, .. } = &mut candidate.prepared else {
        unreachable!()
    };
    *source = Arc::from(&b"{sad"[..]);
    let repeated = candidate
        .prepared
        .once(&ScriptedClock::nanos([0, 1]))
        .unwrap()
        .output;
    assert_eq!(repeated.observe().unwrap(), candidate.observation);
    assert!(LogicalWork::observe(&candidate.prepared, &repeated)
        .unwrap()
        .matches_expected(&candidate.logical_work));
    assert_eq!(
        Registry::load().unwrap().admit_candidate(candidate).err(),
        Some(FixtureFailure::InputContextMismatch)
    );
}

#[test]
fn operation_and_preparation_bounds_are_bound_even_when_output_would_not_change() {
    let declaration = case(
        Operation::FileMaterialization,
        Recipe::Minimal,
        Selector::Absent,
    );
    let registry = Registry::load().unwrap();
    let mut operation = prepare(&declaration).unwrap();
    let Prepared::Entry { limits, .. } = &mut operation.prepared else {
        unreachable!()
    };
    limits.raw.max_file_bytes = Bound::new(1_000_001).unwrap();
    let repeated = operation
        .prepared
        .once(&ScriptedClock::nanos([0, 1]))
        .unwrap()
        .output;
    assert_eq!(repeated.observe().unwrap(), operation.observation);
    assert_eq!(
        registry.admit_candidate(operation).err(),
        Some(FixtureFailure::InputContextMismatch)
    );

    let mut preparation = prepare(&declaration).unwrap();
    preparation.input_limits.as_mut().unwrap().value.max_nodes = Bound::new(100_001).unwrap();
    assert_eq!(
        registry.admit_candidate(preparation).err(),
        Some(FixtureFailure::InputContextMismatch)
    );

    let mut structural = prepare(&case(
        Operation::StructuralAnalysis,
        Recipe::Minimal,
        Selector::Absent,
    ))
    .unwrap();
    let Prepared::Structural(prepared) = &mut structural.prepared else {
        unreachable!()
    };
    prepared.structural.max_profiles = Bound::new(65).unwrap();
    assert_eq!(
        registry.admit_candidate(structural).err(),
        Some(FixtureFailure::InputContextMismatch)
    );
}

#[test]
fn selector_matching_does_not_accept_a_same_length_failure_or_expose_raw_content() {
    let declaration = case(
        Operation::ProfileSelection,
        Recipe::Minimal,
        Selector::Unknown,
    );
    let mut candidate = prepare(&declaration).unwrap();
    let Prepared::Select(prepared) = &mut candidate.prepared else {
        unreachable!()
    };
    let bound = prepared.stage.structural.max_profile_id_bytes;
    prepared.selector = SelectorInput::string("mystery", bound);
    let repeated = candidate
        .prepared
        .once(&ScriptedClock::nanos([0, 1]))
        .unwrap()
        .output;
    assert_eq!(repeated.observe().unwrap(), candidate.observation);
    assert!(LogicalWork::observe(&candidate.prepared, &repeated)
        .unwrap()
        .matches_expected(&candidate.logical_work));
    let error = Registry::load()
        .unwrap()
        .admit_candidate(candidate)
        .err()
        .unwrap();
    assert_eq!(
        error,
        FixtureFailure::Context(ContextFailure::SelectorMismatch)
    );
    assert!(!format!("{error:?}").contains("mystery"));

    // Normalized over-limit input has only the bound's first-over witness. The
    // registry must not recover discarded bytes or a final raw string length.
    let mut marker = prepare(&case(
        Operation::ProfileSelection,
        Recipe::Minimal,
        Selector::FirstOverByteLimit,
    ))
    .unwrap();
    let Prepared::Select(prepared) = &mut marker.prepared else {
        unreachable!()
    };
    let bound = prepared.stage.structural.max_profile_id_bytes;
    prepared.selector = SelectorInput::string(&"secret-canary".repeat(100), bound);
    assert!(Registry::load().unwrap().admit_candidate(marker).is_ok());
}

#[test]
fn authoring_context_retains_source_and_structural_preconditions_not_just_the_root_value() {
    let declaration = case(
        Operation::AuthoringConstruction,
        Recipe::Minimal,
        Selector::Absent,
    );
    let mut candidate = prepare(&declaration).unwrap();
    let padded = prepare(&case(
        Operation::AuthoringConstruction,
        Recipe::PaddedBytes,
        Selector::Absent,
    ))
    .unwrap();
    assert_eq!(candidate.observation, padded.observation);
    candidate.prepared = padded.prepared;
    assert_eq!(
        Registry::load().unwrap().admit_candidate(candidate).err(),
        Some(FixtureFailure::InputContextMismatch)
    );
}

#[test]
fn stage_context_is_bound_to_the_file_its_recipe_spells() {
    let mut candidate = prepare(&case(
        Operation::StructuralAnalysis,
        Recipe::Minimal,
        Selector::Absent,
    ))
    .unwrap();
    let Prepared::Structural(prepared) = &mut candidate.prepared else {
        unreachable!()
    };
    prepared.source = Recipe::PaddedBytes.source();
    assert_eq!(
        context::observe(&candidate),
        Err(ContextFailure::StageInputMismatch)
    );
}

#[test]
fn cached_candidate_summaries_cannot_replace_reobservation_of_actual_output() {
    let declaration = case(
        Operation::FileMaterialization,
        Recipe::Minimal,
        Selector::Absent,
    );
    let mut candidate = prepare(&declaration).unwrap();
    candidate.output = Output::Entry(materialize_file(
        Arc::from(&b"null"[..]),
        candidate.input_limits.unwrap(),
    ));
    // Leave the cached summaries equal to the pinned row deliberately.
    assert_eq!(
        Registry::load().unwrap().admit_candidate(candidate).err(),
        Some(FixtureFailure::ResultMismatch)
    );

    let mut candidate = prepare(&declaration).unwrap();
    let mut work = serde_json::to_value(&candidate.logical_work).unwrap();
    work["facts"][0]["observation"]["value"] = json!("0");
    candidate.logical_work = serde_json::from_value(work).unwrap();
    assert_eq!(
        Registry::load().unwrap().admit_candidate(candidate).err(),
        Some(FixtureFailure::LogicalWorkMismatch)
    );

    let mut candidate = prepare(&declaration).unwrap();
    candidate.observation.shared = different_digest();
    assert_eq!(
        Registry::load().unwrap().admit_candidate(candidate).err(),
        Some(FixtureFailure::ResultMismatch)
    );
}

#[test]
fn locale_resolution_preparation_and_bounds_are_bound_even_when_result_and_work_are_equal() {
    use crate::benchmark::cases::LocalePolicyResolutionRecipe as R;
    use crate::locale::fixtures::{fixture_pins, FixtureProvider};
    use crate::locale::Canonicalizer;
    use crate::resolver::locales::fixture_policy;

    let declaration = case(
        Operation::LocalePolicyResolution,
        Recipe::LocalePolicyResolution(R::Minimal),
        Selector::App,
    );
    let other = case(
        Operation::LocalePolicyResolution,
        Recipe::LocalePolicyResolution(R::OtherProfile),
        Selector::App,
    );
    let registry = Registry::load().unwrap();
    let bound = |value| Bound::new(value).unwrap();
    for change in 0..6 {
        let mut candidate = prepare(&declaration).unwrap();
        let Prepared::LocalePolicyResolution(prepared) = &mut candidate.prepared else {
            unreachable!()
        };
        match change {
            0 => prepared.policy = fixture_policy(bound(128), bound(127), bound(64)),
            1 => prepared.policy = fixture_policy(bound(128), bound(128), bound(63)),
            2 => prepared.policy = fixture_policy(bound(127), bound(128), bound(64)),
            3 => {
                prepared.canonicalizer = Canonicalizers::Finite(Arc::new(
                    Canonicalizer::bind(&fixture_pins(), Some(FixtureProvider::new()), bound(127))
                        .unwrap(),
                ));
            }
            _ => {
                let Prepared::LocalePolicyResolution(other) = prepare(&other).unwrap().prepared
                else {
                    unreachable!()
                };
                if change == 4 {
                    prepared.analysis = other.analysis;
                } else {
                    prepared.config = other.config;
                }
            }
        }
        let repeated = candidate
            .prepared
            .once(&ScriptedClock::nanos([0, 1]))
            .unwrap()
            .output;
        assert_eq!(repeated.observe().unwrap(), candidate.observation);
        assert_eq!(
            LogicalWork::observe(&candidate.prepared, &repeated).unwrap(),
            candidate.logical_work
        );
        assert_eq!(
            registry.admit_candidate(candidate).err(),
            Some(FixtureFailure::InputContextMismatch),
            "change {change}"
        );
    }
    let mut candidate = prepare(&declaration).unwrap();
    candidate.input_limits = None;
    assert_eq!(
        registry.admit_candidate(candidate).err(),
        Some(FixtureFailure::Context(
            ContextFailure::PreparationLimitsMismatch
        ))
    );
    let mut candidate = prepare(&declaration).unwrap();
    let Prepared::LocalePolicyResolution(prepared) = &mut candidate.prepared else {
        unreachable!()
    };
    prepared.selected = serde_json::from_value(json!("unknown")).unwrap();
    assert_eq!(
        registry.admit_candidate(candidate).err(),
        Some(FixtureFailure::Context(ContextFailure::LocaleInputMismatch))
    );
}

#[test]
fn candidates_cannot_be_relabelled_or_rebound_to_other_operations() {
    let declaration = case(
        Operation::FileMaterialization,
        Recipe::Minimal,
        Selector::Absent,
    );
    let registry = Registry::load().unwrap();
    let mut unknown = declaration.clone();
    unknown.fixture_revision = "unknown".into();
    assert_eq!(
        registry.prepare(&unknown).err(),
        Some(FixtureFailure::UndeclaredCase)
    );
    let mut relabelled = prepare(&declaration).unwrap();
    relabelled.declaration = case(
        Operation::FileMaterialization,
        Recipe::PaddedBytes,
        Selector::Absent,
    );
    assert_eq!(
        registry.admit_candidate(relabelled).err(),
        Some(FixtureFailure::InputContextMismatch)
    );
    let mut rebound = prepare(&declaration).unwrap();
    rebound.prepared = prepare(&case(
        Operation::AuthoringConstruction,
        Recipe::Minimal,
        Selector::Absent,
    ))
    .unwrap()
    .prepared;
    assert_eq!(
        registry.admit_candidate(rebound).err(),
        Some(FixtureFailure::Context(ContextFailure::OperationMismatch))
    );
}

/// Print candidates for an explicit review, never update files or admit them.
/// Independent semantic/fixture tests must pass before accepting any printed row.
#[test]
#[ignore = "manual owner-fixture review; never auto-update expectations"]
fn print_candidate_expectations_for_review() {
    let rows = declarations()
        .into_iter()
        .map(|declaration| {
            let candidate = prepare(&declaration).unwrap();
            FixtureExpectation {
                declaration,
                input_context: context::observe(&candidate).unwrap(),
                result: candidate.output.observe().unwrap(),
                logical_work: work_digest(&candidate.logical_work).unwrap(),
                work: candidate.logical_work,
            }
        })
        .collect();
    let document = Document {
        identity: IDENTITY.into(),
        revision: REVISION.into(),
        observation_codec: OBSERVATION_CODEC.into(),
        rows,
    };
    println!("BEGIN_OWNER_FIXTURE_CANDIDATES");
    println!("{}", serde_json::to_string_pretty(&document).unwrap());
    println!("END_OWNER_FIXTURE_CANDIDATES");
}
