<!-- @license MIT -->

# Phase 4 fixtures

Design 015's Phase 4, Target and Compatibility Groups, partitions the Target IDs into Deployment Compatibility Groups exactly, fixes the canonical order of targets, groups, members, and relations, validates the hydration relations, and hands design 020 the Group ID selection vectors. Its resolution phases are 11 to 13: `target-resolution`, `group-resolution`, and `hydration-validation`; `locale-resolution`, Phase 7, checks the target map's and Target IDs' bounds before them. Plan 023 implements them as crate-private semantic state on top of Phase 3's, and plan 024 completes them with 024's hydration roles and static compatibility and with 017's directions. This file maps the phase's coverage to the tests that check it, and names what other phases and designs own.

Like Phase 3, Phase 4 produces no public `LocalizationProjectProfile`, outcome, Finding, or Evidence; Phase 5 builds those from this state. Where a row says a check is blocking, the resolver records a blocking result with 015's code and reason on the unit that found it, and the units that need its value are not evaluated, with that result as their cause.

Each name in a "Checked by" column is a test function in this crate. `tests/fixture_matrix.rs` reads this file and fails when a named test is not a test here. A row naming a later phase or another design states an absence that is a decision, not an oversight.

## Running them

```sh
# every unit and integration test, with the ICU4X provider and the measurements
cargo test -p intlify_config --all-targets --all-features

# the observational measurement, produced and re-admitted from disk
vp run bench:config:smoke
```

## Data files

| File | Contents | Read by |
| --- | --- | --- |
| [`conformance/cases/handoff/`](../../conformance/cases/handoff/) | Twelve Handoff Vectors for 020, one manifest each since Implementation Phase 6: the six selector forms over a profile with one group and over one with two | The conformance runner and the `conformance::handoff_vectors` tests |
| [`src/benchmark/cases/expectations-v0.json`](../../src/benchmark/cases/expectations-v0.json) | The fixed input context, result, and work of every measured case, Phase 4's two operations included | The measurement tests and `bench:config:smoke` |

## Completion conditions

Plan 017 lists five exit criteria for Phase 4.

| Condition | Checked by |
| --- | --- |
| Each Target ID belongs to exactly one group | `targets_partitioned_exactly_once_form_their_groups`, `one_target_in_one_group_is_a_partition`, `a_target_in_no_group_or_in_two_is_no_partition`, `a_target_in_no_group_leaves_only_the_groups_unresolved` |
| The authoring order of members and relations does not change semantic equality | `reordering_targets_and_their_locales_changes_nothing_phase_11_records`, `reordering_groups_and_members_changes_nothing_phase_12_records`, `reordering_relations_changes_nothing_phase_13_records`, `reordering_sets_objects_and_the_collection_changes_no_semantic_state`. Equality is by value; profile equality and the digest are Phase 5's |
| A hydration mismatch is a deterministic blocking result | `equal_endpoints_and_a_repeated_pair_are_invalid_relations`, `an_endpoint_naming_no_target_or_another_groups_member_is_invalid`, `a_target_serving_and_hydrating_in_one_group_takes_two_roles`, `endpoints_with_other_locales_or_defaults_are_incompatible_with_nothing_intersected`, `a_statically_known_incompatibility_blocks_the_relation`, `the_roles_come_from_each_target_profiles_body`. The Finding itself is Phase 5's |
| Requirement planning and linking are not implemented on 015's side | `each_relationship_is_what_015_s_selection_rules_conclude`, `the_two_profiles_hand_over_their_groups_in_canonical_order`: the vectors leave every relationship to 020, and the resolver admits no selector |
| The target and group measurement keeps its Target, Group, membership, and relation work and a deterministic checksum in the common projection, with accounting, diagnostics, and order kept as 026 adopts them | `every_declared_case_is_admitted_against_fixed_input_result_and_work_expectations`, `the_work_counts_the_bounds_units_and_what_resolved`, `the_work_counts_relations_roles_units_and_what_was_checked`, `the_profile_declares_exactly_the_execution_states_its_cases_run_in`, and `vp run bench:config:smoke`. Neither operation reuses an index or scratch, so every case runs fresh (plan 023 decision #15) |

Design 024 defines the hydration roles a Target Profile declares in its body, `ssr-renderer` and `browser-hydration-client`, and the closed static compatibility of two Target Profiles: equal `mf2Specification`, `execution`, and `locale.services`, never their physical dimensions (plan 024). Phase 13 reads both from the Target Profiles Phase 9 resolved, and Phase 11 checks that each target's Target Profile has a direction for each locale it requests, so Phase 4 is complete.

## Acceptance examples

Plan 023 fixes thirteen examples.

| Input | Result | Checked by |
| --- | --- | --- |
| Two targets with their subsets, one overriding the default, in one group with one SSR-to-Browser relation whose endpoints' Target Profiles declare its roles | Phases 11 to 13 admit it: each target's subset and effective default, the group's members, and the relation | `each_target_resolves_its_subset_effective_default_and_target_profile`, `targets_partitioned_exactly_once_form_their_groups`, `fifteens_example_relation_holds_and_keeps_its_pair`, `every_phase_admits_a_complete_invocation` |
| A target subset with a locale the project does not request | `project-profile-target-locales-not-subset`; the other targets are still checked | `a_locale_outside_the_project_is_no_subset_and_the_other_checks_go_on`, `a_target_locale_outside_the_project_leaves_the_target_and_its_relation_unresolved` |
| An override outside the subset, or no override and a project default outside it | `project-profile-target-default-locale-not-supported` with `explicit-override` or `inherited-project-default`; no locale of the subset is picked instead | `an_effective_default_outside_the_subset_says_where_it_came_from`, `an_inherited_default_waits_on_the_project_default_it_inherits` |
| A target in no group, or in two | `project-profile-target-unassigned` or `project-profile-target-assigned-to-multiple-groups`; no partial partition | `a_target_in_no_group_or_in_two_is_no_partition` |
| A member naming no target, or named twice in its group | `project-profile-group-member-unknown` or `project-profile-group-member-duplicate` | `a_member_naming_no_target_is_unknown_and_leaves_no_partition`, `a_member_named_twice_in_its_group_is_one_duplicate` |
| Equal endpoints, an unknown endpoint, another group's member, a repeated pair, or a target in both roles | `project-profile-hydration-relation-invalid` with `equal-endpoint`, `unknown-endpoint`, `cross-group`, `duplicate-relation`, or `dual-role` | `equal_endpoints_and_a_repeated_pair_are_invalid_relations`, `an_endpoint_naming_no_target_or_another_groups_member_is_invalid`, `a_target_serving_and_hydrating_in_one_group_takes_two_roles` |
| Endpoints with other subsets or other effective defaults | `project-profile-hydration-locale-policy-incompatible` with `requested-locales` or `effective-default`; nothing is intersected | `endpoints_with_other_locales_or_defaults_are_incompatible_with_nothing_intersected` |
| An endpoint whose Target Profile lacks its role | `project-profile-hydration-relation-invalid` with `server-capability-missing` or `client-capability-missing` | `the_roles_come_from_each_target_profiles_body`, `a_server_without_its_024_role_leaves_only_the_hydration_unresolved` |
| One server hydrating two clients, and two servers hydrating one client | Both valid | `fan_out_and_fan_in_are_valid` |
| The target map, the group map, members, and relations reordered | An equal state, compared by value | `reordering_targets_and_their_locales_changes_nothing_phase_11_records`, `reordering_groups_and_members_changes_nothing_phase_12_records`, `reordering_relations_changes_nothing_phase_13_records` |
| Each `targetGrouping` bound, and each member's and endpoint's bytes, at their exact value and one more | The exact value holds; one more is a blocking `project-profile-resource-limit-exceeded`, with nothing truncated | `the_map_holds_at_its_bound_and_one_target_more_leaves_every_target_unchecked`, `each_target_id_holds_at_its_bound_and_one_byte_more_blocks_only_that_target`, `the_group_map_holds_at_its_bound_and_one_group_more_leaves_each_group_unchecked`, `every_member_occurrence_counts_toward_the_total_and_one_more_leaves_members_unchecked`, `each_group_id_and_member_count_holds_at_its_bound_and_one_more_blocks_that_group`, `a_member_holds_at_the_target_id_bound_and_one_byte_more_leaves_its_other_checks`, `the_relations_hold_at_their_bound_and_one_occurrence_more_leaves_every_relation_unchecked`, `each_endpoint_holds_at_the_target_id_bound_on_its_own_and_one_byte_more_blocks_its_relation` |
| One group, with the selector omitted or naming it | Vectors in which 020 selects that group | `each_vector_hands_over_its_producer_s_groups_and_their_bindings`, `the_two_profiles_hand_over_their_groups_in_canonical_order` |
| Several groups, with the selector omitted, unknown, repeated, a Target ID, or part of a group | Vectors in which 020 rejects the selection; 020 verifies them | `each_vector_hands_over_its_producer_s_groups_and_their_bindings`, `each_relationship_is_what_015_s_selection_rules_conclude` |

Plan 024 adds six examples of 024's roles and compatibility and of 017's directions.

| Input | Result | Checked by |
| --- | --- | --- |
| 015's example, whose server's Target Profile declares `ssr-renderer` and client's `browser-hydration-client` | The relation holds | `the_roles_come_from_each_target_profiles_body`, `fifteens_example_relation_holds_and_keeps_its_pair` |
| An endpoint whose Target Profile declares no role, whatever its identity says | `server-capability-missing` or `client-capability-missing` | `the_roles_come_from_each_target_profiles_body`, `a_role_is_read_from_the_body_never_from_a_name` |
| Endpoints whose Target Profiles name different `mf2Specification`s | `project-profile-hydration-capability-incompatible` | `a_statically_known_incompatibility_blocks_the_relation` |
| Endpoints whose Target Profiles differ only in mode, adapter, codecs, host, or limits | Compatible | `physical_dimensions_never_make_a_pair_incompatible` |
| A target requesting a locale its Target Profile has no direction for, or only a non-canonical spelling of | `project-profile-target-locale-direction-missing`; only that target does not resolve | `a_requested_locale_without_a_direction_blocks_only_that_target`, `only_a_target_profiles_canonical_entry_directs_a_locale` |
| Roles or directions in another order, and the targets' locales reordered | 017 keeps roles and directions as sets in byte order, so another order is no content at all; reordering the locales changes nothing Phase 11 records | `hydration_roles_are_a_closed_set_in_byte_order`, `directions_are_ordered_by_the_bytes_of_their_locales_without_repeats`, `reordering_targets_and_their_locales_changes_nothing_phase_11_records` |

## The matrix

The rows come from design 015's Coverage inventory, grouped by the resolution phase that checks them.

### Target bounds (Phase 7)

| Requirement | Checked by |
| --- | --- |
| `locale-resolution` checks `maxTargetProfiles` over the Target ID map and then `maxTargetIdBytes` over each Target ID key, each at its exact value and one more | `the_target_bounds_hold_at_their_limits_and_the_ids_wait_on_the_map`, `target_bounds_are_the_sections_target_grouping_bounds`, `the_map_holds_at_its_bound_and_one_target_more_leaves_every_target_unchecked`, `each_target_id_holds_at_its_bound_and_one_byte_more_blocks_only_that_target` |
| A Target ID's bound waits on the map's, and the canonicalization of the target's locales, the Phase 9 resolution of its Target Profile reference, and each of its Phase 11 checks wait on its ID's; a policy's reference waits on neither | `the_target_bounds_hold_at_their_limits_and_the_ids_wait_on_the_map`, `a_target_whose_bounds_do_not_hold_keeps_its_spellings_as_they_are`, `a_target_profile_reference_waits_on_its_target_bounds_and_a_policy_s_does_not`, `a_target_map_over_its_bound_leaves_every_target_profile_reference_waiting`, `the_map_holds_at_its_bound_and_one_target_more_leaves_every_target_unchecked`, `each_target_id_holds_at_its_bound_and_one_byte_more_blocks_only_that_target` |
| Without a confirmed policy, neither bound is checked | `an_unconfirmed_policy_leaves_every_target_bound_not_evaluated` |

### Targets (Phase 11)

| Requirement | Checked by |
| --- | --- |
| Each Target ID entry declares a non-empty subset of the project's requested locales | `a_locale_outside_the_project_is_no_subset_and_the_other_checks_go_on`, `required_collections_and_present_selectors_are_nonempty` |
| An override wins over the project default only inside the target's subset; without one, the project default is inherited only when the subset has it, with no first, sole, sorted, or negotiated locale instead | `each_target_resolves_its_subset_effective_default_and_target_profile`, `an_effective_default_outside_the_subset_says_where_it_came_from`, `an_inherited_default_waits_on_the_project_default_it_inherits` |
| A target excluding a project locale is valid | `each_target_resolves_its_subset_effective_default_and_target_profile` |
| A target's locales are checked even when its Target Profile does not resolve, and a repeated locale leaves the target unresolved | `a_target_profile_phase_9_could_not_resolve_leaves_only_that_target_unresolved`, `a_repeated_target_locale_is_still_checked_but_leaves_the_target_unresolved`, `invalid_target_locales_leave_the_checks_that_need_them_not_evaluated` |
| The Target Profile has a direction for each locale the target requests, by an entry spelled as its canonical form, and a missing one is blocking `project-profile-target-locale-direction-missing`. The check waits only on the target's locales and its Target Profile, and entries for other locales are unused | `a_requested_locale_without_a_direction_blocks_only_that_target`, `only_a_target_profiles_canonical_entry_directs_a_locale`, `a_target_profile_phase_9_could_not_resolve_leaves_only_that_target_unresolved`, `invalid_target_locales_leave_the_checks_that_need_them_not_evaluated` |
| Without a confirmed policy, or a map structural admission did not admit, nothing more is checked | `without_a_confirmed_policy_no_target_is_checked`, `a_map_structural_admission_did_not_admit_has_no_target_unit` |
| Target IDs order by their unsigned bytes | `each_target_is_checked_after_its_bounds_in_phase_7_and_every_phase_10_unit`, `reordering_targets_and_their_locales_changes_nothing_phase_11_records` |

### Groups (Phase 12)

| Requirement | Checked by |
| --- | --- |
| One Target Profile in one single-target group, and several partitioned exactly once | `one_target_in_one_group_is_a_partition`, `targets_partitioned_exactly_once_form_their_groups` |
| Missing or empty groups and duplicate Group IDs are rejected before resolution | `each_required_declaration_member_rejects_omission`, `required_collections_and_present_selectors_are_nonempty`, `unicode_keys_are_decoded_before_scoped_duplicate_detection`, `a_missing_or_empty_group_is_a_finding_and_no_group_is_inferred` |
| Unknown or duplicate members, unassigned targets, and overlapping membership are blocking, with no inferred or partial group | `a_member_naming_no_target_is_unknown_and_leaves_no_partition`, `a_member_named_twice_in_its_group_is_one_duplicate`, `a_target_in_no_group_or_in_two_is_no_partition` |
| Whether a member names a Target ID waits on the target map's bounds, and a target's place only on its own Target ID | `a_member_waits_on_the_target_map_phase_7_bounds`, `a_place_waits_on_its_own_target_id_alone` |
| `maxDeploymentGroups`, `maxGroupIdBytes`, `maxMembersPerGroup`, and `maxMembershipOccurrences` at their exact value and one more, a group's member count waiting on its ID's bytes | `the_group_map_holds_at_its_bound_and_one_group_more_leaves_each_group_unchecked`, `every_member_occurrence_counts_toward_the_total_and_one_more_leaves_members_unchecked`, `each_group_id_and_member_count_holds_at_its_bound_and_one_more_blocks_that_group` |
| Each member's `maxTargetIdBytes` at its exact value and one more, checked on its own before whether it names a Target ID or repeats, with a repeated member one subject | `a_member_holds_at_the_target_id_bound_and_one_byte_more_leaves_its_other_checks`, `a_place_waits_on_its_own_target_id_alone` |
| Without a confirmed policy nothing is checked, and beside a map structural admission did not admit only its two bounds and each declared target's place are recorded, waiting on it | `without_a_confirmed_policy_no_group_is_checked`, `a_group_map_structural_admission_did_not_admit_records_its_bounds_and_each_place` |
| Group IDs and members order by their unsigned bytes | `subjects_order_the_two_bounds_then_groups_members_and_assignments`, `reordering_groups_and_members_changes_nothing_phase_12_records` |

### Hydration (Phase 13)

| Requirement | Checked by |
| --- | --- |
| Hydration is declared only through explicit SSR-to-Browser relations, and a group may have none | `fifteens_example_relation_holds_and_keeps_its_pair` |
| Fan-out and fan-in are valid; duplicate pairs, equal endpoints, endpoints outside the group, a missing role, and one target in both roles are blocking | `fan_out_and_fan_in_are_valid`, `equal_endpoints_and_a_repeated_pair_are_invalid_relations`, `an_endpoint_naming_no_target_or_another_groups_member_is_invalid`, `the_roles_come_from_each_target_profiles_body`, `a_target_serving_and_hydrating_in_one_group_takes_two_roles` |
| A role is the one the Target Profile's body declares in 024's `hydration.roles`, never inferred from a name or an identity | `the_roles_come_from_each_target_profiles_body`, `a_role_is_read_from_the_body_never_from_a_name`, `hydration_roles_are_a_closed_set_in_byte_order`, `an_artifact_that_is_no_target_profile_has_no_role_and_no_compatibility` |
| Both endpoints have equal subsets and effective defaults, and a mismatch is never intersected | `endpoints_with_other_locales_or_defaults_are_incompatible_with_nothing_intersected` |
| A statically known incompatibility of the two Target Profiles, by 024's closed rule, is blocking, and their physical dimensions never are | `a_statically_known_incompatibility_blocks_the_relation`, `physical_dimensions_never_make_a_pair_incompatible` |
| Both endpoints share the project's negotiation profile by construction, so no endpoint-mismatch reason exists | `the_shared_negotiation_profile_is_kept_but_never_compared`, `the_relations_share_the_negotiation_profile_and_never_compare_it` |
| Each check waits only on the facts it compares: each endpoint is checked on its own, a relation with an unresolved target still checks its endpoints, and a relation with an equal, unknown, or outside endpoint still compares the rest | `each_check_waits_only_on_the_facts_it_compares`, `a_relation_with_an_unresolved_target_still_checks_its_endpoints`, `an_endpoint_naming_a_target_waits_on_the_target_map_phase_7_bounds`, `an_endpoint_naming_no_target_or_another_groups_member_is_invalid`, `equal_endpoints_and_a_repeated_pair_are_invalid_relations` |
| `maxHydrationRelations` and each endpoint's own `maxTargetIdBytes` at their exact value and one more, a Target ID's roles waiting only on its own endpoints | `the_relations_hold_at_their_bound_and_one_occurrence_more_leaves_every_relation_unchecked`, `each_endpoint_holds_at_the_target_id_bound_on_its_own_and_one_byte_more_blocks_its_relation` |
| Every check of a group waits on the Group ID map's bound and the group's own ID bytes, and only each endpoint's same-group check on its member count | `every_check_of_a_group_waits_on_its_id_bounds_and_only_membership_on_its_member_count` |
| Without a confirmed policy, or a group map structural admission did not admit, nothing more is checked | `without_a_confirmed_policy_no_relation_is_checked`, `a_group_map_structural_admission_did_not_admit_records_only_the_bound` |
| Each relation is read on its own: the bound counts every occurrence, one that failed holds back no other, and what needs every relation waits on it | `a_relation_that_failed_leaves_the_others_checked`, `the_relation_count_takes_every_occurrence_beside_what_failed`, `the_relation_total_waits_only_when_every_array_failed`, `what_needs_every_relation_waits_on_what_could_not_be_read`, `a_group_whose_key_failed_has_no_relation_subject` |
| A relation with an endpoint that failed is keyed by its content, its other endpoint is checked, and a key that can stand for several values reports the first-over witness | `an_endpoint_that_failed_leaves_the_other_checked`, `the_endpoint_left_reports_what_it_alone_proves`, `a_target_two_relations_give_both_roles_is_found_beside_an_endpoint_that_failed`, `relations_without_an_identity_share_a_subject_and_are_checked_apart`, `an_endpoint_past_its_bound_reports_the_first_over_witness` |
| A relation waits only on the targets it names and the facts it compares; an endpoint is known or in its group by what can be read, and is unproved only when it names none of that | `a_relation_waits_only_on_the_targets_it_names`, `a_relation_beside_a_target_that_failed_waits_only_on_what_it_compares`, `an_endpoint_beside_a_target_key_that_failed_is_unproved_only_when_it_names_none`, `an_endpoint_is_in_its_group_by_the_members_that_can_be_read`, `what_needs_every_target_waits_on_an_undeclared_member` |
| Relations order by `(server, client)`, and every relation's endpoints, the client's field first, before every relation's checks | `subjects_order_the_bound_then_endpoints_relations_and_roles_after_every_phase_12_unit`, `reordering_relations_changes_nothing_phase_13_records` |

### Group selection handed to 020

| Requirement | Checked by |
| --- | --- |
| Omitted and exact selection are equivalent for a one-group profile | `each_vector_hands_over_its_producer_s_groups_and_their_bindings`, `the_two_profiles_hand_over_their_groups_in_canonical_order` |
| With several groups, omission, an unknown Group ID, several selectors, and part of a group fail 020's admission without invalidating the profile | `each_vector_hands_over_its_producer_s_groups_and_their_bindings`, `each_relationship_is_what_015_s_selection_rules_conclude` |
| The producer fields come from the resolver: every group's members with their locale facts, and the bindings planning one group consumes | `each_group_hands_over_its_members_checked_locale_facts`, `planning_a_group_consumes_its_members_target_profiles_and_the_resource_limits`, `a_profile_whose_targets_do_not_all_resolve_hands_over_no_group`, `a_profile_whose_groups_do_not_partition_its_targets_hands_over_no_group`, `reordering_the_profile_changes_nothing_it_hands_over` |
| Membership and relations are semantic, while the selected Group ID stays compiler-transaction input | `the_two_profiles_hand_over_their_groups_in_canonical_order`. The profile equality that includes them is Phase 5's |

### Measurement

| Requirement | Checked by |
| --- | --- |
| `profile_target_group_resolve / target_and_group_resolution` covers Phases 11 and 12 over 015's example, two scales, a reordering, each decision, the failures before them, and the edges of the five bounds the interval counts, of which the Target ID bound's fails in Phase 7 too and leaves the over-bound target's Target Profile reference unresolved in Phase 9; the target map's bound is Phase 7's alone, so its edges are locale policy resolution's | `a_complete_case_resolves_every_target_and_partitions_them`, `each_blocked_recipe_reports_its_one_decision`, `a_prerequisite_failure_leaves_only_what_waits_on_it`, `each_bound_holds_at_its_count_and_one_less_blocks_its_unit`, `the_target_id_bound_is_phase_7_s_too_and_one_less_leaves_its_target_waiting`, `reordering_changes_neither_domain_nor_the_work`, `the_work_counts_the_bounds_units_and_what_resolved` |
| `profile_target_group_resolve / hydration_relation_validation` covers Phase 13 over 015's relation, fans, a scale, a reordering, each code and reason, the failures before them, and the two bounds' edges, with each role declared in a Target Profile's body and every earlier phase, Phase 9 waiting on the target bounds among them, run before the interval | `a_complete_case_keeps_every_declared_relation`, `each_admitted_target_profile_carries_what_its_body_declares`, `the_interval_reads_targets_whose_references_waited_on_their_bounds`, `the_work_counts_relations_roles_units_and_what_was_checked`, `hydration_relation_descriptor_binds_the_configuration_and_the_collection` |
| The rows before them stay byte for byte | `target_group_cases_keep_the_254_rows_and_append_after_them`, `hydration_cases_keep_the_281_rows_and_append_after_them` |

## Rows other phases own

| Requirement | Owner |
| --- | --- |
| Findings, Evidence, outcomes, and the profile equality and digest that include targets, groups, and relations | Phase 5 |
| Resolution from a configuration whose structural admission admitted only part of it | Phase 5 (plan 023 decision ◆#2) |
| The Handoff Vectors' closed schema, the Suite Index, and traceability | Phase 6 |
| Selector admission, Requirement and Message Bundle Plans, graph-artifact applicability, and coverage debt | Design 020 |
| Group-scoped Releases, both hydration outputs in one Release Snapshot, and independent publication of groups | Design 025 |
| Render equivalence between hydration outputs | Designs 026 and 030 |
| The negotiation invocation over a target's subset and effective default | Design 027's runtime, with design 023 bounding each invocation |

## Deliberately not covered in Phase 4

- **Rejecting role-carrying Target Profiles in 024's minimum export** — a rule of 024's exporter, which does not exist yet (016's Phase 5 and design 028 build it).
- **Index and scratch reuse in the target and group measurement** — both operations build a fresh evaluation and state for every case, so there is no reuse to compare (plan 023 decision #15).
