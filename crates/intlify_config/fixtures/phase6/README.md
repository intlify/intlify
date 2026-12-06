<!-- @license MIT -->

# Phase 6 fixtures

Design 015's Phase 6, Conformance Suite Revision `"0"`, materializes the suite that checks the resolver Phase 5 builds. The Suite Index Schema and the Suite Index pin the construction package, its authorities, and the Registry Package by content. One Case Schema closes the five manifest kinds: Resolver Construction Cases, Resolver Input Admission Cases, Resolver Cases with their paired file and programmatic entries, Handoff Vectors, and Conditional Obligations. The runner opens the suite from the index alone and runs every case. The traceability report gives every subject of the suite one record, and the benchmark's traceability document maps each active phase/cost pair and each case of the Workload Profile to what verifies it. Plan 027 implements the phase. This file maps the phase's completion conditions to the tests and commands that check them, and names what Phase 7 and other designs own.

The suite lives in [`conformance/`](../../conformance/README.md), whose README describes its layout and how the generator writes it. The crate builds the runner, the report, and the generator, an example, with its `conformance` feature.

Each name in a "Checked by" column is a test function in this crate, or, where `_(adapter)_` follows it, in `intlify_locale_icu4x`. `tests/fixture_matrix.rs` reads this file and fails when a named test is not a test where its row says.

## Running them

```sh
# the suite's library tests: the index, the Case Schema, every case, the report
cargo test -p intlify_config --features conformance --lib conformance::

# the generator against the committed suite and report, the runner over every
# case, and the independent Node checkers of the suite, the Case Schema, and
# the report
vp run conformance:check

# the construction artifacts the Suite Index pins
vp run construction:check

# the benchmark profile, measured and re-admitted from disk
vp run bench:config:smoke
```

## Data files

| File | Contents | Read by |
| --- | --- | --- |
| [`conformance/suite-index-v0.json`](../../conformance/suite-index-v0.json) | The Suite Index: the pinned artifacts, the Case Schema, and the five manifest arrays | The runner and `vp run conformance:check` |
| [`conformance/schemas/`](../../conformance/schemas/) | The Suite Index Schema and the Case Schema | The runner, the generator's `--check`, and the Node checkers |
| [`conformance/cases/`](../../conformance/cases/), [`conformance/fixtures/`](../../conformance/fixtures/) | Every manifest and every fixture a manifest references | The runner and the Resolver Case tests |
| [`conformance/traceability-v0.json`](../../conformance/traceability-v0.json) | One record for each subject of each of the fifteen kinds, and no gap | The report tests and `tools/shared-json-vectors/scripts/verify-traceability.mjs` |
| [`conformance/benchmark-traceability-v0.json`](../../conformance/benchmark-traceability-v0.json) | The tests and smoke commands that verify each active pair and each case of the Workload Profile | The report tests and the benchmark's traceability tests |

## Completion conditions

Plan 017 lists seven exit criteria for Phase 6.

| Condition | Checked by |
| --- | --- |
| Fixture discovery reads the Suite Index alone: no directory scan or default finds a fixture | `the_suite_root_is_the_directory_that_holds_the_index`, `the_schema_is_read_from_its_fixed_path_and_must_be_the_pinned_one`, `a_body_may_lie_anywhere_below_the_suite_root`, `a_path_is_suite_root_relative`, `the_case_schema_adds_no_default`, `the_case_and_fixture_directories_hold_only_the_written_files` |
| A missing or malformed fixture is a harness failure, not a resolver failure | `an_index_that_is_missing_or_not_strict_json_does_not_open`, `an_index_the_schema_refuses_does_not_open`, `a_body_that_is_missing_or_changed_does_not_open`, `a_body_reached_through_a_symbolic_link_does_not_open`, `a_construction_fixture_is_verified_before_any_case_runs`, `an_admission_fixture_is_verified_before_any_case_runs`, `a_resolver_case_s_fixtures_are_verified_before_any_case_runs`, `a_case_construction_does_not_meet_does_not_pass`, `each_failure_says_what_failed` |
| The Root Package, every construction authority, and the Registry Package are a closure the Suite Index pins by digest | `a_member_that_pins_another_artifact_is_not_revision_zero`, `roles_out_of_their_order_are_not_revision_zero`, `the_index_names_every_artifact_this_crate_writes`, `the_pinned_schema_digest_is_the_written_schema_s`, `the_profile_specification_is_pinned_by_its_semantic_digest`, `the_construction_precedence_is_the_member_the_index_pins`, and `vp run construction:check` |
| No construction, boundary, resolver, handoff, or conditional rule is left unclassified | `each_case_takes_the_class_of_its_manifest_kind`, `the_boundary_table_is_the_reasons_the_boundaries_give`, `each_precedence_follows_the_general_order_and_its_row`, `the_committed_cases_reach_everything_the_check_registry_allows`, `the_suite_s_own_subjects_are_traced_by_its_manifests`, `each_row_is_one_inactive_manifest` |
| The traceability report's unmapped count is zero | `the_report_is_zero_gap`, `the_committed_report_is_the_one_this_crate_writes`, `every_subject_has_one_record_or_one_gap_and_each_record_has_its_form`, and `vp run conformance:check`, whose independent checker refuses a report with a gap |
| Every implemented production boundary has its required and optional benchmark inventory and the applicable positive, negative, and boundary fixtures of the common projection and report, and the smoke validation succeeds without a numeric threshold | `declared_matrix_is_finite_unique_ordered_and_covers_every_active_boundary`, `registry_identity_revision_codec_and_exact_inventory_are_required`, `not_applicable_requires_both_the_planned_rule_and_independent_owner_proof`, `missing_unsupported_malformed_and_duplicate_native_inputs_keep_the_complete_negative_inventory`, `the_committed_fixtures_are_what_a_fixed_value_run_produces`, `each_fixture_is_admitted_by_its_schema_and_decodes_and_encodes_to_its_own_bytes`, `actual_provider_description_is_supported_without_a_numeric_threshold`, `smoke_profile_fixes_the_complete_inventory_and_observational_sampling`, and `vp run bench:config:smoke` |
| The storage, reuse, and measurement requirements, and profiling verification where it is provided, map to the traceability report; a zero-required-runtime-work claim needs Instrumentation Isolation Evidence | `the_benchmark_s_pairs_and_cases_are_mapped_by_its_document`, `a_benchmark_subject_without_evidence_is_a_gap`, `each_active_pair_is_listed_once_in_the_order_the_profile_measures_it`, `each_part_of_each_pair_is_verified_and_profiling_has_a_reason`, `each_domain_states_the_reuse_state_it_observes`, `each_state_runs_its_own_work_once_before_every_start_mark`, `fresh_and_reused_engines_agree_on_every_semantic_and_work_observation`. Neither smoke profile provides a profiler, and the crate makes no zero-required-runtime-work claim, so neither profiling verification nor Instrumentation Isolation Evidence applies |

Plan 017 also lists seven work items.

| Work item | Checked by |
| --- | --- |
| The Suite Index Schema, the Suite Index, and the content-addressed authority closure | `the_committed_schema_and_index_are_the_ones_this_crate_writes`, `the_written_index_is_valid_against_the_draft_7_schema`, `the_schema_closes_every_object_and_value`, `a_manifest_array_lists_ids_of_its_kind`, `the_committed_suite_opens_and_every_body_it_names_is_verified`, `manifests_are_listed_once_in_ascending_order` |
| The Case Schema, the Resolver Construction Cases, and the Resolver Input Admission Cases | `the_committed_case_schema_is_the_one_this_crate_writes`, `each_manifest_kind_is_closed`, `a_construction_case_expects_an_identity_or_one_closed_reason`, `an_admission_case_pairs_each_boundary_kind_with_its_own_reasons`, `an_admission_case_runs_under_an_established_construction_only`, `a_boundary_kind_needs_an_admitted_and_a_rejected_case`, `the_committed_cases_run_and_pass` |
| The Resolver Cases and the paired file and programmatic fixture harness | `a_resolver_case_pairs_its_entries_or_names_why_one_is_unpaired`, `a_resolver_case_runs_under_an_established_construction_only`, `each_side_submits_through_its_own_adapter`, `a_pair_that_reaches_two_sets_agrees_in_its_identity_only`, `paired_entries_reach_one_set_and_agree`, `a_resolver_case_s_inputs_are_admitted_as_given` |
| The Handoff Vector and Conditional Obligation manifests | `a_handoff_vector_names_its_producer_facts_and_owner`, `a_handoff_vector_reproduces_its_producer`, `a_conditional_obligation_is_one_row_of_the_table`, `a_conditional_obligation_is_inactive_while_nothing_activates_it`, `nothing_activates_an_evaluated_obligation_in_revision_zero` |
| Registry reachability, the zero-gap traceability report, and the review of what the suite covers | `the_committed_cases_reach_everything_the_check_registry_allows`, `a_case_is_traced_through_its_manifest_and_the_checks_it_names`, `the_report_is_zero_gap`. The report traces the suite's own subjects and names no design decision; the review of the phase's completion confirms that the suite and this crate's tests cover the design |
| The golden, mutation, bound and first-over, ordering, and digest and framing vectors | `the_committed_cases_run_and_pass`, `each_relation_holds_on_every_side_both_cases_pair`, `a_relation_that_does_not_hold_fails_on_each_side`, `each_case_sits_at_its_bounds_edge`, `the_twin_s_file_reverses_the_four_objects`, and `vp run vectors:framing:check`, `vp run vectors:snapshot:check`, `vp run vectors:evidence-records:check` |
| The benchmark profile's closed phase/cost table, required-case matrix, result schema, boundary topology, checksum codec, and determinism gate | `declared_matrix_is_finite_unique_ordered_and_covers_every_active_boundary`, `complete_schemas_are_fresh_and_agree_with_the_independent_draft7_oracle`, `an_end_to_end_boundary_names_the_component_boundaries_it_includes`, `checksum_codec_has_canonical_encoding_and_unambiguous_framing`, `the_committed_fixtures_are_what_a_fixed_value_run_produces`, and `vp run bench:config:smoke` |

## Checked without a case

The implementation's tests check this behavior rather than a manifest, and such a test never counts as a resolver pass.

| Behavior | Checked by |
| --- | --- |
| The bound edges no case holds: an edge no input reaches, one no invocation counts against, and a construction-root edge whose input would add megabytes to the suite. The benchmark's bound registry gives each a reason, and no case sits at such an edge | `no_edge_missing_its_case_has_one`, and the benchmark's construction limit cases, the admission cases, and the implementation's tests at the edges themselves |
| A second physical export of the canonicalization data: another blob layout of the same dataset, and a blob without one of its marker families. Building either needs the adapter's data generation, which this crate does not link | `two_layouts_or_moved_sources_keep_one_dataset_and_change_the_artifact` _(adapter)_, which keeps one dataset identity and digest across layouts, and `a_blob_with_a_family_missing_or_added_is_refused_by_name` _(adapter)_, which refuses the blob by the family it lacks |

## What Phase 6 leaves to others

- **The Handoff Vectors** — their owners run them in their own suites, so the report records each as owned elsewhere, and this suite checks that each reproduces its producer's outcome.
- **The Conditional Obligations** — every one is inactive in revision `"0"`, with the reason its row gives, until a cross-version revision, an optional adapter, a dynamic bound, or an owner's consumer form activates it.
- **Live host values and product integration** — Phase 7 inspects live hosts, adds the CLI's file loader, and keeps the inputs a replay reads. The suite checks the trees and closed reports a binding hands over.

## Handoff to Phase 7

Phase 7 builds on this phase:

- The suite's entry-path subset, which each binding or product adapter runs against its own entry.
- The Conditional Obligations that a programmatic binding adapter and a host's Delivery Unit Graph integration activate.
- The benchmark profile, whose core records product integration measures beside its adapter overhead without renaming them.
