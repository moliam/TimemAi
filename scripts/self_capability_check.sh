#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT_DIR"

run_exact() {
  local package="$1"
  local target_kind="$2"
  local target_name="$3"
  local test_name="$4"
  local -a target_args=()
  case "$target_kind" in
    lib) target_args=(--lib) ;;
    test) target_args=(--test "$target_name") ;;
    *) echo "error: unsupported target kind: $target_kind" >&2; exit 2 ;;
  esac

  local listed count
  listed="$(cargo test -p "$package" "${target_args[@]}" --locked -- --list)"
  count="$(printf '%s\n' "$listed" | sed -n 's/: test$//p' | grep -Fxc "$test_name" || true)"
  if [[ "$count" -ne 1 ]]; then
    echo "error: required self-capability test must exist exactly once: $package $test_name (found $count)" >&2
    exit 1
  fi
  cargo test -p "$package" "${target_args[@]}" --locked "$test_name" -- --exact --test-threads=1
}

run_dimension() {
  echo "== Timem self-capability: $1 =="
}

run_dimension "who / authoritative identity and UI projection"
run_exact timem_session lib "" tests::session_worker_prompt_includes_identity_runtime_surface_and_command_target
run_exact timem_shell lib "" tests::shell_renders_worker_identity_from_lifecycle_topic
run_exact timem lib "" server::tests::real_concurrent_workers_route_final_topics_to_matching_web_sessions

run_dimension "where / platform, cwd, and matching local tools"
run_exact agent_core lib "" capability::tests::platform_profiles_select_only_the_matching_local_command_tool
run_exact agent_core lib "" capability::tests::builtin_run_bash_description_includes_dynamic_os_and_bash_versions
run_exact timem lib "" server::tests::successful_cwd_action_updates_only_its_session_and_reconnect_snapshot

run_dimension "what / restart recovery and direct continuation"
run_exact agent_core lib "" prompt_component_tests::direct_resume_prompt_follows_the_interruption_note_in_component_order
run_exact timem lib "" server::tests::direct_resume_host_constructs_hidden_turn_and_shared_model_input
run_exact timem lib "" server::tests::runtime_restart_keeps_restored_sessions_on_their_stored_cwd_without_a_gate

run_dimension "how / prompt catalog and executable capability parity"
run_exact agent_core lib "" capability::tests::tool_catalog_is_injected_for_the_active_protocol
run_exact agent_core lib "" tool_registry::tests::builtin_registry_lists_all_compiled_tool_callbacks
run_exact agent_core lib "" capability::tests::host_profile_without_bash_keeps_native_commands_but_filters_run_bash

run_dimension "long work / bounded context and resumable compaction"
run_exact agent_core test core_tests long_context_forces_shrink_at_ninety_percent_window_with_compaction_instruction
run_exact agent_core lib "" session_runtime::tests::session_turn_scratch_context_offload_records_id_and_continues
run_exact agent_core lib "" prompt_render::tests::fixed_prompt_guidance_fits_one_page_in_every_mode
run_exact agent_core lib "" prompt_component_tests::resident_skills_survive_compression_without_changing_system_or_replaying_files
run_exact agent_core lib "" prompt_component_tests::resident_prefix_remains_byte_stable_through_tool_continuations_and_rescans
run_exact agent_core lib "" prompt_component_tests::resource_caps_follow_normal_runtime_history_without_rewriting_the_prefix
run_exact agent_core lib "" prompt_component_tests::resource_warning_survives_compaction_once_as_an_ordinary_runtime_note
run_exact agent_core lib "" prompt_component_tests::resident_compaction_matrix_rejects_protected_refs_then_keeps_and_offloads_only_history
run_exact agent_core lib "" prompt_component_tests::compaction_and_retry_dispatch_send_one_trailer_and_one_attachment_card
run_exact agent_core lib "" prompt_component_tests::compact_reject_receipt_survives_output_budget_guard_when_window_is_tight
run_exact agent_core lib "" session_runtime::tests::session_turn_repeated_invalid_compaction_ids_stop_even_without_a_round_limit
run_exact agent_core lib "" prompt_component_tests::emergency_compaction_trims_largest_old_tool_deltas_once_and_preserves_barrier
run_exact agent_core lib "" prompt_render::tests::native_reasoning_upgrade_never_repeats_static_finish_instruction
run_exact agent_core lib "" prompt_cache::tests::quoted_resident_markers_in_a_checkpoint_never_start_new_cache_blocks
run_exact timem_session lib "" tests::resident_refresh_is_consumed_once_and_never_triggers_a_followup_turn
run_exact timem lib "" server::tests::compaction_completion_refreshes_resident_instructions_without_a_synthetic_input
run_exact agent_core test skill_library skill_share_is_idempotent_across_cwds_and_preserves_target_off
run_exact agent_core test skill_library session_skills_snapshot_defaults_once_and_apply_only_on_request
run_exact agent_core test skill_library apply_all_preserves_custom_and_same_name_local_choices
run_exact agent_core lib "" prompt_component_tests::worker_refreshes_applied_defaults_only_on_new_tasks
# Built-in Skills are always on by product rule (no switch at any level), so
# the former "builtin switch takes effect at the next Turn" test no longer
# exists. Its direct successor below refuses the switch and proves the guide
# and its tool stay on in the running Turn, through a same-Turn supplement
# and in the next Turn, with nothing written. Host gating + cannot-be-
# switched-off and the ordinary-Skill turn-boundary test complete the cover.
run_exact agent_core lib "" prompt_component_tests::a_system_level_switch_of_a_builtin_is_refused_and_changes_nothing
run_exact agent_core test skill_library timem_aboutme_requires_host_support_and_cannot_be_switched_off
run_exact agent_core test skill_library skill_changes_follow_turn_boundaries_and_require_review_of_changed_files
run_exact timem lib "" server::tests::builtin_skills_stay_on_for_every_agent_and_cannot_be_switched_at_any_level
run_exact agent_core test skill_library bundled_skills_are_always_on_and_ignore_every_saved_opt_out
run_exact agent_core test skill_library timem_diagram_requires_the_selected_product_document_and_cannot_be_switched_off
run_exact agent_core lib "" prompt_component_tests::diagram_skill_upgrade_keeps_native_tools_and_cannot_be_switched_off
run_exact agent_core lib "" prompt_component_tests::diagram_saved_native_history_restores_without_registering_or_reexecuting_calls
run_exact agent_core lib "" prompt_component_tests::diagram_drafts_readback_and_publications_are_session_scoped
run_exact agent_core lib "" capability::tests::readfile_advertises_session_artifact_access_without_a_drawing_skill
run_exact timem test diagram_cli_tests timem_aboutme_cli_is_scoped_and_requires_fresh_confirmation
run_exact timem lib "" server::tests::timem_aboutme_inventory_filters_mcp_and_protects_timer_identity
run_exact timem lib "" server::tests::timem_aboutme_runtime_changes_next_request_and_rejects_stale_approval
run_exact timem test diagram_cli_tests diagram_cli_help_and_out_of_session_errors_do_not_start_a_host
run_exact timem test diagram_cli_tests diagram_cli_uses_current_session_for_parallel_approved_commands
run_exact timem test diagram_cli_tests diagram_cli_reports_lost_publication_receipt_without_retrying
run_exact timem lib "" server::tests::diagram_preview_restores_only_confirmed_images_through_bounded_history_and_snapshot
run_exact timem lib "" server::tests::published_artifacts_survive_history_trimming_without_collecting_references_or_sources
run_exact agent_core lib "" prompt_component_tests::native_context_compress_persists_summary_after_replacing_all_old_deltas

run_dimension "runtime completeness / terminal ordering and late input ownership"
run_exact agent_core lib "" session_runtime::tests::cancelled_turn_projection_has_one_token_and_authoritative_terminal_order
run_exact agent_core lib "" shell_exec::tests::concurrent_refresh_delivers_each_terminal_update_exactly_once
run_exact timem_session lib "" tests::worker_option_returns_late_supplement_after_preserving_the_first_final_answer
run_exact timem lib "" server::tests::normal_completion_hands_unconsumed_supplement_off_before_ordinary_queue
run_exact timem lib "" server::tests::stopped_primary_turn_preserves_unconsumed_supplements_without_resubmitting
run_exact timem lib "" server::tests::failed_unconsumed_handoff_preserves_final_answer_and_pending_supplement

echo "self_capability_check: ok"
