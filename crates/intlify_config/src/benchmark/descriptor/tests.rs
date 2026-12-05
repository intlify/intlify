// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

use std::collections::BTreeSet;

use serde_json::{json, Value};

use crate::benchmark::instrument::tests::DESCRIPTION;
use crate::benchmark::operation::tests::operations;

use super::super::quantity::Quantity;
use super::*;

fn prepared(operation: Operation) -> Prepared {
    operations()
        .into_iter()
        .find(|prepared| prepared.operation() == operation)
        .unwrap()
}

fn clock(resolution: u64) -> ClockDescription {
    ClockDescription {
        provider: "rustix",
        provider_revision: intlify_measurement::acquisition::PROVIDER_REVISION,
        clock: "posix-clock-monotonic",
        resolution_nanoseconds: Quantity::new(resolution),
        resolution_source: "clock-getres-reported-granularity",
        conversion: "exact-integer-nanoseconds",
    }
}

#[test]
fn all_active_pairs_keep_distinct_owner_boundaries_and_exact_method_meaning() {
    let mut pairs = BTreeSet::new();
    let mut identities = BTreeSet::new();
    for operation in &operations() {
        let descriptors = Descriptors::for_acquisition(operation, clock(100));
        assert!(descriptors.validate(operation, clock(100)).is_empty());
        let wire = serde_json::to_vec(&descriptors).unwrap();
        let decoded: Descriptors = serde_json::from_slice(&wire).unwrap();
        assert_eq!(decoded, descriptors);
        assert!(decoded.validate(operation, clock(100)).is_empty());
        let boundary = &decoded.boundary;
        assert!(pairs.insert((boundary.phase.clone(), boundary.cost.clone())));
        assert!(identities.insert(boundary.identity.clone()));
        let nested = operation.operation() == Operation::LocaleCanonicalization;
        assert_eq!(
            boundary.occurrence_policy,
            if nested {
                "sequential-aggregate"
            } else {
                "single"
            }
        );
        assert_eq!(
            boundary.included_markers.first(),
            Some(&boundary.first_included_marker)
        );
        assert_eq!(
            boundary.included_markers.last(),
            Some(&boundary.final_included_marker)
        );
        assert_eq!(boundary.direct_parents.is_empty(), !nested);
        let Method::Duration(method) = &decoded.method else {
            panic!("a duration case is timed");
        };
        assert_eq!(method.metric, "wall_duration");
        assert_eq!(method.canonical_unit, "nanosecond");
        assert_eq!(method.sample_aggregation_kind, "batch_total");
        assert_eq!(method.numeric_decision_eligibility, "qualified-runner");
        assert!(!method.estimated_overhead_subtraction);
    }
    assert_eq!(pairs.len(), 20);
    assert_eq!(identities.len(), 20);
}

/// An end-to-end boundary names the component boundary of each stage its
/// invocation runs, its entry's materialization's first; a replay's names
/// those from structural admission through the Shared projection stage.
/// Canonicalization nests in locale policy resolution, whose boundary names
/// it as its one child, so neither names it; no other component names a
/// child.
#[test]
fn an_end_to_end_boundary_names_the_component_boundaries_it_includes() {
    // No invocation builds an authoring model or constructs a resolver, and
    // each materializes only its own entry.
    let excluded = [
        Operation::AuthoringConstruction,
        Operation::ConstructionAuthorityAdmission,
        Operation::ConstructionIdentity,
        Operation::FileMaterialization,
        Operation::ProgrammaticSnapshotAdmission,
        Operation::LocaleCanonicalization,
    ];
    let components = Operation::ALL
        .into_iter()
        .filter(|operation| operation.phase() != "profile_resolve_e2e")
        .filter(|operation| !excluded.contains(operation));
    let rest: Vec<String> = components.map(|child| child.boundary().into()).collect();
    for operation in Operation::ALL {
        let boundary = Boundary::for_operation(operation);
        let entry = match operation {
            Operation::FileEntryCompleteWorkflow => Operation::FileMaterialization,
            Operation::ProgrammaticEntryCompleteWorkflow => {
                Operation::ProgrammaticSnapshotAdmission
            }
            Operation::MaterializedReresolution => {
                let stages = [Operation::EntryEvidence, Operation::OutcomeFinalization];
                let replayed = stages.map(|stage| stage.boundary().to_owned());
                let (included, after) = rest.split_at(rest.len() - 2);
                assert_eq!(
                    (&boundary.direct_children[..], after),
                    (included, &replayed[..])
                );
                continue;
            }
            Operation::LocalePolicyResolution => {
                assert_eq!(
                    boundary.direct_children,
                    [Operation::LocaleCanonicalization.boundary()]
                );
                continue;
            }
            _ => {
                assert!(boundary.direct_children.is_empty(), "{operation:?}");
                continue;
            }
        };
        let (first, others) = boundary.direct_children.split_first().unwrap();
        assert_eq!((first.as_str(), others), (entry.boundary(), &rest[..]));
    }
}

/// A component nests in another only where the registry declares it:
/// canonicalization, one interval over its whole sequence, in locale policy
/// resolution. No other boundary names a parent, and a descriptor naming
/// any other parent, or dropping the declared one, is refused.
#[test]
fn only_the_declared_nesting_names_a_parent() {
    let nested = Operation::LocaleCanonicalization;
    let parent = Operation::LocalePolicyResolution;
    let foreign = Operation::FileEntryCompleteWorkflow.boundary().to_owned();
    for operation in Operation::ALL {
        let boundary = Boundary::for_operation(operation);
        if operation == nested {
            assert_eq!(boundary.direct_parents, [parent.boundary()]);
            assert_eq!(boundary.occurrence_policy, "sequential-aggregate");
        } else {
            assert!(boundary.direct_parents.is_empty(), "{operation:?}");
            assert_eq!(boundary.occurrence_policy, "single", "{operation:?}");
        }
        let memory = Boundary::for_memory(operation);
        assert!(memory.is_none_or(|memory| memory.direct_parents.is_empty()));
    }
    let canonicalization = prepared(nested);
    let valid = Descriptors::for_acquisition(&canonicalization, clock(10));
    assert!(valid.validate(&canonicalization, clock(10)).is_empty());
    for parents in [
        Vec::new(),
        vec![foreign.clone()],
        vec![parent.boundary().to_owned(), foreign.clone()],
    ] {
        let mut changed = valid.clone();
        changed.boundary.direct_parents = parents;
        assert_eq!(
            changed.validate(&canonicalization, clock(10)),
            vec![DescriptorIssue::BoundaryMismatch]
        );
    }
    let mut single = valid;
    single.boundary.occurrence_policy = "single".into();
    assert_eq!(
        single.validate(&canonicalization, clock(10)),
        vec![DescriptorIssue::BoundaryMismatch]
    );
    let resolution = prepared(parent);
    let mut named = Descriptors::for_acquisition(&resolution, clock(10));
    named.boundary.direct_parents.push(foreign);
    assert_eq!(
        named.validate(&resolution, clock(10)),
        vec![DescriptorIssue::BoundaryMismatch]
    );
}

/// A construction case builds a fresh resolver in every interval; the
/// identity reuses the resolver its preparation built.
#[test]
fn construction_builds_a_fresh_resolver_and_the_identity_reuses_one() {
    let state = |operation| prepared_core(operation, None, None).engine_state;
    assert_eq!(state(Operation::ConstructionAuthorityAdmission), "fresh");
    assert_eq!(state(Operation::ConstructionIdentity), "reused");
    assert_eq!(state(Operation::HydrationRelationValidation), "reused");
    // Both bind the construction input they were prepared from; no other
    // case does.
    for operation in Operation::ALL {
        let descriptors = Descriptors::for_acquisition(&prepared(operation), clock(100));
        assert_eq!(
            descriptors.construction_input.is_some(),
            matches!(
                operation,
                Operation::ConstructionAuthorityAdmission | Operation::ConstructionIdentity
            ),
            "{operation:?}"
        );
    }
}

#[test]
fn wrong_operation_and_mutated_marker_order_or_nesting_are_rejected() {
    let operation = &prepared(Operation::FileMaterialization);
    let valid = Descriptors::for_acquisition(operation, clock(10));
    assert_eq!(
        valid.validate(&prepared(Operation::StructuralAnalysis), clock(10)),
        vec![DescriptorIssue::BoundaryMismatch]
    );
    let mut reordered = valid.clone();
    reordered.boundary.included_markers.reverse();
    assert_eq!(
        reordered.validate(operation, clock(10)),
        vec![DescriptorIssue::BoundaryMismatch]
    );
    let mut nested = valid;
    nested
        .boundary
        .direct_parents
        .push("invented-workflow".into());
    assert_eq!(
        nested.validate(operation, clock(10)),
        vec![DescriptorIssue::BoundaryMismatch]
    );
}

#[test]
fn every_descriptor_leaf_is_validated_not_just_identity_and_revision() {
    for operation in &operations() {
        let descriptors = Descriptors::for_acquisition(operation, clock(17));
        let original = serde_json::to_value(descriptors).unwrap();
        let mut paths = Vec::new();
        leaf_paths(&original, "", &mut paths);
        assert!(paths.len() > 50, "include every policy and placement field");
        for path in paths {
            let mut tampered = original.clone();
            let value = tampered.pointer_mut(&path).unwrap();
            *value = match value {
                Value::Bool(value) => Value::Bool(!*value),
                _ => json!("__unexpected_descriptor_value"),
            };
            // Decoding or validation against separate acquisition must reject.
            if let Ok(decoded) = serde_json::from_value::<Descriptors>(tampered) {
                assert!(
                    !decoded.validate(operation, clock(17)).is_empty(),
                    "unvalidated field {path} for {:?}",
                    operation.operation()
                );
            }
        }
    }
}

fn leaf_paths(value: &Value, path: &str, output: &mut Vec<String>) {
    match value {
        Value::Object(object) => {
            for (key, value) in object {
                // All owner descriptor field names are fixed ASCII, not input
                // identifiers requiring pointer escaping.
                leaf_paths(value, &format!("{path}/{key}"), output);
            }
        }
        Value::Array(array) if !array.is_empty() => {
            for (index, value) in array.iter().enumerate() {
                leaf_paths(value, &format!("{path}/{index}"), output);
            }
        }
        _ => output.push(path.into()),
    }
}

#[test]
fn missing_or_unknown_fields_cannot_supply_implicit_method_defaults() {
    for operation in &operations() {
        let original =
            serde_json::to_value(Descriptors::for_acquisition(operation, clock(1))).unwrap();
        let mut paths = vec![
            "",
            "/boundary",
            "/method",
            "/method/optimizationBarrier",
            "/clockObservation",
            "/execution",
            "/execution/outputBufferState",
        ];
        if matches!(
            operation.operation(),
            Operation::LocaleCanonicalization | Operation::LocalePolicyResolution
        ) {
            paths.extend([
                "/localeInput",
                "/localeInput/specification",
                "/localeInput/dataset",
                "/localeInput/provider",
                "/localeInput/providerSchema",
            ]);
        }
        if operation.operation() == Operation::LocalePolicyResolution {
            paths.push("/localePolicyResolutionInput");
        }
        for path in paths {
            let mut extra = original.clone();
            extra
                .pointer_mut(path)
                .unwrap()
                .as_object_mut()
                .unwrap()
                .insert("unknown".into(), json!(true));
            assert!(
                serde_json::from_value::<Descriptors>(extra).is_err(),
                "{path}"
            );
            for key in original.pointer(path).unwrap().as_object().unwrap().keys() {
                let mut missing = original.clone();
                missing
                    .pointer_mut(path)
                    .unwrap()
                    .as_object_mut()
                    .unwrap()
                    .remove(key);
                // A memory case reads no clock, so descriptors without one
                // decode, but they are not this duration case's.
                if path.is_empty() && key == "clockObservation" {
                    let decoded: Descriptors = serde_json::from_value(missing).unwrap();
                    assert!(decoded
                        .validate(operation, clock(1))
                        .contains(&DescriptorIssue::ClockBindingMismatch));
                    continue;
                }
                assert!(
                    serde_json::from_value::<Descriptors>(missing).is_err(),
                    "{path}/{key}"
                );
            }
        }
    }
}

#[test]
fn resolution_is_bound_to_the_actual_acquisition_not_storage_precision() {
    let operation = &prepared(Operation::FileMaterialization);
    let valid = Descriptors::for_acquisition(operation, clock(100));
    assert_eq!(
        valid.validate(operation, clock(1)),
        vec![DescriptorIssue::ClockBindingMismatch]
    );
    let zero = Descriptors::for_acquisition(operation, clock(0));
    assert_eq!(
        zero.validate(operation, clock(0)),
        vec![DescriptorIssue::InvalidClockObservation]
    );
    let mut unqualified_source = clock(1);
    unqualified_source.resolution_source = "guessed-from-nanosecond-storage";
    assert_eq!(
        Descriptors::for_acquisition(operation, unqualified_source)
            .validate(operation, unqualified_source),
        vec![DescriptorIssue::InvalidClockObservation]
    );
}

#[test]
fn observational_profile_cannot_relax_the_duration_methods_eligibility() {
    let operation = &prepared(Operation::StructuralAnalysis);
    let mut changed = Descriptors::for_acquisition(operation, clock(1));
    let Method::Duration(method) = &mut changed.method else {
        panic!("a duration case is timed");
    };
    method.numeric_decision_eligibility = "observational-only".into();
    assert_eq!(
        changed.validate(operation, clock(1)),
        vec![DescriptorIssue::MethodMismatch]
    );
}

#[test]
fn cache_heap_scratch_and_output_states_are_independent_and_not_inferred() {
    let operation = &prepared(Operation::ProfileSelection);
    let original = Descriptors::for_acquisition(operation, clock(1));
    assert_eq!(original.execution.cache_state, "disabled");
    assert_eq!(original.execution.managed_heap_state, "not-applicable");
    assert_eq!(original.execution.scratch_reuse_state, "fresh");
    assert_eq!(
        original.execution.output_buffer_state,
        OutputBuffer::Applicable {
            ownership: "caller-owned".into(),
            reuse: "fresh".into()
        }
    );
    let mut changed = original;
    changed.execution.scratch_reuse_state = "reset-reused".into();
    assert_eq!(
        changed.validate(operation, clock(1)),
        vec![DescriptorIssue::ExecutionMismatch]
    );
}

#[test]
fn locale_data_is_resident_but_has_no_mutable_scratch_or_output_buffer() {
    let operation = &prepared(Operation::LocaleCanonicalization);
    let descriptors = Descriptors::for_acquisition(operation, clock(1));
    assert_eq!(descriptors.execution.engine_state, "reused");
    assert_eq!(descriptors.execution.initial_preparation_state, "resident");
    assert_eq!(descriptors.execution.cache_state, "disabled");
    assert_eq!(descriptors.execution.scratch_reuse_state, "not-applicable");
    assert_eq!(
        descriptors.execution.output_buffer_state,
        OutputBuffer::NotApplicable {}
    );
    let encoded = serde_json::to_value(&descriptors).unwrap();
    assert_eq!(
        encoded["execution"]["outputBufferState"],
        json!({"state": "not-applicable"})
    );
    assert_eq!(encoded["localeInput"]["identifierByteLimit"], "128");
    assert_eq!(encoded["localeInput"]["identifierByteUnit"], "utf8-octet");
    assert_eq!(
        encoded["localeInput"]["providerReuse"],
        "resident-immutable-provider-reused-between-invocations"
    );
    assert_eq!(
        encoded["localeInput"]["canonicalValueStorage"],
        "result-shares-immutable-provider-storage"
    );
    // Required-nullable: absence is rejected during decoding; null on the
    // locale operation cannot suppress actual provider/data validation.
    let mut changed = encoded;
    changed["localeInput"] = Value::Null;
    let changed: Descriptors = serde_json::from_value(changed).unwrap();
    assert_eq!(
        changed.validate(operation, clock(1)),
        vec![DescriptorIssue::LocaleInputBindingMismatch]
    );
}

/// Each execution state field holds only the value of the state the case
/// runs in: every other value the common vocabulary names for it is refused,
/// on a case with an output buffer and on one without, whether another
/// process, engine, preparation, cache, runtime compilation, managed heap,
/// or scratch state, or an output buffer of another ownership or reuse, or
/// none where the case has one, or one where it has none.
#[test]
fn every_other_value_of_each_execution_state_field_is_refused() {
    const FIELDS: [(&str, &[&str]); 7] = [
        ("processState", &["fresh-process", "reused-process"]),
        ("engineState", &["fresh", "reused"]),
        ("initialPreparationState", &["absent", "resident"]),
        ("cacheState", &["disabled", "enabled"]),
        (
            "runtimeCompilationState",
            &[
                "not-applicable",
                "ahead-of-time",
                "interpreter",
                "jit-cold",
                "jit-warmed",
                "platform-managed",
            ],
        ),
        (
            "managedHeapState",
            &[
                "not-applicable",
                "natural",
                "forced-collection-before-case",
                "forced-collection-before-sample",
                "declared-precondition",
            ],
        ),
        (
            "scratchReuseState",
            &["not-applicable", "fresh", "reset-reused"],
        ),
    ];
    let mut buffers = vec![json!({"state": "not-applicable"})];
    for ownership in ["producer-owned", "caller-owned", "recycle-pool"] {
        for reuse in ["fresh", "reset-reused"] {
            buffers.push(json!({"state": "applicable", "ownership": ownership, "reuse": reuse}));
        }
    }
    for operation in [
        Operation::ProfileSelection,
        Operation::LocaleCanonicalization,
    ] {
        let operation = &prepared(operation);
        let original =
            serde_json::to_value(Descriptors::for_acquisition(operation, clock(1))).unwrap();
        let values = FIELDS
            .iter()
            .flat_map(|(field, values)| values.iter().map(|value| (*field, json!(value))))
            .chain(
                buffers
                    .iter()
                    .map(|buffer| ("outputBufferState", buffer.clone())),
            );
        let mut refused = 0;
        for (field, value) in values {
            let own = original["execution"][field] == value;
            let mut changed = original.clone();
            changed["execution"][field] = value;
            let changed: Descriptors = serde_json::from_value(changed).unwrap();
            let issues = changed.validate(operation, clock(1));
            if own {
                assert!(issues.is_empty(), "{field}");
            } else {
                assert_eq!(issues, [DescriptorIssue::ExecutionMismatch], "{field}");
                refused += 1;
            }
        }
        // Of the 29 values, each field's own one holds.
        assert_eq!(refused, 21, "{:?}", operation.operation());
    }
}

#[test]
fn icu4x_descriptors_record_the_engine_state_and_the_admitted_binding() {
    use crate::benchmark::cases::prepare::prepare;
    use crate::benchmark::cases::{declarations, Engine, LocalePolicyResolutionRecipe, Recipe};

    let prepare = |engine| {
        let input = LocalePolicyResolutionRecipe::EveryRole;
        let case = declarations()
            .into_iter()
            .find(|case| case.fixture == Recipe::Icu4xLocaleCanonicalization { input, engine })
            .unwrap();
        prepare(&case).unwrap().prepared
    };
    let reused = prepare(Engine::Reused);
    let fresh = prepare(Engine::Fresh);
    let descriptors = Descriptors::for_acquisition(&reused, clock(1));
    assert!(descriptors.validate(&reused, clock(1)).is_empty());
    assert_eq!(
        descriptors.boundary,
        Boundary::for_operation(Operation::LocaleCanonicalization)
    );
    // Unlike the finite provider, each call works in and returns new storage.
    assert_eq!(
        descriptors.execution,
        Execution {
            process_state: "reused-process".into(),
            engine_state: "reused".into(),
            initial_preparation_state: "resident".into(),
            cache_state: "disabled".into(),
            runtime_compilation_state: "ahead-of-time".into(),
            managed_heap_state: "not-applicable".into(),
            scratch_reuse_state: "fresh".into(),
            output_buffer_state: OutputBuffer::Applicable {
                ownership: "caller-owned".into(),
                reuse: "fresh".into()
            },
        }
    );
    let encoded = serde_json::to_value(&descriptors).unwrap();
    assert_eq!(encoded["localeInput"], Value::Null);
    assert_eq!(encoded["localeCoreInput"], Value::Null);
    assert_eq!(
        encoded["admittedLocaleInput"]["providerReuse"],
        "resident-admitted-provider-reused-between-invocations"
    );
    let other = Descriptors::for_acquisition(&fresh, clock(1));
    assert!(other.validate(&fresh, clock(1)).is_empty());
    assert_eq!(
        Execution {
            engine_state: "reused".into(),
            ..other.execution.clone()
        },
        descriptors.execution
    );
    assert_eq!(other.execution.engine_state, "fresh");
    // Neither engine's record passes for the other.
    assert_eq!(
        other.validate(&reused, clock(1)),
        vec![
            DescriptorIssue::ExecutionMismatch,
            DescriptorIssue::LocaleInputBindingMismatch
        ]
    );
    // Required-nullable: the admitted facts cannot be dropped.
    let mut changed = encoded;
    changed["admittedLocaleInput"] = Value::Null;
    let changed: Descriptors = serde_json::from_value(changed).unwrap();
    assert_eq!(
        changed.validate(&reused, clock(1)),
        vec![DescriptorIssue::LocaleInputBindingMismatch]
    );
    for operation in &operations() {
        assert_eq!(
            Descriptors::for_acquisition(operation, clock(1)).admitted_locale_input,
            None
        );
    }
}

#[test]
fn locale_resolution_descriptor_binds_its_bounds_roles_and_actual_reuse() {
    let mut operation = prepared(Operation::LocalePolicyResolution);
    let descriptors = Descriptors::for_acquisition(&operation, clock(1));
    assert_eq!(descriptors.execution.scratch_reuse_state, "fresh");
    assert_eq!(descriptors.execution.cache_state, "disabled");
    let encoded = serde_json::to_value(&descriptors).unwrap();
    let input = &encoded["localePolicyResolutionInput"];
    assert_eq!(input["localeOccurrenceLimit"], "128");
    assert_eq!(input["requestedLocaleLimit"], "64");
    assert_eq!(input["identifierByteLimit"], "128");
    assert_eq!(input["occurrenceDomain"].as_array().unwrap().len(), 10);
    assert_eq!(input["selectedProfile"], "app");
    assert_eq!(encoded["localeInput"]["identifierByteLimit"], "128");
    let Prepared::LocalePolicyResolution(locales) = &mut operation else {
        unreachable!()
    };
    let bound = |value| crate::input_limits::Bound::new(value).unwrap();
    locales.policy = crate::resolver::locales::fixture_policy(bound(128), bound(127), bound(64));
    assert_eq!(
        descriptors.validate(&operation, clock(1)),
        [DescriptorIssue::LocalePolicyResolutionInputBindingMismatch]
    );
    let original = prepared(Operation::LocalePolicyResolution);
    for field in ["localePolicyResolutionInput", "localeInput"] {
        let mut missing = encoded.clone();
        missing[field] = Value::Null;
        let decoded: Descriptors = serde_json::from_value(missing).unwrap();
        assert!(!decoded.validate(&original, clock(1)).is_empty());
    }
}

#[test]
fn resource_policy_descriptor_binds_the_capability_and_the_collection() {
    use crate::boundary::capability::ImplementationCapability;

    let mut operation = prepared(Operation::ResourcePolicyBootstrap);
    let descriptors = Descriptors::for_acquisition(&operation, clock(1));
    assert_eq!(descriptors.execution.scratch_reuse_state, "fresh");
    let encoded = serde_json::to_value(&descriptors).unwrap();
    let input = &encoded["resourcePolicyInput"];
    assert_eq!(input["selectedProfile"], "app");
    assert_eq!(input["submittedMembers"], "1");
    assert_eq!(input["artifactLimit"], "1000");
    assert_eq!(input["profileIdByteLimit"], "256");
    for field in [
        "localeInput",
        "localePolicyResolutionInput",
        "admittedLocaleInput",
        "artifactCollectionInput",
        "resolvedBindingInput",
        "targetAndGroupInput",
        "hydrationRelationInput",
    ] {
        assert_eq!(encoded[field], Value::Null, "{field}");
    }
    let Prepared::ResourcePolicy(policy) = &mut operation else {
        unreachable!()
    };
    let mut limits = policy.capability.policy_comparable().clone();
    limits.artifact_admission.max_artifacts = crate::input_limits::Bound::new(999).unwrap();
    policy.capability = ImplementationCapability::fixture_owned(limits);
    assert_eq!(
        descriptors.validate(&operation, clock(1)),
        [DescriptorIssue::ResourcePolicyInputBindingMismatch]
    );
    let original = prepared(Operation::ResourcePolicyBootstrap);
    let mut missing = encoded;
    missing["resourcePolicyInput"] = Value::Null;
    let decoded: Descriptors = serde_json::from_value(missing).unwrap();
    assert_eq!(
        decoded.validate(&original, clock(1)),
        [DescriptorIssue::ResourcePolicyInputBindingMismatch]
    );
    for operation in &operations() {
        assert_eq!(
            Descriptors::for_acquisition(operation, clock(1))
                .resource_policy_input
                .is_some(),
            operation.operation() == Operation::ResourcePolicyBootstrap
        );
    }
}

#[test]
fn artifact_collection_descriptor_binds_the_policy_and_the_collection() {
    use crate::resolver::limits::ConfirmedPolicy;

    let mut operation = prepared(Operation::ArtifactCollectionAdmission);
    let descriptors = Descriptors::for_acquisition(&operation, clock(1));
    assert_eq!(descriptors.execution.scratch_reuse_state, "fresh");
    let encoded = serde_json::to_value(&descriptors).unwrap();
    // 015's pair for the complete collection admission.
    let boundary = &encoded["boundary"];
    assert_eq!(boundary["identity"], "artifact-collection-admission/0");
    assert_eq!(boundary["phase"], "profile_artifact_admit");
    assert_eq!(boundary["cost"], "complete_artifact_collection_admission");
    let input = &encoded["artifactCollectionInput"];
    assert_eq!(input["submittedMembers"], "1");
    assert_eq!(input["artifactLimit"], "1000");
    for field in [
        "localeInput",
        "localePolicyResolutionInput",
        "admittedLocaleInput",
        "resourcePolicyInput",
        "resolvedBindingInput",
        "targetAndGroupInput",
        "hydrationRelationInput",
    ] {
        assert_eq!(encoded[field], Value::Null, "{field}");
    }
    let Prepared::ArtifactCollection(collection) = &mut operation else {
        unreachable!()
    };
    let mut limits = collection.policy.limits().clone();
    limits.artifact_admission.max_artifacts = crate::input_limits::Bound::new(999).unwrap();
    collection.policy = ConfirmedPolicy::fixture_owned(limits);
    assert_eq!(
        descriptors.validate(&operation, clock(1)),
        [DescriptorIssue::ArtifactCollectionInputBindingMismatch]
    );
    let original = prepared(Operation::ArtifactCollectionAdmission);
    let mut missing = encoded;
    missing["artifactCollectionInput"] = Value::Null;
    let decoded: Descriptors = serde_json::from_value(missing).unwrap();
    assert_eq!(
        decoded.validate(&original, clock(1)),
        [DescriptorIssue::ArtifactCollectionInputBindingMismatch]
    );
    for operation in &operations() {
        assert_eq!(
            Descriptors::for_acquisition(operation, clock(1))
                .artifact_collection_input
                .is_some(),
            operation.operation() == Operation::ArtifactCollectionAdmission
        );
    }
}

#[test]
fn resolved_binding_descriptor_binds_the_configuration_and_the_collection() {
    use crate::benchmark::cases::prepare::prepare;
    use crate::benchmark::cases::{declarations, Recipe, ResolvedBindingRecipe};

    let mut operation = prepared(Operation::ResolvedBindingConstruction);
    let descriptors = Descriptors::for_acquisition(&operation, clock(1));
    assert_eq!(descriptors.execution.scratch_reuse_state, "fresh");
    let encoded = serde_json::to_value(&descriptors).unwrap();
    // 015's pair for the exact resolution and the bindings.
    let boundary = &encoded["boundary"];
    assert_eq!(boundary["identity"], "resolved-binding-construction/0");
    assert_eq!(boundary["phase"], "profile_artifact_admit");
    assert_eq!(boundary["cost"], "resolved_binding_construction");
    let input = &encoded["resolvedBindingInput"];
    assert_eq!(input["selectedProfile"], "app");
    assert_eq!(input["submittedMembers"], "6");
    for field in [
        "localeInput",
        "localePolicyResolutionInput",
        "admittedLocaleInput",
        "resourcePolicyInput",
        "artifactCollectionInput",
        "targetAndGroupInput",
        "hydrationRelationInput",
    ] {
        assert_eq!(encoded[field], Value::Null, "{field}");
    }
    // Another collection is another input.
    let every = declarations()
        .into_iter()
        .find(|case| case.fixture == Recipe::ResolvedBinding(ResolvedBindingRecipe::EveryReference))
        .unwrap();
    let Prepared::ResolvedBinding(other) = prepare(&every).unwrap().prepared else {
        unreachable!()
    };
    let Prepared::ResolvedBinding(bindings) = &mut operation else {
        unreachable!()
    };
    bindings.collection = other.collection;
    assert_eq!(
        descriptors.validate(&operation, clock(1)),
        [DescriptorIssue::ResolvedBindingInputBindingMismatch]
    );
    let original = prepared(Operation::ResolvedBindingConstruction);
    let mut missing = encoded;
    missing["resolvedBindingInput"] = Value::Null;
    let decoded: Descriptors = serde_json::from_value(missing).unwrap();
    assert_eq!(
        decoded.validate(&original, clock(1)),
        [DescriptorIssue::ResolvedBindingInputBindingMismatch]
    );
    for operation in &operations() {
        assert_eq!(
            Descriptors::for_acquisition(operation, clock(1))
                .resolved_binding_input
                .is_some(),
            operation.operation() == Operation::ResolvedBindingConstruction
        );
    }
}

#[test]
fn target_and_group_descriptor_binds_the_configuration_and_the_collection() {
    use crate::benchmark::cases::prepare::prepare;
    use crate::benchmark::cases::{declarations, Recipe, TargetAndGroupRecipe};

    let mut operation = prepared(Operation::TargetAndGroupResolution);
    let descriptors = Descriptors::for_acquisition(&operation, clock(1));
    // Each invocation builds its own evaluation and state: nothing of one is
    // reused by the next.
    assert_eq!(descriptors.execution.scratch_reuse_state, "fresh");
    let encoded = serde_json::to_value(&descriptors).unwrap();
    // 015's first pair of the target and group resolution.
    let boundary = &encoded["boundary"];
    assert_eq!(boundary["identity"], "target-and-group-resolution/0");
    assert_eq!(boundary["phase"], "profile_target_group_resolve");
    assert_eq!(boundary["cost"], "target_and_group_resolution");
    let input = &encoded["targetAndGroupInput"];
    assert_eq!(input["selectedProfile"], "app");
    assert_eq!(input["submittedMembers"], "6");
    for field in [
        "localeInput",
        "localePolicyResolutionInput",
        "admittedLocaleInput",
        "resourcePolicyInput",
        "artifactCollectionInput",
        "resolvedBindingInput",
        "hydrationRelationInput",
    ] {
        assert_eq!(encoded[field], Value::Null, "{field}");
    }
    // Another collection is another input.
    let storefront = declarations()
        .into_iter()
        .find(|case| {
            case.fixture == Recipe::TargetAndGroup(TargetAndGroupRecipe::Storefront)
                && case.limit.is_none()
        })
        .unwrap();
    let Prepared::TargetAndGroup(other) = prepare(&storefront).unwrap().prepared else {
        unreachable!()
    };
    let Prepared::TargetAndGroup(targets) = &mut operation else {
        unreachable!()
    };
    targets.collection = other.collection;
    assert_eq!(
        descriptors.validate(&operation, clock(1)),
        [DescriptorIssue::TargetAndGroupInputBindingMismatch]
    );
    let original = prepared(Operation::TargetAndGroupResolution);
    let mut missing = encoded;
    missing["targetAndGroupInput"] = Value::Null;
    let decoded: Descriptors = serde_json::from_value(missing).unwrap();
    assert_eq!(
        decoded.validate(&original, clock(1)),
        [DescriptorIssue::TargetAndGroupInputBindingMismatch]
    );
    for operation in &operations() {
        assert_eq!(
            Descriptors::for_acquisition(operation, clock(1))
                .target_and_group_input
                .is_some(),
            operation.operation() == Operation::TargetAndGroupResolution
        );
    }
}

#[test]
fn hydration_relation_descriptor_binds_the_configuration_and_the_collection() {
    use crate::benchmark::cases::prepare::prepare;
    use crate::benchmark::cases::{declarations, HydrationRecipe, Recipe};

    let mut operation = prepared(Operation::HydrationRelationValidation);
    let descriptors = Descriptors::for_acquisition(&operation, clock(1));
    // Each invocation builds its own evaluation and state.
    assert_eq!(descriptors.execution.scratch_reuse_state, "fresh");
    let encoded = serde_json::to_value(&descriptors).unwrap();
    // 015's second pair of the target and group resolution.
    let boundary = &encoded["boundary"];
    assert_eq!(boundary["identity"], "hydration-relation-validation/0");
    assert_eq!(boundary["phase"], "profile_target_group_resolve");
    assert_eq!(boundary["cost"], "hydration_relation_validation");
    let input = &encoded["hydrationRelationInput"];
    assert_eq!(input["selectedProfile"], "app");
    assert_eq!(input["submittedMembers"], "7");
    for field in [
        "localeInput",
        "localePolicyResolutionInput",
        "admittedLocaleInput",
        "resourcePolicyInput",
        "artifactCollectionInput",
        "resolvedBindingInput",
        "targetAndGroupInput",
    ] {
        assert_eq!(encoded[field], Value::Null, "{field}");
    }
    // Another collection is another input.
    let fan = declarations()
        .into_iter()
        .find(|case| {
            case.fixture == Recipe::Hydration(HydrationRecipe::FanOutFanIn) && case.limit.is_none()
        })
        .unwrap();
    let Prepared::Hydration(other) = prepare(&fan).unwrap().prepared else {
        unreachable!()
    };
    let Prepared::Hydration(hydration) = &mut operation else {
        unreachable!()
    };
    hydration.collection = other.collection;
    assert_eq!(
        descriptors.validate(&operation, clock(1)),
        [DescriptorIssue::HydrationRelationInputBindingMismatch]
    );
    let original = prepared(Operation::HydrationRelationValidation);
    let mut missing = encoded;
    missing["hydrationRelationInput"] = Value::Null;
    let decoded: Descriptors = serde_json::from_value(missing).unwrap();
    assert_eq!(
        decoded.validate(&original, clock(1)),
        [DescriptorIssue::HydrationRelationInputBindingMismatch]
    );
    for operation in &operations() {
        assert_eq!(
            Descriptors::for_acquisition(operation, clock(1))
                .hydration_relation_input
                .is_some(),
            operation.operation() == Operation::HydrationRelationValidation
        );
    }
}

#[test]
fn shared_evidence_descriptor_binds_the_collection() {
    let mut operation = prepared(Operation::SharedEvidence);
    let descriptors = Descriptors::for_acquisition(&operation, clock(1));
    // Each invocation builds its own evaluation.
    assert_eq!(descriptors.execution.scratch_reuse_state, "fresh");
    let encoded = serde_json::to_value(&descriptors).unwrap();
    // 015's first Evidence materialization stage, of a file entry.
    let boundary = &encoded["boundary"];
    assert_eq!(boundary["identity"], "shared-evidence-projection/0");
    assert_eq!(boundary["phase"], "profile_evidence_materialize");
    assert_eq!(boundary["cost"], "shared_evidence");
    let input = &encoded["sharedEvidenceInput"];
    assert_eq!(input["entryKind"], "file");
    assert_eq!(input["submittedMembers"], "9");
    for field in [
        "localeInput",
        "localePolicyResolutionInput",
        "admittedLocaleInput",
        "resourcePolicyInput",
        "artifactCollectionInput",
        "resolvedBindingInput",
        "targetAndGroupInput",
        "hydrationRelationInput",
        "constructionInput",
        "entryEvidenceInput",
        "outcomeFinalizationInput",
    ] {
        assert_eq!(encoded[field], Value::Null, "{field}");
    }
    // Another collection, of seven members, is another input.
    let Prepared::Hydration(other) = prepared(Operation::HydrationRelationValidation) else {
        unreachable!()
    };
    let Prepared::SharedEvidence(evidence) = &mut operation else {
        unreachable!()
    };
    evidence.collection = other.collection;
    assert_eq!(
        descriptors.validate(&operation, clock(1)),
        [DescriptorIssue::SharedEvidenceInputBindingMismatch]
    );
    let original = prepared(Operation::SharedEvidence);
    let mut missing = encoded;
    missing["sharedEvidenceInput"] = Value::Null;
    let decoded: Descriptors = serde_json::from_value(missing).unwrap();
    assert_eq!(
        decoded.validate(&original, clock(1)),
        [DescriptorIssue::SharedEvidenceInputBindingMismatch]
    );
    for operation in &operations() {
        assert_eq!(
            Descriptors::for_acquisition(operation, clock(1))
                .shared_evidence_input
                .is_some(),
            operation.operation() == Operation::SharedEvidence
        );
    }
}

#[test]
fn entry_evidence_descriptor_binds_the_collection() {
    let mut operation = prepared(Operation::EntryEvidence);
    let descriptors = Descriptors::for_acquisition(&operation, clock(1));
    // Each invocation builds its own evaluation.
    assert_eq!(descriptors.execution.scratch_reuse_state, "fresh");
    let encoded = serde_json::to_value(&descriptors).unwrap();
    // 015's second Evidence materialization stage, of a file entry, after
    // the Shared one.
    let boundary = &encoded["boundary"];
    assert_eq!(boundary["identity"], "entry-evidence-projection/0");
    assert_eq!(boundary["phase"], "profile_evidence_materialize");
    assert_eq!(boundary["cost"], "entry_evidence");
    let input = &encoded["entryEvidenceInput"];
    assert_eq!(
        input["scope"],
        "the-entry-domain-of-one-file-entry-invocation"
    );
    assert_eq!(input["entryKind"], "file");
    assert_eq!(input["submittedMembers"], "9");
    for field in [
        "localeInput",
        "localePolicyResolutionInput",
        "admittedLocaleInput",
        "resourcePolicyInput",
        "artifactCollectionInput",
        "resolvedBindingInput",
        "targetAndGroupInput",
        "hydrationRelationInput",
        "constructionInput",
        "sharedEvidenceInput",
        "outcomeFinalizationInput",
    ] {
        assert_eq!(encoded[field], Value::Null, "{field}");
    }
    // Another collection, of seven members, is another input.
    let Prepared::Hydration(other) = prepared(Operation::HydrationRelationValidation) else {
        unreachable!()
    };
    let Prepared::EntryEvidence(evidence) = &mut operation else {
        unreachable!()
    };
    evidence.collection = other.collection;
    assert_eq!(
        descriptors.validate(&operation, clock(1)),
        [DescriptorIssue::EntryEvidenceInputBindingMismatch]
    );
    let original = prepared(Operation::EntryEvidence);
    let mut missing = encoded;
    missing["entryEvidenceInput"] = Value::Null;
    let decoded: Descriptors = serde_json::from_value(missing).unwrap();
    assert_eq!(
        decoded.validate(&original, clock(1)),
        [DescriptorIssue::EntryEvidenceInputBindingMismatch]
    );
    for operation in &operations() {
        assert_eq!(
            Descriptors::for_acquisition(operation, clock(1))
                .entry_evidence_input
                .is_some(),
            operation.operation() == Operation::EntryEvidence
        );
    }
}

#[test]
fn outcome_finalization_descriptor_binds_the_collection() {
    let mut operation = prepared(Operation::OutcomeFinalization);
    let descriptors = Descriptors::for_acquisition(&operation, clock(1));
    // Each invocation builds its own evaluation.
    assert_eq!(descriptors.execution.scratch_reuse_state, "fresh");
    let encoded = serde_json::to_value(&descriptors).unwrap();
    // 015's last Evidence materialization stage, of a file entry, after both
    // projection stages.
    let boundary = &encoded["boundary"];
    assert_eq!(boundary["identity"], "outcome-finalization/0");
    assert_eq!(boundary["phase"], "profile_evidence_materialize");
    assert_eq!(boundary["cost"], "outcome_finalization");
    let input = &encoded["outcomeFinalizationInput"];
    assert_eq!(input["scope"], "the-outcome-of-one-file-entry-invocation");
    assert_eq!(input["entryKind"], "file");
    assert_eq!(input["submittedMembers"], "9");
    for field in [
        "localeInput",
        "localePolicyResolutionInput",
        "admittedLocaleInput",
        "resourcePolicyInput",
        "artifactCollectionInput",
        "resolvedBindingInput",
        "targetAndGroupInput",
        "hydrationRelationInput",
        "constructionInput",
        "sharedEvidenceInput",
        "entryEvidenceInput",
    ] {
        assert_eq!(encoded[field], Value::Null, "{field}");
    }
    // Another collection, of seven members, is another input.
    let Prepared::Hydration(other) = prepared(Operation::HydrationRelationValidation) else {
        unreachable!()
    };
    let Prepared::OutcomeFinalization(outcome) = &mut operation else {
        unreachable!()
    };
    outcome.evidence.collection = other.collection;
    assert_eq!(
        descriptors.validate(&operation, clock(1)),
        [DescriptorIssue::OutcomeFinalizationInputBindingMismatch]
    );
    let original = prepared(Operation::OutcomeFinalization);
    let mut missing = encoded;
    missing["outcomeFinalizationInput"] = Value::Null;
    let decoded: Descriptors = serde_json::from_value(missing).unwrap();
    assert_eq!(
        decoded.validate(&original, clock(1)),
        [DescriptorIssue::OutcomeFinalizationInputBindingMismatch]
    );
    for operation in &operations() {
        assert_eq!(
            Descriptors::for_acquisition(operation, clock(1))
                .outcome_finalization_input
                .is_some(),
            operation.operation() == Operation::OutcomeFinalization
        );
    }
}

#[test]
fn icu4x_resolution_descriptors_bind_the_admitted_provider_beside_the_resolution_input() {
    use crate::benchmark::cases::{
        declarations, prepare::prepare, Engine, LocalePolicyResolutionRecipe, Recipe,
    };

    let prepared = |fixture| {
        let declaration = declarations()
            .into_iter()
            .find(|case| case.fixture == fixture)
            .unwrap();
        prepare(&declaration).unwrap().prepared
    };
    let input = LocalePolicyResolutionRecipe::EveryRole;
    let finite = prepared(Recipe::LocalePolicyResolution(input));
    let reused = prepared(Recipe::Icu4xLocalePolicyResolution {
        input,
        engine: Engine::Reused,
    });
    let fresh = prepared(Recipe::Icu4xLocalePolicyResolution {
        input,
        engine: Engine::Fresh,
    });
    let record = |operation| Descriptors::for_acquisition(operation, clock(1));
    for (operation, engine, reuse) in [
        (
            &reused,
            "reused",
            "resident-admitted-provider-reused-between-invocations",
        ),
        (
            &fresh,
            "fresh",
            "artifact-admitted-and-bound-before-each-invocation",
        ),
    ] {
        let descriptors = record(operation);
        assert!(descriptors.validate(operation, clock(1)).is_empty());
        assert_eq!(
            descriptors.boundary,
            Boundary::for_operation(Operation::LocalePolicyResolution)
        );
        assert_eq!(descriptors.execution.engine_state, engine);
        let encoded = serde_json::to_value(&descriptors).unwrap();
        assert_eq!(encoded["localeInput"], Value::Null);
        assert_eq!(encoded["admittedLocaleInput"]["providerReuse"], reuse);
        assert_eq!(
            descriptors.locale_policy_resolution_input,
            record(&finite).locale_policy_resolution_input
        );
    }
    // Phases 7 and 8's own state is the one their reused engine runs in, so
    // only the provider's facts tell the finite record from the ICU4X one.
    assert_eq!(record(&reused).execution, record(&finite).execution);
    assert_eq!(
        record(&finite).validate(&reused, clock(1)),
        [DescriptorIssue::LocaleInputBindingMismatch]
    );
    assert_eq!(
        record(&fresh).validate(&reused, clock(1)),
        [
            DescriptorIssue::ExecutionMismatch,
            DescriptorIssue::LocaleInputBindingMismatch
        ]
    );
}

#[test]
fn simultaneous_descriptor_issues_have_stable_registry_order() {
    let operation = &prepared(Operation::FileMaterialization);
    let mut broken = Descriptors::for_acquisition(operation, clock(2));
    broken.boundary.metric = "peak_live_bytes".into();
    let Method::Duration(method) = &mut broken.method else {
        panic!("a duration case is timed");
    };
    method.estimated_overhead_subtraction = true;
    broken
        .clock_observation
        .as_mut()
        .unwrap()
        .resolution_nanoseconds = Quantity::new(0);
    broken.execution.initial_preparation_state = "absent".into();
    assert_eq!(
        broken.validate(operation, clock(2)),
        vec![
            DescriptorIssue::BoundaryMismatch,
            DescriptorIssue::MethodMismatch,
            DescriptorIssue::ClockBindingMismatch,
            DescriptorIssue::InvalidClockObservation,
            DescriptorIssue::ExecutionMismatch,
        ]
    );
}

#[test]
#[cfg(any(target_os = "linux", target_os = "macos"))]
fn actual_provider_description_is_supported_without_a_numeric_threshold() {
    let clock = crate::benchmark::clock::MonotonicClock::acquire().unwrap();
    for operation in &operations() {
        assert!(Descriptors::for_acquisition(operation, clock.description())
            .validate(operation, clock.description())
            .is_empty());
    }
}

/// Only a construction and each entry's
/// complete invocation have a memory pair. Each invocation has a boundary of
/// its own, whose interval is its duration's, with the same markers and the
/// same component overlap, and states its entry, which the one cost does not
/// name; a replay has none.
#[test]
fn each_entry_invocation_has_a_memory_boundary_of_its_own() {
    use crate::benchmark::cases::EntryKind;

    let measured: Vec<Operation> = Operation::ALL
        .into_iter()
        .filter(|operation| operation.peak_memory().is_some())
        .collect();
    assert_eq!(
        measured,
        [
            Operation::ConstructionAuthorityAdmission,
            Operation::FileEntryCompleteWorkflow,
            Operation::ProgrammaticEntryCompleteWorkflow,
        ]
    );
    let construction = Operation::ConstructionAuthorityAdmission.peak_memory();
    assert_eq!(construction.unwrap().entry_kind, None);
    let observer = InstrumentDescription::Observer(DESCRIPTION);
    for (operation, identity, entry) in [
        (
            Operation::FileEntryCompleteWorkflow,
            "file-entry-invocation-peak-memory/0",
            EntryKind::File,
        ),
        (
            Operation::ProgrammaticEntryCompleteWorkflow,
            "programmatic-entry-invocation-peak-memory/0",
            EntryKind::Programmatic,
        ),
    ] {
        assert_eq!(operation.peak_memory().unwrap().entry_kind, Some(entry));
        let (memory, duration) = (
            Boundary::for_memory(operation).unwrap(),
            Boundary::for_operation(operation),
        );
        assert_eq!(memory.identity, identity);
        assert_eq!(
            (memory.phase.as_str(), memory.cost.as_str()),
            ("profile_resolve_peak_memory", "invocation_peak_live_memory")
        );
        assert_eq!(memory.metric, "peak_live_bytes");
        assert_eq!(memory.operation, operation);
        assert_eq!(memory.included_markers, duration.included_markers);
        assert_eq!(memory.direct_children, duration.direct_children);
        assert!(memory.direct_parents.is_empty());
        let prepared = &prepared(operation);
        let descriptors = Descriptors::for_observer(prepared, DESCRIPTION).unwrap();
        assert_eq!(descriptors.boundary, memory);
        assert!(descriptors.validate_with(prepared, observer).is_empty());
    }
}

#[test]
fn a_memory_case_is_described_by_its_observer_and_reads_no_clock() {
    let operation = &prepared(Operation::ConstructionAuthorityAdmission);
    let observer = InstrumentDescription::Observer(DESCRIPTION);
    let descriptors = Descriptors::for_observer(operation, DESCRIPTION).unwrap();
    assert!(descriptors.validate_with(operation, observer).is_empty());
    let value = serde_json::to_value(&descriptors).unwrap();
    assert!(value.get("clockObservation").is_none());
    let decoded: Descriptors = serde_json::from_value(value).unwrap();
    assert_eq!(decoded, descriptors);
    let boundary = &decoded.boundary;
    assert_eq!(boundary.identity, "resolver-construction-peak-memory/0");
    assert_eq!(
        (boundary.phase.as_str(), boundary.cost.as_str()),
        (
            "profile_resolve_peak_memory",
            "construction_peak_live_memory"
        )
    );
    assert_eq!(boundary.metric, "peak_live_bytes");
    assert_eq!(
        boundary.operation,
        Operation::ConstructionAuthorityAdmission
    );
    // The interval is enclosed by the markers its duration is.
    let duration = Boundary::for_operation(Operation::ConstructionAuthorityAdmission);
    assert_eq!(boundary.included_markers, duration.included_markers);
    assert!(boundary
        .excluded_markers
        .iter()
        .any(|marker| marker == "observer-and-collector-setup"));
    assert!(!boundary
        .excluded_markers
        .iter()
        .any(|marker| marker == "clock-and-collector-setup"));
    let Method::Memory(method) = &decoded.method else {
        panic!("a memory case is observed");
    };
    assert_eq!(method.metric, "peak_live_bytes");
    assert_eq!(method.canonical_unit, "octet");
    assert_eq!(method.sample_aggregation_kind, "peak_over_batch");
    assert_eq!(method.numeric_decision_eligibility, "qualified-runner");
    assert_eq!(
        (method.provider.as_str(), method.provider_revision.as_str()),
        ("test-provider", "9.9.9")
    );
    assert_eq!(
        (method.observer.as_str(), method.observer_revision.as_str()),
        ("intlify-config-test-observer", "0")
    );
    assert_eq!(method.counting, "scripted-reports");
    assert_eq!(method.limitations, ["reports-are-written-by-the-test"]);
    assert_eq!(
        method.optimization_barrier.input_placement,
        "before-start-mark"
    );
    // Another observer is another method, and a clock binding is foreign.
    let other = ObserverDescription {
        revision: "1",
        ..DESCRIPTION
    };
    assert_eq!(
        descriptors.validate_with(operation, InstrumentDescription::Observer(other)),
        vec![DescriptorIssue::MethodMismatch]
    );
    let mut clocked = descriptors.clone();
    clocked.clock_observation = Some(clock(1).observation());
    assert_eq!(
        clocked.validate_with(operation, observer),
        vec![DescriptorIssue::ClockBindingMismatch]
    );
    // A memory record is not a duration record, nor the other way round.
    let mismatched = vec![
        DescriptorIssue::BoundaryMismatch,
        DescriptorIssue::MethodMismatch,
        DescriptorIssue::ClockBindingMismatch,
    ];
    assert_eq!(descriptors.validate(operation, clock(1)), mismatched);
    assert_eq!(
        Descriptors::for_acquisition(operation, clock(1)).validate_with(operation, observer),
        mismatched
    );
}

#[test]
fn only_an_operation_with_a_memory_boundary_has_memory_descriptors() {
    for operation in &operations() {
        let memory = Descriptors::for_observer(operation, DESCRIPTION);
        assert_eq!(
            memory.is_some(),
            matches!(
                operation.operation(),
                Operation::ConstructionAuthorityAdmission
                    | Operation::FileEntryCompleteWorkflow
                    | Operation::ProgrammaticEntryCompleteWorkflow
            ),
            "{:?}",
            operation.operation()
        );
        assert_eq!(
            Descriptors::for_instrument(operation, InstrumentDescription::Observer(DESCRIPTION)),
            memory
        );
        assert_eq!(
            Descriptors::for_instrument(operation, InstrumentDescription::Clock(clock(1))),
            Some(Descriptors::for_acquisition(operation, clock(1)))
        );
    }
}

#[test]
fn each_method_decodes_as_its_own_shape_and_a_mixed_one_as_neither() {
    let duration = serde_json::to_value(Method::monotonic_invocation()).unwrap();
    let memory = serde_json::to_value(Method::observed_peak(DESCRIPTION)).unwrap();
    assert!(matches!(
        serde_json::from_value(duration.clone()).unwrap(),
        Method::Duration(_)
    ));
    assert!(matches!(
        serde_json::from_value(memory.clone()).unwrap(),
        Method::Memory(_)
    ));
    let mut mixed = memory;
    mixed["clock"] = duration["clock"].clone();
    assert!(serde_json::from_value::<Method>(mixed).is_err());
}

/// Every interval leaves out what 015 keeps outside component intervals:
/// fixture generation and input acquisition, timer or allocator setup,
/// checksum observation and result validation, reporting, and teardown.
/// Each duration and memory boundary names a marker for each and
/// includes none of them.
#[test]
fn every_interval_excludes_the_work_015_keeps_outside_it() {
    let outside = |setup: &'static str| {
        [
            "fixture-and-input-acquisition",
            setup,
            "semantic-observation-and-validation",
            "reporting",
            "output-destruction-and-teardown",
        ]
    };
    for operation in Operation::ALL {
        let mut boundaries = vec![(
            Boundary::for_operation(operation),
            outside("clock-and-collector-setup"),
        )];
        if let Some(memory) = Boundary::for_memory(operation) {
            boundaries.push((memory, outside("observer-and-collector-setup")));
        }
        for (boundary, markers) in boundaries {
            for marker in markers {
                assert!(
                    boundary.excluded_markers.iter().any(|each| each == marker),
                    "{operation:?} {marker}"
                );
                assert!(
                    !boundary.included_markers.iter().any(|each| each == marker),
                    "{operation:?} {marker}"
                );
            }
        }
    }
}

/// An interval that runs one whole resolver stage names its stage's work
/// between its marks, and the stages each repetition runs before its start
/// mark among what it leaves out; authoring-model construction names the
/// whole-root admission its preparation ran, and canonicalization the
/// locale resolution that recorded its sequence in preparation. Every other
/// interval keeps one preserved core invocation.
#[test]
fn a_whole_stage_boundary_names_its_stage_and_what_runs_before_it() {
    let core = [
        "preserved-core-invocation",
        "ordinary-complete-result-construction",
        "complete-output-black-box",
    ];
    for operation in Operation::ALL {
        let boundary = Boundary::for_operation(operation);
        let (identity, before) = match operation {
            Operation::StructuralAnalysis => (
                "structural-admission/0",
                "project-profile-and-entry-admission-on-a-fresh-evaluation",
            ),
            Operation::ProfileSelection => (
                "profile-selection/0",
                "project-profile-entry-and-structural-admission-on-a-fresh-evaluation",
            ),
            Operation::AuthoringConstruction => (
                "authoring-model-construction/0",
                "whole-root-structural-admission-in-preparation",
            ),
            Operation::LocaleCanonicalization => (
                "locale-canonicalization/0",
                "locale-resolution-recording-its-spellings-in-preparation",
            ),
            _ => {
                assert_eq!(boundary.included_markers, core, "{operation:?}");
                continue;
            }
        };
        assert_eq!(boundary.identity, identity);
        assert!(boundary.excluded_markers.iter().any(|each| each == before));
        assert!(boundary
            .included_markers
            .iter()
            .all(|each| each != before && !core.contains(&each.as_str())));
    }
}
