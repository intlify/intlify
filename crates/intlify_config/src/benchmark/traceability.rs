// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! What verifies this owner's benchmark, for the conformance suite's
//! traceability report: each active phase/cost pair with the tests and
//! commands that verify each part of it, and each case of the Workload
//! Profile with those that verify every case.
//!
//! A pair is verified in parts: the checked registry that fixes it, the
//! matrix of its required cases, its interval boundary, its result schema and
//! common projection, its semantic checksum with how its storage is kept and
//! reused, and the smoke command that measures it. No pair has profiling to
//! verify, for the reason [`PROFILING`] gives. A test is named by its crate,
//! its module path, and its name, as the projection fixture table names one.
//! Some tests verify a part for every pair, or for every pair of one metric,
//! and each pair names those that verify it alone.
//!
//! [`document`] writes the pairs, by `<phase>/<cost>` with their boundaries,
//! and the cases, by their Workload Profile IDs with the pairs that measure
//! them, each with its evidence: the tests and commands that verify it, in
//! byte order. The document is committed beside the traceability report,
//! which reads it, and the `traceability` kind of the measurement schema
//! generator writes it with `--write` and compares it with `--check`.

use std::collections::BTreeSet;

use intlify_measurement::measurement::Metric;
use serde::Serialize;

use super::cases::{declarations, Declaration};
use super::operation::Operation;
use super::profile::measures;

/// Why no pair has profiling to verify.
pub(super) const PROFILING: &str =
    "Neither smoke profile provides a profiler: each collects with diagnostic profiling \
     disabled, and no build has a profiling feature, a span registry, or a Profiler \
     Observation, so no pair has profiling verification to apply.";

/// The tests that verify each part of a pair that a test can verify.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Parts {
    /// The checked registry that fixes the pair: its phase and cost, its
    /// boundary, the Workload Profile its cases are pinned in, and the
    /// expectation rows that pin them.
    pub(super) registry: &'static [&'static str],
    /// The matrix of its required cases: each recipe, scale, limit edge, and
    /// state, with the input, result, and work its row pins.
    pub(super) matrix: &'static [&'static str],
    /// Its interval: what is prepared before the start mark, what runs
    /// between the marks, what stays outside, and how intervals nest.
    pub(super) boundary: &'static [&'static str],
    /// Its result schema and common projection.
    pub(super) projection: &'static [&'static str],
    /// Its semantic checksum, what the checksum observes, and how storage is
    /// kept and reused: the output an interval hands back and retains, and
    /// the engine or resolver a case reuses.
    pub(super) checksum: &'static [&'static str],
}

impl Parts {
    /// Each part's tests, in the order above.
    pub(super) const fn each(&self) -> [&'static [&'static str]; 5] {
        [
            self.registry,
            self.matrix,
            self.boundary,
            self.projection,
            self.checksum,
        ]
    }
}

/// One active pair, the metric that measures it, and the tests that verify
/// each part of it alone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Pair {
    pub(super) phase: &'static str,
    pub(super) cost: &'static str,
    pub(super) metric: Metric,
    pub(super) own: Parts,
}

impl Pair {
    /// The pair's ID, `<phase>/<cost>`.
    pub(super) fn id(&self) -> String {
        format!("{}/{}", self.phase, self.cost)
    }

    /// The boundaries whose intervals measure the pair, in operation order.
    pub(super) fn boundaries(&self) -> Vec<&'static str> {
        let pair = (self.phase, self.cost);
        Operation::ALL
            .into_iter()
            .filter_map(|operation| match self.metric {
                Metric::WallDuration => {
                    ((operation.phase(), operation.cost()) == pair).then_some(operation.boundary())
                }
                Metric::PeakLiveBytes => operation
                    .peak_memory()
                    .filter(|memory| (memory.phase, memory.cost) == pair)
                    .map(|memory| memory.boundary),
            })
            .collect()
    }

    /// The tests that verify each part of the pair: those of every pair,
    /// those of every pair of its metric, and its own.
    pub(super) fn parts(&self) -> [Vec<&'static str>; 5] {
        let shared = [EVERY_PAIR.each(), measured(self.metric).parts.each()];
        let own = self.own.each();
        std::array::from_fn(|part| {
            shared
                .iter()
                .map(|parts| parts[part])
                .chain([own[part]])
                .flatten()
                .copied()
                .collect()
        })
    }

    /// Every test and command that verifies the pair.
    fn evidence(&self) -> BTreeSet<&'static str> {
        let mut evidence: BTreeSet<&str> = self.parts().into_iter().flatten().collect();
        evidence.insert(measured(self.metric).smoke);
        evidence
    }
}

/// What verifies the pairs and the cases of one metric.
#[derive(Debug)]
pub(super) struct Measured {
    /// The tests that verify a part for every pair of the metric.
    pub(super) parts: Parts,
    /// The tests that verify every case the metric's smoke profile measures.
    pub(super) cases: &'static [&'static str],
    /// The command that runs the metric's smoke profile and validates the
    /// records it saves, as the repository's smoke script runs it.
    pub(super) smoke: &'static str,
}

/// What verifies the pairs and the cases of `metric`.
pub(super) fn measured(metric: Metric) -> &'static Measured {
    match metric {
        Metric::WallDuration => &DURATION,
        Metric::PeakLiveBytes => &PEAK_MEMORY,
    }
}

/// The tests that verify a part for every pair.
#[rustfmt::skip]
pub(super) static EVERY_PAIR: Parts = Parts {
    registry: &[
        "intlify_config::benchmark::cases::registry::tests::registry_identity_revision_codec_and_exact_inventory_are_required",
        "intlify_config::benchmark::cases::registry::tests::expectation_objects_are_closed_and_nullable_fields_must_be_present",
        "intlify_config::benchmark::cases::registry::tests::changed_pinned_context_result_or_work_does_not_authorize_a_fixture",
        "intlify_config::benchmark::cases::registry::tests::candidates_cannot_be_relabelled_or_rebound_to_other_operations",
        "intlify_config::benchmark::cases::registry::tests::planning_work_is_complete_and_checked_before_fixture_preparation",
        "intlify_config::benchmark::shared::plan::tests::each_phase_is_grouped_as_026_maps_it",
        "intlify_config::benchmark::shared::plan::tests::each_case_names_the_benchmark_profile_and_the_workload_its_registry_row_pins",
        "intlify_config::benchmark::traceability::tests::each_active_pair_is_listed_once_in_the_order_the_profile_measures_it",
    ],
    matrix: &[
        "intlify_config::benchmark::cases::tests::declared_matrix_is_finite_unique_ordered_and_covers_every_active_boundary",
        "intlify_config::benchmark::cases::tests::each_case_has_its_own_id_which_its_declaration_alone_derives",
        "intlify_config::benchmark::cases::tests::every_declared_case_is_admitted_against_fixed_input_result_and_work_expectations",
        "intlify_config::benchmark::cases::tests::every_finite_case_prepares_its_exact_result_and_work_including_all_limit_edges",
        "intlify_config::benchmark::traceability::tests::the_document_lists_each_pair_and_each_case_with_its_pairs",
    ],
    boundary: &[
        "intlify_config::benchmark::descriptor::tests::every_interval_excludes_the_work_015_keeps_outside_it",
        "intlify_config::benchmark::descriptor::tests::only_the_declared_nesting_names_a_parent",
    ],
    projection: &[
        "intlify_config::benchmark::shared::plan::tests::complete_schemas_are_fresh_closed_and_accept_actual_issued_plan_and_case_inputs",
        "intlify_config::benchmark::shared::pipeline::tests::complete_schemas_are_fresh_and_agree_with_the_independent_draft7_oracle",
        "intlify_config::benchmark::canonical_fixtures::each_fixture_is_admitted_by_its_schema_and_decodes_and_encodes_to_its_own_bytes",
        "intlify_config::benchmark::run::tests::closed_bounded_decode_rejects_extra_missing_duplicate_and_malformed_data",
        "intlify_config::benchmark::run::tests::common_projection_keeps_failed_cases_diagnostic_and_invalid_precedence",
        "intlify_config::benchmark::sample::tests::warmup_is_excluded_and_raw_sample_order_and_repetitions_are_retained",
        "intlify_config::benchmark::sample::tests::decoded_samples_are_revalidated_against_exact_binding_and_sampling_policy",
        "intlify_config::benchmark::sample::tests::a_peak_sample_keeps_its_largest_repetition_and_a_duration_sample_their_sum",
    ],
    checksum: &[
        "intlify_config::benchmark::operation::tests::checksum_codec_has_canonical_encoding_and_unambiguous_framing",
        "intlify_config::benchmark::collect::tests::wrong_expected_semantics_returns_failure_not_a_serializable_success_prefix",
        "intlify_config::benchmark::run::tests::semantic_mismatch_retains_both_observations_and_is_never_an_operational_success",
        "intlify_config::benchmark::sample::tests::wrong_semantics_during_warmup_withholds_the_entire_case",
        "intlify_config::benchmark::descriptor::tests::cache_heap_scratch_and_output_states_are_independent_and_not_inferred",
    ],
};

/// The tests that verify every case of the Workload Profile.
#[rustfmt::skip]
pub(super) static EVERY_CASE: &[&str] = &[
    "intlify_config::benchmark::cases::tests::each_case_has_its_own_id_which_its_declaration_alone_derives",
    "intlify_config::benchmark::cases::tests::every_declared_case_is_admitted_against_fixed_input_result_and_work_expectations",
    "intlify_config::benchmark::cases::tests::every_finite_case_prepares_its_exact_result_and_work_including_all_limit_edges",
];

/// What verifies the duration pairs and every case.
#[rustfmt::skip]
pub(super) static DURATION: Measured = Measured {
    parts: Parts {
        registry: &[
            "intlify_config::benchmark::descriptor::tests::all_active_pairs_keep_distinct_owner_boundaries_and_exact_method_meaning",
        ],
        matrix: &[
            "intlify_config::benchmark::profile_tests::smoke_profile_fixes_the_complete_inventory_and_observational_sampling",
            "intlify_config::benchmark::collect::tests::all_pinned_cases_collect_and_revalidate_through_the_admitted_fixture_path",
            "intlify_config::benchmark::work::tests::every_active_operation_retains_the_complete_ordered_vocabulary_and_its_stages",
        ],
        boundary: &[
            "intlify_config::benchmark::operation::tests::every_active_pair_calls_its_real_core_operation_between_exact_markers",
            "intlify_config::benchmark::descriptor::tests::a_whole_stage_boundary_names_its_stage_and_what_runs_before_it",
            "intlify_config::benchmark::descriptor::tests::an_end_to_end_boundary_names_the_component_boundaries_it_includes",
            "intlify_config::benchmark::descriptor::tests::wrong_operation_and_mutated_marker_order_or_nesting_are_rejected",
            "intlify_config::benchmark::instrument::tests::a_duration_interval_is_its_nanoseconds_and_a_sample_their_checked_sum",
        ],
        projection: &[
            "intlify_config::benchmark::shared::pipeline::tests::actual_owner_run_projects_all_twenty_pairs_and_raw_samples_through_report_admission",
            "intlify_config::benchmark::shared::plan::tests::every_projection_declares_the_common_dimensions_it_serializes",
            "intlify_config::benchmark::collect::tests::all_active_real_pairs_produce_revalidated_serializable_owner_fragments",
            "intlify_config::benchmark::run::tests::native_run_collects_all_planned_cases_and_roundtrips_as_one_bound_result",
            "intlify_config::benchmark::facade::tests::facade_returns_only_completed_bytes_and_revalidates_saved_inventory",
        ],
        checksum: &[
            "intlify_config::benchmark::operation::tests::real_clock_runs_all_active_pairs_without_numeric_performance_gates",
            "intlify_config::benchmark::work::tests::sample_capture_rechecks_work_even_when_the_semantic_checksum_matches",
            "intlify_config::benchmark::profile_tests::the_profile_declares_exactly_the_execution_states_its_cases_run_in",
            "intlify_config::benchmark::shared::plan::tests::each_case_projection_carries_the_execution_state_its_prepared_case_runs_in",
        ],
    },
    cases: &[
        "intlify_config::benchmark::profile_tests::smoke_profile_fixes_the_complete_inventory_and_observational_sampling",
        "intlify_config::benchmark::collect::tests::all_pinned_cases_collect_and_revalidate_through_the_admitted_fixture_path",
    ],
    smoke: "cargo bench -p intlify_config --bench profile_resolver --features benchmark -- --profile smoke --validate",
};

/// What verifies the peak live memory pairs and the cases they measure.
#[rustfmt::skip]
pub(super) static PEAK_MEMORY: Measured = Measured {
    parts: Parts {
        registry: &[
            "intlify_config::benchmark::descriptor::tests::each_entry_invocation_has_a_memory_boundary_of_its_own",
            "intlify_config::benchmark::memory_domain::tests::the_two_domains_are_015s_at_revision_zero",
        ],
        matrix: &[
            "intlify_config::benchmark::profile_tests::the_memory_profile_measures_each_construction_and_invocation_case_at_its_peak",
        ],
        boundary: &[
            "intlify_config::benchmark::descriptor::tests::a_memory_case_is_described_by_its_observer_and_reads_no_clock",
            "intlify_config::benchmark::descriptor::tests::only_an_operation_with_a_memory_boundary_has_memory_descriptors",
            "intlify_config::benchmark::collect::tests::an_operation_without_a_memory_boundary_is_refused_before_any_interval",
            "intlify_config::benchmark::instrument::tests::a_memory_interval_is_its_peak_and_a_sample_the_largest_peak",
            "intlify_config::benchmark::instrument::tests::a_memory_interval_that_frees_earlier_storage_panics_or_never_runs_has_no_peak",
            "intlify_config::benchmark::shared::pipeline::tests::only_a_panicking_memory_interval_is_a_failed_invocation",
        ],
        projection: &[
            "intlify_config::benchmark::shared::plan::tests::a_memory_run_projects_each_construction_and_invocation_case_as_its_peak",
            "intlify_config::benchmark::shared::plan::tests::a_dimension_that_applies_is_present_and_one_that_does_not_is_never_null",
            "intlify_config::benchmark::shared::pipeline::tests::a_memory_run_projects_each_construction_and_invocation_peak_through_report_admission",
            "intlify_config::benchmark::run::tests::a_memory_run_plans_its_cases_apart_and_keeps_failed_from_invalid",
            "intlify_config::benchmark::canonical_fixtures::the_committed_fixtures_are_what_a_fixed_value_run_produces",
            "intlify_config::benchmark::facade::tests::the_memory_facade_observes_each_memory_case_and_revalidates_its_bytes",
            "intlify_config::benchmark::environment::tests::a_memory_run_records_its_observer_as_it_describes_itself_and_no_clock",
        ],
        checksum: &[
            "intlify_config::benchmark::collect::tests::a_memory_capture_keeps_each_samples_largest_peak_under_the_observers_descriptors",
            "intlify_config::benchmark::memory_domain::tests::each_domain_states_the_reuse_state_it_observes",
            "intlify_config::benchmark::memory_domain::tests::a_domain_agrees_only_with_the_engine_state_it_states",
            "intlify_config::benchmark::memory_domain::tests::both_domains_say_what_they_count_without_contradiction",
        ],
    },
    cases: &[
        "intlify_config::benchmark::profile_tests::the_memory_profile_measures_each_construction_and_invocation_case_at_its_peak",
        "intlify_config::benchmark::facade::tests::the_memory_facade_observes_each_memory_case_and_revalidates_its_bytes",
    ],
    smoke: "cargo bench -p intlify_config_memory_bench --bench profile_resolver_memory -- --profile smoke --validate",
};

const fn duration(phase: &'static str, cost: &'static str, own: Parts) -> Pair {
    Pair {
        phase,
        cost,
        metric: Metric::WallDuration,
        own,
    }
}

const fn peak_memory(phase: &'static str, cost: &'static str, own: Parts) -> Pair {
    Pair {
        phase,
        cost,
        metric: Metric::PeakLiveBytes,
        own,
    }
}

/// Every active pair: the duration pairs in operation order, then the peak
/// live memory pairs in the order their operations come.
#[rustfmt::skip]
pub(super) static PAIRS: [Pair; 22] = [
    duration("profile_entry_materialize", "file_decode_and_source_map", Parts {
        registry: &[
            "intlify_config::benchmark::cases::registry::tests::equivalent_failures_do_not_hide_different_raw_inputs",
            "intlify_config::benchmark::cases::registry::tests::operation_and_preparation_bounds_are_bound_even_when_output_would_not_change",
            "intlify_config::benchmark::cases::registry::tests::cached_candidate_summaries_cannot_replace_reobservation_of_actual_output",
        ],
        matrix: &[
            "intlify_config::benchmark::cases::tests::declared_unbounded_case_kinds_agree_with_independently_checked_fixture_semantics",
            "intlify_config::benchmark::cases::tests::invalid_entry_recipes_have_exact_declared_failure_kinds_not_any_generic_failure",
            "intlify_config::benchmark::cases::tests::raw_scaling_and_member_permutation_preserve_logical_input_but_not_source_identity",
            "intlify_config::benchmark::cases::tests::the_unicode_heavy_and_escape_heavy_files_hold_what_their_names_say",
            "intlify_config::benchmark::bounds::tests::each_named_case_is_a_limit_case_of_its_bound_edge_and_boundary",
            "intlify_config::benchmark::bounds::tests::every_limit_case_is_held_by_the_bound_it_tests",
            "intlify_config::benchmark::work::tests::formal_configuration_work_agrees_with_an_independent_json_tree_count",
            "intlify_config::benchmark::work::tests::incomplete_raw_parsing_does_not_fabricate_zero_complete_value_counts",
            "intlify_config::benchmark::work::tests::scalar_counts_use_complete_logical_units_not_serialized_byte_lengths",
            "intlify_config::benchmark::work::tests::logical_limit_failure_still_retains_complete_counts_after_parsing",
        ],
        boundary: &[],
        projection: &[],
        checksum: &[
            "intlify_config::benchmark::operation::tests::document_codec_is_iterative_and_preserves_normalized_numeric_semantics",
            "intlify_config::benchmark::operation::tests::member_permutations_preserve_shared_output_but_not_source_observations",
            "intlify_config::benchmark::operation::tests::expected_blocked_operations_can_have_valid_completed_observations",
        ],
    }),
    duration("profile_structural_admit", "structural_analysis", Parts {
        registry: &[
            "intlify_config::benchmark::cases::registry::tests::stage_context_is_bound_to_the_file_its_recipe_spells",
        ],
        matrix: &[
            "intlify_config::benchmark::cases::tests::declared_unbounded_case_kinds_agree_with_independently_checked_fixture_semantics",
            "intlify_config::benchmark::bounds::tests::each_named_case_is_a_limit_case_of_its_bound_edge_and_boundary",
            "intlify_config::benchmark::bounds::tests::every_limit_case_is_held_by_the_bound_it_tests",
            "intlify_config::benchmark::work::stages::tests::structural_admission_counts_its_records_and_the_analysis_past_its_bound",
            "intlify_config::benchmark::work::stages::tests::only_the_capabilitys_bound_counts_an_analysis_held_back",
            "intlify_config::benchmark::work::tests::structural_first_over_keeps_the_complete_preflight_total_without_a_fake_evaluation",
            "intlify_config::benchmark::work::tests::suppressed_analysis_is_unavailable_but_the_stages_records_are_actual_counts",
        ],
        boundary: &[
            "intlify_config::benchmark::structural_admission::tests::each_repetition_admits_its_own_value_after_the_stages_before_it",
            "intlify_config::benchmark::operation::tests::a_stage_whose_prior_stages_refuse_its_file_fails_before_the_start_read",
            "intlify_config::benchmark::operation::tests::the_timed_stage_records_into_the_evaluation_its_prior_stages_recorded",
        ],
        projection: &[],
        checksum: &[
            "intlify_config::benchmark::structural_admission::tests::the_checksum_covers_the_records_the_analysis_and_each_value",
            "intlify_config::benchmark::structural_admission::tests::each_way_a_candidate_looked_is_framed_apart",
            "intlify_config::benchmark::structural_admission::tests::member_order_changes_only_the_entry_domain",
            "intlify_config::benchmark::structural_admission::tests::a_defect_or_a_record_past_the_stage_fails_the_case",
            "intlify_config::benchmark::stage_records::tests::what_each_check_found_and_where_it_looked_are_framed",
            "intlify_config::benchmark::stage_records::tests::a_key_found_through_nothing_is_framed_where_the_stage_looked",
            "intlify_config::benchmark::stage_records::tests::a_check_its_kind_does_not_run_is_unframed",
            "intlify_config::benchmark::stage_records::tests::a_later_stages_records_never_enter_an_earlier_stages_frames",
            "intlify_config::benchmark::operation::tests::semantic_mutations_change_complete_authoring_and_structural_observations",
            "intlify_config::benchmark::operation::tests::expected_blocked_operations_can_have_valid_completed_observations",
        ],
    }),
    duration("profile_structural_admit", "authoring_model_construction", Parts {
        registry: &[
            "intlify_config::benchmark::cases::registry::tests::authoring_context_retains_source_and_structural_preconditions_not_just_the_root_value",
        ],
        matrix: &[
            "intlify_config::benchmark::cases::tests::declared_unbounded_case_kinds_agree_with_independently_checked_fixture_semantics",
        ],
        boundary: &[
            "intlify_config::benchmark::structural_admission::tests::authoring_construction_starts_from_the_analysis_admitted_whole",
            "intlify_config::benchmark::structural_admission::tests::only_a_root_admitted_whole_hands_on_its_analysis",
            "intlify_config::benchmark::operation::tests::unavailable_authoring_prerequisites_do_not_produce_a_fake_construction_observation",
        ],
        projection: &[],
        checksum: &[
            "intlify_config::benchmark::operation::tests::semantic_mutations_change_complete_authoring_and_structural_observations",
        ],
    }),
    duration("profile_select", "named_profile_selection", Parts {
        registry: &[
            "intlify_config::benchmark::cases::registry::tests::selector_matching_does_not_accept_a_same_length_failure_or_expose_raw_content",
        ],
        matrix: &[
            "intlify_config::benchmark::cases::tests::declared_unbounded_case_kinds_agree_with_independently_checked_fixture_semantics",
            "intlify_config::benchmark::bounds::tests::each_named_case_is_a_limit_case_of_its_bound_edge_and_boundary",
            "intlify_config::benchmark::bounds::tests::every_limit_case_is_held_by_the_bound_it_tests",
            "intlify_config::benchmark::work::stages::tests::profile_selection_counts_the_declarations_and_only_its_own_records",
            "intlify_config::benchmark::work::tests::selector_counts_keep_only_the_first_over_witness_and_no_rejected_contents",
        ],
        boundary: &[
            "intlify_config::benchmark::profile_selection::tests::the_stage_runs_after_every_stage_before_it_on_its_own_evaluation",
            "intlify_config::benchmark::operation::tests::a_stage_whose_prior_stages_refuse_its_file_fails_before_the_start_read",
        ],
        projection: &[],
        checksum: &[
            "intlify_config::benchmark::profile_selection::tests::the_checksum_covers_what_each_check_found",
            "intlify_config::benchmark::profile_selection::tests::a_selector_finding_rejects_and_any_other_leaves_the_selection_unavailable",
            "intlify_config::benchmark::profile_selection::tests::a_defect_or_a_record_past_the_stage_fails_the_case",
            "intlify_config::benchmark::operation::tests::unknown_and_rejected_selectors_never_enter_checksums_by_their_raw_content",
            "intlify_config::benchmark::operation::tests::expected_blocked_operations_can_have_valid_completed_observations",
        ],
    }),
    duration("profile_locale_resolve", "locale_canonicalization", Parts {
        registry: &[
            "intlify_config::benchmark::cases::locale_tests::icu4x_context_requires_the_declared_input_and_engine",
            "intlify_config::benchmark::cases::locale_tests::locale_context_requires_actual_declared_input_and_no_fabricated_file_preparation",
            "intlify_config::benchmark::collect::tests::equal_locale_results_cannot_conceal_a_changed_provider_input_byte_bound",
            "intlify_config::benchmark::locale_icu4x::tests::the_admitted_facts_pin_the_binding_both_limits_and_the_engine_state",
            "intlify_config::benchmark::locale_icu4x::tests::the_committed_artifact_binds_the_dataset_revision_0_admits",
        ],
        matrix: &[
            "intlify_config::benchmark::cases::locale_tests::canonicalization_cases_extend_the_catalog_without_changing_the_original_inventory",
            "intlify_config::benchmark::cases::locale_tests::icu4x_cases_follow_the_original_catalog_with_both_engines_for_each_input",
            "intlify_config::benchmark::cases::locale_tests::locale_declarations_match_their_exact_independent_semantic_expectations",
            "intlify_config::benchmark::cases::locale_tests::identifier_bound_edges_keep_every_spelling_in_the_sequence",
            "intlify_config::benchmark::cases::locale_tests::each_case_canonicalizes_what_locale_policy_resolution_over_its_configuration_reaches",
            "intlify_config::benchmark::cases::locale_tests::the_sequence_is_every_spelling_locale_resolution_hands_over_in_its_order",
            "intlify_config::benchmark::bounds::tests::each_named_case_is_a_limit_case_of_its_bound_edge_and_boundary",
            "intlify_config::benchmark::bounds::tests::every_limit_case_is_held_by_the_bound_it_tests",
            "intlify_config::benchmark::work::tests::canonicalization_work_counts_every_spelling_and_what_the_sequence_gave",
        ],
        boundary: &[
            "intlify_config::benchmark::operation::tests::both_icu4x_engines_run_the_canonicalization_boundary_between_the_same_markers",
            "intlify_config::benchmark::operation::tests::a_fresh_engine_that_binds_otherwise_fails_before_the_start_read",
            "intlify_config::benchmark::measure::tests::the_private_locale_boundary_runs_between_the_existing_measurement_markers",
            "intlify_config::benchmark::descriptor::tests::icu4x_descriptors_record_the_engine_state_and_the_admitted_binding",
            "intlify_config::benchmark::locale_canonicalization::tests::a_locale_resolution_that_could_not_finish_records_no_sequence",
        ],
        projection: &[],
        checksum: &[
            "intlify_config::benchmark::locale_canonicalization::tests::each_answer_frames_apart",
            "intlify_config::benchmark::locale_canonicalization::tests::order_and_corrections_change_only_the_entry_domain",
            "intlify_config::benchmark::locale_canonicalization::tests::a_failure_no_author_can_fix_fails_the_case",
            "intlify_config::benchmark::cases::locale_tests::equal_answers_from_either_provider_are_one_semantic_observation",
            "intlify_config::benchmark::cases::locale_tests::equivalent_locale_spellings_share_only_the_semantic_observation",
            "intlify_config::benchmark::cases::locale_tests::fresh_and_reused_engines_agree_on_every_semantic_and_work_observation",
            "intlify_config::benchmark::cases::locale_tests::provider_unavailability_and_invariants_never_become_completed_locale_observations",
            "intlify_config::benchmark::collect::tests::unsupported_locale_input_cannot_be_recorded_as_a_successful_expected_failure",
            "intlify_config::benchmark::locale_icu4x::tests::a_reused_engine_stays_resident_and_a_fresh_one_keeps_only_its_binding",
            "intlify_config::benchmark::locale_icu4x::tests::a_fresh_engine_that_binds_otherwise_is_never_invoked",
            "intlify_config::benchmark::measure::tests::native_clock_retains_the_locale_result_after_the_provider_is_released",
            "intlify_config::benchmark::descriptor::tests::locale_data_is_resident_but_has_no_mutable_scratch_or_output_buffer",
        ],
    }),
    duration("profile_locale_resolve", "locale_policy_resolution", Parts {
        registry: &[
            "intlify_config::benchmark::cases::registry::tests::locale_resolution_preparation_and_bounds_are_bound_even_when_result_and_work_are_equal",
            "intlify_config::benchmark::cases::resolution_tests::the_input_context_refuses_a_candidate_bound_to_another_input",
            "intlify_config::benchmark::cases::resolution_tests::the_input_context_refuses_a_provider_or_engine_other_than_the_declared_one",
        ],
        matrix: &[
            "intlify_config::benchmark::cases::resolution_tests::resolution_cases_keep_their_rows_and_append_after_the_icu4x_rows",
            "intlify_config::benchmark::cases::resolution_tests::icu4x_resolution_cases_follow_every_finite_row_with_both_engines_for_each_input",
            "intlify_config::benchmark::cases::resolution_tests::complete_recipes_have_independent_value_and_correction_expectations",
            "intlify_config::benchmark::cases::resolution_tests::blocked_recipes_keep_exact_subjects_codes_and_independent_checks",
            "intlify_config::benchmark::cases::resolution_tests::aliases_add_suggestions_and_never_change_a_value_or_unit",
            "intlify_config::benchmark::cases::resolution_tests::a_coverage_selector_phase_7_counts_is_phase_8s_to_reject",
            "intlify_config::benchmark::cases::resolution_tests::every_role_hands_each_locale_policy_input_to_phase_8_which_resolves_each_policy",
            "intlify_config::benchmark::cases::resolution_tests::phase_8_workloads_block_exactly_the_check_each_change_names",
            "intlify_config::benchmark::cases::resolution_tests::the_occurrence_bound_counts_every_role_at_its_exact_value_and_first_over",
            "intlify_config::benchmark::cases::resolution_tests::phase_8_bounds_count_every_role_at_their_exact_values_and_first_over",
            "intlify_config::benchmark::cases::resolution_tests::the_target_map_bound_counts_every_roles_targets_at_its_exact_value_and_first_over",
            "intlify_config::benchmark::cases::resolution_tests::the_identifier_bound_reports_a_shared_subjects_witness_and_a_fields_length",
            "intlify_config::benchmark::cases::resolution_tests::the_scales_grow_spellings_and_canonical_locales_through_icu4x",
            "intlify_config::benchmark::cases::resolution_tests::the_policy_scales_grow_one_dimension_each_through_icu4x",
            "intlify_config::benchmark::bounds::tests::each_named_case_is_a_limit_case_of_its_bound_edge_and_boundary",
            "intlify_config::benchmark::bounds::tests::every_limit_case_is_held_by_the_bound_it_tests",
            "intlify_config::benchmark::work::resolution::tests::work_disagreeing_with_the_declaration_is_rejected",
            "intlify_config::benchmark::work::resolution::tests::a_policy_resolved_for_another_declaration_is_no_workload_of_this_one",
            "intlify_config::benchmark::work::tests::locale_resolution_work_counts_every_role_and_marks_unresolved_sets_unavailable",
        ],
        boundary: &[
            "intlify_config::benchmark::operation::tests::both_icu4x_engines_run_phases_7_and_8_between_the_same_markers_as_the_finite_provider",
            "intlify_config::benchmark::operation::tests::locale_resolution_requires_complete_preparation_and_declared_selection_before_clock_markers",
            "intlify_config::benchmark::operation::tests::a_fresh_resolution_engine_that_binds_otherwise_fails_before_the_start_read",
            "intlify_config::benchmark::descriptor::tests::locale_resolution_descriptor_binds_its_bounds_roles_and_actual_reuse",
            "intlify_config::benchmark::descriptor::tests::icu4x_resolution_descriptors_bind_the_admitted_provider_beside_the_resolution_input",
        ],
        projection: &[],
        checksum: &[
            "intlify_config::benchmark::locale_resolution::tests::only_phase_7_and_8_units_frame",
            "intlify_config::benchmark::locale_resolution::tests::phase_8_subjects_frame_apart",
            "intlify_config::benchmark::locale_resolution::tests::a_witness_frames_apart_from_an_exact_total",
            "intlify_config::benchmark::locale_resolution::tests::the_target_bounds_results_frame",
            "intlify_config::benchmark::locale_resolution::tests::each_group_owner_follows_the_call_that_establishes_its_group",
            "intlify_config::benchmark::locale_resolution::tests::a_resolver_defect_or_an_unanswered_spelling_fails_the_case",
            "intlify_config::benchmark::cases::resolution_tests::changed_meanings_change_the_shared_domain_and_unread_inputs_do_not",
            "intlify_config::benchmark::cases::resolution_tests::set_and_member_order_change_only_the_entry_domain",
            "intlify_config::benchmark::cases::resolution_tests::reordered_rules_and_selector_items_change_no_observation",
            "intlify_config::benchmark::cases::resolution_tests::either_provider_resolves_a_finite_recipe_to_one_observation_and_work",
            "intlify_config::benchmark::cases::resolution_tests::fresh_and_reused_engines_agree_on_phases_7_and_8_for_every_input",
            "intlify_config::benchmark::collect::tests::unsupported_resolution_input_cannot_supply_samples_even_as_an_expected_failure",
        ],
    }),
    duration("profile_artifact_admit", "resource_policy_bootstrap", Parts {
        registry: &[
            "intlify_config::benchmark::cases::policy_tests::the_input_context_refuses_a_candidate_bound_to_another_input",
            "intlify_config::benchmark::cases::policy_tests::the_input_context_binds_the_capabilitys_bootstrap_bounds",
        ],
        matrix: &[
            "intlify_config::benchmark::cases::policy_tests::policy_cases_keep_the_160_rows_and_append_after_them",
            "intlify_config::benchmark::cases::policy_tests::a_confirmed_case_confirms_the_policy_its_reference_names",
            "intlify_config::benchmark::cases::policy_tests::a_policy_needing_more_than_the_capability_is_incompatible",
            "intlify_config::benchmark::cases::policy_tests::each_decision_stage_reports_its_own_code_and_reason",
            "intlify_config::benchmark::cases::policy_tests::each_bound_edge_holds_at_its_exact_value_and_blocks_one_below",
            "intlify_config::benchmark::cases::policy_tests::each_authority_edge_holds_at_its_count_and_is_the_first_bound_one_under",
            "intlify_config::benchmark::cases::policy_tests::the_scales_count_occurrences_and_distinct_bodies_apart",
            "intlify_config::benchmark::cases::policy_tests::the_inputs_hand_phase_4_what_the_earlier_phases_measured",
            "intlify_config::benchmark::cases::policy_inputs::tests::every_reference_names_its_member_by_a_computed_digest",
            "intlify_config::benchmark::bounds::tests::each_named_case_is_a_limit_case_of_its_bound_edge_and_boundary",
            "intlify_config::benchmark::bounds::tests::every_limit_case_is_held_by_the_bound_it_tests",
            "intlify_config::benchmark::work::policy::tests::every_present_reference_counts_once",
            "intlify_config::benchmark::work::policy::tests::work_disagreeing_with_the_collection_is_rejected",
        ],
        boundary: &[
            "intlify_config::benchmark::descriptor::tests::resource_policy_descriptor_binds_the_capability_and_the_collection",
        ],
        projection: &[],
        checksum: &[
            "intlify_config::benchmark::resource_policy::tests::only_phase_4_units_frame_and_each_check_frames_apart",
            "intlify_config::benchmark::resource_policy::tests::every_subject_frames_apart",
            "intlify_config::benchmark::resource_policy::tests::details_frame_apart_by_kind_and_value",
            "intlify_config::benchmark::resource_policy::tests::length_facts_frame_apart",
            "intlify_config::benchmark::resource_policy::tests::a_resolver_defect_fails_the_case",
            "intlify_config::benchmark::cases::policy_tests::changed_decisions_change_the_shared_domain",
            "intlify_config::benchmark::cases::policy_tests::reordering_the_collection_changes_neither_domain_nor_the_work",
        ],
    }),
    duration("profile_artifact_admit", "complete_artifact_collection_admission", Parts {
        registry: &[
            "intlify_config::benchmark::cases::collection_tests::the_input_context_refuses_a_candidate_bound_to_another_input",
        ],
        matrix: &[
            "intlify_config::benchmark::cases::collection_tests::collection_cases_keep_the_186_rows_and_append_after_them",
            "intlify_config::benchmark::cases::collection_tests::an_admitted_collection_is_the_set_of_its_distinct_tuples",
            "intlify_config::benchmark::cases::collection_tests::each_blocked_recipe_reports_its_one_kind_of_failure",
            "intlify_config::benchmark::cases::collection_tests::phase_4_confirms_every_collection_phase_9_checks",
            "intlify_config::benchmark::cases::collection_tests::the_scales_count_occurrences_bodies_and_units_apart",
            "intlify_config::benchmark::cases::collection_inputs::tests::each_recipe_adds_the_member_its_name_says",
            "intlify_config::benchmark::cases::collection_inputs::tests::the_scales_count_what_their_names_say",
            "intlify_config::benchmark::work::collection::tests::work_disagreeing_with_the_collection_is_rejected",
        ],
        boundary: &[
            "intlify_config::benchmark::descriptor::tests::artifact_collection_descriptor_binds_the_policy_and_the_collection",
        ],
        projection: &[],
        checksum: &[
            "intlify_config::benchmark::artifact_collection::tests::only_phase_9_collection_units_frame_and_each_check_frames_apart",
            "intlify_config::benchmark::artifact_collection::tests::only_what_a_confirmed_collection_admission_records_is_observed",
            "intlify_config::benchmark::artifact_collection::tests::every_part_of_a_set_frames_apart",
            "intlify_config::benchmark::artifact_collection::tests::a_member_key_frames_its_form_before_its_tuple_or_body",
            "intlify_config::benchmark::artifact_collection::tests::a_resolver_defect_fails_the_case",
            "intlify_config::benchmark::artifact_collection::tests::the_retained_set_is_the_set_the_admission_built",
            "intlify_config::benchmark::cases::collection_tests::every_other_collection_has_its_own_shared_domain",
            "intlify_config::benchmark::cases::collection_tests::reordering_the_collection_changes_neither_domain_nor_the_work",
        ],
    }),
    duration("profile_artifact_admit", "resolved_binding_construction", Parts {
        registry: &[
            "intlify_config::benchmark::cases::binding_tests::the_input_context_refuses_a_candidate_bound_to_another_input",
        ],
        matrix: &[
            "intlify_config::benchmark::cases::binding_tests::binding_cases_keep_the_198_rows_and_append_after_them",
            "intlify_config::benchmark::cases::binding_tests::a_complete_resolution_binds_each_distinct_reference_once",
            "intlify_config::benchmark::cases::binding_tests::each_blocked_recipe_reports_its_one_decision",
            "intlify_config::benchmark::cases::binding_tests::phase_4_confirms_every_declaration_phase_9_resolves",
            "intlify_config::benchmark::cases::binding_tests::the_scales_count_references_bindings_and_the_set_apart",
            "intlify_config::benchmark::cases::binding_tests::unreferenced_artifacts_change_the_work_but_not_the_result",
            "intlify_config::benchmark::cases::binding_inputs::tests::each_blocked_recipe_breaks_only_what_its_name_says",
            "intlify_config::benchmark::cases::binding_inputs::tests::every_reference_names_a_member_by_a_computed_digest",
            "intlify_config::benchmark::cases::binding_inputs::tests::the_scales_declare_what_their_names_say",
            "intlify_config::benchmark::work::binding::tests::work_disagreeing_with_the_declaration_is_rejected",
        ],
        boundary: &[
            "intlify_config::benchmark::descriptor::tests::resolved_binding_descriptor_binds_the_configuration_and_the_collection",
            "intlify_config::benchmark::resolved_binding::tests::the_interval_waits_on_the_target_bounds_phase_7_checked_before_it",
        ],
        projection: &[],
        checksum: &[
            "intlify_config::benchmark::resolved_binding::tests::only_reference_units_frame_and_collection_units_only_as_causes",
            "intlify_config::benchmark::resolved_binding::tests::only_what_exact_resolution_records_is_observed",
            "intlify_config::benchmark::resolved_binding::tests::every_part_of_a_result_frames_apart",
            "intlify_config::benchmark::resolved_binding::tests::the_interval_observes_a_reference_that_names_nothing",
            "intlify_config::benchmark::resolved_binding::tests::a_resolver_defect_fails_the_case",
            "intlify_config::benchmark::resolved_binding::tests::the_retained_resolution_is_the_one_the_interval_made",
            "intlify_config::benchmark::cases::binding_tests::every_other_case_has_its_own_shared_domain",
            "intlify_config::benchmark::cases::binding_tests::reordering_changes_neither_domain_nor_the_work",
        ],
    }),
    duration("profile_target_group_resolve", "target_and_group_resolution", Parts {
        registry: &[
            "intlify_config::benchmark::cases::target_group_tests::the_input_context_refuses_a_candidate_bound_to_another_input",
        ],
        matrix: &[
            "intlify_config::benchmark::cases::target_group_tests::target_group_cases_keep_the_254_rows_and_append_after_them",
            "intlify_config::benchmark::cases::target_group_tests::a_complete_case_resolves_every_target_and_partitions_them",
            "intlify_config::benchmark::cases::target_group_tests::a_prerequisite_failure_leaves_only_what_waits_on_it",
            "intlify_config::benchmark::cases::target_group_tests::each_blocked_recipe_reports_its_one_decision",
            "intlify_config::benchmark::cases::target_group_tests::each_bound_holds_at_its_count_and_one_less_blocks_its_unit",
            "intlify_config::benchmark::cases::target_group_tests::the_target_id_bound_is_phase_7_s_too_and_one_less_leaves_its_target_waiting",
            "intlify_config::benchmark::cases::target_group_tests::the_work_counts_the_bounds_units_and_what_resolved",
            "intlify_config::benchmark::cases::target_group_inputs::tests::each_blocked_recipe_changes_only_what_its_name_says",
            "intlify_config::benchmark::cases::target_group_inputs::tests::every_reference_names_a_member_by_a_computed_digest",
            "intlify_config::benchmark::cases::target_group_inputs::tests::the_scales_and_the_reordering_declare_what_their_names_say",
            "intlify_config::benchmark::cases::target_group_inputs::tests::the_storefront_is_fifteens_example",
            "intlify_config::benchmark::bounds::tests::each_named_case_is_a_limit_case_of_its_bound_edge_and_boundary",
            "intlify_config::benchmark::bounds::tests::every_limit_case_is_held_by_the_bound_it_tests",
            "intlify_config::benchmark::work::target_group::tests::the_units_follow_the_targets_groups_and_distinct_members",
            "intlify_config::benchmark::work::target_group::tests::work_disagreeing_with_the_declaration_is_rejected",
        ],
        boundary: &[
            "intlify_config::benchmark::descriptor::tests::target_and_group_descriptor_binds_the_configuration_and_the_collection",
        ],
        projection: &[],
        checksum: &[
            "intlify_config::benchmark::target_group::tests::only_target_and_group_units_frame_and_other_phases_only_as_causes",
            "intlify_config::benchmark::target_group::tests::only_what_phases_11_and_12_record_is_observed",
            "intlify_config::benchmark::target_group::tests::every_part_of_a_result_frames_apart",
            "intlify_config::benchmark::target_group::tests::the_interval_observes_a_group_past_its_bound",
            "intlify_config::benchmark::target_group::tests::the_interval_observes_a_member_or_a_target_out_of_place",
            "intlify_config::benchmark::target_group::tests::the_interval_observes_a_target_outside_its_locales",
            "intlify_config::benchmark::target_group::tests::a_resolver_defect_fails_the_case",
            "intlify_config::benchmark::target_group::tests::the_retained_facts_are_the_ones_the_interval_made",
            "intlify_config::benchmark::cases::target_group_tests::every_other_case_has_its_own_shared_domain",
            "intlify_config::benchmark::cases::target_group_tests::reordering_changes_neither_domain_nor_the_work",
        ],
    }),
    duration("profile_target_group_resolve", "hydration_relation_validation", Parts {
        registry: &[
            "intlify_config::benchmark::cases::hydration_tests::the_input_context_refuses_a_candidate_bound_to_another_input",
        ],
        matrix: &[
            "intlify_config::benchmark::cases::hydration_tests::hydration_cases_keep_the_281_rows_and_append_after_them",
            "intlify_config::benchmark::cases::hydration_tests::a_complete_case_keeps_every_declared_relation",
            "intlify_config::benchmark::cases::hydration_tests::a_prerequisite_failure_leaves_only_what_waits_on_it",
            "intlify_config::benchmark::cases::hydration_tests::each_blocked_recipe_reports_its_decision_and_what_else_it_proves",
            "intlify_config::benchmark::cases::hydration_tests::each_bound_holds_at_its_count_and_one_less_blocks_its_unit",
            "intlify_config::benchmark::cases::hydration_tests::the_work_counts_relations_roles_units_and_what_was_checked",
            "intlify_config::benchmark::cases::hydration_inputs::tests::each_blocked_recipe_changes_only_what_its_name_says",
            "intlify_config::benchmark::cases::hydration_inputs::tests::the_fans_and_the_scale_declare_what_their_names_say",
            "intlify_config::benchmark::cases::hydration_inputs::tests::the_storefront_keeps_fifteens_relation",
            "intlify_config::benchmark::bounds::tests::each_named_case_is_a_limit_case_of_its_bound_edge_and_boundary",
            "intlify_config::benchmark::bounds::tests::every_limit_case_is_held_by_the_bound_it_tests",
            "intlify_config::benchmark::work::hydration::tests::a_group_counts_occurrences_distinct_pairs_and_roles_between_distinct_endpoints",
            "intlify_config::benchmark::work::hydration::tests::the_units_follow_the_relations_and_the_roles",
            "intlify_config::benchmark::work::hydration::tests::work_disagreeing_with_the_declaration_is_rejected",
        ],
        boundary: &[
            "intlify_config::benchmark::descriptor::tests::hydration_relation_descriptor_binds_the_configuration_and_the_collection",
            "intlify_config::benchmark::hydration_relation::tests::the_preparation_observes_phase_11_as_the_resolver_does",
            "intlify_config::benchmark::hydration_relation::tests::the_preparation_observes_phase_12_as_the_resolver_does",
            "intlify_config::benchmark::cases::hydration_tests::the_interval_reads_targets_whose_references_waited_on_their_bounds",
        ],
        projection: &[],
        checksum: &[
            "intlify_config::benchmark::hydration_relation::tests::only_hydration_units_frame_and_other_phases_only_as_causes",
            "intlify_config::benchmark::hydration_relation::tests::only_what_phase_13_records_is_observed",
            "intlify_config::benchmark::hydration_relation::tests::every_part_of_a_result_frames_apart",
            "intlify_config::benchmark::hydration_relation::tests::the_interval_observes_an_endpoint_that_fails",
            "intlify_config::benchmark::hydration_relation::tests::each_admitted_target_profile_carries_what_its_body_declares",
            "intlify_config::benchmark::hydration_relation::tests::a_resolver_defect_fails_the_case",
            "intlify_config::benchmark::hydration_relation::tests::the_retained_relations_are_the_ones_the_interval_made",
            "intlify_config::benchmark::cases::hydration_tests::every_other_case_has_its_own_shared_domain",
            "intlify_config::benchmark::cases::hydration_tests::reordering_changes_neither_domain_nor_the_work",
        ],
    }),
    duration("profile_resolver_construct", "construction_authority_admission", Parts {
        registry: &[],
        matrix: &[
            "intlify_config::benchmark::cases::construction_tests::construction_cases_keep_the_304_rows_and_append_after_them",
            "intlify_config::benchmark::cases::construction_tests::bound_edges_keep_the_318_rows_and_append_after_them",
            "intlify_config::benchmark::cases::construction_tests::the_inputs_that_construct_are_one_construction",
            "intlify_config::benchmark::cases::construction_tests::each_refused_recipe_is_refused_at_its_own_row",
            "intlify_config::benchmark::cases::construction_tests::each_edge_is_at_its_bound_or_one_past_it",
            "intlify_config::benchmark::cases::construction_tests::the_edges_left_out_are_exceeded_after_an_earlier_bound",
            "intlify_config::benchmark::cases::construction_inputs::tests::sizes_make_up_every_deficit_their_steps_reach_with_the_most_of_the_first",
            "intlify_config::benchmark::cases::construction_inputs::tests::the_validation_work_inputs_grow_by_fixed_steps",
            "intlify_config::benchmark::cases::construction_inputs::tests::the_validation_work_inputs_are_refused_at_one_row_whatever_their_sizes",
            "intlify_config::benchmark::bounds::tests::each_named_case_is_a_limit_case_of_its_bound_edge_and_boundary",
            "intlify_config::benchmark::bounds::tests::every_limit_case_is_held_by_the_bound_it_tests",
            "intlify_config::benchmark::work::tests::construction_work_is_the_bounds_totals_and_the_identity_preimage",
        ],
        boundary: &[
            "intlify_config::benchmark::construction::tests::a_construction_case_constructs_from_a_copy_of_its_input",
        ],
        projection: &[],
        checksum: &[
            "intlify_config::benchmark::construction::tests::a_refusal_is_observed_by_its_row_and_hands_its_input_back",
            "intlify_config::benchmark::descriptor::tests::construction_builds_a_fresh_resolver_and_the_identity_reuses_one",
        ],
    }),
    duration("profile_resolver_construct", "construction_identity", Parts {
        registry: &[],
        matrix: &[
            "intlify_config::benchmark::work::tests::construction_work_is_the_bounds_totals_and_the_identity_preimage",
        ],
        boundary: &[],
        projection: &[],
        checksum: &[
            "intlify_config::benchmark::construction::tests::a_constructed_resolver_is_observed_by_the_preimage_of_its_identity",
            "intlify_config::benchmark::descriptor::tests::construction_builds_a_fresh_resolver_and_the_identity_reuses_one",
        ],
    }),
    duration("profile_evidence_materialize", "shared_evidence", Parts {
        registry: &[
            "intlify_config::benchmark::cases::evidence_inputs::tests::the_input_context_refuses_a_candidate_bound_to_another_input",
            "intlify_config::benchmark::cases::evidence_inputs::tests::the_input_context_binds_every_supported_specification",
            "intlify_config::benchmark::cases::context::tests::a_programmatic_evidence_context_binds_its_snapshot",
        ],
        matrix: &[
            "intlify_config::benchmark::cases::evidence_inputs::tests::each_recipe_changes_only_what_it_names",
            "intlify_config::benchmark::cases::evidence_inputs::tests::each_recipe_names_every_member_it_submits_exactly",
            "intlify_config::benchmark::cases::evidence_inputs::tests::each_shared_edge_sits_at_its_count_and_one_under",
            "intlify_config::benchmark::cases::evidence_inputs::tests::each_authority_edge_sits_at_its_count_and_one_under",
            "intlify_config::benchmark::cases::evidence_inputs::tests::each_authority_recipe_changes_only_what_it_names",
            "intlify_config::benchmark::cases::evidence_inputs::tests::only_the_diagnostic_bounds_differ_from_the_capacity",
            "intlify_config::benchmark::cases::evidence_inputs::tests::an_edges_file_names_the_policy_the_collection_submits_first",
            "intlify_config::benchmark::bounds::tests::each_named_case_is_a_limit_case_of_its_bound_edge_and_boundary",
            "intlify_config::benchmark::bounds::tests::every_limit_case_is_held_by_the_bound_it_tests",
            "intlify_config::benchmark::evidence::tests::the_storefront_invocation_is_checked",
            "intlify_config::benchmark::evidence::tests::the_shared_scope_work_is_what_its_bounds_count",
            "intlify_config::benchmark::work::tests::the_shared_evidence_work_counts_what_the_stage_committed",
        ],
        boundary: &[
            "intlify_config::benchmark::descriptor::tests::shared_evidence_descriptor_binds_the_collection",
            "intlify_config::benchmark::evidence::tests::the_file_is_classified_under_the_capabilitys_bounds",
            "intlify_config::benchmark::evidence::tests::the_snapshot_is_classified_under_the_capabilitys_bounds",
            "intlify_config::benchmark::evidence::tests::each_snapshot_is_read_under_the_bounds_it_is_admitted_under",
            "intlify_config::benchmark::evidence::tests::only_the_default_bounds_are_described_as_room_for_every_count",
            "intlify_config::benchmark::evidence::tests::the_vocabulary_slot_asserts_the_sealed_vocabularys_digest",
        ],
        projection: &[],
        checksum: &[
            "intlify_config::benchmark::evidence::tests::the_stage_commits_the_records_of_the_shared_projection",
            "intlify_config::benchmark::evidence::tests::each_recipe_commits_the_shared_domain_whole",
            "intlify_config::benchmark::evidence::tests::every_recipe_has_its_own_shared_observation_and_no_entry_domain",
            "intlify_config::benchmark::evidence::tests::an_exhausted_shared_domain_is_retained_and_observed_with_its_bound",
            "intlify_config::benchmark::evidence::tests::how_a_shared_domain_was_exhausted_is_observed_whole",
            "intlify_config::benchmark::evidence::tests::each_programmatic_stage_shares_the_shared_domain_of_its_files_case",
        ],
    }),
    duration("profile_evidence_materialize", "entry_evidence", Parts {
        registry: &[
            "intlify_config::benchmark::cases::evidence_inputs::tests::the_input_context_refuses_a_candidate_bound_to_another_input",
            "intlify_config::benchmark::cases::evidence_inputs::tests::the_input_context_binds_every_supported_specification",
        ],
        matrix: &[
            "intlify_config::benchmark::cases::evidence_inputs::tests::each_entry_edge_sits_at_its_count_and_one_under",
            "intlify_config::benchmark::cases::evidence_inputs::tests::each_authority_edge_sits_at_its_count_and_one_under",
            "intlify_config::benchmark::cases::evidence_inputs::tests::only_the_truncated_recipe_tightens_a_bound",
            "intlify_config::benchmark::cases::evidence_inputs::tests::only_the_malformed_and_inadmissible_files_are_no_json",
            "intlify_config::benchmark::cases::evidence_inputs::tests::the_inadmissible_file_repeats_a_member_and_holds_a_lone_surrogate",
            "intlify_config::benchmark::bounds::tests::each_named_case_is_a_limit_case_of_its_bound_edge_and_boundary",
            "intlify_config::benchmark::bounds::tests::every_limit_case_is_held_by_the_bound_it_tests",
            "intlify_config::benchmark::evidence::entry::tests::the_invocation_work_is_what_its_bounds_count",
            "intlify_config::benchmark::evidence::entry::tests::the_largest_path_is_what_each_path_bound_counts",
            "intlify_config::benchmark::evidence::entry::tests::the_largest_path_of_a_file_without_a_value_is_its_logical_input_path",
            "intlify_config::benchmark::work::tests::the_entry_evidence_work_counts_what_the_stage_committed",
            "intlify_config::benchmark::work::tests::only_a_required_path_past_its_bound_leaves_the_admitted_counts_unavailable",
        ],
        boundary: &[
            "intlify_config::benchmark::descriptor::tests::entry_evidence_descriptor_binds_the_collection",
            "intlify_config::benchmark::evidence::tests::the_file_is_classified_under_the_capabilitys_bounds",
        ],
        projection: &[],
        checksum: &[
            "intlify_config::benchmark::evidence::entry::tests::the_stage_commits_the_records_of_the_entry_projection",
            "intlify_config::benchmark::evidence::entry::tests::each_recipe_commits_the_entry_domain_whole",
            "intlify_config::benchmark::evidence::entry::tests::every_recipe_has_its_own_entry_observation_and_an_empty_shared_domain",
            "intlify_config::benchmark::evidence::entry::tests::an_exhausted_entry_domain_is_retained_and_observed_with_its_bound",
            "intlify_config::benchmark::evidence::entry::tests::a_logical_input_path_past_its_bound_is_still_measured",
            "intlify_config::benchmark::evidence::entry::tests::a_required_path_past_its_bound_ends_the_invocation_count",
        ],
    }),
    duration("profile_evidence_materialize", "outcome_finalization", Parts {
        registry: &[],
        matrix: &[
            "intlify_config::benchmark::evidence::outcome::tests::each_recipe_finalizes_its_expected_outcome",
            "intlify_config::benchmark::work::tests::the_outcome_finalization_work_counts_the_records_and_the_reserve",
        ],
        boundary: &[
            "intlify_config::benchmark::descriptor::tests::outcome_finalization_descriptor_binds_the_collection",
            "intlify_config::benchmark::evidence::outcome::tests::the_stage_finalizes_the_outcome_the_resolver_builds",
        ],
        projection: &[],
        checksum: &[
            "intlify_config::benchmark::evidence::outcome::tests::every_part_of_the_outcome_is_observed",
            "intlify_config::benchmark::evidence::outcome::tests::every_recipe_has_its_own_outcome_observation",
        ],
    }),
    duration("profile_resolve_e2e", "file_entry_complete_workflow", Parts {
        registry: &[
            "intlify_config::benchmark::cases::context::tests::a_workflow_context_binds_the_state_and_what_it_resolves_first",
            "intlify_config::benchmark::cases::context::tests::a_workflow_context_refuses_any_input_its_recipe_does_not_rebuild",
            "intlify_config::benchmark::cases::workflow_inputs::tests::the_submitted_data_binds_the_supported_pins",
        ],
        matrix: &[
            "intlify_config::benchmark::cases::workflow_inputs::tests::each_recipe_is_admitted_and_resolves_as_declared",
            "intlify_config::benchmark::cases::workflow_inputs::tests::the_capability_widens_only_the_groups_the_invocation_reads",
            "intlify_config::benchmark::cases::workflow_inputs::tests::a_submission_naming_another_identity_is_a_failure",
            "intlify_config::benchmark::workflow::tests::each_recipe_completes_and_its_interval_retains_what_an_untimed_run_does",
            "intlify_config::benchmark::workflow::tests::every_state_is_expected_to_resolve_each_recipe_as_the_reused_resolver_does",
            "intlify_config::benchmark::work::workflow::tests::the_work_counts_what_the_interval_admitted_and_the_outcome_holds",
        ],
        boundary: &[
            "intlify_config::benchmark::workflow::tests::the_interval_is_handed_the_submission_not_an_admitted_set",
        ],
        projection: &[
            "intlify_config::benchmark::shared::plan::tests::a_workflow_case_on_the_core_surface_is_admitted",
        ],
        checksum: &[
            "intlify_config::benchmark::workflow::tests::a_checked_outcome_is_framed_as_the_codec_spells_it",
            "intlify_config::benchmark::workflow::tests::every_part_of_the_outcome_and_the_set_is_observed_in_its_domain",
            "intlify_config::benchmark::workflow::tests::the_admitted_set_is_counted_and_the_bindings_keep_their_bodies",
            "intlify_config::benchmark::workflow::tests::each_state_runs_its_own_work_once_before_every_start_mark",
            "intlify_config::benchmark::workflow::tests::a_case_reused_after_a_blocked_outcome_needs_that_outcome_first",
        ],
    }),
    duration("profile_entry_materialize", "programmatic_snapshot_admission", Parts {
        registry: &[
            "intlify_config::benchmark::cases::context::tests::a_snapshot_context_binds_the_tree_as_submitted_and_its_bounds",
        ],
        matrix: &[
            "intlify_config::benchmark::cases::snapshot_inputs::tests::each_snapshot_copies_the_file_recipe_it_names",
            "intlify_config::benchmark::cases::snapshot_inputs::tests::each_snapshot_submits_what_its_files_bytes_spell",
            "intlify_config::benchmark::cases::snapshot_inputs::tests::a_files_value_is_submitted_as_written_at_every_depth",
            "intlify_config::benchmark::cases::snapshot_inputs::tests::a_deep_value_is_submitted_without_recursion",
            "intlify_config::benchmark::cases::snapshot_inputs::tests::each_edge_is_at_its_count_or_its_first_overrun",
            "intlify_config::benchmark::cases::snapshot_inputs::tests::each_edge_is_on_the_first_recipe_that_reaches_it",
            "intlify_config::benchmark::cases::snapshot_inputs::tests::no_snapshot_reaches_the_single_marker_bound",
            "intlify_config::benchmark::bounds::tests::each_named_case_is_a_limit_case_of_its_bound_edge_and_boundary",
            "intlify_config::benchmark::bounds::tests::every_limit_case_is_held_by_the_bound_it_tests",
            "intlify_config::benchmark::work::snapshot::tests::the_work_counts_the_admitted_tree_and_its_document",
        ],
        boundary: &[
            "intlify_config::benchmark::snapshot_admission::tests::the_interval_is_handed_the_report_and_hands_back_the_document",
            "intlify_config::benchmark::snapshot_admission::tests::each_recipe_is_admitted_in_its_interval_through_its_document",
        ],
        projection: &[],
        checksum: &[
            "intlify_config::benchmark::snapshot_admission::tests::each_case_observes_what_its_expectation_pins",
            "intlify_config::benchmark::snapshot_admission::tests::a_snapshot_frames_the_shared_domain_its_files_case_pins",
            "intlify_config::benchmark::snapshot_admission::tests::the_entry_domain_is_framed_as_the_codec_spells_it",
            "intlify_config::benchmark::snapshot_admission::tests::reversed_members_are_observed_as_the_minimal_snapshot",
            "intlify_config::benchmark::snapshot_admission::tests::a_marked_snapshot_is_admitted_without_a_document",
            "intlify_config::benchmark::snapshot_admission::tests::markers_are_found_in_canonical_order",
        ],
    }),
    duration("profile_resolve_e2e", "programmatic_entry_complete_workflow", Parts {
        registry: &[
            "intlify_config::benchmark::cases::context::tests::a_programmatic_context_binds_the_snapshot_as_submitted",
        ],
        matrix: &[
            "intlify_config::benchmark::cases::workflow_inputs::tests::each_programmatic_recipe_submits_the_value_of_the_file_it_names",
            "intlify_config::benchmark::workflow::tests::a_programmatic_entry_submits_and_counts_the_snapshot_of_its_files_value",
            "intlify_config::benchmark::work::workflow::tests::a_programmatic_entry_counts_its_snapshot_in_place_of_the_file",
        ],
        boundary: &[
            "intlify_config::benchmark::workflow::tests::a_programmatic_entry_is_submitted_in_its_own_slots",
        ],
        projection: &[
            "intlify_config::benchmark::shared::plan::tests::a_workflow_case_on_the_core_surface_is_admitted",
        ],
        checksum: &[
            "intlify_config::benchmark::workflow::tests::a_programmatic_entry_shares_the_shared_domain_of_its_files_case",
        ],
    }),
    duration("profile_resolve_e2e", "materialized_reresolution", Parts {
        registry: &[
            "intlify_config::benchmark::cases::context::tests::a_replay_context_binds_its_submission_and_its_set",
        ],
        matrix: &[
            "intlify_config::benchmark::reresolution::tests::a_case_needs_an_invocation_that_materializes_a_set",
            "intlify_config::benchmark::reresolution::tests::each_declared_recipe_replays_alike_through_either_entry",
            "intlify_config::benchmark::reresolution::tests::a_programmatic_entry_set_replays_as_the_file_set",
            "intlify_config::benchmark::reresolution::tests::a_replay_counts_its_set_and_its_result",
            "intlify_config::benchmark::work::workflow::tests::a_replay_counts_its_set_and_its_result",
        ],
        boundary: &[
            "intlify_config::benchmark::reresolution::tests::the_interval_is_handed_the_retained_set",
        ],
        projection: &[
            "intlify_config::benchmark::shared::plan::tests::a_workflow_case_on_the_core_surface_is_admitted",
        ],
        checksum: &[
            "intlify_config::benchmark::reresolution::tests::a_replay_frames_what_the_invocation_of_its_set_predicts",
            "intlify_config::benchmark::reresolution::tests::each_declared_replay_frames_what_the_invocation_of_its_set_predicts",
            "intlify_config::benchmark::reresolution::tests::a_replay_is_framed_as_the_codec_spells_it",
            "intlify_config::benchmark::reresolution::tests::every_part_of_the_result_is_observed",
            "intlify_config::benchmark::reresolution::tests::a_stale_set_and_a_resolver_defect_are_benchmark_failures",
        ],
    }),
    peak_memory("profile_resolve_peak_memory", "construction_peak_live_memory", Parts {
        registry: &[],
        matrix: &[
            "intlify_config::benchmark::cases::construction_tests::construction_cases_keep_the_304_rows_and_append_after_them",
            "intlify_config::benchmark::cases::construction_tests::the_inputs_that_construct_are_one_construction",
        ],
        boundary: &[
            "intlify_config::benchmark::construction::tests::a_construction_case_constructs_from_a_copy_of_its_input",
        ],
        projection: &[
            "intlify_config::benchmark::shared::plan::tests::a_memory_case_takes_the_grouping_of_its_pair_not_of_its_duration",
        ],
        checksum: &[
            "intlify_config::benchmark::descriptor::tests::construction_builds_a_fresh_resolver_and_the_identity_reuses_one",
        ],
    }),
    peak_memory("profile_resolve_peak_memory", "invocation_peak_live_memory", Parts {
        registry: &[],
        matrix: &[
            "intlify_config::benchmark::workflow::tests::every_state_is_expected_to_resolve_each_recipe_as_the_reused_resolver_does",
            "intlify_config::benchmark::workflow::tests::a_programmatic_entry_submits_and_counts_the_snapshot_of_its_files_value",
        ],
        boundary: &[
            "intlify_config::benchmark::workflow::tests::the_interval_is_handed_the_submission_not_an_admitted_set",
            "intlify_config::benchmark::workflow::tests::a_programmatic_entry_is_submitted_in_its_own_slots",
        ],
        projection: &[],
        checksum: &[
            "intlify_config::benchmark::memory_domain::tests::only_an_invocation_leaves_out_what_the_resolver_held_before",
            "intlify_config::benchmark::workflow::tests::each_state_is_described_in_the_engine_state_its_memory_domain_agrees_with",
        ],
    }),
];

/// The document's form.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct Document {
    revision: &'static str,
    pairs: Vec<PairRow>,
    cases: Vec<CaseRow>,
}

#[derive(Debug, Serialize)]
struct PairRow {
    id: String,
    boundaries: Vec<&'static str>,
    evidence: BTreeSet<&'static str>,
}

#[derive(Debug, Serialize)]
struct CaseRow {
    id: String,
    pairs: Vec<String>,
    evidence: BTreeSet<&'static str>,
}

/// Each metric that measures `case`: duration, and peak live memory where
/// the case's operation has a memory boundary.
fn metrics(case: &Declaration) -> impl Iterator<Item = Metric> + '_ {
    [Metric::WallDuration, Metric::PeakLiveBytes]
        .into_iter()
        .filter(|metric| measures(*metric, case))
}

/// The pair `metric` measures `case` under.
fn pair_of(case: &Declaration, metric: Metric) -> String {
    match (metric, case.operation.peak_memory()) {
        (Metric::PeakLiveBytes, Some(memory)) => format!("{}/{}", memory.phase, memory.cost),
        _ => format!("{}/{}", case.operation.phase(), case.operation.cost()),
    }
}

/// The document's bytes: two-space indentation, members in the order the
/// form holds them, the pairs in the table's order and the cases in the
/// Workload Profile's, each evidence list in byte order, and one final
/// newline.
///
/// # Errors
///
/// Returns the failure to serialize the document, which its form rules out.
pub(super) fn document() -> Result<String, serde_json::Error> {
    let pairs = PAIRS
        .iter()
        .map(|pair| PairRow {
            id: pair.id(),
            boundaries: pair.boundaries(),
            evidence: pair.evidence(),
        })
        .collect();
    let cases = declarations()
        .iter()
        .map(|case| {
            let mut evidence: BTreeSet<&str> = EVERY_CASE.iter().copied().collect();
            let mut pairs = Vec::new();
            for metric in metrics(case) {
                let measured = measured(metric);
                evidence.extend(measured.cases);
                evidence.insert(measured.smoke);
                pairs.push(pair_of(case, metric));
            }
            CaseRow {
                id: case.id(),
                pairs,
                evidence,
            }
        })
        .collect();
    let mut text = serde_json::to_string_pretty(&Document {
        revision: "0",
        pairs,
        cases,
    })?;
    text.push('\n');
    Ok(text)
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, BTreeSet};

    use serde_json::Value;

    use crate::benchmark::bounds::{Edge, REGISTRY};
    use crate::benchmark::cases::registry::Registry;
    use crate::benchmark::profile::AdmittedProfile;
    use crate::benchmark::projection_fixtures::tests::names_a_test;

    use super::*;

    const BOUND_REGISTRY: [&str; 2] = [
        "intlify_config::benchmark::bounds::tests::each_named_case_is_a_limit_case_of_its_bound_edge_and_boundary",
        "intlify_config::benchmark::bounds::tests::every_limit_case_is_held_by_the_bound_it_tests",
    ];

    /// Every list of tests the table names: those of every pair, each
    /// metric's, every case's, and each pair's own.
    fn lists() -> Vec<&'static [&'static str]> {
        let metrics = [&DURATION, &PEAK_MEMORY];
        EVERY_PAIR
            .each()
            .into_iter()
            .chain(metrics.iter().flat_map(|measured| measured.parts.each()))
            .chain([EVERY_CASE])
            .chain(metrics.iter().map(|measured| measured.cases))
            .chain(PAIRS.iter().flat_map(|pair| pair.own.each()))
            .collect()
    }

    /// The written document, parsed.
    fn written() -> Value {
        serde_json::from_str(&document().unwrap()).unwrap()
    }

    /// A row's evidence.
    fn evidence(row: &Value) -> BTreeSet<&str> {
        row["evidence"]
            .as_array()
            .unwrap()
            .iter()
            .map(|each| each.as_str().unwrap())
            .collect()
    }

    #[test]
    fn each_active_pair_is_listed_once_in_the_order_the_profile_measures_it() {
        // Each operation's duration pair, then the memory pair of each
        // operation that has one, each once, in operation order.
        let mut measured: Vec<(&str, &str, Metric)> = Vec::new();
        let durations = Operation::ALL
            .into_iter()
            .map(|operation| (operation.phase(), operation.cost(), Metric::WallDuration));
        let memories = Operation::ALL
            .into_iter()
            .filter_map(Operation::peak_memory)
            .map(|memory| (memory.phase, memory.cost, Metric::PeakLiveBytes));
        for pair in durations.chain(memories) {
            if !measured.contains(&pair) {
                measured.push(pair);
            }
        }
        let listed: Vec<(&str, &str, Metric)> = PAIRS
            .iter()
            .map(|pair| (pair.phase, pair.cost, pair.metric))
            .collect();
        assert_eq!(listed, measured);
        assert_eq!(PAIRS.len(), 22);
        let ids: BTreeSet<String> = PAIRS.iter().map(Pair::id).collect();
        assert_eq!(ids.len(), PAIRS.len());
        // Each duration pair is one operation's interval, and the invocation
        // memory pair one interval for each entry.
        for pair in &PAIRS {
            let boundaries = pair.boundaries();
            let expected = match (pair.metric, pair.cost) {
                (Metric::PeakLiveBytes, "invocation_peak_live_memory") => 2,
                _ => 1,
            };
            assert_eq!(boundaries.len(), expected, "{pair:?}");
        }
        // Every boundary of the profile measures exactly one pair.
        let mut measuring: Vec<&str> = PAIRS.iter().flat_map(Pair::boundaries).collect();
        let mut boundaries: Vec<&str> = Operation::ALL
            .map(Operation::boundary)
            .into_iter()
            .chain(
                Operation::ALL
                    .into_iter()
                    .filter_map(Operation::peak_memory)
                    .map(|memory| memory.boundary),
            )
            .collect();
        measuring.sort_unstable();
        boundaries.sort_unstable();
        assert_eq!(measuring, boundaries);
        assert_eq!(measuring.len(), 23);
    }

    #[test]
    fn each_part_of_each_pair_is_verified_and_profiling_has_a_reason() {
        for pair in &PAIRS {
            for (part, tests) in pair.parts().iter().enumerate() {
                assert!(!tests.is_empty(), "{} part {part}", pair.id());
            }
            // A pair names only what verifies it alone: no test the shared
            // lists already name for it.
            let shared: BTreeSet<&str> = EVERY_PAIR
                .each()
                .into_iter()
                .chain(measured(pair.metric).parts.each())
                .flatten()
                .copied()
                .collect();
            for own in pair.own.each().into_iter().flatten() {
                assert!(!shared.contains(own), "{} {own}", pair.id());
            }
            assert!(pair.evidence().contains(measured(pair.metric).smoke));
        }
        for list in lists() {
            for (index, test) in list.iter().enumerate() {
                assert!(!list[..index].contains(test), "{test}");
            }
        }
        // The reason is a sentence, and both smoke profiles collect with
        // diagnostic profiling disabled.
        assert!(!PROFILING.trim().is_empty() && PROFILING.ends_with('.'));
        let registry = Registry::load().unwrap();
        for profile in [
            AdmittedProfile::smoke(&registry),
            AdmittedProfile::memory_smoke(&registry),
        ] {
            let document = serde_json::to_value(profile.document()).unwrap();
            assert_eq!(document["diagnosticProfiling"], "disabled");
        }
    }

    #[test]
    fn every_named_test_is_a_test_function_where_its_path_says() {
        let named: BTreeSet<&str> = lists().into_iter().flatten().copied().collect();
        for path in &named {
            assert!(names_a_test(path), "{path} names no test");
        }
        assert_eq!(named.len(), 403);
    }

    #[test]
    fn a_pair_names_the_bound_registry_tests_exactly_where_bounds_hold_cases() {
        let holding: BTreeSet<&str> = REGISTRY
            .iter()
            .flat_map(|entry| entry.registration.holdings())
            .filter(|holding| {
                holding
                    .edges()
                    .iter()
                    .any(|(_, edge)| matches!(edge, Edge::Held(_)))
            })
            .map(|holding| holding.boundary)
            .collect();
        let mut naming = 0;
        for pair in &PAIRS {
            let named = BOUND_REGISTRY.map(|test| pair.own.matrix.contains(&test));
            let held = pair.metric == Metric::WallDuration
                && pair
                    .boundaries()
                    .iter()
                    .any(|boundary| holding.contains(boundary));
            assert_eq!(named, [held; 2], "{}", pair.id());
            naming += usize::from(held);
        }
        assert_eq!(naming, 12);
    }

    #[test]
    fn each_smoke_command_is_one_the_repository_s_smoke_script_runs() {
        let manifest = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../package.json");
        let package: Value =
            serde_json::from_str(&std::fs::read_to_string(manifest).unwrap()).unwrap();
        let script = package["scripts"]["bench:config:smoke"].as_str().unwrap();
        assert_eq!(
            script.split(" && ").collect::<Vec<_>>(),
            [DURATION.smoke, PEAK_MEMORY.smoke]
        );
    }

    #[test]
    fn the_document_lists_each_pair_and_each_case_with_its_pairs() {
        let document = written();
        assert_eq!(document["revision"], "0");
        let pairs = document["pairs"].as_array().unwrap();
        assert_eq!(pairs.len(), PAIRS.len());
        for (row, pair) in pairs.iter().zip(&PAIRS) {
            assert_eq!(row["id"], pair.id());
            assert_eq!(row["boundaries"], serde_json::json!(pair.boundaries()));
            // Every test the table names for the pair, and its smoke command.
            let measured = measured(pair.metric);
            let named: BTreeSet<&str> = EVERY_PAIR
                .each()
                .into_iter()
                .chain(measured.parts.each())
                .chain(pair.own.each())
                .flatten()
                .copied()
                .chain([measured.smoke])
                .collect();
            assert_eq!(evidence(row), named, "{}", pair.id());
        }
        // The cases are the Workload Profile's, in its order, each under its
        // operation's pair, and those the memory profile measures under its
        // memory pair too.
        let registry = Registry::load().unwrap();
        let memory = AdmittedProfile::memory_smoke(&registry);
        let peaks: BTreeSet<String> = memory
            .document()
            .cases()
            .iter()
            .map(Declaration::id)
            .collect();
        let cases = document["cases"].as_array().unwrap();
        let profile: Vec<&Declaration> = registry.declarations().collect();
        assert_eq!(cases.len(), profile.len());
        assert_eq!(cases.len(), 572);
        let mut twice = 0;
        for (row, case) in cases.iter().zip(profile) {
            let id = case.id();
            assert_eq!(row["id"], id);
            let operation = case.operation;
            let mut expected = vec![format!("{}/{}", operation.phase(), operation.cost())];
            // The tests of every case, and of every case of each smoke
            // profile that measures it, with that profile's command.
            let mut named: BTreeSet<&str> = EVERY_CASE.iter().copied().collect();
            named.extend(DURATION.cases.iter().chain([&DURATION.smoke]));
            if peaks.contains(&id) {
                let pair = operation.peak_memory().unwrap();
                expected.push(format!("{}/{}", pair.phase, pair.cost));
                named.extend(PEAK_MEMORY.cases.iter().chain([&PEAK_MEMORY.smoke]));
                twice += 1;
            }
            assert_eq!(row["pairs"], serde_json::json!(expected), "{id}");
            assert_eq!(evidence(row), named, "{id}");
        }
        assert_eq!(twice, 73);
        // Every pair measures a case, and every case is listed once.
        let listed: BTreeMap<&str, usize> = cases
            .iter()
            .flat_map(|row| row["pairs"].as_array().unwrap())
            .fold(BTreeMap::new(), |mut counts, pair| {
                *counts.entry(pair.as_str().unwrap()).or_default() += 1;
                counts
            });
        assert_eq!(listed.len(), PAIRS.len());
        let ids: BTreeSet<&str> = cases
            .iter()
            .map(|row| row["id"].as_str().unwrap())
            .collect();
        assert_eq!(ids.len(), cases.len());
    }

    #[test]
    fn each_evidence_list_is_in_byte_order_and_names_each_entry_once() {
        let document = written();
        for row in document["pairs"]
            .as_array()
            .unwrap()
            .iter()
            .chain(document["cases"].as_array().unwrap())
        {
            let evidence: Vec<&str> = row["evidence"]
                .as_array()
                .unwrap()
                .iter()
                .map(|each| each.as_str().unwrap())
                .collect();
            assert!(!evidence.is_empty(), "{}", row["id"]);
            assert!(
                evidence
                    .windows(2)
                    .all(|pair| pair[0].as_bytes() < pair[1].as_bytes()),
                "{}",
                row["id"]
            );
        }
    }

    #[test]
    fn the_committed_document_is_the_one_this_module_writes() {
        assert!(
            include_str!("../../conformance/benchmark-traceability-v0.json") == document().unwrap(),
            "rerun generate_measurement_schema traceability --write"
        );
    }
}
