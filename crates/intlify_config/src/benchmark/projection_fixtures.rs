// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! The required projection fixtures, as this owner's benchmark profile has
//! them: each item, by a short name, applies and names the tests that cover
//! it, or does not apply and carries the reason, which says what does not
//! happen in this profile.
//!
//! A test is named by its crate, its module path, and its name. Besides this
//! crate's, the tests of the measurement crate cover the common records this
//! owner's projection is made of; that crate's owner run is not this owner's,
//! so none of its tests is named. The profile's inventory is all required and
//! unconditional, so in place of the inventory's optional and not-applicable
//! part, a case that rejects an optional or conditional inventory entry is an
//! item of its own.

/// One item, by a short name, and what covers it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Item {
    pub(super) name: &'static str,
    pub(super) coverage: Coverage,
}

/// Whether an item applies, and what covers it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Coverage {
    /// The item applies, and `tests` cover it. `except`, if any, is the part
    /// of the item that does not apply, and why.
    Applies {
        tests: &'static [&'static str],
        except: Option<&'static str>,
    },
    /// The item does not apply, for the reason given.
    NotApplicable(&'static str),
}

impl Coverage {
    /// The tests that cover the item, none where it does not apply.
    pub(super) const fn tests(&self) -> &'static [&'static str] {
        match *self {
            Self::Applies { tests, .. } => tests,
            Self::NotApplicable(_) => &[],
        }
    }
}

const fn covered(name: &'static str, tests: &'static [&'static str]) -> Item {
    Item {
        name,
        coverage: Coverage::Applies {
            tests,
            except: None,
        },
    }
}

const fn covered_except(
    name: &'static str,
    tests: &'static [&'static str],
    except: &'static str,
) -> Item {
    Item {
        name,
        coverage: Coverage::Applies {
            tests,
            except: Some(except),
        },
    }
}

const fn not_applicable(name: &'static str, reason: &'static str) -> Item {
    Item {
        name,
        coverage: Coverage::NotApplicable(reason),
    }
}

/// Every item: the one that stands in for the inventory's optional and
/// not-applicable part, then each in the list's order.
#[rustfmt::skip]
pub(super) static ITEMS: [Item; 31] = [
    covered("optional-or-conditional-entry-rejected", &[
        "intlify_config::benchmark::shared::pipeline::tests::complete_inventory_and_exact_nested_references_cannot_be_rewritten_into_success",
        "intlify_config::benchmark::inventory_tests::changed_inventory_members_order_requirements_and_rules_are_invalid",
    ]),
    covered("exact-owner-schema-and-profile-revision", &[
        "intlify_config::benchmark::shared::pipeline::tests::missing_unsupported_malformed_and_duplicate_native_inputs_keep_the_complete_negative_inventory",
        "intlify_config::benchmark::shared::pipeline::tests::self_rehashed_common_content_never_replaces_the_independently_acquired_owner_facts",
        "intlify_config::benchmark::shared::plan::tests::each_case_names_the_benchmark_profile_and_the_workload_its_registry_row_pins",
        "intlify_config::benchmark::shared::plan::tests::case_identity_preserves_canonical_object_order_and_rejects_unlisted_dimensions",
        "intlify_config::benchmark::profile_tests::smoke_profile_fixes_the_complete_inventory_and_observational_sampling",
        "intlify_config::benchmark::profile_tests::altered_sampling_and_inventories_do_not_select_their_own_validation_rules",
        "intlify_config::benchmark::profile_tests::every_policy_leaf_is_checked_and_every_fixed_object_is_closed",
        "intlify_config::benchmark::cases::registry::tests::registry_identity_revision_codec_and_exact_inventory_are_required",
    ]),
    covered("unknown-phase-or-cost", &[
        "intlify_config::benchmark::descriptor::tests::every_descriptor_leaf_is_validated_not_just_identity_and_revision",
        "intlify_config::benchmark::shared::plan::tests::each_phase_is_grouped_as_026_maps_it",
    ]),
    covered("missing-owner-record", &[
        "intlify_config::benchmark::shared::pipeline::tests::missing_unsupported_malformed_and_duplicate_native_inputs_keep_the_complete_negative_inventory",
        "intlify_config::benchmark::run::tests::missing_duplicate_reordered_unknown_or_rebound_attempts_are_not_complete_runs",
        "intlify_config::benchmark::inventory_tests::a_missing_evaluation_is_invalid_but_explicit_required_unavailability_is_incomplete",
    ]),
    covered("duplicate-owner-record", &[
        "intlify_config::benchmark::shared::pipeline::tests::missing_unsupported_malformed_and_duplicate_native_inputs_keep_the_complete_negative_inventory",
        "intlify_config::benchmark::run::tests::missing_duplicate_reordered_unknown_or_rebound_attempts_are_not_complete_runs",
        "intlify_config::benchmark::inventory_tests::duplicate_conflicting_references_and_cases_have_no_first_or_last_wins_path",
    ]),
    covered("wrong-metric-or-unit", &[
        "intlify_measurement::measurement::tests::the_metric_fixes_the_unit",
        "intlify_measurement::measurement::tests::a_wider_026_value_that_no_owner_measures_is_refused",
        "intlify_config::benchmark::collect::tests::missing_unknown_or_tampered_record_parts_never_become_admitted_defaults",
        "intlify_config::benchmark::descriptor::tests::simultaneous_descriptor_issues_have_stable_registry_order",
        "intlify_config::benchmark::shared::pipeline::tests::self_rehashed_common_content_never_replaces_the_independently_acquired_owner_facts",
    ]),
    covered("missing-or-unknown-surface", &[
        "intlify_measurement::measurement::tests::a_wider_026_value_that_no_owner_measures_is_refused",
        "intlify_measurement::measurement::tests::the_surface_is_independent_of_the_category_and_the_class",
        "intlify_config::benchmark::shared::plan::tests::complete_schemas_are_fresh_closed_and_accept_actual_issued_plan_and_case_inputs",
        "intlify_config::benchmark::shared::plan::tests::every_projection_declares_the_common_dimensions_it_serializes",
        "intlify_config::benchmark::shared::plan::tests::a_dimension_that_applies_is_present_and_one_that_does_not_is_never_null",
        "intlify_config::benchmark::shared::plan::tests::a_workflow_case_on_the_core_surface_is_admitted",
    ]),
    not_applicable(
        "artifact-set-scope",
        "No case measures the size of an artifact set, the only kind of case that requires an \
         Artifact Set Scope, so no case carries one.",
    ),
    covered("memory-observation-domain", &[
        "intlify_measurement::measurement::tests::a_duration_case_and_a_memory_case_with_its_domain_are_eligible",
        "intlify_measurement::measurement::tests::each_combination_outside_revision_zero_is_named",
        "intlify_config::benchmark::memory_domain::tests::each_domain_states_the_reuse_state_it_observes",
        "intlify_config::benchmark::memory_domain::tests::a_domain_agrees_only_with_the_engine_state_it_states",
        "intlify_config::benchmark::shared::plan::tests::a_dimension_that_applies_is_present_and_one_that_does_not_is_never_null",
    ]),
    covered("method-descriptor", &[
        "intlify_config::benchmark::descriptor::tests::missing_or_unknown_fields_cannot_supply_implicit_method_defaults",
        "intlify_config::benchmark::descriptor::tests::every_descriptor_leaf_is_validated_not_just_identity_and_revision",
    ]),
    covered("sample-aggregation-kind", &[
        "intlify_config::benchmark::profile_tests::every_policy_leaf_is_checked_and_every_fixed_object_is_closed",
        "intlify_config::benchmark::descriptor::tests::missing_or_unknown_fields_cannot_supply_implicit_method_defaults",
        "intlify_measurement::measurement::tests::a_wider_026_value_that_no_owner_measures_is_refused",
        "intlify_config::benchmark::shared::pipeline::tests::a_projection_outside_the_common_vocabulary_is_never_projected",
    ]),
    covered("metric-and-aggregation-combinations", &[
        "intlify_measurement::measurement::tests::only_the_combinations_in_026s_matrix_are_admitted",
        "intlify_measurement::measurement::tests::each_combination_outside_revision_zero_is_named",
        "intlify_measurement::measurement::tests::a_case_samples_under_the_aggregation_its_metric_takes",
        "intlify_config::benchmark::shared::pipeline::tests::a_projection_outside_the_common_vocabulary_is_never_projected",
    ]),
    covered_except("execution-state-combinations", &[
        "intlify_config::benchmark::descriptor::tests::cache_heap_scratch_and_output_states_are_independent_and_not_inferred",
        "intlify_config::benchmark::descriptor::tests::locale_data_is_resident_but_has_no_mutable_scratch_or_output_buffer",
        "intlify_config::benchmark::descriptor::tests::every_other_value_of_each_execution_state_field_is_refused",
        "intlify_config::benchmark::profile_tests::the_profile_declares_exactly_the_execution_states_its_cases_run_in",
        "intlify_config::benchmark::shared::plan::tests::each_case_projection_carries_the_execution_state_its_prepared_case_runs_in",
        "intlify_measurement::execution::tests::the_output_buffer_state_separates_absence_from_a_reused_buffer",
    ],
        "Every case runs with the cache disabled, so no combination of an enabled cache's entry \
         state and access applies.",
    ),
    covered("optimization-barrier-policy", &[
        "intlify_config::benchmark::descriptor::tests::missing_or_unknown_fields_cannot_supply_implicit_method_defaults",
        "intlify_config::benchmark::descriptor::tests::every_descriptor_leaf_is_validated_not_just_identity_and_revision",
    ]),
    covered("zero-and-maximum-quantity", &[
        "intlify_measurement::acquisition::tests::timestamp_domain_is_validated_before_subtraction",
        "intlify_measurement::acquisition::tests::duration_accepts_u64_max_but_rejects_the_first_over_witness",
        "intlify_measurement::acquisition::memory::tests::a_net_of_zero_is_a_peak_and_a_net_below_zero_is_not",
        "intlify_measurement::acquisition::memory::tests::the_largest_count_is_kept_exactly",
        "intlify_config::benchmark::sample::tests::zero_warmup_and_one_sample_are_valid_observations_not_a_numeric_gate",
    ]),
    covered("first-over-or-lossy-number", &[
        "intlify_measurement::acquisition::tests::duration_accepts_u64_max_but_rejects_the_first_over_witness",
        "intlify_config::benchmark::sample::tests::aggregate_overflow_rejects_the_complete_sample_without_saturation",
        "intlify_config::benchmark::shared::plan::tests::malformed_missing_extra_or_duplicate_fields_and_size_overruns_are_rejected",
        "intlify_config::benchmark::profile_tests::every_policy_leaf_is_checked_and_every_fixed_object_is_closed",
    ]),
    covered_except("duration-conversion", &[
        "intlify_measurement::acquisition::tests::timestamp_domain_is_validated_before_subtraction",
        "intlify_measurement::acquisition::tests::large_absolute_timestamps_do_not_overflow_small_intervals",
        "intlify_measurement::acquisition::tests::duration_accepts_u64_max_but_rejects_the_first_over_witness",
        "intlify_measurement::acquisition::tests::a_failed_or_reversed_end_read_produces_no_successful_measurement",
        "intlify_config::benchmark::descriptor::tests::resolution_is_bound_to_the_actual_acquisition_not_storage_precision",
    ],
        "The clock reads whole nanoseconds and an interval is the exact difference of two reads, \
         so no conversion rounds, and no read is a NaN or an infinity.",
    ),
    covered("absent-raw-samples", &[
        "intlify_config::benchmark::sample::tests::clock_failure_is_not_an_empty_or_zero_successful_sample",
        "intlify_config::benchmark::collect::tests::missing_unknown_or_tampered_record_parts_never_become_admitted_defaults",
        "intlify_config::benchmark::run::tests::missing_duplicate_reordered_unknown_or_rebound_attempts_are_not_complete_runs",
    ]),
    covered("checksum-mismatch", &[
        "intlify_config::benchmark::run::tests::semantic_mismatch_retains_both_observations_and_is_never_an_operational_success",
        "intlify_config::benchmark::sample::tests::wrong_semantics_during_warmup_withholds_the_entire_case",
    ]),
    covered_except("evidence-set-of-distinct-cases", &[
        "intlify_config::benchmark::shared::pipeline::tests::actual_owner_run_projects_all_twenty_pairs_and_raw_samples_through_report_admission",
        "intlify_config::benchmark::sample::tests::warmup_is_excluded_and_raw_sample_order_and_repetitions_are_retained",
        "intlify_config::benchmark::sample::tests::cross_run_cross_case_and_reordered_samples_cannot_pass_revalidation",
        "intlify_config::benchmark::snapshot_admission::tests::a_snapshot_frames_the_shared_domain_its_files_case_pins",
        "intlify_config::benchmark::evidence::tests::each_programmatic_stage_shares_the_shared_domain_of_its_files_case",
        "intlify_config::benchmark::workflow::tests::a_programmatic_entry_shares_the_shared_domain_of_its_files_case",
    ],
        "No case declares a finite output family: each case's output is one value, observed \
         whole.",
    ),
    covered("interval-boundary-mismatch", &[
        "intlify_config::benchmark::descriptor::tests::wrong_operation_and_mutated_marker_order_or_nesting_are_rejected",
        "intlify_config::benchmark::descriptor::tests::only_the_declared_nesting_names_a_parent",
    ]),
    covered("environment-entries", &[
        "intlify_config::benchmark::shared::pipeline::tests::all_environment_fields_are_ordered_typed_and_not_upgraded_from_hints_or_unknown_facts",
        "intlify_config::benchmark::environment::tests::native_acquisition_retains_one_owned_snapshot_and_the_actual_clock",
        "intlify_measurement::environment::tests::the_inventory_keeps_every_registered_field_in_its_registered_order",
        "intlify_measurement::environment::tests::the_generated_schema_pins_each_position_the_way_admission_does",
        "intlify_measurement::environment::tests::an_observation_reported_under_another_field_is_rejected",
        "intlify_measurement::environment::tests::an_absent_field_keeps_its_reason_rather_than_a_weaker_value",
        "intlify_measurement::environment::tests::a_reason_must_explain_the_field_and_record_it_was_filed_under",
    ]),
    covered("unsupported-method", &[
        "intlify_config::benchmark::context::unsupported_clock_does_not_fallback_to_another_provider",
        "intlify_config::benchmark::collect::tests::an_operation_without_a_memory_boundary_is_refused_before_any_interval",
    ]),
    covered("owner-failure-or-partial-prefix", &[
        "intlify_config::benchmark::sample::tests::a_later_failed_repetition_keeps_only_a_diagnostic_prefix_not_successful_evidence",
        "intlify_config::benchmark::run::tests::a_failed_multi_sample_prefix_roundtrips_but_is_not_a_successful_capture",
        "intlify_config::benchmark::run::tests::collection_failure_retains_the_case_and_all_later_attempts_without_success_promotion",
        "intlify_config::benchmark::shared::pipeline::tests::only_a_panicking_memory_interval_is_a_failed_invocation",
    ]),
    covered_except("full-inventory", &[
        "intlify_config::benchmark::inventory_tests::every_explicit_unavailability_kind_obeys_required_optional_accounting",
        "intlify_config::benchmark::inventory_tests::not_applicable_requires_both_the_planned_rule_and_independent_owner_proof",
        "intlify_config::benchmark::inventory_tests::invalid_overrides_incomplete_and_successful_cases_are_not_a_numeric_prefix",
        "intlify_config::benchmark::shared::pipeline::tests::withholding_eligible_evidence_cannot_manufacture_projection_ineligibility",
    ],
        "Every case is required and unconditional, so the inventory holds no optional or \
         not-applicable evaluation; the item that rejects an optional or conditional entry stands \
         in for that part.",
    ),
    covered("inventory-entries-and-precedence", &[
        "intlify_config::benchmark::inventory_tests::a_missing_evaluation_is_invalid_but_explicit_required_unavailability_is_incomplete",
        "intlify_config::benchmark::inventory_tests::duplicate_plan_cases_cannot_create_an_immutable_inventory_view",
        "intlify_config::benchmark::inventory_tests::reference_resolution_distinguishes_absence_staleness_corruption_and_case_mismatch",
        "intlify_config::benchmark::inventory_tests::invalid_overrides_incomplete_and_successful_cases_are_not_a_numeric_prefix",
        "intlify_config::benchmark::inventory_tests::duplicate_conflicting_references_and_cases_have_no_first_or_last_wins_path",
        "intlify_config::benchmark::run::tests::common_projection_keeps_failed_cases_diagnostic_and_invalid_precedence",
        "intlify_config::benchmark::run::tests::invalid_benchmark_takes_precedence_over_operational_failure_in_either_order",
    ]),
    covered("absent-or-corrupt-owner-result", &[
        "intlify_config::benchmark::shared::pipeline::tests::missing_unsupported_malformed_and_duplicate_native_inputs_keep_the_complete_negative_inventory",
        "intlify_config::benchmark::run::tests::invalid_benchmark_takes_precedence_over_operational_failure_in_either_order",
        "intlify_config::benchmark::run::tests::closed_bounded_decode_rejects_extra_missing_duplicate_and_malformed_data",
        "intlify_config::benchmark::inventory_tests::failure_views_without_a_common_cause_are_invalid_even_for_optional_cases",
    ]),
    covered("run-binding", &[
        "intlify_config::benchmark::shared::plan::tests::issuance_freezes_unique_case_inventory_but_fresh_instances_do_not_change_case_identity",
        "intlify_config::benchmark::shared::plan::tests::self_rehashed_changes_do_not_replace_the_plan_issued_for_the_acquired_context",
        "intlify_config::benchmark::inventory_tests::both_the_submission_and_resolved_evidence_must_match_every_plan_binding",
        "intlify_config::benchmark::inventory_tests::non_applicability_proof_from_a_different_run_plan_profile_subject_or_build_is_unusable",
        "intlify_config::benchmark::profile_tests::native::all_cases_use_the_admitted_profile_for_native_capture_and_revalidation",
        "intlify_config::benchmark::sample::tests::cross_run_cross_case_and_reordered_samples_cannot_pass_revalidation",
        "intlify_config::benchmark::shared::pipeline::tests::complete_inventory_and_exact_nested_references_cannot_be_rewritten_into_success",
    ]),
    covered("sample-identities-and-proofs", &[
        "intlify_config::benchmark::run::tests::each_invocation_has_a_fresh_binding_without_changing_case_identity",
        "intlify_config::benchmark::sample::tests::warmup_is_excluded_and_raw_sample_order_and_repetitions_are_retained",
        "intlify_config::benchmark::sample::tests::decoded_samples_are_revalidated_against_exact_binding_and_sampling_policy",
        "intlify_config::benchmark::sample::tests::cross_run_cross_case_and_reordered_samples_cannot_pass_revalidation",
        "intlify_config::benchmark::shared::pipeline::tests::new_record_instances_preserve_semantics_without_retiming_or_copying_issuer_bytes",
    ]),
    not_applicable(
        "optional-owner-metadata",
        "No record this owner writes has a member for optional metadata: its decoders refuse any \
         member they do not name, and each member they name is required wherever it applies.",
    ),
    covered("input-order-permutation", &[
        "intlify_config::benchmark::operation::tests::member_permutations_preserve_shared_output_but_not_source_observations",
        "intlify_config::benchmark::cases::resolution_tests::set_and_member_order_change_only_the_entry_domain",
        "intlify_config::benchmark::shared::pipeline::tests::finite_catalog_rejects_duplicates_conflicts_and_unsupported_tuples_without_input_order_selection",
    ]),
];

#[cfg(test)]
pub(super) mod tests {
    use std::collections::BTreeSet;
    use std::path::{Path, PathBuf};

    use super::*;

    /// The source directory of the crate a test path starts with.
    fn crate_sources(name: &str) -> Option<PathBuf> {
        let here = Path::new(env!("CARGO_MANIFEST_DIR"));
        match name {
            "intlify_config" => Some(here.join("src")),
            "intlify_measurement" => Some(here.join("../intlify_measurement/src")),
            _ => None,
        }
    }

    /// The file a module path is in, and how many of its modules are files:
    /// the longest leading part of the path that names a file of its own.
    /// The rest are modules written inside that file.
    fn module_file(sources: &Path, modules: &[&str]) -> Option<(PathBuf, usize)> {
        (0..=modules.len()).rev().find_map(|files| {
            let file = match &modules[..files] {
                [] => sources.join("lib.rs"),
                [parents @ .., last] => {
                    let mut file = sources.to_path_buf();
                    file.extend(parents);
                    file.join(format!("{last}.rs"))
                }
            };
            file.is_file().then_some((file, files))
        })
    }

    /// A line of code without the visibility it starts with.
    fn without_visibility(code: &str) -> &str {
        match code.strip_prefix("pub(") {
            Some(rest) => rest.split_once(") ").map_or(code, |(_, item)| item),
            None => code.strip_prefix("pub ").unwrap_or(code),
        }
    }

    fn identifier(text: &str) -> bool {
        !text.is_empty()
            && text
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
    }

    /// The module a line opens and writes inside its file, if any.
    fn inline_module(code: &str) -> Option<&str> {
        let name = without_visibility(code)
            .strip_prefix("mod ")?
            .strip_suffix(" {")?;
        identifier(name).then_some(name)
    }

    /// The function a line declares, if any.
    fn function(code: &str) -> Option<&str> {
        let rest = without_visibility(code).strip_prefix("fn ")?;
        let name = &rest[..rest.find(['(', '<'])?];
        identifier(name).then_some(name)
    }

    /// Each `#[test]` function of a source file that runs, by the modules
    /// written inside the file that hold it and its name: an `#[ignore]`d one
    /// runs only when asked for, so it verifies nothing. rustfmt indents a
    /// module's items past the line that opens it and closes the module at
    /// that line's indentation, so the modules are read off the indentation,
    /// as the attributes and comments above a function are read off the lines
    /// right before it.
    fn tests_in(text: &str) -> BTreeSet<(Vec<&str>, &str)> {
        let mut modules: Vec<(&str, usize)> = Vec::new();
        let mut above: Vec<&str> = Vec::new();
        let mut tests = BTreeSet::new();
        for line in text.lines() {
            let code = line.trim_start();
            let indentation = line.len() - code.len();
            if code == "}" && modules.last().is_some_and(|(_, at)| *at == indentation) {
                modules.pop();
            }
            if let Some(module) = inline_module(code) {
                modules.push((module, indentation));
            }
            if let Some(name) = function(code) {
                let ignored = above.iter().any(|line| line.starts_with("#[ignore"));
                if above.contains(&"#[test]") && !ignored {
                    tests.insert((modules.iter().map(|(module, _)| *module).collect(), name));
                }
            }
            if code.starts_with("#[") || code.starts_with("//") {
                above.push(code);
            } else {
                above.clear();
            }
        }
        tests
    }

    /// Whether `path` names a `#[test]` function that runs: its crate's
    /// sources hold the module path, and the function is a test of that
    /// module.
    pub(in crate::benchmark) fn names_a_test(path: &str) -> bool {
        let mut parts: Vec<&str> = path.split("::").collect();
        let (Some(name), Some(sources)) = (
            parts.pop(),
            crate_sources(parts.first().copied().unwrap_or_default()),
        ) else {
            return false;
        };
        let modules = &parts[1..];
        let Some((file, files)) = module_file(&sources, modules) else {
            return false;
        };
        let text = std::fs::read_to_string(file).expect("a readable source");
        tests_in(&text).contains(&(modules[files..].to_vec(), name))
    }

    #[test]
    fn each_item_is_named_once_and_covered_or_has_a_reason() {
        let mut names = BTreeSet::new();
        let (mut applying, mut not_applying) = (0, 0);
        let said = |text: &str| !text.trim().is_empty() && text.ends_with('.');
        for item in &ITEMS {
            assert!(
                !item.name.is_empty()
                    && item
                        .name
                        .bytes()
                        .all(|byte| byte.is_ascii_lowercase() || byte == b'-'),
                "{item:?}"
            );
            assert!(names.insert(item.name), "{item:?}");
            match item.coverage {
                Coverage::Applies { tests, except } => {
                    assert!(!tests.is_empty(), "{item:?}");
                    for (index, test) in tests.iter().enumerate() {
                        assert!(!tests[..index].contains(test), "{item:?}");
                    }
                    assert!(except.is_none_or(said), "{item:?}");
                    applying += 1;
                }
                Coverage::NotApplicable(reason) => {
                    assert!(said(reason), "{item:?}");
                    not_applying += 1;
                }
            }
        }
        assert_eq!((applying, not_applying), (29, 2));
    }

    #[test]
    fn every_named_test_is_a_test_function_where_its_path_says() {
        let named: BTreeSet<&str> = ITEMS
            .iter()
            .flat_map(|item| item.coverage.tests())
            .copied()
            .collect();
        for path in &named {
            // The measurement crate's owner run is another owner's harness.
            assert!(!path.contains("::owner_run::"), "{path}");
            assert!(names_a_test(path), "{path} names no test");
        }
        assert_eq!(named.len(), 93);
    }

    /// A comment between the test attribute and the function keeps the
    /// function a test, and an ignored one stays ignored.
    #[test]
    fn a_comment_between_the_attribute_and_the_function_keeps_the_test() {
        let text = "#[test]\n// Why it holds.\nfn kept() {}\n\n/// Writes.\n#[test]\n#[ignore = \"writes\"]\nfn ignored() {}\n";
        assert_eq!(tests_in(text), BTreeSet::from([(Vec::new(), "kept")]));
    }

    /// The reading finds a test only where its path says, and only a
    /// function marked as a test.
    #[test]
    fn a_path_names_a_test_only_where_the_test_is() {
        for (path, named) in [
            (
                "intlify_config::benchmark::bounds::tests::every_reason_is_of_its_kind_and_says_what_happens",
                true,
            ),
            // A test outside the module the file writes its tests in.
            (
                "intlify_config::benchmark::context::unsupported_clock_does_not_fallback_to_another_provider",
                true,
            ),
            (
                "intlify_config::benchmark::context::tests::unsupported_clock_does_not_fallback_to_another_provider",
                false,
            ),
            // A module written inside another one, in the other crate.
            (
                "intlify_measurement::acquisition::memory::tests::allocation_counter_observer::the_observer_names_itself_apart_from_the_crate_it_counts_with",
                true,
            ),
            (
                "intlify_measurement::acquisition::memory::tests::the_observer_names_itself_apart_from_the_crate_it_counts_with",
                false,
            ),
            // An ignored writer runs only when asked for.
            (
                "intlify_config::benchmark::canonical_fixtures::write_canonical_fixtures",
                false,
            ),
            // A helper beside the tests is no test, nor is a name no
            // function has, nor one in a crate no test is named in.
            ("intlify_config::benchmark::bounds::tests::workload_profile", false),
            ("intlify_config::benchmark::bounds::tests::no_such_test", false),
            ("intlify_config::benchmark::no_such_module::tests::no_such_test", false),
            ("intlify_shared_json::tests::no_such_test", false),
            ("no_path", false),
        ] {
            assert_eq!(names_a_test(path), named, "{path}");
        }
    }
}
